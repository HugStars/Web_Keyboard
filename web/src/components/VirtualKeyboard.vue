<template>
    <section class="vkeyboard">
        <div class="vk_statusbar" :class="{ is_empty: statusbarEmpty }">
            <div class="vk_badges" aria-live="polite">
                <span v-if="capsOn" class="vk_badge is_warn">CAPS</span>
                <span v-if="numOn" class="vk_badge">NUM</span>
                <span v-if="scrollOn" class="vk_badge">SCROLL</span>
                <span v-if="stickyEnabled" class="vk_badge">粘滞键已开启</span>
            </div>
            <div v-if="wsState.local" class="vk_local_inline">
                <span>{{ wsState.localInputEnabled ? '本机预览 · 输入已启用' : '本机预览 · 输入已暂停' }}</span>
                <button type="button" class="vk_local_btn" @click="toggleLocalInput">
                    {{ wsState.localInputEnabled ? '暂停输入' : '启用输入' }}
                </button>
            </div>
        </div>

        <div ref="areaRef" class="vk_area">
            <div v-if="activePanel === 'main'" key="board_main" class="vk_board vk_board_main"
                :style="boardStyle">
                <template v-for="item in MainKeys" :key="item.id">
                    <span v-if="item.kind === 'gap'" class="vk_gap"
                        :style="{ gridColumn: `span ${item.span}` }"></span>
                    <button v-else type="button" class="vk_key" :class="[
                        `is_${item.kind}`,
                        {
                            is_accent: item.accent,
                            is_pressed: isPressed(item),
                            is_on: isActive(item)
                        }
                    ]" :style="{ gridColumn: `span ${item.span}` }" :title="item.label"
                        :aria-label="item.label" @pointerdown.prevent="onKeyDown(item, $event)"
                        @contextmenu.prevent>
                        <span v-if="item.icon" class="vk_key_icon" v-html="item.icon"></span>
                        <span v-else class="vk_key_label">{{ item.label }}</span>
                    </button>
                </template>
            </div>

            <div v-else key="board_control" class="vk_board vk_board_control" :style="boardStyle">
                <template v-for="item in ControlKeys" :key="item.id">
                    <span v-if="item.kind === 'gap'" class="vk_gap"
                        :style="{ gridColumn: `span ${item.span}` }"></span>
                    <button v-else type="button" class="vk_key" :class="[
                        `is_${item.kind}`,
                        {
                            is_accent: item.accent,
                            is_pressed: isPressed(item),
                            is_on: isActive(item)
                        }
                    ]" :style="{ gridColumn: `span ${item.span || 1}` }" :title="item.label"
                        :aria-label="item.label" @pointerdown.prevent="onKeyDown(item, $event)"
                        @contextmenu.prevent>
                        <span v-if="item.icon" class="vk_key_icon" v-html="item.icon"></span>
                        <span v-else class="vk_key_label">{{ item.label }}</span>
                    </button>
                </template>
            </div>
        </div>
    </section>
</template>

<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { ControlKeys, MainKeys } from '@/core/keyboardLayout.js'
import { askConfirm } from '@/core/confirm.js'
import {
    onSocketMessage,
    requestKeyboardState,
    sendInput,
    setLocalInputEnabled,
    wsState
} from '@/core/ws.js'

const emit = defineEmits(['open-tool'])

const activePanel = ref('main')
const stickyEnabled = ref(false)
const capsOn = ref(false)
const numOn = ref(false)
const scrollOn = ref(false)
const statusbarEmpty = computed(() => {
    return !capsOn.value && !numOn.value && !scrollOn.value &&
        !stickyEnabled.value && !wsState.local
})
const pressedKeys = reactive(new Set())
const stickyHeld = reactive(new Set())
const activePointers = new Map()
const pendingActions = new Map()
const flashedId = ref('')
const areaRef = ref(null)
const boardStyle = ref({})
let flashTimer = null
let stateTimer = null
let offMessage = null
let resizeObserver = null

/**
 * 生成按键尺寸相关的 CSS 变量，让圆角、字号与图标随键帽等比缩放
 * @param {number} keySize 键帽边长（px）
 * @param {boolean} controlPanel 是否为 5×5 控制面板
 * @returns {object} CSS 变量集合
 */
function keyVars(keySize, controlPanel = false) {
    const radius = Math.round(Math.min(22, Math.max(8, keySize * 0.22)))
    const font = Math.round(Math.min(17, Math.max(10, keySize * 0.26)))
    const icon = controlPanel
        ? Math.round(Math.min(24, Math.max(13, keySize * 0.3)))
        : Math.round(Math.min(22, Math.max(12, keySize * 0.32)))
    return {
        '--vk_radius': `${radius}px`,
        '--vk_font': `${font}px`,
        '--vk_icon': `${icon}px`
    }
}

/**
 * 计算正方形键帽尺寸并居中布局
 */
