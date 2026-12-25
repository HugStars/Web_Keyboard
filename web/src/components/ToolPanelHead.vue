<template>
    <header class="panel_head">
        <div class="panel_head_title">
            <span class="panel_head_dot" aria-hidden="true"></span>
            <button v-if="linkable && linkTo" type="button" class="panel_head_name is_link"
                :title="`打开${title}页面`" @click="openPage">
                <span>{{ title }}</span>
                <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor"
                    stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    <path d="M7 17 17 7M9 7h8v8" />
                </svg>
            </button>
            <span v-else class="panel_head_name">{{ title }}</span>
        </div>
        <div v-if="$slots.default" class="panel_head_tools">
            <slot />
        </div>
    </header>
</template>

<script setup>
import { useRouter } from 'vue-router'

const props = defineProps({
    title: {
        type: String,
        default: ''
    },
    linkTo: {
        type: String,
        default: ''
    },
    linkable: {
        type: Boolean,
        default: false
    }
})
const router = useRouter()

/**
 * 点击标题跳转到对应独立页面
 */
function openPage() {
    if (!props.linkable || !props.linkTo) return
    router.push(props.linkTo)
}
</script>
