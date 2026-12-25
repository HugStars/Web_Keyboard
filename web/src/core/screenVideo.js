import { computed, onBeforeUnmount, reactive, ref } from 'vue'
import {
    connectSocket,
    listMonitors,
    onBinaryFrame,
    onSocketClose,
    onSocketMessage,
    onSocketOpen,
    releaseAllInput,
    sendRaw,
    setMonitor,
    wsState
} from '@/core/ws.js'

/** 画质档位定义 */
export const QUALITY_PRESETS = {
    min: { fps: 10, quality: 35, label: '省流 10fps' },
    low: { fps: 20, quality: 50, label: '流畅 20fps' },
    normal: { fps: 30, quality: 65, label: '标准 30fps' },
    high: { fps: 30, quality: 80, label: '高清 30fps' },
    ultra: { fps: 60, quality: 72, label: '60 帧 60fps' }
}

/**
 * 屏幕视频流解码与采集状态管理
 * @param {import('vue').Ref<HTMLCanvasElement|null>} canvasRef 画布引用
 */
export function useScreenVideo(canvasRef) {
    const canH264 = typeof window !== 'undefined' &&
        Boolean(window.isSecureContext) &&
        typeof VideoDecoder !== 'undefined' &&
        typeof EncodedVideoChunk !== 'undefined'

    let savedQuality = 'normal'
    try {
        const stored = localStorage.getItem('rc_quality')
        if (stored && QUALITY_PRESETS[stored]) savedQuality = stored
    } catch {
        // 忽略隐私模式下的存储限制
    }

    const qualityKey = ref(savedQuality)
    const paused = ref(false)
    const selectedCodec = ref(canH264 ? 'h264' : 'jpeg')
    const activeCodec = ref('jpeg')
    const hint = ref('等待画面…')
    const showHint = ref(true)
    const videoStarted = ref(false)
    const lastError = ref('')
    const monitors = ref([])
    const currentMonitor = ref(1)
    const monitorBusy = ref(false)
    const stats = reactive({
        inFps: 0,
        outFps: 0,
        kbps: 0,
        width: 0,
        height: 0,
        activeCodec: 'jpeg',
        targetFps: QUALITY_PRESETS[savedQuality].fps,
        targetQuality: QUALITY_PRESETS[savedQuality].quality
    })

    const activeConfig = computed(() => QUALITY_PRESETS[qualityKey.value] || QUALITY_PRESETS.normal)
    const codecLabel = computed(() => (selectedCodec.value === 'h264' ? 'H.264' : 'MJPEG'))

    let decoder = null
    let decoderConfigKey = ''
    let lastDecodeTs = 0
    let lastSeq = 0
    let pendingFrame = null
    let decoding = false
    let frameCounter = 0
    let receivedCounter = 0
    let receivedBytes = 0
    let waitKeyframe = false
    let keyframeRequested = false
    let h264DecodeErrors = 0
    let h264ErrorWindowAt = 0
    let latestDecodedFrame = null
    let drawScheduled = false
    let videoSubscribed = false
    let statsTimer = null
    let retryTimer = null
    let unmounted = false

    let offMessage = null
    let offBinary = null
    let offOpen = null
    let offClose = null

    /**
     * 设置提示文案并显示提示层
     * @param {string} text 提示文本
     */
    function setHint(text) {
        hint.value = text
        showHint.value = true
    }

    /**
     * 更新画布尺寸与分辨率统计
     * @param {number} width 宽度
     * @param {number} height 高度
     */
    function applyCanvasSize(width, height) {
        const canvas = canvasRef.value
        if (!canvas) return
        if (canvas.width !== width || canvas.height !== height) {
            canvas.width = width
            canvas.height = height
        }
        stats.width = width
        stats.height = height
    }

    /**
     * 重置并释放 H.264 解码器
     */
    function resetH264Decoder() {
        if (decoder) {
            try {
                decoder.close()
            } catch {
                // 解码器可能已关闭
            }
            decoder = null
        }
        decoderConfigKey = ''
        if (latestDecodedFrame) {
            try {
                latestDecodedFrame.close()
            } catch {
                // 忽略释放异常
            }
            latestDecodedFrame = null
        }
        drawScheduled = false
    }

    /**
     * 请求一个关键帧
     */
    function requestKeyframe() {
        if (keyframeRequested) return
        keyframeRequested = true
        sendRaw({ type: 'request_keyframe' })
    }

    /**
     * 回退到 MJPEG 兼容模式
     * @param {string} reason 回退原因
     */
    function fallbackToJpeg(reason) {
        if (selectedCodec.value !== 'h264') return
        selectedCodec.value = 'jpeg'
        waitKeyframe = false
        keyframeRequested = false
        resetH264Decoder()
        if (reason) console.warn('切换至 MJPEG 兼容模式:', reason)
        if (wsState.connected && !paused.value) {
            videoSubscribed = false
            subscribeVideo()
        }
    }

    /**
     * 处理 H.264 解码错误
     * @param {unknown} err 错误对象
     */
    function handleDecoderError(err) {
        console.warn('H.264 解码失败', err)
        resetH264Decoder()
        waitKeyframe = true
        keyframeRequested = false
        const now = performance.now()
        if (now - h264ErrorWindowAt > 5000) {
            h264ErrorWindowAt = now
            h264DecodeErrors = 0
        }
        h264DecodeErrors++
        if (h264DecodeErrors >= 4) {
            fallbackToJpeg('H.264 连续解码失败')
            return
        }
        requestKeyframe()
    }

    /**
     * 按配置创建并配置 H.264 解码器
     * @param {object} config 服务端下发的配置
     * @returns {boolean} 是否配置成功
     */
    function ensureH264Decoder(config) {
        if (!canH264) return false
        const key = `${config.codec}|${config.width}x${config.height}|${config.description}`
        if (decoder && decoderConfigKey === key && decoder.state === 'configured') return true
        resetH264Decoder()
        let pendingDecoder = null
        try {
            const hex = config.description || ''
            const bytes = new Uint8Array(hex.length / 2)
            for (let i = 0; i < bytes.length; i++) {
                bytes[i] = parseInt(hex.substr(i * 2, 2), 16)
            }
            let thisDecoder = null
            const createDecoder = () => new VideoDecoder({
                output: frame => {
                    if (decoder !== thisDecoder) {
                        try {
                            frame.close()
                        } catch {
                            // 忽略释放异常
                        }
                        return
                    }
                    handleDecodedFrame(frame)
                },
                error: err => {
                    if (decoder === thisDecoder) handleDecoderError(err)
                }
            })
            thisDecoder = createDecoder()
            pendingDecoder = thisDecoder
            const baseConfig = {
                codec: config.codec,
                description: bytes,
                codedWidth: config.width,
                codedHeight: config.height,
                optimizeForLatency: true
            }
            try {
                thisDecoder.configure({ ...baseConfig, hardwareAcceleration: 'prefer-hardware' })
            } catch {
                try {
                    thisDecoder.close()
                } catch {
                    // 忽略关闭异常
                }
                thisDecoder = createDecoder()
                pendingDecoder = thisDecoder
                thisDecoder.configure(baseConfig)
            }
            decoder = thisDecoder
            pendingDecoder = null
            decoderConfigKey = key
            lastDecodeTs = 0
            return true
        } catch (err) {
            if (pendingDecoder) {
                try {
                    pendingDecoder.close()
                } catch {
                    // 忽略关闭异常
                }
            }
            decoder = null
            decoderConfigKey = ''
            fallbackToJpeg(`创建解码器失败: ${err}`)
            return false
        }
    }

    /**
     * 保存最新解码帧并通过 requestAnimationFrame 合并绘制
     * @param {VideoFrame} frame 解码帧
     */
    function handleDecodedFrame(frame) {
        if (latestDecodedFrame) {
            try {
                latestDecodedFrame.close()
            } catch {
                // 忽略释放异常
            }
        }
        latestDecodedFrame = frame
        if (drawScheduled) return
        drawScheduled = true
        requestAnimationFrame(drawDecodedFrame)
    }

    /**
     * 绘制最新 H.264 解码帧
     */
    function drawDecodedFrame() {
        drawScheduled = false
        const frame = latestDecodedFrame
        latestDecodedFrame = null
        if (!frame) return
        try {
            const canvas = canvasRef.value
            if (!canvas) return
            const width = frame.displayWidth || frame.codedWidth
            const height = frame.displayHeight || frame.codedHeight
            if (!width || !height) return
            applyCanvasSize(width, height)
            const context = canvas.getContext('2d')
            context.drawImage(frame, 0, 0, width, height)
            frameCounter++
            showHint.value = false
        } catch (err) {
            console.warn('H.264 帧绘制失败', err)
        } finally {
            try {
                frame.close()
            } catch {
                // 忽略释放异常
            }
        }
    }

    /**
     * 解码一帧 MJPEG 并绘制到画布
     */
    async function pumpDecode() {
        if (decoding || !pendingFrame) return
        decoding = true
        const task = pendingFrame
        pendingFrame = null
        try {
            const blob = new Blob([task.jpeg], { type: 'image/jpeg' })
            if (!canvasRef.value) return
            let source
            let cleanup
            if (window.createImageBitmap) {
                source = await createImageBitmap(blob)
                cleanup = () => source.close && source.close()
            } else {
                const url = URL.createObjectURL(blob)
                const image = new Image()
                await new Promise((resolve, reject) => {
                    image.onload = resolve
                    image.onerror = reject
                    image.src = url
                })
                source = image
                cleanup = () => URL.revokeObjectURL(url)
            }
            const canvas = canvasRef.value
            if (!canvas || unmounted) {
                cleanup?.()
                return
            }
            applyCanvasSize(task.width, task.height)
            const context = canvas.getContext('2d')
            context.drawImage(source, 0, 0, task.width, task.height)
            cleanup()
            lastSeq = task.seq
            frameCounter++
            showHint.value = false
        } catch (err) {
            console.warn('视频帧解码失败', err)
        } finally {
            decoding = false
            if (pendingFrame) pumpDecode()
        }
    }

    /**
     * 处理二进制 JPEG 帧
     * @param {ArrayBuffer} buffer 二进制帧
     */
    function handleJpegFrame(buffer) {
        if (activeCodec.value !== 'jpeg' || selectedCodec.value !== 'jpeg') return
        const view = new DataView(buffer)
        const seq = view.getUint32(1)
        if (seq === lastSeq) return
        const width = view.getUint16(13)
        const height = view.getUint16(15)
        if (!width || !height || (seq < lastSeq && lastSeq - seq < 0x80000000)) return
        receivedCounter++
        receivedBytes += buffer.byteLength
        pendingFrame = {
            seq,
            width,
            height,
            jpeg: new Uint8Array(buffer, 20)
        }
        pumpDecode()
    }

    /**
     * 处理二进制 H.264 帧
     * @param {ArrayBuffer} buffer 二进制帧
     * @param {DataView} view 数据视图
     */
    function handleH264Frame(buffer, view) {
        if (activeCodec.value !== 'h264' || selectedCodec.value !== 'h264') return
        const seq = view.getUint32(1)
        if (seq === lastSeq) return
        const width = view.getUint16(13)
        const height = view.getUint16(15)
        const key = (view.getUint8(18) & 0x01) !== 0
        if (!width || !height || (seq < lastSeq && lastSeq - seq < 0x80000000)) return
        receivedCounter++
        receivedBytes += buffer.byteLength
        if (key) {
            keyframeRequested = false
            waitKeyframe = false
        }
        if (!decoder || decoder.state !== 'configured') {
            waitKeyframe = true
            requestKeyframe()
            return
        }
        if (waitKeyframe) {
            if (!key) {
                requestKeyframe()
                return
            }
            waitKeyframe = false
        }
        if (decoder.decodeQueueSize > 30) {
            resetH264Decoder()
            waitKeyframe = true
            keyframeRequested = false
            requestKeyframe()
            return
        }
        const timestamp = Math.max(lastDecodeTs + 1, Math.round(performance.now() * 1000))
        try {
            decoder.decode(new EncodedVideoChunk({
                type: key ? 'key' : 'delta',
                timestamp,
                data: new Uint8Array(buffer, 20)
            }))
            lastDecodeTs = timestamp
            lastSeq = seq
        } catch (err) {
            handleDecoderError(err)
        }
    }

    /**
     * 处理服务端下发的二进制帧
     * @param {ArrayBuffer} buffer 二进制数据
     */
    function handleBinaryFrame(buffer) {
        if (buffer.byteLength < 20) return
        const view = new DataView(buffer)
        const type = view.getUint8(0)
        if (type === 1) handleJpegFrame(buffer)
        else if (type === 2) handleH264Frame(buffer, view)
    }

    /**
     * 订阅视频流
     */
    function subscribeVideo() {
        const config = activeConfig.value
        const sent = sendRaw({
            type: 'subscribe_video',
            fps: config.fps,
            quality: config.quality,
            codec: selectedCodec.value
        })
        if (!sent) return
        videoSubscribed = true
        receivedCounter = 0
        frameCounter = 0
        lastSeq = 0
        pendingFrame = null
    }

    /**
     * 取消订阅视频流
     */
    function unsubscribeVideo() {
        if (sendRaw({ type: 'unsubscribe_video' })) videoSubscribed = false
    }

    /**
     * 服务端文本消息处理
     * @param {object} message 消息
     */
    function handleMessage(message) {
        switch (message.type) {
            case 'video_started': {
                activeCodec.value = message.codec === 'h264' ? 'h264' : 'jpeg'
                stats.activeCodec = activeCodec.value
                videoSubscribed = true
                videoStarted.value = true
                lastSeq = 0
                pendingFrame = null
                receivedCounter = 0
                frameCounter = 0
                h264DecodeErrors = 0
                h264ErrorWindowAt = 0
                keyframeRequested = false
                resetH264Decoder()
                if (activeCodec.value === 'h264') {
                    waitKeyframe = true
                    setHint('正在启动 H.264 解码…')
                } else {
                    waitKeyframe = false
                    setHint('等待画面…')
                }
                break
            }
            case 'video_stopped': {
                videoSubscribed = false
                videoStarted.value = false
                if (message.reason === 'ended' && wsState.connected && !paused.value) {
                    setHint('视频流中断，正在重连…')
                    if (retryTimer) window.clearTimeout(retryTimer)
                    retryTimer = window.setTimeout(() => {
                        retryTimer = null
                        if (wsState.connected && !paused.value && !videoSubscribed) subscribeVideo()
                    }, 600)
                } else if (paused.value) {
                    setHint('画面已暂停')
                }
                break
            }
            case 'h264_config': {
                if (selectedCodec.value === 'h264' && activeCodec.value === 'h264') {
                    ensureH264Decoder(message)
                }
                break
            }
            case 'error': {
                if (message.codec === 'h264' && selectedCodec.value === 'h264') {
                    fallbackToJpeg(message.message)
                    break
                }
                lastError.value = message.message || '服务错误'
                break
            }
            default:
                break
        }
    }

    /**
     * 连接成功后重新订阅
     */
    function handleSocketOpen() {
        lastError.value = ''
        if (!paused.value) subscribeVideo()
        loadMonitors()
    }

    /**
     * 连接断开时清理视频状态
     */
    function handleSocketClose() {
        videoSubscribed = false
        videoStarted.value = false
        waitKeyframe = false
        pendingFrame = null
        resetH264Decoder()
        if (!unmounted && !paused.value) setHint('连接断开，正在重连…')
    }

    /**
     * 切换暂停状态
     */
    function togglePause() {
        paused.value = !paused.value
        if (paused.value) {
            if (wsState.connected) unsubscribeVideo()
            videoStarted.value = false
            resetH264Decoder()
            pendingFrame = null
            setHint('画面已暂停')
        } else {
            resetH264Decoder()
            waitKeyframe = selectedCodec.value === 'h264'
            setHint('正在恢复画面…')
            if (wsState.connected) subscribeVideo()
        }
    }

    /**
     * 切换画质档位
     * @param {string} key 档位键
     */
    function setQuality(key) {
        if (!QUALITY_PRESETS[key] || qualityKey.value === key) return
        qualityKey.value = key
        try {
            localStorage.setItem('rc_quality', key)
        } catch {
            // 忽略隐私模式下的存储限制
        }
        stats.targetFps = QUALITY_PRESETS[key].fps
        stats.targetQuality = QUALITY_PRESETS[key].quality
        if (wsState.connected && !paused.value) {
            videoSubscribed = false
            resetH264Decoder()
            subscribeVideo()
        }
    }

    /**
     * 加载显示器列表
     */
    async function loadMonitors() {
        try {
            const result = await listMonitors()
            monitors.value = Array.isArray(result.monitors) ? result.monitors : []
            currentMonitor.value = Number(result.current) || 1
        } catch {
            // 显示器列表加载失败不影响视频播放
        }
    }

    /**
     * 切换捕获显示器
     * @param {number} index 显示器序号
     * @returns {Promise<{ok: boolean, error?: string}>} 切换结果
     */
    async function switchMonitor(index) {
        if (monitorBusy.value || index === currentMonitor.value) return { ok: true }
        monitorBusy.value = true
        try {
            const result = await setMonitor(index)
            if (!result.ok) return { ok: false, error: result.error || '切换显示器失败' }
            currentMonitor.value = Number(result.index) || index
            if (Array.isArray(result.monitors)) monitors.value = result.monitors
            releaseAllInput()
            resetH264Decoder()
            waitKeyframe = selectedCodec.value === 'h264'
            setHint('正在切换显示器…')
            videoSubscribed = false
            if (!paused.value) subscribeVideo()
            return { ok: true }
        } catch (err) {
            return { ok: false, error: err.message || '切换显示器失败' }
        } finally {
            monitorBusy.value = false
        }
    }

    connectSocket()
    offMessage = onSocketMessage(handleMessage)
    offBinary = onBinaryFrame(handleBinaryFrame)
    offOpen = onSocketOpen(handleSocketOpen)
    offClose = onSocketClose(handleSocketClose)
    if (wsState.connected) {
        if (!paused.value) subscribeVideo()
        loadMonitors()
    }

    statsTimer = window.setInterval(() => {
        stats.inFps = receivedCounter
        stats.outFps = frameCounter
        stats.kbps = Math.round(receivedBytes / 1024)
        receivedCounter = 0
        frameCounter = 0
        receivedBytes = 0
    }, 1000)

    onBeforeUnmount(() => {
        unmounted = true
        if (statsTimer) window.clearInterval(statsTimer)
        if (retryTimer) window.clearTimeout(retryTimer)
        if (wsState.connected) unsubscribeVideo()
        resetH264Decoder()
        if (pendingFrame) pendingFrame = null
        offMessage?.()
        offBinary?.()
        offOpen?.()
        offClose?.()
    })

    // TODO selectedCodec / activeCodec / videoStarted / lastError / subscribeVideo / unsubscribeVideo / loadMonitors 当前页面未使用，保留为组合式 API，确认无外部调用后可精简
    return {
        qualityKey,
        paused,
        selectedCodec,
        activeCodec,
        codecLabel,
        hint,
        showHint,
        videoStarted,
        lastError,
        monitors,
        currentMonitor,
        monitorBusy,
        stats,
        activeConfig,
        subscribeVideo,
        unsubscribeVideo,
        togglePause,
        setQuality,
        loadMonitors,
        switchMonitor
    }
}