function computeBoard() {
    const area = areaRef.value
    if (!area) return
    const width = area.clientWidth
    const height = area.clientHeight
    if (width <= 0 || height <= 0) return
    const gap = width < 560 || height < 340 ? 4 : 5
    if (activePanel.value === 'main') {
        const limitWidth = Math.min(width, 1160)
        const keySize = Math.max(14, Math.min((limitWidth - 14 * gap) / 15, (height - 5 * gap) / 6))
        const boardWidth = 15 * keySize + 14 * gap
        const boardHeight = 6 * keySize + 5 * gap
        const track = Math.max(1, (keySize - gap) / 2)
        boardStyle.value = {
            ...keyVars(keySize),
            width: `${boardWidth}px`,
            height: `${boardHeight}px`,
            gap: `${gap}px`,
            gridTemplateColumns: `repeat(30, ${track}px)`,
            gridTemplateRows: `repeat(6, ${keySize}px)`
        }
        return
    }
    // * 控制面板键帽与主键区比例协调：移动端竖屏下不再铺满半个屏幕
    const mainLimitWidth = Math.min(width, 1160)
    const mainKeySize = Math.max(
        14,
        Math.min((mainLimitWidth - 14 * gap) / 15, (height - 5 * gap) / 6)
    )
    const maxControlKey = Math.min(76, Math.max(38, mainKeySize * 1.5))
    const limitWidth = Math.min(width, 620)
    const keySize = Math.max(
        14,
        Math.min((limitWidth - 4 * gap) / 5, (height - 4 * gap) / 5, maxControlKey)
    )
    const boardSize = 5 * keySize + 4 * gap
    boardStyle.value = {
        ...keyVars(keySize, true),
        width: `${boardSize}px`,
        height: `${boardSize}px`,
        gap: `${gap}px`,
        gridTemplateColumns: `repeat(5, ${keySize}px)`,
        gridTemplateRows: `repeat(5, ${keySize}px)`
    }
}

watch(activePanel, () => {
    nextTick(computeBoard)
})

/**
 * 判断按键是否按下
 * @param {object} item 按键定义
 * @returns {boolean} 是否处于按下状态
 */
function isPressed(item) {
    return pressedKeys.has(item.id) || flashedId.value === item.id
}

/**
 * 判断按键是否处于持续选中状态
 * @param {object} item 按键定义
 * @returns {boolean} 是否选中
 */
function isActive(item) {
    if (item.id === 'CapsLock') return capsOn.value
    if (item.id === 'Viscous') return stickyEnabled.value
    if (item.id === 'Change') return activePanel.value === 'control'
    return stickyHeld.has(item.id)
}

/**
 * 短暂闪烁按键反馈
 * @param {string} id 按键 ID
 */
function flash(id) {
    flashedId.value = id
    if (flashTimer) window.clearTimeout(flashTimer)
    flashTimer = window.setTimeout(() => {
        flashedId.value = ''
    }, 150)
}

/**
 * 短暂发送一个扫描码
 * @param {number} scan 扫描码
 */
function tapScan(scan) {
    sendInput({ type: 'key', scan, down: true })
    sendInput({ type: 'key', scan, down: false })
}

/**
 * 本机预览切换输入开关
 */
function toggleLocalInput() {
    releaseAllHeld()
    setLocalInputEnabled(!wsState.localInputEnabled)
}

/**
 * 查找主键盘按键定义
 * @param {string} id 按键 ID
 * @returns {object|undefined} 按键定义
 */
function findKeyById(id) {
    return MainKeys.find(item => item.id === id)
}

/**
 * 释放所有按住的按键
 */
function releaseAllHeld() {
    stickyHeld.forEach(id => {
        const key = findKeyById(id)
        if (key?.scan) sendInput({ type: 'key', scan: key.scan, down: false })
        pressedKeys.delete(id)
    })
    stickyHeld.clear()
    activePointers.forEach(key => {
        if (key?.scan) sendInput({ type: 'key', scan: key.scan, down: false })
        pressedKeys.delete(key.id)
    })
    activePointers.clear()
    pendingActions.clear()
    pressedKeys.clear()
}

/**
 * 切换粘滞键模式
 */
function toggleSticky() {
    stickyEnabled.value = !stickyEnabled.value
    if (!stickyEnabled.value) {
        stickyHeld.forEach(id => {
            const key = findKeyById(id)
            if (key?.scan) sendInput({ type: 'key', scan: key.scan, down: false })
            pressedKeys.delete(id)
        })
        stickyHeld.clear()
    }
}

/**
 * 发起系统操作请求
 * @param {object} item 操作定义
 */
async function runRequest(item) {
    flash(item.id)
    if (item.confirm) {
        const ok = await askConfirm({
            title: '确认操作',
            message: item.confirm,
            confirmText: '确定',
            danger: item.id === 'Shutdown'
        })
        if (!ok) return
    }
    try {
        await fetch(item.request, { credentials: 'same-origin' })
    } catch (err) {
        console.warn('请求失败', err)
    }
}

/**
 * 处理按键动作
 * @param {object} item 按键定义
 */
