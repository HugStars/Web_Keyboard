import { reactive, ref } from 'vue'
import { inputAllowed, releaseAllInput, sendInput } from '@/core/ws.js'

/**
 * 屏幕画布输入处理（鼠标 / 触控板 / 直接触控 / 滚轮）
 * @param {import('vue').Ref<HTMLCanvasElement|null>} canvasRef 画布引用
 * @param {import('vue').Ref<HTMLElement|null>} stageRef 舞台引用
 * @param {{ isRotated?: () => boolean }} options 额外选项
 */
export function useScreenInput(canvasRef, stageRef, options = {}) {
    const isRotated = options.isRotated || (() => false)
    let savedTouch = 'pad'
    try {
        const value = localStorage.getItem('rc_touch_mode')
        if (value === 'direct' || value === 'pad') savedTouch = value
    } catch {
        // 忽略隐私模式下的存储限制
    }
    const directTouch = ref(savedTouch === 'direct')
    const cursorDot = reactive({ visible: false, x: 0, y: 0 })

    const MoveInterval = 8
    let pendingMove = null
    let pendingRawMove = null
    let moveTimer = null
    let lastMoveAt = 0
    let pendingDeltaX = 0
    let pendingDeltaY = 0
    let deltaFrame = 0
    let canvasScaleX = 0
    let canvasScaleY = 0

    const activePointers = new Map()
    const touchPointers = new Map()
    let touchMode = null
    let touchLongTimer = null
    let touchScrollAccumX = 0
    let touchScrollAccumY = 0
    let touchLastCentroid = null
    let touchLastTapAt = 0
    let touchLastTapX = 0
    let touchLastTapY = 0

    /**
     * 限制数值在 0 到 1 之间
     * @param {number} value 数值
     * @returns {number} 限制结果
     */
    function clamp01(value) {
        return Math.min(1, Math.max(0, value))
    }

    // 缓存画布内部分辨率与显示尺寸比例，避免触摸移动时每次读取布局
    function refreshCanvasScale() {
        const canvas = canvasRef.value
        if (!canvas) {
            canvasScaleX = 0
            canvasScaleY = 0
            return
        }
        const rect = canvas.getBoundingClientRect()
        if (!rect.width || !rect.height) {
            canvasScaleX = 0
            canvasScaleY = 0
            return
        }
        canvasScaleX = canvas.width / rect.width
        canvasScaleY = canvas.height / rect.height
    }

    /**
     * 将屏幕坐标换算成画布归一化坐标（0..65535）与舞台局部像素
     * @param {number} clientX 视口 X
     * @param {number} clientY 视口 Y
     * @returns {{x: number, y: number, localX: number, localY: number}|null} 坐标
     */
    function getNormPoint(clientX, clientY) {
        const canvas = canvasRef.value
        const stage = stageRef.value
        if (!canvas || !stage) return null
        if (isRotated()) {
            const vw = window.innerWidth
            const vh = window.innerHeight
            const W = vh
            const H = vw
            const cw = canvas.offsetWidth || canvas.clientWidth
            const ch = canvas.offsetHeight || canvas.clientHeight
            if (!cw || !ch) return null
            const stageW = stage.offsetWidth || W
            const stageH = stage.offsetHeight || H
            const left = (stageW - cw) / 2
            const top = (stageH - ch) / 2
            const sx = clientX - vw / 2
            const sy = clientY - vh / 2
            const lx = W / 2 + sy
            const ly = H / 2 - sx
            const nx = clamp01((lx - left) / cw)
            const ny = clamp01((ly - top) / ch)
            return {
                x: Math.round(nx * 65535),
                y: Math.round(ny * 65535),
                localX: lx,
                localY: ly
            }
        }
        const rect = canvas.getBoundingClientRect()
        if (!rect.width || !rect.height) return null
        const stageRect = stage.getBoundingClientRect()
        const nx = clamp01((clientX - rect.left) / rect.width)
        const ny = clamp01((clientY - rect.top) / rect.height)
        return {
            x: Math.round(nx * 65535),
            y: Math.round(ny * 65535),
            localX: clientX - stageRect.left,
            localY: clientY - stageRect.top
        }
    }

    /**
     * 更新画布上的虚拟光标点
     * @param {object|null} point 归一化点
     * @param {boolean} visible 是否显示
     */
    function updateCursorDot(point, visible) {
        if (point) {
            cursorDot.x = point.localX
            cursorDot.y = point.localY
        }
        cursorDot.visible = Boolean(visible)
    }

    /**
     * 立即发送缓存的移动事件
     */
    function flushMove() {
        if (moveTimer) {
            window.clearTimeout(moveTimer)
            moveTimer = null
        }
        let point = pendingMove
        pendingMove = null
        const raw = pendingRawMove
        pendingRawMove = null
        if (!point && raw) point = getNormPoint(raw.x, raw.y)
        if (!point) return
        updateCursorDot(point, true)
        lastMoveAt = performance.now()
        sendInput({ type: 'mouse_move', x: point.x, y: point.y })
    }

    // 统一调度绝对移动发送
    function scheduleMove(force) {
        if (force) return flushMove()
        const wait = Math.max(0, MoveInterval - (performance.now() - lastMoveAt))
        if (wait === 0) return flushMove()
        if (!moveTimer) {
            moveTimer = window.setTimeout(() => {
                moveTimer = null
                flushMove()
            }, wait)
        }
    }

    /**
     * 节流发送鼠标移动
     * @param {object} point 目标点
     * @param {boolean} force 是否立即发送
     */
    function queueMove(point, force) {
        pendingRawMove = null
        pendingMove = point
        scheduleMove(force)
    }

    // 缓存客户端坐标，在节流触发时再换算画布归一化坐标
    function queueRawMove(clientX, clientY, force) {
        pendingMove = null
        pendingRawMove = { x: clientX, y: clientY }
        scheduleMove(force)
    }

    /**
     * 将 DOM 鼠标按键转换为协议按键编号
     * @param {number} button DOM 按键编号
     * @returns {number} 协议按键编号
     */
    function domButtonToProtocol(button) {
        if (button === 2) return 1
        if (button === 1) return 2
        if (button === 3) return 3
        if (button === 4) return 4
        return 0
    }

    /**
     * 清除长按计时器
     */
    function clearTouchTimer() {
        if (touchLongTimer) {
            window.clearTimeout(touchLongTimer)
            touchLongTimer = null
        }
    }

    /**
     * 发送一次完整点击
     * @param {number} button 按键编号
     */
    function sendTouchClick(button) {
        sendInput({ type: 'mouse_button', button, down: true })
        sendInput({ type: 'mouse_button', button, down: false })
    }

    /**
     * 计算所有触摸点的质心
     * @returns {{x: number, y: number}|null} 质心
     */
    function touchCentroid() {
        let x = 0
        let y = 0
        let count = 0
        touchPointers.forEach(pointer => {
            x += pointer.lastX
            y += pointer.lastY
            count++
        })
        return count ? { x: x / count, y: y / count } : null
    }

    // 按动画帧合并发送触摸板相对位移，避免高频 pointermove 造成界面卡顿
    function flushRelativeMove() {
        deltaFrame = 0
        const dxPx = pendingDeltaX
        const dyPx = pendingDeltaY
        pendingDeltaX = 0
        pendingDeltaY = 0
        if (dxPx === 0 && dyPx === 0) return
        if (!canvasScaleX || !canvasScaleY) refreshCanvasScale()
        if (!canvasScaleX || !canvasScaleY) return
        const dx = Math.max(-30000, Math.min(30000, Math.round(dxPx * canvasScaleX)))
        const dy = Math.max(-30000, Math.min(30000, Math.round(dyPx * canvasScaleY)))
        if (dx || dy) sendInput({ type: 'mouse_delta', dx, dy })
    }

    /**
     * 累加相对位移并在下一帧统一发送
     * @param {number} dxPx 水平像素位移
     * @param {number} dyPx 垂直像素位移
     */
    function queueRelativeMove(dxPx, dyPx) {
        pendingDeltaX += dxPx
        pendingDeltaY += dyPx
        if (deltaFrame) return
        deltaFrame = window.requestAnimationFrame(flushRelativeMove)
    }

    /**
     * 触摸按下
     * @param {PointerEvent} event 指针事件
     */
    function handleTouchStart(event) {
        const canvas = canvasRef.value
        if (!inputAllowed() || !canvas || !canvas.width) return
        event.preventDefault()
        refreshCanvasScale()
        try {
            canvas.setPointerCapture(event.pointerId)
        } catch {
            // 忽略不支持捕获的环境
        }
        touchPointers.set(event.pointerId, {
            startX: event.clientX,
            startY: event.clientY,
            lastX: event.clientX,
            lastY: event.clientY,
            moved: false,
            secondTap: false
        })
        if (touchPointers.size === 1) {
            clearTouchTimer()
            touchScrollAccumX = 0
            touchScrollAccumY = 0
            const state = touchPointers.get(event.pointerId)
            if (directTouch.value) {
                touchMode = 'direct'
                const point = getNormPoint(event.clientX, event.clientY)
                updateCursorDot(point, true)
                if (point) queueMove(point, true)
                sendInput({ type: 'mouse_button', button: 0, down: true })
                touchLongTimer = window.setTimeout(() => {
                    touchLongTimer = null
                    const current = touchPointers.get(event.pointerId)
                    if (!current || touchPointers.size !== 1 || touchMode !== 'direct' || current.moved) return
                    touchMode = 'long'
                    sendInput({ type: 'mouse_button', button: 0, down: false })
                    sendTouchClick(1)
                    if (navigator.vibrate) navigator.vibrate(25)
                }, 550)
                return
            }
            touchMode = 'pending'
            const sinceTap = performance.now() - touchLastTapAt
            state.secondTap = sinceTap < 360 &&
                Math.hypot(event.clientX - touchLastTapX, event.clientY - touchLastTapY) < 60
            if (!state.secondTap) {
                touchLongTimer = window.setTimeout(() => {
                    touchLongTimer = null
                    const current = touchPointers.get(event.pointerId)
                    if (!current || touchPointers.size !== 1 || touchMode !== 'pending' || current.moved) return
                    touchMode = 'long'
                    sendTouchClick(1)
                    if (navigator.vibrate) navigator.vibrate(25)
                }, 550)
            }
            return
        }
        // 第二根手指按下：切换为双指滚动
        clearTouchTimer()
        if (touchMode === 'drag' || touchMode === 'direct') {
            sendInput({ type: 'mouse_button', button: 0, down: false })
        }
        touchMode = 'scroll'
        touchLastCentroid = touchCentroid()
        touchScrollAccumX = 0
        touchScrollAccumY = 0
    }

    /**
     * 触摸移动
     * @param {PointerEvent} event 指针事件
     */
    function handleTouchMove(event) {
        const canvas = canvasRef.value
        if (!inputAllowed() || !canvas || !canvas.width) return
        const state = touchPointers.get(event.pointerId)
        if (!state) return
        event.preventDefault()
        if (touchPointers.size >= 2 && touchMode === 'scroll') {
            state.lastX = event.clientX
            state.lastY = event.clientY
            const centroid = touchCentroid()
            if (!centroid) return
            if (touchLastCentroid) {
                const dx = centroid.x - touchLastCentroid.x
                const dy = centroid.y - touchLastCentroid.y
                touchScrollAccumX += dx
                touchScrollAccumY += dy
                const step = 36
                if (Math.abs(touchScrollAccumY) >= step) {
                    const notches = Math.trunc(touchScrollAccumY / step)
                    touchScrollAccumY -= notches * step
                    sendInput({ type: 'wheel', delta: notches * 120, horizontal: false })
                }
                if (Math.abs(touchScrollAccumX) >= step) {
                    const notches = Math.trunc(touchScrollAccumX / step)
                    touchScrollAccumX -= notches * step
                    sendInput({ type: 'wheel', delta: notches * 120, horizontal: true })
                }
            }
            touchLastCentroid = centroid
            return
        }
        if (touchPointers.size !== 1 || touchMode === 'suppress' || touchMode === 'scroll') {
            state.lastX = event.clientX
            state.lastY = event.clientY
            return
        }
        if (touchMode === 'direct') {
            if (!state.moved && Math.hypot(event.clientX - state.startX, event.clientY - state.startY) > 8) {
                state.moved = true
                clearTouchTimer()
            }
            state.lastX = event.clientX
            state.lastY = event.clientY
            queueRawMove(event.clientX, event.clientY, false)
            return
        }
        const dxPx = event.clientX - state.lastX
        const dyPx = event.clientY - state.lastY
        const moveX = event.clientX - state.startX
        const moveY = event.clientY - state.startY
        if (!state.moved && Math.hypot(moveX, moveY) > 8) {
            state.moved = true
            clearTouchTimer()
            if (state.secondTap) {
                touchMode = 'drag'
                sendInput({ type: 'mouse_button', button: 0, down: true })
            } else if (touchMode === 'pending') {
                touchMode = 'move'
            }
        }
        state.lastX = event.clientX
        state.lastY = event.clientY
        if (touchMode !== 'move' && touchMode !== 'drag') return
        queueRelativeMove(dxPx, dyPx)
    }

    /**
     * 触摸抬起或取消
     * @param {PointerEvent} event 指针事件
     * @param {boolean} cancelled 是否取消
     */
    function handleTouchEnd(event, cancelled) {
        const state = touchPointers.get(event.pointerId)
        if (!state) return
        touchPointers.delete(event.pointerId)
        if (touchPointers.size === 0) clearTouchTimer()
        if (cancelled) {
            if (touchMode === 'drag' || touchMode === 'direct') {
                sendInput({ type: 'mouse_button', button: 0, down: false })
            }
            if (touchPointers.size === 0) touchMode = null
            return
        }
        if (touchMode === 'scroll') {
            if (touchPointers.size >= 2) {
                touchLastCentroid = touchCentroid()
            } else if (touchPointers.size === 1) {
                touchMode = 'suppress'
                touchLastCentroid = null
            } else {
                touchMode = null
                touchLastCentroid = null
            }
            return
        }
        if (touchMode === 'direct') {
            sendInput({ type: 'mouse_button', button: 0, down: false })
            updateCursorDot(null, false)
            if (touchPointers.size === 0) touchMode = null
            return
        }
        if (touchMode === 'drag') {
            sendInput({ type: 'mouse_button', button: 0, down: false })
            if (touchPointers.size === 0) touchMode = null
            return
        }
        if (touchMode === 'long' || touchMode === 'suppress' || touchMode === 'move') {
            if (touchPointers.size === 0) touchMode = null
            return
        }
        if (touchMode === 'pending' && touchPointers.size === 0 && !state.moved) {
            sendTouchClick(0)
            touchLastTapAt = performance.now()
            touchLastTapX = state.startX
            touchLastTapY = state.startY
        }
        if (touchPointers.size === 0) touchMode = null
    }

    /**
     * 指针按下
     * @param {PointerEvent} event 指针事件
     */
    function handlePointerDown(event) {
        if (event.pointerType === 'touch') {
            handleTouchStart(event)
            return
        }
        const canvas = canvasRef.value
        if (!inputAllowed() || !canvas || !canvas.width) return
        event.preventDefault()
        refreshCanvasScale()
        try {
            canvas.setPointerCapture(event.pointerId)
        } catch {
            // 忽略不支持捕获的环境
        }
        const point = getNormPoint(event.clientX, event.clientY)
        if (!point) return
        updateCursorDot(point, true)
        queueMove(point, true)
        const button = domButtonToProtocol(event.button)
        activePointers.set(event.pointerId, { button })
        sendInput({ type: 'mouse_button', button, down: true })
    }

    /**
     * 指针移动
     * @param {PointerEvent} event 指针事件
     */
    function handlePointerMove(event) {
        if (event.pointerType === 'touch') {
            handleTouchMove(event)
            return
        }
        if (!inputAllowed()) return
        const point = getNormPoint(event.clientX, event.clientY)
        if (!point) return
        updateCursorDot(point, true)
        queueMove(point, false)
    }

    /**
     * 指针抬起或取消
     * @param {PointerEvent} event 指针事件
     * @param {boolean} cancelled 是否取消
     */
    function handlePointerEnd(event, cancelled) {
        if (event.pointerType === 'touch') {
            handleTouchEnd(event, cancelled)
            return
        }
        const point = getNormPoint(event.clientX, event.clientY)
        if (point) {
            updateCursorDot(point, true)
            queueMove(point, true)
        }
        const state = activePointers.get(event.pointerId)
        if (!state) return
        activePointers.delete(event.pointerId)
        sendInput({ type: 'mouse_button', button: state.button, down: false })
    }

    /**
     * 指针离开画布
     */
    function handlePointerLeave() {
        if (activePointers.size === 0 && touchPointers.size === 0) {
            updateCursorDot(null, false)
        }
    }

    /**
     * 滚轮事件
     * @param {WheelEvent} event 滚轮事件
     */
    function handleWheel(event) {
        const canvas = canvasRef.value
        if (!inputAllowed() || !canvas || !canvas.width) return
        event.preventDefault()
        let deltaX = event.deltaX
        let deltaY = event.deltaY
        if (event.deltaMode === 1) {
            deltaX *= 32
            deltaY *= 32
        } else if (event.deltaMode === 2) {
            deltaX *= 400
            deltaY *= 400
        }
        if (deltaY !== 0) {
            const notches = Math.sign(deltaY) * Math.max(1, Math.round(Math.abs(deltaY) / 100))
            sendInput({ type: 'wheel', delta: -notches * 120, horizontal: false })
        }
        if (deltaX !== 0) {
            const notches = Math.sign(deltaX) * Math.max(1, Math.round(Math.abs(deltaX) / 100))
            sendInput({ type: 'wheel', delta: notches * 120, horizontal: true })
        }
    }

    /**
     * 切换触控模式
     */
    function toggleTouchMode() {
        directTouch.value = !directTouch.value
        clearInput()
        try {
            localStorage.setItem('rc_touch_mode', directTouch.value ? 'direct' : 'pad')
        } catch {
            // 忽略隐私模式下的存储限制
        }
    }

    /**
     * 清理当前输入状态并释放远程按键
     */
    function clearInput() {
        clearTouchTimer()
        const canvas = canvasRef.value
        if (canvas?.hasPointerCapture) {
            const pointerIds = new Set([...touchPointers.keys(), ...activePointers.keys()])
            pointerIds.forEach(id => {
                try {
                    if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id)
                } catch {
                    // 忽略已失效的指针捕获
                }
            })
        }
        touchPointers.clear()
        activePointers.clear()
        touchMode = null
        touchLastCentroid = null
        touchScrollAccumX = 0
        touchScrollAccumY = 0
        pendingMove = null
        pendingRawMove = null
        pendingDeltaX = 0
        pendingDeltaY = 0
        canvasScaleX = 0
        canvasScaleY = 0
        if (deltaFrame) {
            window.cancelAnimationFrame(deltaFrame)
            deltaFrame = 0
        }
        if (moveTimer) {
            window.clearTimeout(moveTimer)
            moveTimer = null
        }
        cursorDot.visible = false
        releaseAllInput()
    }

    // TODO getNormPoint / clearInput 当前仅内部调用，页面未使用其返回值，确认无外部调用后可精简返回对象
    return {
        directTouch,
        cursorDot,
        getNormPoint,
        handlePointerDown,
        handlePointerMove,
        handlePointerEnd,
        handlePointerLeave,
        handleWheel,
        toggleTouchMode,
        clearInput
    }
}
