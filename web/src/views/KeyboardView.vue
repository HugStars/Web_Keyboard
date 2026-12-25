<template>
    <div class="page_root keyboard_page immersive_keyboard"
        :class="{ rotate_landscape: autoRotate, read_only: wsState.readOnly }"
        :style="rotateStyle">
        <PageHeader title="虚拟键盘" :subtitle="keyboardStatus"
            :hide-tools="wsState.readOnly" @open-tool="openTool" />

        <main class="ik_main">
            <VirtualKeyboard @open-tool="openTool" />
        </main>

        <ToolDialog :open="toolDialog === 'cmd'" title="命令行" headless @close="toolDialog = null">
            <CmdPanel />
        </ToolDialog>
        <ToolDialog :open="toolDialog === 'processes'" title="进程管理" headless @close="toolDialog = null">
            <ProcessPanel />
        </ToolDialog>
    </div>
</template>

<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'

import PageHeader from '@/components/PageHeader.vue'
import VirtualKeyboard from '@/components/VirtualKeyboard.vue'
import ToolDialog from '@/components/ToolDialog.vue'
import CmdPanel from '@/components/CmdPanel.vue'
import ProcessPanel from '@/components/ProcessPanel.vue'
import { connectSocket, wsState } from '@/core/ws.js'

const route = useRoute()
const embed = computed(() => route.query.embed === '1')
const viewportSize = ref({ w: window.innerWidth, h: window.innerHeight })
const portrait = ref(window.innerHeight > window.innerWidth)
const toolDialog = ref(null)
const keyboardStatus = computed(() => {
    if (wsState.readOnly) return '只读采集模式'
    if (!wsState.connected) return '正在连接控制服务…'
    return wsState.local ? '本机预览' : '在线控制'
})
const autoRotate = computed(() => !embed.value && portrait.value)
const rotateStyle = computed(() => {
    if (!autoRotate.value) return undefined
    return {
        width: `${viewportSize.value.h}px`,
        height: `${viewportSize.value.w}px`
    }
})

/**
 * 键盘页内打开工具弹框
 * @param {'cmd'|'processes'} tool 工具类型
 */
function openTool(tool) {
    if (wsState.readOnly) return
    toolDialog.value = tool
}

/**
 * 只读模式开启时关闭已打开的工具弹框
 */
watch(() => wsState.readOnly, value => {
    if (value) toolDialog.value = null
})

/**
 * 监听窗口方向变化
 */
function onResize() {
    viewportSize.value = { w: window.innerWidth, h: window.innerHeight }
    portrait.value = window.innerHeight > window.innerWidth
}

/**
 * ESC 关闭工具弹框
 * @param {KeyboardEvent} event 键盘事件
 */
function onKeydown(event) {
    if (event.key === 'Escape' && toolDialog.value) {
        toolDialog.value = null
    }
}

onMounted(() => {
    connectSocket()
    window.addEventListener('resize', onResize)
    window.addEventListener('orientationchange', onResize)
    window.addEventListener('keydown', onKeydown)
})

onBeforeUnmount(() => {
    window.removeEventListener('resize', onResize)
    window.removeEventListener('orientationchange', onResize)
    window.removeEventListener('keydown', onKeydown)
})
</script>