function runAction(item) {
    switch (item.action) {
        case 'click': {
            sendInput({ type: 'mouse_button', button: 0, down: true })
            sendInput({ type: 'mouse_button', button: 0, down: false })
            flash(item.id)
            return
        }
        case 'viscous':
            toggleSticky()
            flash(item.id)
            return
        case 'change':
            releaseAllHeld()
            flashedId.value = ''
            if (flashTimer) {
                window.clearTimeout(flashTimer)
                flashTimer = null
            }
            if (document.activeElement instanceof HTMLElement) {
                document.activeElement.blur()
            }
            activePanel.value = activePanel.value === 'main' ? 'control' : 'main'
            return
        case 'cmd':
        case 'processes':
            releaseAllHeld()
            emit('open-tool', item.action)
            return
        case 'screenshot': {
            flash(item.id)
            let shot = null
            try {
                shot = window.open('/screen_shot', '_blank')
            } catch {
                shot = null
            }
            if (!shot || shot.closed) window.location.assign('/screen_shot')
            return
        }
        case 'screen_stream':
            if (window.location.pathname !== '/screen_stream') {
                releaseAllHeld()
                window.location.href = '/screen_stream'
            }
            return
        case 'request':
            runRequest(item)
            return
        default:
            return
    }
}

/**
 * 释放触摸隐式指针捕获，防止页面切换后按压状态残留
 * @param {PointerEvent} event 指针事件
 */
function releaseCapture(event) {
    const el = event.currentTarget
    if (el?.hasPointerCapture?.(event.pointerId)) {
        try {
            el.releasePointerCapture(event.pointerId)
        } catch {
            // 忽略已失效的指针捕获
        }
    }
}

/**
 * 按键按下
 * @param {object} item 按键定义
 * @param {PointerEvent} event 指针事件
 */
function onKeyDown(item, event) {
    if (!item || item.kind === 'gap' || activePointers.has(event.pointerId)) return
    if (item.action) {
        // * 动作键在抬起时触发并释放捕获，避免打开新页面后触摸捕获残留
        releaseCapture(event)
        pendingActions.set(event.pointerId, item)
        return
    }
    if (!item.scan) return
    if (item.kind === 'panel' || item.tap) {
        tapScan(item.scan)
        flash(item.id)
        return
    }
    if (item.kind === 'mod' && stickyEnabled.value) {
        if (stickyHeld.has(item.id)) {
            stickyHeld.delete(item.id)
            pressedKeys.delete(item.id)
            sendInput({ type: 'key', scan: item.scan, down: false })
        } else {
            stickyHeld.add(item.id)
            pressedKeys.add(item.id)
            sendInput({ type: 'key', scan: item.scan, down: true })
        }
        return
    }
    activePointers.set(event.pointerId, item)
    pressedKeys.add(item.id)
    sendInput({ type: 'key', scan: item.scan, down: true })
}

/**
 * 按键抬起
 * @param {PointerEvent} event 指针事件
 */
function onKeyUp(event) {
    const pending = pendingActions.get(event.pointerId)
    if (pending) {
        pendingActions.delete(event.pointerId)
        if (event.type === 'pointerup') runAction(pending)
        return
    }
    const item = activePointers.get(event.pointerId)
    if (!item) return
    activePointers.delete(event.pointerId)
    pressedKeys.delete(item.id)
    sendInput({ type: 'key', scan: item.scan, down: false })
}

/**
 * 键盘状态消息处理
 * @param {object} message 服务端消息
 */
function onMessage(message) {
    if (message.type !== 'keyboard_state') return
    capsOn.value = Boolean(message.caps)
    numOn.value = Boolean(message.num)
    scrollOn.value = Boolean(message.scroll)
}

// 页面隐藏时释放按压状态与待触发动作，避免回退后误触
function onVisibilityChange() {
    if (document.hidden) releaseAllHeld()
}

onMounted(() => {
    window.addEventListener('pointerup', onKeyUp)
    window.addEventListener('pointercancel', onKeyUp)
    window.addEventListener('blur', releaseAllHeld)
    window.addEventListener('pagehide', releaseAllHeld)
    document.addEventListener('visibilitychange', onVisibilityChange)
    offMessage = onSocketMessage(onMessage)
    requestKeyboardState()
    stateTimer = window.setInterval(requestKeyboardState, 500)
    nextTick(computeBoard)
    if (window.ResizeObserver && areaRef.value) {
        resizeObserver = new ResizeObserver(() => computeBoard())
        resizeObserver.observe(areaRef.value)
    }
})

onBeforeUnmount(() => {
    releaseAllHeld()
    window.removeEventListener('pointerup', onKeyUp)
    window.removeEventListener('pointercancel', onKeyUp)
    window.removeEventListener('blur', releaseAllHeld)
    window.removeEventListener('pagehide', releaseAllHeld)
    document.removeEventListener('visibilitychange', onVisibilityChange)
    if (stateTimer) window.clearInterval(stateTimer)
    if (flashTimer) window.clearTimeout(flashTimer)
    if (resizeObserver) resizeObserver.disconnect()
    offMessage?.()
})
</script>
