<template>
    <span class="brand_mark_svg" :style="{ width: `${size}px`, height: `${size}px` }" aria-hidden="true">
        <svg viewBox="0 0 64 64" width="100%" height="100%">
            <defs>
                <linearGradient :id="gid" x1="0" y1="0" x2="64" y2="64" gradientUnits="userSpaceOnUse">
                    <stop offset="0" stop-color="#2e2e2e" />
                    <stop offset="1" stop-color="#141414" />
                </linearGradient>
            </defs>
            <rect width="64" height="64" rx="14.5" :fill="`url(#${gid})`" />
            <g fill="#f7f9fb">
                <rect x="12.25" y="17.3" width="9.1" height="8.7" rx="1.9" />
                <rect x="22.5" y="17.3" width="9.1" height="8.7" rx="1.9" />
                <rect x="12.25" y="27.6" width="9.1" height="8.7" rx="1.9" />
                <rect x="22.5" y="27.6" width="9.1" height="8.7" rx="1.9" />
                <rect x="32.75" y="27.6" width="9.1" height="8.7" rx="1.9" />
                <rect x="43" y="27.6" width="9.1" height="8.7" rx="1.9" />
                <rect x="12.25" y="37.9" width="9.1" height="8.7" rx="1.9" />
                <rect x="22.5" y="37.9" width="19" height="8.7" rx="1.9" />
                <rect x="43" y="37.9" width="9.1" height="8.7" rx="1.9" />
            </g>
            <rect x="32.75" y="17.3" width="19" height="8.7" rx="1.9" fill="#41cf7d" />
        </svg>
    </span>
</template>

<script setup>
import { useId } from 'vue'

defineProps({
    size: {
        type: Number,
        default: 30
    }
})

const gid = `wb-brand-${useId().replace(/[^a-zA-Z0-9]/g, '')}`
</script>
