import { reactive } from 'vue'

/**
 * 全局自定义确认框状态
 */
export const confirmState = reactive({
    open: false,
    title: '确认操作',
    message: '',
    confirmText: '确定',
    cancelText: '取消',
    danger: false,
    resolve: null
})

/**
 * 打开自定义确认框并等待用户选择
 * @param {{ title?: string, message?: string, confirmText?: string, cancelText?: string, danger?: boolean } | string} options 确认内容
 * @returns {Promise<boolean>} 用户是否确认
 */
export function askConfirm(options = {}) {
    const config = typeof options === 'string' ? { message: options } : options
    if (confirmState.resolve) confirmState.resolve(false)
    confirmState.title = config.title || '确认操作'
    confirmState.message = config.message || ''
    confirmState.confirmText = config.confirmText || '确定'
    confirmState.cancelText = config.cancelText || '取消'
    confirmState.danger = Boolean(config.danger)
    confirmState.open = true
    return new Promise(resolve => {
        confirmState.resolve = resolve
    })
}

/**
 * 关闭确认框并返回选择结果
 * @param {boolean} result 是否确认
 */
export function resolveConfirm(result) {
    const resolve = confirmState.resolve
    confirmState.open = false
    confirmState.resolve = null
    if (resolve) resolve(Boolean(result))
}
