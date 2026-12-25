//! 通过 Windows SendInput 注入鼠标、键盘输入。
//! 键盘使用 Set-1 扫描码，鼠标使用 0..=65535 归一化绝对坐标，文本使用 UTF-16 Unicode 注入。

use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

#[cfg(windows)]
use std::mem::size_of;

#[cfg(windows)]
mod win {
    pub const INPUT_MOUSE: u32 = 0;
    pub const INPUT_KEYBOARD: u32 = 1;

    pub const MOUSEEVENTF_MOVE: u32 = 0x0001;
    pub const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    pub const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    pub const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    pub const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    pub const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
    pub const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
    pub const MOUSEEVENTF_XDOWN: u32 = 0x0080;
    pub const MOUSEEVENTF_XUP: u32 = 0x0100;
    pub const MOUSEEVENTF_WHEEL: u32 = 0x0800;
    pub const MOUSEEVENTF_HWHEEL: u32 = 0x1000;
    pub const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
    pub const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;

    pub const XBUTTON1: u32 = 0x0001;
    pub const XBUTTON2: u32 = 0x0002;

    pub const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    pub const KEYEVENTF_KEYUP: u32 = 0x0002;
    pub const KEYEVENTF_UNICODE: u32 = 0x0004;
    pub const KEYEVENTF_SCANCODE: u32 = 0x0008;

