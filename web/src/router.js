import { createRouter, createWebHistory } from 'vue-router'

import ScreenView from './views/ScreenView.vue'
import KeyboardView from './views/KeyboardView.vue'
import CmdView from './views/CmdView.vue'
import ProcessesView from './views/ProcessesView.vue'

const router = createRouter({
    history: createWebHistory(),
    routes: [
        { path: '/', redirect: '/screen_stream' },
        { path: '/screen_stream', name: 'screen', component: ScreenView, meta: { title: '屏幕控制' } },
        { path: '/keyboard', name: 'keyboard', component: KeyboardView, meta: { title: '虚拟键盘' } },
        { path: '/cmd', name: 'cmd', component: CmdView, meta: { title: '命令行' } },
        { path: '/processes', name: 'processes', component: ProcessesView, meta: { title: '进程管理' } },
        { path: '/:pathMatch(.*)*', redirect: '/screen_stream' }
    ]
})

router.afterEach(to => {
    document.title = to.meta?.title ? `${to.meta.title} · Web KeyBoard` : 'Web KeyBoard'
})

export default router
