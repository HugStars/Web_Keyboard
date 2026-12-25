<template>
    <Transition name="tool_anim">
        <div v-if="open" class="tool_overlay" :class="{ is_headless: headless }"
            role="dialog" aria-modal="true" @click.self="$emit('close')">
            <section class="tool_card" :class="{ is_compact: size === 'compact', is_headless: headless }"
                :style="{ width, height }">
                <header v-if="!headless" class="tool_card_head">
                    <div class="tool_card_title">
                        <span class="tool_card_dot"></span>
                        <h2>{{ title }}</h2>
                    </div>
                    <button type="button" class="tool_close" aria-label="关闭" @click="$emit('close')">
                        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
                            stroke-width="2" stroke-linecap="round">
                            <path d="M6 6l12 12M18 6 6 18" />
                        </svg>
                    </button>
                </header>
                <button v-else type="button" class="tool_close tool_close_floating" aria-label="关闭"
                    @click="$emit('close')">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
                        stroke-width="2" stroke-linecap="round">
                        <path d="M6 6l12 12M18 6 6 18" />
                    </svg>
                </button>
                <div class="tool_card_body">
                    <slot />
                </div>
            </section>
        </div>
    </Transition>
</template>

<script setup>
import { onBeforeUnmount, onMounted } from 'vue'

const props = defineProps({
    open: {
        type: Boolean,
        default: false
    },
    title: {
        type: String,
        default: ''
    },
    width: {
        type: String,
        default: 'min(940px, 94vw)'
    },
    height: {
        type: String,
        default: 'min(660px, 86vh)'
    },
    size: {
        type: String,
        default: 'large'
    },
    headless: Boolean
})
const emit = defineEmits(['close'])

/**
 * ESC 关闭弹框
 * @param {KeyboardEvent} event 键盘事件
 */
function onKeydown(event) {
    if (event.key !== 'Escape' || !props.open) return
    event.preventDefault()
    event.stopPropagation()
    emit('close')
}

onMounted(() => window.addEventListener('keydown', onKeydown))
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))
</script>
