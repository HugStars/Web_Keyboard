<template>
    <section class="process_panel">
        <ToolPanelHead title="进程管理" link-to="/processes" :linkable="linkTitle">
            <span class="proc_count">显示 {{ visibleList.length }} / 共 {{ processes.length }} 个进程</span>
        </ToolPanelHead>
        <div class="proc_toolbar">
            <WaInput v-model="keyword" class="search_box" type="search"
                placeholder="搜索进程名或 PID" aria-label="搜索进程" clearable>
                <template #prefix>
                    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
                        stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
                        <circle cx="11" cy="11" r="6.5" />
                        <path d="m16 16 4.5 4.5" />
                    </svg>
                </template>
            </WaInput>
            <div class="proc_tools">
                <WaSelect v-model="sortMode" :options="sortOptions" aria-label="排序方式" />
                <button type="button" class="btn btn_line btn_sm proc_refresh_btn" :disabled="loading"
                    @click="load">
                    {{ loading ? '刷新中' : '刷新' }}
                </button>
            </div>
        </div>
        <div v-if="actionMessage" class="proc_notice" :class="{ is_error: actionError }">
            {{ actionMessage }}
        </div>
        <div class="proc_content">
            <div class="proc_table">
                <div class="proc_row proc_head">
                    <span>进程名称</span>
                    <span>PID</span>
                    <span>内存占用</span>
                    <span class="col_actions">操作</span>
                </div>
                <div class="proc_body">
                    <div v-if="error" class="proc_empty">{{ error }}</div>
                    <div v-else-if="loading && !processes.length" class="proc_empty">正在加载进程列表…</div>
                    <div v-else-if="!visibleList.length" class="proc_empty">
                        {{ keyword ? '没有匹配的进程' : '暂无进程数据' }}
                    </div>
                    <template v-else>
                        <div v-for="proc in visibleList" :key="proc.pid" class="proc_row">
                            <div class="proc_name">
                                <span class="proc_avatar" aria-hidden="true">{{ initial(proc.name) }}</span>
                                <span class="proc_label" :title="proc.name">{{ proc.name || '—' }}</span>
                            </div>
                            <span class="proc_pid">{{ proc.pid }}</span>
                            <div class="proc_mem">
                                <span class="mem_num">{{ Number(proc.memory_mb || 0).toFixed(1) }} MB</span>
                                <span class="mem_bar" aria-hidden="true">
                                    <i :style="{ width: barWidth(proc) }"></i>
                                </span>
                            </div>
                            <div class="proc_actions">
                                <button type="button" class="btn btn_line btn_sm" :disabled="workingPid === proc.pid"
                                    @click="act('restart', proc)">重启</button>
                                <button type="button" class="btn btn_danger btn_sm" :disabled="workingPid === proc.pid"
                                    @click="act('end', proc)">结束</button>
                            </div>
                        </div>
                    </template>
                </div>
            </div>
        </div>
    </section>
</template>

<script setup>
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import WaInput from '@/components/WaInput.vue'
import WaSelect from '@/components/WaSelect.vue'
import ToolPanelHead from '@/components/ToolPanelHead.vue'
import { askConfirm } from '@/core/confirm.js'
import { endProcess, listProcesses, onSocketOpen, restartProcess } from '@/core/ws.js'

defineProps({
    linkTitle: {
        type: Boolean,
        default: true
    }
})

const sortOptions = [
    { value: 'memory', label: '内存降序' },
    { value: 'name', label: '名称排序' },
    { value: 'pid', label: 'PID 排序' }
]

const processes = ref([])
const loading = ref(false)
const error = ref('')
const keyword = ref('')
const sortMode = ref('memory')
const workingPid = ref(null)
const actionMessage = ref('')
const actionError = ref(false)

const visibleList = computed(() => {
    const filter = keyword.value.trim().toLowerCase()
    let list = processes.value.filter(proc => {
        if (!filter) return true
        const name = String(proc.name || '').toLowerCase()
        return name.includes(filter) || String(proc.pid).includes(filter)
    })
    list = list.slice()
    if (sortMode.value === 'name') {
        list.sort((a, b) => String(a.name || '').localeCompare(String(b.name || '')))
    } else if (sortMode.value === 'pid') {
        list.sort((a, b) => Number(a.pid) - Number(b.pid))
    } else {
        list.sort((a, b) => Number(b.memory_mb || 0) - Number(a.memory_mb || 0))
    }
    return list
})

const maxMemory = computed(() => {
    return Math.max(1, ...processes.value.map(proc => Number(proc.memory_mb || 0)))
})

/**
 * 刷新进程列表
 */
async function load() {
    if (loading.value) return
    loading.value = true
    error.value = ''
    try {
        const result = await listProcesses()
        if (result.error) {
            error.value = result.error
            processes.value = []
            return
        }
        processes.value = Array.isArray(result.processes) ? result.processes : []
    } catch (err) {
        error.value = err.message || '获取进程列表失败'
    } finally {
        loading.value = false
    }
}

/**
 * 结束或重启进程
 * @param {'end'|'restart'} action 操作类型
 * @param {object} proc 进程条目
 */
async function act(action, proc) {
    const isRestart = action === 'restart'
    const ok = await askConfirm({
        title: isRestart ? '重启进程' : '结束进程',
        message: `确定${isRestart ? '重启' : '结束'}进程「${proc.name}」(PID ${proc.pid})？`,
        confirmText: isRestart ? '重启' : '结束',
        danger: !isRestart
    })
    if (!ok) return
    workingPid.value = proc.pid
    actionMessage.value = isRestart ? `正在重启 PID ${proc.pid}…` : `正在结束 PID ${proc.pid}…`
    actionError.value = false
    try {
        const result = isRestart ? await restartProcess(proc.pid) : await endProcess(proc.pid)
        actionError.value = !result.ok
        actionMessage.value = result.message || (result.ok ? '操作成功' : '操作失败')
        await load()
    } catch (err) {
        actionError.value = true
        actionMessage.value = err.message || '操作失败'
    } finally {
        workingPid.value = null
    }
}

/**
 * 进程名称首字母
 * @param {string} name 进程名
 * @returns {string} 首字母
 */
function initial(name) {
    return String(name || '?').trim().charAt(0).toUpperCase() || '?'
}

/**
 * 计算内存占用条宽度
 * @param {object} proc 进程条目
 * @returns {string} CSS 宽度
 */
function barWidth(proc) {
    const memory = Number(proc.memory_mb || 0)
    return `${Math.max(2, Math.round((memory / maxMemory.value) * 100))}%`
}

let offOpen = null

onMounted(() => {
    load()
    offOpen = onSocketOpen(() => {
        if (!processes.value.length) load()
    })
})

onBeforeUnmount(() => {
    offOpen?.()
})
</script>
