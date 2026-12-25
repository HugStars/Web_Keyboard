<template>
    <button class="theme_switch" type="button" :title="`主题：${label}（点击切换）`" @click="cycle">
        <span class="theme_switch_icon" aria-hidden="true">
            <svg v-if="mode === 'auto'" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
                stroke-width="1.8" stroke-linecap="round">
                <circle cx="12" cy="12" r="8" />
                <path d="M12 4a8 8 0 0 1 0 16z" fill="currentColor" stroke="none" />
            </svg>
            <svg v-else-if="theme === 'dark'" viewBox="0 0 24 24" width="16" height="16" fill="none"
                stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
                <path d="M20 14.5A8.2 8.2 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5z" />
            </svg>
            <svg v-else viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor"
                stroke-width="1.8" stroke-linecap="round">
                <circle cx="12" cy="12" r="4" />
                <path d="M12 2.5v2.2M12 19.3v2.2M2.5 12h2.2M19.3 12h2.2M5.3 5.3l1.6 1.6M17.1 17.1l1.6 1.6M18.7 5.3l-1.6 1.6M6.9 17.1l-1.6 1.6" />
            </svg>
        </span>
        <span class="theme_switch_label">{{ label }}</span>
    </button>
</template>

<script setup>
import { computed } from 'vue'
import { useTheme } from '@/core/theme.js'

const { mode, theme, setTheme } = useTheme()
const order = ['auto', 'light', 'dark']
const labels = {
    auto: '系统',
    light: '浅色',
    dark: '深色'
}
const label = computed(() => labels[mode.value] || '系统')

function cycle() {
    const index = order.indexOf(mode.value)
    setTheme(order[(index + 1) % order.length])
}
</script>
