import { reactive } from 'vue'

/** 全局 WebSocket 连接状态 */
export const wsState = reactive({
    connected: false,
    connecting: false,
    local: false,
    localDetected: false,
    localInputEnabled: false,
    readOnly: false,
    latency: null,
    cwd: ''
})

let socket = null
let reconnectTimer = null
let pingTimer = null
let pingSentAt = 0
let requestSeq = 0
const pending = new Map()
const messageListeners = new Set()
const openListeners = new Set()
const closeListeners = new Set()
const binaryListeners = new Set()

/**
 * 发送原始 JSON 消息
 * @param {object} message 消息体
 * @returns {boolean} 是否发送成功
 */
export function sendRaw(message) {
    if (!socket || socket.readyState !== WebSocket.OPEN) return false
    socket.send(JSON.stringify(message))
    return true
}

/**
 * 判断当前是否允许发送输入事件（本机预览默认暂停）
 * @returns {boolean} 是否允许输入
 */
export function inputAllowed() {
    return !wsState.readOnly && (!wsState.local || wsState.localInputEnabled)
}

/**
 * 发送输入事件
 * @param {object} message 输入消息
 * @returns {boolean} 是否发送成功
 */
export function sendInput(message) {
    if (!inputAllowed()) return false
    return sendRaw(message)
}

/**
 * 释放远程所有已按下按键与鼠标
 */
export function releaseAllInput() {
    sendRaw({ type: 'release_all' })
}

/**
 * 启用或暂停本机预览输入
 * @param {boolean} enabled 是否启用
 */
export function setLocalInputEnabled(enabled) {
    if (!enabled && wsState.localInputEnabled) releaseAllInput()
    wsState.localInputEnabled = Boolean(enabled)
}

/**
 * 注册 JSON 消息监听
 * @param {(message: object) => void} handler 回调
 * @returns {() => void} 取消监听
 */
export function onSocketMessage(handler) {
    messageListeners.add(handler)
    return () => messageListeners.delete(handler)
}

/**
 * 注册连接成功监听
 * @param {() => void} handler 回调
 * @returns {() => void} 取消监听
 */
export function onSocketOpen(handler) {
    openListeners.add(handler)
    return () => openListeners.delete(handler)
}

/**
 * 注册连接断开监听
 * @param {() => void} handler 回调
 * @returns {() => void} 取消监听
 */
export function onSocketClose(handler) {
    closeListeners.add(handler)
    return () => closeListeners.delete(handler)
}

/**
 * 注册二进制视频帧监听
 * @param {(buffer: ArrayBuffer) => void} handler 回调
 * @returns {() => void} 取消监听
 */
export function onBinaryFrame(handler) {
    binaryListeners.add(handler)
    return () => binaryListeners.delete(handler)
}

/**
 * 发送带 id 的请求并等待对应响应
 * @param {string} type 消息类型
 * @param {object} payload 附加参数
 * @param {number} timeout 超时毫秒
 * @returns {Promise<object>} 服务端响应
 */
export function request(type, payload = {}, timeout = 12000) {
    if (!socket || socket.readyState !== WebSocket.OPEN) {
        return Promise.reject(new Error('连接尚未就绪'))
    }
    const id = ++requestSeq
    return new Promise((resolve, reject) => {
        const timer = window.setTimeout(() => {
            pending.delete(id)
            reject(new Error('请求超时'))
        }, timeout)
        pending.set(id, { resolve, reject, timer })
        socket.send(JSON.stringify({ type, id, ...payload }))
    })
}

/**
 * 请求执行 CMD 命令
 * @param {string} command 命令文本
 * @returns {Promise<{ok: boolean, output: string}>} 执行结果
 */
export function runCommand(command) {
    return request('run_command', { command }, 20000)
}

/**
 * 请求进程列表
 * @returns {Promise<{processes: Array}>} 进程数据
 */
export function listProcesses() {
    return request('list_processes', {}, 12000)
}

/**
 * 结束指定进程
 * @param {number} pid 进程 PID
 * @returns {Promise<{ok: boolean, message: string}>} 操作结果
 */
export function endProcess(pid) {
    return request('end_process', { pid }, 12000)
}

/**
 * 重启指定进程
 * @param {number} pid 进程 PID
 * @returns {Promise<{ok: boolean, message: string}>} 操作结果
 */
export function restartProcess(pid) {
    return request('restart_process', { pid }, 15000)
}

/**
 * 请求显示器列表
 * @returns {Promise<{monitors: Array, current: number}>} 显示器数据
 */
