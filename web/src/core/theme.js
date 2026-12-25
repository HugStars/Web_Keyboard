import { readonly, ref } from 'vue'

const STORAGE_KEY = 'wa_theme'
const mode = ref('auto')
const theme = ref('light')
let inited = false
let mediaBound = false

const media = typeof window !== 'undefined' && window.matchMedia
    ? window.matchMedia('(prefers-color-scheme: dark)')
    : null

/**
 * 系统当前主题
 * @returns {'light'|'dark'} 系统主题
 */
function systemTheme() {
    return media?.matches ? 'dark' : 'light'
}

/**
 * 解析主题模式
 * @param {string} value 主题模式
 * @returns {'light'|'dark'} 实际主题
 */
function resolve(value) {
    return value === 'dark' || value === 'light' ? value : systemTheme()
}

/**
 * 应用主题到 HTML 根元素
 */
function apply() {
    theme.value = resolve(mode.value)
    if (typeof document !== 'undefined') {
        document.documentElement.dataset.theme = theme.value
    }
}

/**
 * 读取本地保存的主题模式
 * @returns {string|null} 主题模式
 */
function readStored() {
    if (typeof localStorage === 'undefined') return null
    try {
        return localStorage.getItem(STORAGE_KEY)
    } catch {
        return null
    }
}

/**
 * 判断主题模式是否合法
 * @param {unknown} value 待判断值
 * @returns {boolean} 是否合法
 */
function isValid(value) {
    return value === 'light' || value === 'dark' || value === 'auto'
}

/**
 * 初始化主题系统
 * @param {'auto'|'light'|'dark'} initial 默认模式
 */
export function initTheme(initial = 'auto') {
    if (inited) return
    inited = true
    if (!mediaBound && media) {
        mediaBound = true
        media.addEventListener('change', () => {
            if (mode.value === 'auto') apply()
        })
    }
    const saved = readStored()
    mode.value = isValid(saved) ? saved : (isValid(initial) ? initial : 'auto')
    apply()
}

/**
 * 设置主题并持久化
 * @param {'auto'|'light'|'dark'} next 主题模式
 */
export function setTheme(next) {
    if (!isValid(next)) return
    mode.value = next
    try {
        localStorage.setItem(STORAGE_KEY, next)
    } catch {
        // 忽略隐私模式下的存储限制
    }
    apply()
}

// TODO toggleTheme 目前仅在模块内导出，页面未使用，保留为公共主题 API
/**
 * 在浅色和深色之间切换（系统主题时切到当前主题的反色）
 */
export function toggleTheme() {
    setTheme(theme.value === 'dark' ? 'light' : 'dark')
}

/**
 * 获取主题响应式状态与操作方法
 * @returns {{mode: import('vue').Ref<string>, theme: import('vue').Ref<'light'|'dark'>, setTheme: Function, toggleTheme: Function}} 主题接口
 */
export function useTheme() {
    if (!inited) initTheme()
    return {
        mode: readonly(mode),
        theme: readonly(theme),
        setTheme,
        toggleTheme
    }
}
