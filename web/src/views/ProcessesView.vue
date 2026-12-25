<template>
    <div class="page_root">
        <PageHeader />
        <main class="standalone_main">
            <section class="standalone_card">
                <header class="standalone_head">
                    <div>
                        <h1 class="page_title">进程管理</h1>
                        <p class="page_sub">查看进程内存占用，支持按名称 / PID 搜索排序，并可结束或重启进程</p>
                    </div>
                </header>
                <div class="standalone_panel">
                    <ProcessPanel :link-title="false" />
                </div>
            </section>
        </main>
    </div>
</template>

<script setup>
import PageHeader from '@/components/PageHeader.vue'
import ProcessPanel from '@/components/ProcessPanel.vue'
import { connectSocket } from '@/core/ws.js'

connectSocket()
</script>