export function listMonitors() {
    return request('list_monitors', {}, 8000)
}

/**
 * 切换捕获显示器
 * @param {number} index 显示器序号（从 1 开始）
 * @returns {Promise<{ok: boolean, index?: number}>} 切换结果
 */
export function setMonitor(index) {
    return request('set_monitor', { index }, 18000)
}

/**
 * 切换只读采集模式
 * @param {boolean} enabled 是否开启只读
 * @returns {Promise<{readOnly?: boolean}>} 切换结果
 */
export function setReadOnly(enabled) {
    return request('set_read_only', { read_only: Boolean(enabled) }, 8000)
}

/**
 * 请求键盘锁定状态（服务端异步回复 keyboard_state）
 */
export function requestKeyboardState() {
    sendRaw({ type: 'get_keyboard_state' })
}

/**
 * 处理服务端文本消息
 * @param {string} raw 原始 JSON 文本
 */
function handleTextMessage(raw) {
    let message
    try {
        message = JSON.parse(raw)
    } catch {
        return
    }
    if (message.type === 'hello') {
        const nextLocal = Boolean(message.local)
        if (nextLocal && !wsState.local) wsState.localInputEnabled = false
        wsState.local = nextLocal
        wsState.localDetected = true
        wsState.readOnly = Boolean(message.readOnly)
        if (typeof message.cwd === 'string') wsState.cwd = message.cwd
    }
    if (message.type === 'read_only') {
        wsState.readOnly = Boolean(message.readOnly)
    }
    if (message.type === 'pong') {
        if (pingSentAt > 0) {
            wsState.latency = Math.max(0, Math.round(performance.now() - pingSentAt))
            pingSentAt = 0
        }
        return
    }
    if (message.id != null && pending.has(message.id)) {
        const task = pending.get(message.id)
        pending.delete(message.id)
        window.clearTimeout(task.timer)
        task.resolve(message)
    }
    messageListeners.forEach(handler => {
        try {
            handler(message)
        } catch (err) {
            console.warn('消息处理失败', err)
        }
    })
}

/**
 * 开始延迟探测
 */
function startPing() {
    stopPing()
    const ping = () => {
        if (!socket || socket.readyState !== WebSocket.OPEN) return
        pingSentAt = performance.now()
        socket.send(JSON.stringify({ type: 'ping' }))
    }
    ping()
    pingTimer = window.setInterval(ping, 2500)
}

/**
 * 停止延迟探测
 */
function stopPing() {
    if (pingTimer) {
        window.clearInterval(pingTimer)
        pingTimer = null
    }
    pingSentAt = 0
}

/**
 * 拒绝所有等待中的请求
 * @param {string} reason 失败原因
 */
function rejectPending(reason) {
    pending.forEach(task => {
        window.clearTimeout(task.timer)
        task.reject(new Error(reason))
    })
    pending.clear()
}

/**
 * 建立 WebSocket 连接（单例，断线自动重连）
 */
export function connectSocket() {
    if (socket && (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING)) {
        return
    }
    if (reconnectTimer) {
        window.clearTimeout(reconnectTimer)
        reconnectTimer = null
    }
    wsState.connecting = true
    wsState.local = false
    wsState.localDetected = false
    wsState.localInputEnabled = false
    const protocol = location.protocol === 'https:' ? 'wss' : 'ws'
    const current = new WebSocket(`${protocol}://${location.host}/ws`)
    current.binaryType = 'arraybuffer'
    socket = current

    current.onopen = () => {
        if (socket !== current) return
        wsState.connected = true
        wsState.connecting = false
        startPing()
        openListeners.forEach(handler => handler())
    }

    current.onmessage = event => {
        if (socket !== current) return
        if (typeof event.data === 'string') {
            handleTextMessage(event.data)
            return
        }
        if (event.data instanceof ArrayBuffer) {
            binaryListeners.forEach(handler => {
                try {
                    handler(event.data)
                } catch (err) {
                    console.warn('视频帧处理失败', err)
                }
            })
        }
    }

    current.onclose = () => {
        if (socket === current) socket = null
        wsState.connected = false
        wsState.connecting = false
        wsState.local = false
        wsState.localDetected = false
        wsState.localInputEnabled = false
        wsState.readOnly = false
        stopPing()
        rejectPending('连接已断开')
        closeListeners.forEach(handler => handler())
        if (!reconnectTimer) {
            reconnectTimer = window.setTimeout(() => {
                reconnectTimer = null
                connectSocket()
            }, 900)
        }
    }

    current.onerror = () => {
        if (socket === current) wsState.connecting = false
    }
}
