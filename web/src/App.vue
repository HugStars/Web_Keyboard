<template>
    <router-view />
    <ConfirmDialog />
</template>

<script setup>
import { onMounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

import ConfirmDialog from '@/components/ConfirmDialog.vue'
import { connectSocket, wsState } from '@/core/ws.js'

const route = useRoute()
const router = useRouter()

watch(() => wsState.readOnly, value => {
    if (!value) return
    if (route.path === '/cmd' || route.path === '/processes') {
        router.replace('/screen_stream')
    }
})

onMounted(() => {
    connectSocket()
})
</script>
