<template>
    <div class="page_root">
        <PageHeader />
        <main class="standalone_main">
            <section class="standalone_card">
                <header class="standalone_head">
                    <div>
                        <h1 class="page_title">命令行</h1>
                        <p class="page_sub">在被控电脑上执行 CMD 命令并查看输出，单次超时 15 秒、输出上限 32KB</p>
                    </div>
                </header>
                <div class="standalone_panel">
                    <CmdPanel :link-title="false" />
                </div>
            </section>
        </main>
    </div>
</template>

<script setup>
import PageHeader from '@/components/PageHeader.vue'
import CmdPanel from '@/components/CmdPanel.vue'
import { connectSocket } from '@/core/ws.js'

connectSocket()
</script>
