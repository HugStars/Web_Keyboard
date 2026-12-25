import { KEY_ICONS } from '@/core/keyboardIcons.js'

/** Windows Set-1 扫描码映射 */
export const ScanMap = {
    Escape: 0x01,
    Digit1: 0x02, Digit2: 0x03, Digit3: 0x04, Digit4: 0x05, Digit5: 0x06,
    Digit6: 0x07, Digit7: 0x08, Digit8: 0x09, Digit9: 0x0A, Digit0: 0x0B,
    Minus: 0x0C, Equal: 0x0D, Backspace: 0x0E, Tab: 0x0F,
    KeyQ: 0x10, KeyW: 0x11, KeyE: 0x12, KeyR: 0x13, KeyT: 0x14,
    KeyY: 0x15, KeyU: 0x16, KeyI: 0x17, KeyO: 0x18, KeyP: 0x19,
    BracketLeft: 0x1A, BracketRight: 0x1B, Backslash: 0x2B,
    CapsLock: 0x3A,
    KeyA: 0x1E, KeyS: 0x1F, KeyD: 0x20, KeyF: 0x21, KeyG: 0x22,
    KeyH: 0x23, KeyJ: 0x24, KeyK: 0x25, KeyL: 0x26,
    Semicolon: 0x27, Quote: 0x28, Enter: 0x1C,
    ShiftLeft: 0x2A,
    KeyZ: 0x2C, KeyX: 0x2D, KeyC: 0x2E, KeyV: 0x2F, KeyB: 0x30,
    KeyN: 0x31, KeyM: 0x32, Comma: 0x33, Period: 0x34, Slash: 0x35,
    ShiftRight: 0x36,
    ControlLeft: 0x1D, MetaLeft: 0xE05B, AltLeft: 0x38, Space: 0x39,
    AltRight: 0xE038, MetaRight: 0xE05C, ContextMenu: 0xE05D, ControlRight: 0xE01D,
    ArrowUp: 0xE048, ArrowLeft: 0xE04B, ArrowDown: 0xE050, ArrowRight: 0xE04D,
    Insert: 0xE052, Delete: 0xE053, Home: 0xE047, End: 0xE04F,
    PageUp: 0xE049, PageDown: 0xE051,
    F1: 0x3B, F2: 0x3C, F3: 0x3D, F4: 0x3E, F5: 0x3F, F6: 0x40,
    F7: 0x41, F8: 0x42, F9: 0x43, F10: 0x44, F11: 0x57, F12: 0x58,
    Backquote: 0x29,
    PrintScreen: 0xE037,
    VolumeMute: 0xE020, VolumeDown: 0xE02E, VolumeUp: 0xE030,
    MediaPrevTrack: 0xE010, MediaPlayPause: 0xE022, MediaNextTrack: 0xE019
}

// TODO 当前项目中无引用，保留导出的兼容 API；确认无外部使用后可移除
/** 粘滞组合键可保持按下的修饰键 ID */
export const ModifierKeyIds = new Set([
    'ShiftLeft', 'ShiftRight', 'ControlLeft', 'ControlRight',
    'AltLeft', 'AltRight', 'MetaLeft', 'MetaRight'
])

/** 30 列网格中的空白占位 */
export function gap(span = 1) {
    return { id: `gap-${Math.random().toString(36).slice(2)}`, kind: 'gap', span }
}

/**
 * 构造主键盘按键定义
 * @param {string} id 按键 ID（对应 ScanMap）
 * @param {string} label 显示文本
 * @param {object} options 额外属性
 * @returns {object} 按键定义
 */
function key(id, label, options = {}) {
    return {
        id,
        label,
        icon: options.icon || '',
        scan: ScanMap[id],
        span: options.span || 2,
        kind: options.kind || 'key',
        action: options.action || '',
        request: options.request || '',
        confirm: options.confirm || '',
        accent: Boolean(options.accent)
    }
}

