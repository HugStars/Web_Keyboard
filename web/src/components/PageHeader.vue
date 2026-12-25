<template>
    <header class="ik_topbar">
        <router-link to="/screen_stream" class="ik_brand">
            <BrandMark :size="30" />
            <span class="ik_brand_text"><span class="ik_brand_web">Web</span> KeyBoard</span>
        </router-link>

        <div v-if="title || subtitle" class="ik_page_info">
            <span class="ik_page_title">{{ title }}</span>
        </div>

        <div class="ik_actions">
            <template v-if="showTools">
                <button type="button" class="ik_btn is_tool"
                    @click="$emit('open-tool', 'cmd')">命令</button>
                <button type="button" class="ik_btn is_tool"
                    @click="$emit('open-tool', 'processes')">进程</button>
            </template>
            <router-link v-if="isScreen" to="/keyboard" class="ik_btn">键盘页面</router-link>
            <router-link v-else-if="isKeyboard" to="/screen_stream" class="ik_btn">屏幕控制</router-link>
            <template v-else>
                <router-link to="/screen_stream" class="ik_btn">屏幕控制</router-link>
                <router-link to="/keyboard" class="ik_btn">键盘页面</router-link>
            </template>
            <ThemeSwitcher />
        </div>
    </header>
</template>

<script setup>
import { computed } from 'vue'
import { useRoute } from 'vue-router'

import BrandMark from './BrandMark.vue'
import ThemeSwitcher from './ThemeSwitcher.vue'

const props = defineProps({
    title: {
        type: String,
        default: ''
    },
    subtitle: {
        type: String,
        default: ''
    },
    hideTools: {
        type: Boolean,
        default: false
    }
})
defineEmits(['open-tool'])

const route = useRoute()
const isScreen = computed(() => route.path === '/screen_stream')
const isKeyboard = computed(() => route.path === '/keyboard')
const showTools = computed(() => {
    return (isScreen.value || isKeyboard.value) && !props.hideTools
})
</script>