    pub const VK_NUMLOCK: u16 = 0x90;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct MouseInput {
        pub dx: i32,
        pub dy: i32,
        pub mouse_data: u32,
        pub flags: u32,
        pub time: u32,
        pub extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct KeybdInput {
        pub vk: u16,
        pub scan: u16,
        pub flags: u32,
        pub time: u32,
        pub extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub union InputUnion {
        pub mi: MouseInput,
        pub ki: KeybdInput,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Input {
        pub kind: u32,
        pub data: InputUnion,
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
        pub fn GetSystemMetrics(index: i32) -> i32;
    }
}

/// 读取虚拟桌面范围（左、上、宽、高）
/// @returns {(i32, i32, i32, i32)} 虚拟桌面矩形
#[cfg(windows)]
fn virtual_screen_rect() -> (i32, i32, i32, i32) {
    unsafe {
        (
            win::GetSystemMetrics(76),
            win::GetSystemMetrics(77),
            win::GetSystemMetrics(78),
            win::GetSystemMetrics(79),
        )
    }
}

/// 键鼠注入器，记录当前按下的键和鼠标按键，便于失焦或断线时全部释放
pub struct Injector {
    keys: HashSet<u16>,
    buttons: [bool; 5],
}

impl Injector {
    /// 创建新的注入器
    /// @returns {Injector} 内部状态为空的注入器
    pub fn new() -> Self {
        Self {
            keys: HashSet::new(),
            buttons: [false; 5],
        }
    }

    /// 将归一化坐标移动到主屏幕绝对位置
    /// @param {u16} x 水平坐标 0..=65535
    /// @param {u16} y 垂直坐标 0..=65535
    pub fn mouse_move(&mut self, x: u16, y: u16) {
        if let Some((left, top, width, height)) = crate::capture::selected_monitor_rect() {
            let (vx, vy, vw, vh) = virtual_screen_rect();
            if vw > 0 && vh > 0 && width > 0 && height > 0 {
                let abs_x = (left as i64 + x as i64 * width as i64 / 65535 - vx as i64)
                    * 65535
                    / vw as i64;
                let abs_y = (top as i64 + y as i64 * height as i64 / 65535 - vy as i64)
                    * 65535
                    / vh as i64;
                send(&[mouse_input(
                    abs_x.clamp(0, 65535) as i32,
                    abs_y.clamp(0, 65535) as i32,
                    0,
                    win::MOUSEEVENTF_MOVE
                        | win::MOUSEEVENTF_ABSOLUTE
                        | win::MOUSEEVENTF_VIRTUALDESK,
                )]);
                return;
            }
        }
        send(&[mouse_input(
            x as i32,
            y as i32,
            0,
            win::MOUSEEVENTF_MOVE | win::MOUSEEVENTF_ABSOLUTE,
        )]);
    }

    /// 发送相对鼠标移动
    /// @param {i16} dx 水平位移
    /// @param {i16} dy 垂直位移
    pub fn mouse_delta(&mut self, dx: i16, dy: i16) {
        if dx == 0 && dy == 0 {
            return;
        }
        send(&[mouse_input(dx as i32, dy as i32, 0, win::MOUSEEVENTF_MOVE)]);
    }

    /// 按下或抬起鼠标按键
    /// @param {u8} button 0 左键、1 右键、2 中键、3 后退、4 前进
    /// @param {bool} down true 按下，false 抬起
    pub fn mouse_button(&mut self, button: u8, down: bool) {
        let index = button as usize;
        if index >= self.buttons.len() {
            return;
        }
        let (flags, data) = match (button, down) {
            (0, true) => (win::MOUSEEVENTF_LEFTDOWN, 0),
            (0, false) => (win::MOUSEEVENTF_LEFTUP, 0),
            (1, true) => (win::MOUSEEVENTF_RIGHTDOWN, 0),
            (1, false) => (win::MOUSEEVENTF_RIGHTUP, 0),
            (2, true) => (win::MOUSEEVENTF_MIDDLEDOWN, 0),
            (2, false) => (win::MOUSEEVENTF_MIDDLEUP, 0),
            (3, true) => (win::MOUSEEVENTF_XDOWN, win::XBUTTON1),
            (3, false) => (win::MOUSEEVENTF_XUP, win::XBUTTON1),
            (4, true) => (win::MOUSEEVENTF_XDOWN, win::XBUTTON2),
            (4, false) => (win::MOUSEEVENTF_XUP, win::XBUTTON2),
            _ => return,
        };

        if send(&[mouse_input(0, 0, data, flags)]) {
            self.buttons[index] = down;
        }
    }

    /// 发送滚轮事件
    /// @param {i16} delta 滚动量，120 为一格（正数向上/向右）
    /// @param {bool} horizontal 是否水平滚动
    pub fn wheel(&mut self, delta: i16, horizontal: bool) {
        if delta == 0 {
            return;
        }
        let flags = if horizontal {
            win::MOUSEEVENTF_HWHEEL
        } else {
            win::MOUSEEVENTF_WHEEL
        };
        send(&[mouse_input(0, 0, delta as i32 as u32, flags)]);
    }

    /// 按下或抬起键盘扫描码
    /// @param {u16} scan Set-1 扫描码，扩展键使用 0xE000 前缀
    /// @param {bool} down true 按下，false 抬起
    pub fn key(&mut self, scan: u16, down: bool) {
        if down {
            self.keys.insert(scan);
        } else {
            self.keys.remove(&scan);
        }
        send(&[scan_input(scan, down)]);
    }

    /// 通过 KEYEVENTF_UNICODE 注入文本，换行转换为回车
    /// @param {&str} text 要输入的 UTF-8 文本
    pub fn text(&mut self, text: &str) {
        let mut batch: Vec<WinInput> = Vec::with_capacity(32);

        for (line_index, line) in text.split('\n').enumerate() {
            if line_index > 0 {
                batch.push(scan_input(0x1C, true));
                batch.push(scan_input(0x1C, false));
            }

            for unit in line.trim_end_matches('\r').encode_utf16() {
                batch.push(key_input(0, unit, win::KEYEVENTF_UNICODE));
                batch.push(key_input(
                    0,
                    unit,
                    win::KEYEVENTF_UNICODE | win::KEYEVENTF_KEYUP,
                ));
                if batch.len() >= 60 {
                    send(&batch);
                    batch.clear();
                }
            }
        }

        send(&batch);
    }

    /// 释放所有仍处于按下状态的键和鼠标按键
    pub fn release_all(&mut self) {
        let keys: Vec<u16> = self.keys.drain().collect();
        for scan in keys {
            send(&[scan_input(scan, false)]);
        }

        for button in 0..self.buttons.len() {
            if self.buttons[button] {
                self.buttons[button] = false;
                match button {
                    0 => {
                        send(&[mouse_input(0, 0, 0, win::MOUSEEVENTF_LEFTUP)]);
                    }
                    1 => {
                        send(&[mouse_input(0, 0, 0, win::MOUSEEVENTF_RIGHTUP)]);
                    }
                    2 => {
                        send(&[mouse_input(0, 0, 0, win::MOUSEEVENTF_MIDDLEUP)]);
                    }
                    3 => {
                        send(&[mouse_input(
                            0,
                            0,
                            win::XBUTTON1,
                            win::MOUSEEVENTF_XUP,
                        )]);
                    }
                    4 => {
                        send(&[mouse_input(
                            0,
                            0,
                            win::XBUTTON2,
                            win::MOUSEEVENTF_XUP,
                        )]);
                    }
                    _ => {}
                }
            }
        }
    }
}

impl Default for Injector {
    /// 创建默认注入器
    /// @returns {Injector} 默认状态
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
type WinInput = win::Input;

/// 全局共享注入器，保证多个控制端连接看到同一份按键状态
static INJECTOR: OnceLock<Mutex<Injector>> = OnceLock::new();

/// 在全局注入器锁内执行操作
/// @param {impl FnOnce(&mut Injector) -> R} action 注入操作
/// @returns {R} 操作返回值
fn with_injector<R>(action: impl FnOnce(&mut Injector) -> R) -> R {
    let mutex = INJECTOR.get_or_init(|| Mutex::new(Injector::new()));
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    action(&mut guard)
}

/// 移动鼠标到归一化坐标
/// @param {u16} x 水平坐标 0..=65535
/// @param {u16} y 垂直坐标 0..=65535
pub fn mouse_move(x: u16, y: u16) {
    with_injector(|injector| injector.mouse_move(x, y));
}

/// 发送相对鼠标移动
/// @param {i16} dx 水平位移
/// @param {i16} dy 垂直位移
pub fn mouse_delta(dx: i16, dy: i16) {
    with_injector(|injector| injector.mouse_delta(dx, dy));
}

/// 按下或抬起鼠标按键
/// @param {u8} button 0 左键、1 右键、2 中键、3 后退、4 前进
/// @param {bool} down true 按下，false 抬起
pub fn mouse_button(button: u8, down: bool) {
    with_injector(|injector| injector.mouse_button(button, down));
}

/// 发送滚轮事件
/// @param {i16} delta 滚动量（120 为一格）
/// @param {bool} horizontal 是否水平滚动
pub fn wheel(delta: i16, horizontal: bool) {
    with_injector(|injector| injector.wheel(delta, horizontal));
}

/// 按下或抬起扫描码对应的按键
/// @param {u16} scan Set-1 扫描码
/// @param {bool} down true 按下，false 抬起
pub fn key(scan: u16, down: bool) {
    with_injector(|injector| injector.key(scan, down));
}

/// 注入 UTF-8 文本
/// @param {&str} text 要输入的文本
pub fn text(text: &str) {
    with_injector(|injector| injector.text(text));
}

/// 释放当前注入器记录的所有按键
pub fn release_all() {
    with_injector(|injector| injector.release_all());
}

/// 构造鼠标输入记录
/// @param {i32} dx 水平坐标或位移
/// @param {i32} dy 垂直坐标或位移
/// @param {u32} mouse_data 按键附加数据或滚轮量
/// @param {u32} flags 鼠标事件标志
/// @returns {WinInput} SendInput 输入记录
#[cfg(windows)]
fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: u32) -> WinInput {
    win::Input {
        kind: win::INPUT_MOUSE,
        data: win::InputUnion {
            mi: win::MouseInput {
                dx,
                dy,
                mouse_data,
                flags,
                time: 0,
                extra_info: 0,
            },
        },
    }
}

/// 构造键盘输入记录
/// @param {u16} vk 虚拟键码
/// @param {u16} scan 扫描码或 UTF-16 码元
/// @param {u32} flags 键盘事件标志
/// @returns {WinInput} SendInput 输入记录
#[cfg(windows)]
fn key_input(vk: u16, scan: u16, flags: u32) -> WinInput {
    win::Input {
        kind: win::INPUT_KEYBOARD,
        data: win::InputUnion {
            ki: win::KeybdInput {
                vk,
                scan,
                flags,
                time: 0,
                extra_info: 0,
            },
        },
    }
}

/// 根据扫描码构造按键输入，扩展键自动带 EXTENDEDKEY
/// @param {u16} scan Set-1 扫描码，扩展键使用 0xE000 前缀
/// @param {bool} down true 按下，false 抬起
/// @returns {WinInput} SendInput 输入记录
#[cfg(windows)]
fn scan_input(scan: u16, down: bool) -> WinInput {
    if scan == 0xE045 {
        let mut flags = win::KEYEVENTF_EXTENDEDKEY;
        if !down {
            flags |= win::KEYEVENTF_KEYUP;
        }
        return key_input(win::VK_NUMLOCK, 0x45, flags);
    }

    let mut flags = win::KEYEVENTF_SCANCODE;
    if scan & 0xFF00 == 0xE000 {
        flags |= win::KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= win::KEYEVENTF_KEYUP;
    }
    key_input(0, scan & 0xFF, flags)
}

/// 批量调用 SendInput 并记录失败日志
/// @param {&[WinInput]} inputs 待发送的输入记录
/// @returns {bool} 是否全部发送成功
#[cfg(windows)]
fn send(inputs: &[WinInput]) -> bool {
    if inputs.is_empty() {
        return true;
    }
    let inserted = unsafe {
        win::SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<win::Input>() as i32,
        )
    };
    if inserted as usize != inputs.len() {
        eprintln!(
            "[input] SendInput 失败: {}/{} ({})",
            inserted,
            inputs.len(),
            std::io::Error::last_os_error()
        );
        return false;
    }
    true
}
