import './styles/tokens.css'
import './styles/app.css'

import { createApp } from 'vue'

import App from './App.vue'
import router from './router.js'
import { initTheme } from './core/theme.js'

initTheme('auto')
createApp(App).use(router).mount('#app')
