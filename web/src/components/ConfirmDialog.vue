<template>
    <Transition name="tool_anim">
        <div v-if="confirmState.open" class="tool_overlay confirm_overlay" role="alertdialog"
            aria-modal="true" :aria-label="confirmState.title" @click.self="resolveConfirm(false)">
            <section class="confirm_card">
                <header class="confirm_head">
                    <span class="confirm_title">{{ confirmState.title }}</span>
                </header>
                <div class="confirm_body">{{ confirmState.message }}</div>
                <footer class="confirm_actions">
                    <button type="button" class="btn btn_line btn_sm" @click="resolveConfirm(false)">
                        {{ confirmState.cancelText }}
                    </button>
                    <button type="button" class="btn btn_sm"
                        :class="confirmState.danger ? 'btn_danger' : 'btn_primary'"
                        @click="resolveConfirm(true)">
                        {{ confirmState.confirmText }}
                    </button>
                </footer>
            </section>
        </div>
    </Transition>
</template>

<script setup>
import { onBeforeUnmount, onMounted } from 'vue'
import { confirmState, resolveConfirm } from '@/core/confirm.js'

/**
 * 拦截 ESC，关闭确认框
 * @param {KeyboardEvent} event 键盘事件
 */
function onKeydown(event) {
    if (!confirmState.open) return
    if (event.key === 'Escape') {
        event.preventDefault()
        event.stopPropagation()
        resolveConfirm(false)
    }
}

onMounted(() => window.addEventListener('keydown', onKeydown, true))
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown, true))
</script>
