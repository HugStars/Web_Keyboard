<template>
    <section class="cmd_panel">
        <ToolPanelHead title="命令提示符" link-to="/cmd" :linkable="linkTitle">
            <span class="term_state" :class="`is_${statusType}`">{{ statusText }}</span>
            <button type="button" class="text_btn term_copy" :disabled="!output" @click="copyOutput">复制输出</button>
        </ToolPanelHead>

        <div class="cmd_body">
            <aside class="cmd_side" :class="{ has_history: history.length > 0 }">
                <div class="side_heading">快捷命令</div>
                <div class="preset_list">
                    <button v-for="preset in presets" :key="preset.cmd" type="button" class="preset_item"
                        :disabled="busy" @click="run(preset.cmd)">
                        <span class="preset_label">{{ preset.label }}</span>
                        <code class="preset_cmd">{{ preset.cmd }}</code>
                    </button>
                </div>

                <div class="side_heading side_heading_row">
                    <span>最近使用</span>
                    <button v-if="history.length" type="button" class="text_btn" @click="clearHistory">清空</button>
                </div>
                <div v-if="!history.length" class="side_empty">暂无历史命令</div>
                <div v-else class="history_list">
                    <button v-for="item in history" :key="item" type="button" class="history_item"
                        :title="item" @click="fillCommand(item)">
                        <span>{{ item }}</span>
                    </button>
                </div>
            </aside>

            <div class="cmd_main">
                <pre ref="outputRef" class="term_output">{{ output }}</pre>
                <form class="cmd_form" @submit.prevent="run()">
                    <span class="cmd_prompt" aria-hidden="true"
                        :title="wsState.cwd || 'C:\\'">{{ wsState.cwd || 'C:\\' }}&gt;</span>
                    <WaInput ref="inputRef" v-model="input" class="cmd_input" mono
                        placeholder="输入 CMD 命令，回车执行" enterkeyhint="send" />
                    <button type="submit" class="btn btn_primary" :disabled="busy || !input.trim()">
                        <span v-if="busy" class="btn_spinner" aria-hidden="true"></span>
                        {{ busy ? '执行中' : '运行' }}
                    </button>
                </form>
            </div>
        </div>
    </section>
</template>

<script setup>
import { nextTick, onMounted, ref } from 'vue'
import WaInput from '@/components/WaInput.vue'
import ToolPanelHead from '@/components/ToolPanelHead.vue'
import { runCommand, wsState } from '@/core/ws.js'

defineProps({
    linkTitle: {
        type: Boolean,
        default: true
    }
})

const HISTORY_KEY = 'kb_cmd_history'
const HISTORY_LIMIT = 12

const presets = [
    { label: 'IP 配置', cmd: 'ipconfig' },
    { label: '完整网络信息', cmd: 'ipconfig /all' },
    { label: '系统信息', cmd: 'systeminfo' },
    { label: '进程列表', cmd: 'tasklist' },
    { label: '端口连接', cmd: 'netstat -ano' },
    { label: '测试本机网络', cmd: 'ping 127.0.0.1 -n 2' },
    { label: '当前用户', cmd: 'whoami' },
    { label: '磁盘文件', cmd: 'dir C:\\' },
    { label: 'Windows 版本', cmd: 'ver' },
    { label: '命令帮助', cmd: 'help' }
]

const input = ref('')
const inputRef = ref(null)
const outputRef = ref(null)
const output = ref('等待执行命令…')
const busy = ref(false)
const history = ref([])
const statusType = ref('idle')
const statusText = ref('就绪')

/**
 * 读取本地命令历史
 */
function loadHistory() {
    try {
        const saved = JSON.parse(localStorage.getItem(HISTORY_KEY) || '[]')
        if (Array.isArray(saved)) {
            history.value = saved.filter(item => typeof item === 'string').slice(0, HISTORY_LIMIT)
        }
    } catch {
        history.value = []
    }
}

/**
 * 写入本地命令历史
 */
function saveHistory() {
    try {
        localStorage.setItem(HISTORY_KEY, JSON.stringify(history.value.slice(0, HISTORY_LIMIT)))
    } catch {
        // 忽略隐私模式下的存储限制
    }
}

/**
 * 添加一条命令历史
 * @param {string} command 命令文本
 */
function pushHistory(command) {
    history.value = [command, ...history.value.filter(item => item !== command)].slice(0, HISTORY_LIMIT)
    saveHistory()
}

/**
 * 清空历史命令
 */
function clearHistory() {
    history.value = []
    saveHistory()
}

/**
 * 将历史命令填入输入框
 * @param {string} command 命令文本
 */
function fillCommand(command) {
    input.value = command
    nextTick(() => {
        inputRef.value?.focus()
    })
}

/**
 * 滚动终端输出到底部
 */
function scrollOutput() {
    nextTick(() => {
        if (outputRef.value) outputRef.value.scrollTop = outputRef.value.scrollHeight
    })
}

/**
 * 执行命令并展示输出
 * @param {string} [preset] 快捷命令，可省略使用输入框内容
 */
async function run(preset) {
    const command = (preset ?? input.value).trim()
    if (!command || busy.value) return
    busy.value = true
    statusType.value = 'running'
    statusText.value = '执行中…'
    output.value = `> ${command}\n\n正在执行，请稍候…`
    scrollOutput()
    try {
        const result = await runCommand(command)
        if (result.cwd) wsState.cwd = result.cwd
        const ok = Boolean(result.ok)
        statusType.value = ok ? 'ok' : 'error'
        statusText.value = ok ? '执行完成' : '执行失败'
        output.value = `> ${command}\n\n${result.output || (ok ? '(无输出)' : '命令执行失败')}`
        pushHistory(command)
    } catch (err) {
        statusType.value = 'error'
        statusText.value = '请求失败'
        output.value = `> ${command}\n\n${err.message || err}`
    } finally {
        busy.value = false
        if (preset == null) input.value = ''
        scrollOutput()
    }
}

/**
 * 复制终端输出
 */
async function copyOutput() {
    if (!output.value) return
    try {
        await navigator.clipboard.writeText(output.value)
        const previous = statusText.value
        statusText.value = '已复制到剪贴板'
        window.setTimeout(() => {
            if (!busy.value) statusText.value = previous
        }, 1400)
    } catch {
        statusType.value = 'error'
        statusText.value = '复制失败（需要 HTTPS 或本机环境）'
    }
}

onMounted(loadHistory)
</script>
