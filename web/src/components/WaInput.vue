<template>
    <div class="wa_input" :class="{ is_focus: focused, is_disabled: disabled, is_mono: mono }">
        <span v-if="$slots.prefix" class="wa_input_prefix" aria-hidden="true">
            <slot name="prefix" />
        </span>
        <input ref="inputRef" class="wa_input_el" :type="type" :value="modelValue"
            :placeholder="placeholder" :disabled="disabled" :autocomplete="autocomplete"
            :autocapitalize="autocapitalize" :spellcheck="spellcheck" :enterkeyhint="enterkeyhint"
            :aria-label="ariaLabel || undefined" @input="onInput" @focus="focused = true"
            @blur="focused = false" />
        <button v-if="clearable && hasValue" type="button" class="wa_input_clear"
            aria-label="清空" @click="clear">
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor"
                stroke-width="2.2" stroke-linecap="round" aria-hidden="true">
                <path d="M6 6l12 12M18 6 6 18" />
            </svg>
        </button>
    </div>
</template>

<script setup>
import { computed, ref } from 'vue'

const props = defineProps({
    modelValue: {
        type: [String, Number],
        default: ''
    },
    type: {
        type: String,
        default: 'text'
    },
    placeholder: {
        type: String,
        default: ''
    },
    disabled: Boolean,
    mono: Boolean,
    clearable: Boolean,
    autocomplete: {
        type: String,
        default: 'off'
    },
    autocapitalize: {
        type: String,
        default: 'off'
    },
    spellcheck: {
        type: Boolean,
        default: false
    },
    enterkeyhint: {
        type: String,
        default: 'enter'
    },
    ariaLabel: {
        type: String,
        default: ''
    }
})
const emit = defineEmits(['update:modelValue', 'clear'])

const inputRef = ref(null)
const focused = ref(false)
const hasValue = computed(() => String(props.modelValue ?? '').length > 0)

/**
 * 输入事件同步 v-model
 * @param {InputEvent} event 输入事件
 */
function onInput(event) {
    emit('update:modelValue', event.target.value)
}

/**
 * 清空输入内容
 */
function clear() {
    emit('update:modelValue', '')
    emit('clear')
    inputRef.value?.focus()
}

/**
 * 聚焦输入框
 */
function focus() {
    inputRef.value?.focus()
}

/**
 * 让输入框失去焦点
 */
function blur() {
    inputRef.value?.blur()
}

defineExpose({ focus, blur, inputRef })
</script>
