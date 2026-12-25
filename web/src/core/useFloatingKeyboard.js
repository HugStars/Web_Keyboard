import { computed, onBeforeUnmount, ref, watch } from 'vue'

/**
 * 全屏悬浮键盘的拖动与缩放控制
 * @param {object} options 状态依赖
 * @param {import('vue').Ref<boolean>} options.keyboardOpen 键盘是否打开
 * @param {import('vue').ComputedRef<boolean>} options.isFullscreenView 是否全屏
 * @param {import('vue').ComputedRef<boolean>} options.rotateActive 是否旋转显示
 * @param {import('vue').Ref<{w:number,h:number}>} options.viewportSize 视口尺寸
 */
export function useFloatingKeyboard({
    keyboardOpen,
    isFullscreenView,
    rotateActive,
    viewportSize
}) {
    const offset = ref({ x: 0, y: 0 })
    const width = ref(null)
    let drag = null
    let resize = null

    const keyboardSheetStyle = computed(() => {
        const style = {
            '--kb_drag_x': `${offset.value.x}px`,
            '--kb_drag_y': `${offset.value.y}px`
        }
        if (width.value != null) {
            style['--kb_width'] = `${width.value}px`
        }
        return style
    })

    /**
     * 结束键盘拖动并移除全局监听
     */
    function endKeyboardDrag() {
        if (!drag) return
        try {
            drag.sheet.releasePointerCapture?.(drag.pointerId)
        } catch {
            // 忽略已释放的指针捕获
        }
        window.removeEventListener('pointermove', onKeyboardDragMove)
        window.removeEventListener('pointerup', endKeyboardDrag)
        window.removeEventListener('pointercancel', endKeyboardDrag)
        drag = null
    }

    /**
     * 结束键盘尺寸调整并移除全局监听
     */
    function endKeyboardResize() {
        if (!resize) return
        try {
            resize.sheet.releasePointerCapture?.(resize.pointerId)
        } catch {
            // 忽略已释放的指针捕获
        }
        window.removeEventListener('pointermove', onKeyboardResizeMove)
        window.removeEventListener('pointerup', endKeyboardResize)
        window.removeEventListener('pointercancel', endKeyboardResize)
        resize = null
    }

    /**
     * 重置悬浮键盘位置与尺寸
     */
    function resetKeyboardPosition() {
        endKeyboardDrag()
        endKeyboardResize()
        offset.value = { x: 0, y: 0 }
        width.value = null
    }

    /**
     * 开始调整全屏悬浮键盘大小（右下角手柄）
     * @param {PointerEvent} event 指针事件
     */
    function onKeyboardResizeStart(event) {
        if (!isFullscreenView.value || !keyboardOpen.value) return
        if (event.pointerType === 'mouse' && event.button !== 0) return
        const target = event.currentTarget
        if (!(target instanceof Element)) return
        const sheet = target.closest('.keyboard_sheet')
        const parent = sheet?.parentElement
        if (!sheet || !parent) return
        endKeyboardDrag()
        endKeyboardResize()
        const sheetW = sheet.offsetWidth
        const sheetH = sheet.offsetHeight
        if (!sheetW || !sheetH) return
        const aspect = 34 / 15
        const parentW = parent.clientWidth
        const parentH = parent.clientHeight
        const bottom = Number.parseFloat(window.getComputedStyle(sheet).bottom) || 0
        const offsetX = offset.value.x
        const offsetY = offset.value.y
        const margin = 4
        const maxH = Math.min(parentH - bottom + offsetY - margin, parentH - 12)
        const maxByWidth = parentW - 2 * Math.abs(offsetX) - margin * 2
        const maxByHeight = maxH * aspect
        const minW = Math.min(300, sheetW)
        const maxW = Math.max(
            minW,
            Math.min(900, Math.max(sheetW, maxByWidth), Math.max(sheetW, maxByHeight))
        )
        resize = {
            startX: event.clientX,
            startY: event.clientY,
            startW: sheetW,
            minW,
            maxW,
            aspect,
            sheet: target,
            pointerId: event.pointerId
        }
        try {
            target.setPointerCapture?.(event.pointerId)
        } catch {
            // 忽略指针捕获失败
        }
        window.addEventListener('pointermove', onKeyboardResizeMove, { passive: false })
        window.addEventListener('pointerup', endKeyboardResize)
        window.addEventListener('pointercancel', endKeyboardResize)
    }

    /**
     * 拖动右下角调整全屏悬浮键盘大小
     * @param {PointerEvent} event 指针事件
     */
    function onKeyboardResizeMove(event) {
        if (!resize) return
        event.preventDefault()
        const screenDx = event.clientX - resize.startX
        const screenDy = event.clientY - resize.startY
        const localDx = rotateActive.value ? screenDy : screenDx
        const localDy = rotateActive.value ? -screenDx : screenDy
        const alongX = localDx
        const alongY = localDy * resize.aspect
        const delta = Math.abs(alongX) >= Math.abs(alongY) ? alongX : alongY
        const clamp = (value, min, max) => Math.min(Math.max(value, min), max)
        const nextW = clamp(resize.startW + delta, resize.minW, resize.maxW)
        width.value = Math.round(nextW)
    }

    /**
     * 开始拖动全屏悬浮键盘（状态栏、顶部拖动条或面板边缘）
     * @param {PointerEvent} event 指针事件
     */
    function onKeyboardDragStart(event) {
        if (!isFullscreenView.value || !keyboardOpen.value) return
        if (event.pointerType === 'mouse' && event.button !== 0) return
        const sheet = event.currentTarget
        const target = event.target
        if (!(target instanceof Element)) return
        if (target.closest('button')) return
        const canDrag = target.closest('.vk_drag_handle') || target.closest('.vk_statusbar') ||
            target === sheet
        if (!canDrag) return
        endKeyboardDrag()
        const bottom = Number.parseFloat(window.getComputedStyle(sheet).bottom) || 0
        const sheetW = sheet.offsetWidth
        const sheetH = sheet.offsetHeight
        const parent = sheet.parentElement
        if (!parent || !sheetW || !sheetH) return
        const parentW = parent.clientWidth
        const parentH = parent.clientHeight
        const baseLeft = (parentW - sheetW) / 2
        const baseTop = parentH - sheetH - bottom
        const margin = 4
        drag = {
            sheet,
            pointerId: event.pointerId,
            startX: event.clientX,
            startY: event.clientY,
            originX: offset.value.x,
            originY: offset.value.y,
            minX: margin - baseLeft,
            maxX: parentW - sheetW - margin - baseLeft,
            minY: margin - baseTop,
            maxY: parentH - sheetH - margin - baseTop
        }
        event.preventDefault()
        try {
            sheet.setPointerCapture?.(event.pointerId)
        } catch {
            // 忽略指针捕获失败
        }
        window.addEventListener('pointermove', onKeyboardDragMove, { passive: false })
        window.addEventListener('pointerup', endKeyboardDrag)
        window.addEventListener('pointercancel', endKeyboardDrag)
    }

    /**
     * 拖动全屏悬浮键盘
     * @param {PointerEvent} event 指针事件
     */
    function onKeyboardDragMove(event) {
        if (!drag) return
        event.preventDefault()
        const screenDx = event.clientX - drag.startX
        const screenDy = event.clientY - drag.startY
        const localDx = rotateActive.value ? screenDy : screenDx
        const localDy = rotateActive.value ? -screenDx : screenDy
        const clamp = (value, min, max) => Math.min(Math.max(value, min), max)
        offset.value = {
            x: clamp(drag.originX + localDx, drag.minX, drag.maxX),
            y: clamp(drag.originY + localDy, drag.minY, drag.maxY)
        }
    }

    watch([keyboardOpen, isFullscreenView, rotateActive, viewportSize], resetKeyboardPosition)
    onBeforeUnmount(resetKeyboardPosition)

    return {
        keyboardSheetStyle,
        onKeyboardDragStart,
        onKeyboardResizeStart,
        resetKeyboardPosition
    }
}