/** 旧版主键盘布局（30 列网格）：Esc / F 区 / 主键区 / 方向键 / Click / Viscous / Change */
export const MainKeys = [
    key('Escape', 'Esc', { span: 3, kind: 'special' }),
    gap(1),
    key('F1', 'F1', { kind: 'fn' }), key('F2', 'F2', { kind: 'fn' }),
    key('F3', 'F3', { kind: 'fn' }), key('F4', 'F4', { kind: 'fn' }),
    gap(1),
    key('F5', 'F5', { kind: 'fn' }), key('F6', 'F6', { kind: 'fn' }),
    key('F7', 'F7', { kind: 'fn' }), key('F8', 'F8', { kind: 'fn' }),
    gap(1),
    key('F9', 'F9', { kind: 'fn' }), key('F10', 'F10', { kind: 'fn' }),
    key('F11', 'F11', { kind: 'fn' }), key('F12', 'F12', { kind: 'fn' }),

    key('Backquote', '`'), key('Digit1', '1'), key('Digit2', '2'), key('Digit3', '3'),
    key('Digit4', '4'), key('Digit5', '5'), key('Digit6', '6'), key('Digit7', '7'),
    key('Digit8', '8'), key('Digit9', '9'), key('Digit0', '0'), key('Minus', '-'),
    key('Equal', '='), key('Backspace', '退格', { span: 4, kind: 'special', icon: KEY_ICONS.Backspace }),

    key('Tab', 'Tab', { span: 3, kind: 'special' }),
    key('KeyQ', 'Q'), key('KeyW', 'W'), key('KeyE', 'E'), key('KeyR', 'R'), key('KeyT', 'T'),
    key('KeyY', 'Y'), key('KeyU', 'U'), key('KeyI', 'I'), key('KeyO', 'O'), key('KeyP', 'P'),
    key('BracketLeft', '['), key('BracketRight', ']'), key('Backslash', '\\', { span: 3 }),

    key('CapsLock', 'Caps', { span: 3, kind: 'special' }),
    key('KeyA', 'A'), key('KeyS', 'S'), key('KeyD', 'D'), key('KeyF', 'F'), key('KeyG', 'G'),
    key('KeyH', 'H'), key('KeyJ', 'J'), key('KeyK', 'K'), key('KeyL', 'L'),
    key('Semicolon', ';'), key('Quote', "'"), key('Enter', 'Enter', { span: 5, accent: true }),

    key('ShiftLeft', 'Shift', { span: 4, kind: 'mod' }),
    key('KeyZ', 'Z'), key('KeyX', 'X'), key('KeyC', 'C'), key('KeyV', 'V'), key('KeyB', 'B'),
    key('KeyN', 'N'), key('KeyM', 'M'), key('Comma', ','), key('Period', '.'),
    key('Slash', '/'), gap(2), key('ArrowUp', '↑', { kind: 'special' }), gap(2),

    key('ControlLeft', 'Ctrl', { span: 2, kind: 'mod' }),
    key('MetaLeft', 'Win', { span: 2, kind: 'mod', icon: KEY_ICONS.Meta }),
    key('AltLeft', 'Alt', { span: 2, kind: 'mod' }),
    key('Space', 'Space', { span: 10, kind: 'space' }),
    key('Click', '单击', { span: 2, kind: 'action', action: 'click', icon: KEY_ICONS.Click }),
    key('Viscous', '粘滞', { span: 2, kind: 'action', action: 'viscous', icon: KEY_ICONS.Viscous }),
    key('Change', '功能', { span: 2, kind: 'action', action: 'change', accent: true, icon: KEY_ICONS.Change }),
    gap(2),
    key('ArrowLeft', '←', { kind: 'special' }),
    key('ArrowDown', '↓', { kind: 'special' }),
    key('ArrowRight', '→', { kind: 'special' })
]

/** 控制面板布局（5 列 × 5 行）：音量 / 媒体 / 锁屏关机 / 截图 / 返回；已移除屏幕控制、CMD、进程入口 */
export const ControlKeys = [
    key('VolumeMute', '静音', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.VolumeMute }),
    key('VolumeDown', '音量 -', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.VolumeDown }),
    key('VolumeUp', '音量 +', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.VolumeUp }),
    gap(1),
    { id: 'LockScreen', label: '锁屏', icon: KEY_ICONS.LockScreen, span: 1, kind: 'panel', action: 'request', request: '/lock_screen' },

    key('MediaPrevTrack', '上一曲', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.MediaPrevTrack }),
    key('MediaPlayPause', '播放 / 暂停', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.MediaPlayPause }),
    key('MediaNextTrack', '下一曲', { span: 1, kind: 'panel', tap: true, icon: KEY_ICONS.MediaNextTrack }),
    gap(1),
    {
        id: 'Shutdown',
        label: '关机',
        icon: KEY_ICONS.Shutdown,
        span: 1,
        kind: 'panel',
        action: 'request',
        request: '/shutdown?time=30',
        confirm: '确定在 30 秒后关闭电脑？'
    },

    {
        id: 'ScreenShot',
        label: '截图',
        icon: KEY_ICONS.ScreenShot,
        span: 1,
        kind: 'panel',
        action: 'screenshot'
    },
    gap(1),
    gap(1),
    gap(1),
    {
        id: 'CancelShutdown',
        label: '取消关机',
        icon: KEY_ICONS.CancelShutdown,
        span: 1,
        kind: 'panel',
        action: 'request',
        request: '/cancel_shutdown'
    },

    gap(1),
    gap(1),
    gap(1),
    gap(1),
    gap(1),

    {
        id: 'ChangeBack',
        label: '返回键盘',
        icon: KEY_ICONS.Change,
        span: 1,
        kind: 'panel',
        action: 'change',
        accent: true
    },
    gap(1),
    gap(1),
    gap(1),
    gap(1)
]
