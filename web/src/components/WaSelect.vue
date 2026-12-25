<template>
    <div ref="rootRef" class="wa_select" :class="{ is_disabled: disabled, is_open: open }">
        <button ref="triggerRef" type="button" class="wa_select_trigger" :disabled="disabled"
            :title="selectedOption ? selectedOption.label : placeholder" :aria-label="ariaLabel"
            :aria-expanded="open" aria-haspopup="listbox" @click="toggle" @keydown="onTriggerKeydown">
            <span class="wa_select_value" :class="{ is_placeholder: !selectedOption }">
                {{ selectedOption ? selectedOption.label : placeholder }}
            </span>
            <svg class="wa_select_arrow" viewBox="0 0 24 24" width="15" height="15" fill="none"
                stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"
                aria-hidden="true">
                <path d="m6 9 6 6 6-6" />
            </svg>
        </button>

        <Teleport to="body">
            <div v-if="open" ref="panelRef" class="wa_select_panel"
                :class="[{ is_rotated: panelRotated, is_fs_theme: panelDark }, panelClass]"
                :style="panelStyle" role="listbox" :aria-label="ariaLabel">
                <button v-for="(option, index) in options" :key="String(option.value)" type="button"
                    class="wa_select_option" :class="{
                        is_selected: option.value === modelValue,
                        is_active: index === activeIndex
                    }" :disabled="option.disabled" role="option"
                    :aria-selected="option.value === modelValue" @mouseenter="activeIndex = index"
                    @click="choose(option)">
                    <span class="wa_select_check" aria-hidden="true">
                        <svg v-if="option.value === modelValue" viewBox="0 0 24 24" width="14" height="14"
                            fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"
                            stroke-linejoin="round">
                            <path d="m5 12.5 4.5 4.5L19 7" />
                        </svg>
                    </span>
                    <span class="wa_select_label">{{ option.label }}</span>
                </button>
            </div>
        </Teleport>
    </div>
</template>

<script setup>
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'

const props = defineProps({
    modelValue: {
        type: [String, Number],
        default: ''
    },
    options: {
        type: Array,
        default: () => []
    },
    disabled: Boolean,
    placeholder: {
        type: String,
        default: '请选择'
    },
    ariaLabel: {
        type: String,
        default: ''
    },
    panelClass: {
        type: String,
        default: ''
    }
})
const emit = defineEmits(['update:modelValue', 'change'])

const rootRef = ref(null)
const triggerRef = ref(null)
const panelRef = ref(null)
const open = ref(false)
const activeIndex = ref(-1)
const panelStyle = ref({})
const panelRotated = ref(false)
const panelDark = ref(false)

const selectedOption = computed(() => {
    return props.options.find(option => option.value === props.modelValue) || null
})

/**
 * 切换下拉面板开关
 */
function toggle() {
    if (props.disabled) return
    if (open.value) {
        close()
    } else {
        show()
    }
}

/**
 * 打开下拉面板并定位
 */
function show() {
    activeIndex.value = props.options.findIndex(option => option.value === props.modelValue)
    open.value = true
    nextTick(updatePosition)
    document.addEventListener('pointerdown', onDocumentPointerDown, true)
    window.addEventListener('resize', updatePosition)
    window.addEventListener('scroll', updatePosition, true)
}

/**
 * 关闭下拉面板
 */
function close() {
    if (!open.value) return
    open.value = false
    document.removeEventListener('pointerdown', onDocumentPointerDown, true)
    window.removeEventListener('resize', updatePosition)
    window.removeEventListener('scroll', updatePosition, true)
}

/**
 * 选择某一项
 * @param {object} option 选项
 */
function choose(option) {
    if (option.disabled) return
    emit('update:modelValue', option.value)
    emit('change', option.value)
    close()
    triggerRef.value?.focus()
}

/**
 * 计算面板位置（兼容旋转后的横屏容器）
 */
function updatePosition() {
    const trigger = triggerRef.value
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const rotated = Boolean(trigger.closest('.rotate_landscape'))
    panelRotated.value = rotated
    panelDark.value = Boolean(trigger.closest('.is_fullscreen'))
    if (rotated) {
        const vw = window.innerWidth
        const localLeft = rect.top
        const localTop = vw - rect.right
        const localWidth = rect.height
        const localHeight = rect.width
        const y0 = localTop + localHeight + 6
        panelStyle.value = {
            left: `${vw - y0}px`,
            top: `${localLeft}px`,
            width: `${localWidth}px`,
            transform: 'rotate(90deg)',
            transformOrigin: 'top left'
        }
        return
    }
    const vw = window.innerWidth
    const vh = window.innerHeight
    const width = Math.max(rect.width, 144)
    const left = Math.max(8, Math.min(rect.left, vw - width - 8))
    const style = { left: `${left}px`, width: `${width}px` }
    const spaceBelow = vh - rect.bottom
    if (spaceBelow < 190 && rect.top > spaceBelow) {
        style.bottom = `${vh - rect.top + 6}px`
    } else {
        style.top = `${rect.bottom + 6}px`
    }
    panelStyle.value = style
}

/**
 * 点击面板外关闭
 * @param {PointerEvent} event 指针事件
 */
function onDocumentPointerDown(event) {
    const target = event.target
    if (rootRef.value?.contains(target) || panelRef.value?.contains(target)) return
    close()
}

/**
 * 触发器键盘操作
 * @param {KeyboardEvent} event 键盘事件
 */
function onTriggerKeydown(event) {
    if (props.disabled) return
    const keys = ['ArrowDown', 'ArrowUp', 'Enter', ' ', 'Escape']
    if (!keys.includes(event.key)) return
    if (event.key === 'Escape') {
        close()
        return
    }
    if (!open.value) {
        event.preventDefault()
        show()
        return
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault()
        if (!props.options.length) return
        const step = event.key === 'ArrowDown' ? 1 : -1
        let next = activeIndex.value
        for (let i = 0; i < props.options.length; i++) {
            next = (next + step + props.options.length) % props.options.length
            if (!props.options[next]?.disabled) break
        }
        activeIndex.value = next
        return
    }
    if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault()
        const option = props.options[activeIndex.value]
        if (option) choose(option)
    }
}

watch(open, value => {
    if (value) nextTick(updatePosition)
})

onBeforeUnmount(() => {
    document.removeEventListener('pointerdown', onDocumentPointerDown, true)
    window.removeEventListener('resize', updatePosition)
    window.removeEventListener('scroll', updatePosition, true)
})
</script>
