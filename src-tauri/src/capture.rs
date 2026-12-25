//! Windows 屏幕捕获：复用 GDI 内存 DC 与 32 位 DIBSection。
//! 每帧只执行一次 BitBlt 并叠加系统鼠标光标，直接输出自上而下的 BGRA 像素。

use std::{
    ffi::c_void,
    mem::size_of,
    ptr,
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        Mutex,
    },
};

type WinHandle = *mut c_void;

const SRCCOPY: u32 = 0x00CC_0020;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const DI_NORMAL: u32 = 0x0003;
const CURSOR_SHOWING: u32 = 1;

/// 当前捕获后端标记（固定为 GDI）
static CAPTURE_BACKEND: AtomicU8 = AtomicU8::new(0);
/// 当前选中的显示器序号（0 表示跟随主屏，从 1 开始与 windows-capture 的 Monitor 序号一致）
static MONITOR_INDEX: AtomicUsize = AtomicUsize::new(0);
/// 当前选中显示器矩形缓存（左、上、宽、高）
static SELECTED_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

/// 显示器信息
#[derive(Clone)]
pub struct CaptureMonitor {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

/// 显示器矩形（虚拟桌面坐标）
#[derive(Clone, Copy)]
#[repr(C)]
struct RectI {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfoExW {
    cb_size: u32,
    rc_monitor: RectI,
    rc_work: RectI,
    dw_flags: u32,
    sz_device: [u16; 32],
}

/// 获取当前捕获后端名称
/// @returns {&'static str} 固定返回 gdi
pub fn backend_name() -> &'static str {
    CAPTURE_BACKEND.store(2, Ordering::Relaxed);
    "gdi"
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels_per_meter: i32,
    y_pels_per_meter: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RgbQuad {
    blue: u8,
    green: u8,
    red: u8,
    reserved: u8,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [RgbQuad; 1],
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct CursorInfo {
    cb_size: u32,
    flags: u32,
    h_cursor: WinHandle,
    pt_screen_pos: Point,
}

#[repr(C)]
#[derive(Default)]
struct IconInfo {
    f_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: WinHandle,
    hbm_color: WinHandle,
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: WinHandle) -> WinHandle;
    fn DeleteDC(hdc: WinHandle) -> i32;
    fn CreateDIBSection(
        hdc: WinHandle,
        pbmi: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: WinHandle,
        offset: u32,
    ) -> WinHandle;
    fn SelectObject(hdc: WinHandle, object: WinHandle) -> WinHandle;
    fn DeleteObject(object: WinHandle) -> i32;
    fn BitBlt(
        hdc_dest: WinHandle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        hdc_src: WinHandle,
        x_src: i32,
        y_src: i32,
        rop: u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: WinHandle) -> WinHandle;
    fn ReleaseDC(hwnd: WinHandle, hdc: WinHandle) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetCursorInfo(pci: *mut CursorInfo) -> i32;
    fn GetIconInfo(hicon: WinHandle, piconinfo: *mut IconInfo) -> i32;
    fn DrawIconEx(
        hdc: WinHandle,
        x_left: i32,
        y_top: i32,
        h_icon: WinHandle,
        cx: i32,
        cy: i32,
        step: u32,
        h_br: WinHandle,
        flags: u32,
    ) -> i32;
    fn EnumDisplayMonitors(
        hdc: WinHandle,
        lprc_clip: *const RectI,
        lpfn: Option<
            unsafe extern "system" fn(WinHandle, WinHandle, *mut RectI, isize) -> i32,
        >,
        lparam: isize,
    ) -> i32;
    fn GetMonitorInfoW(hmonitor: WinHandle, lpmi: *mut MonitorInfoExW) -> i32;
}

/// 枚举所有显示器（顺序与 EnumDisplayMonitors 一致）
/// @returns {Vec<CaptureMonitor>} 显示器列表
pub fn enumerate_monitors() -> Vec<CaptureMonitor> {
    unsafe extern "system" fn collect(
        hmonitor: WinHandle,
        _hdc: WinHandle,
        _clip: *mut RectI,
        data: isize,
    ) -> i32 {
        if data == 0 {
            return 1;
        }
        let list = &mut *(data as *mut Vec<CaptureMonitor>);
        let mut info = MonitorInfoExW {
            cb_size: size_of::<MonitorInfoExW>() as u32,
            rc_monitor: RectI {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: RectI {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dw_flags: 0,
            sz_device: [0u16; 32],
        };
        if GetMonitorInfoW(hmonitor, &mut info) != 0 {
            let len = info
                .sz_device
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.sz_device.len());
            let name = String::from_utf16_lossy(&info.sz_device[..len]);
            let index = list.len() + 1;
            let width = (info.rc_monitor.right - info.rc_monitor.left).max(1);
            let height = (info.rc_monitor.bottom - info.rc_monitor.top).max(1);
            list.push(CaptureMonitor {
                index,
                name,
                width: width as u32,
                height: height as u32,
                left: info.rc_monitor.left,
                top: info.rc_monitor.top,
                primary: info.dw_flags & 1 != 0,
            });
        }
        1
    }
    let mut monitors: Vec<CaptureMonitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            &mut monitors as *mut Vec<CaptureMonitor> as isize,
        );
    }
    monitors
}

/// 获取当前选中的显示器序号（1 起始）
/// @returns {usize} 显示器序号
pub fn selected_monitor_index() -> usize {
    let stored = MONITOR_INDEX.load(Ordering::Relaxed);
    if stored > 0 {
        return stored;
    }
    let primary = enumerate_monitors()
        .iter()
        .find(|monitor| monitor.primary)
        .map(|monitor| monitor.index)
        .unwrap_or(1);
    MONITOR_INDEX.store(primary, Ordering::Relaxed);
    primary
}

/// 设置当前选中的显示器序号
/// @param {usize} index 显示器序号（1 起始）
/// @returns {Result<(), String>} 设置结果
pub fn set_selected_monitor(index: usize) -> Result<(), String> {
    let monitors = enumerate_monitors();
    if index == 0 || index > monitors.len() {
        return Err(format!("显示器 {} 不存在", index));
    }
    MONITOR_INDEX.store(index, Ordering::Relaxed);
    *SELECTED_RECT
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = monitors.get(index - 1).map(|monitor| {
        (
            monitor.left,
            monitor.top,
            monitor.width as i32,
            monitor.height as i32,
        )
    });
    Ok(())
}

/// 获取当前选中显示器的矩形（带缓存）
/// @returns {Option<(i32, i32, i32, i32)>} 左、上、宽、高
pub fn selected_monitor_rect() -> Option<(i32, i32, i32, i32)> {
    {
        let guard = SELECTED_RECT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(rect) = *guard {
            return Some(rect);
        }
    }
    let index = selected_monitor_index();
    let rect = enumerate_monitors().get(index.saturating_sub(1)).map(|monitor| {
        (
            monitor.left,
            monitor.top,
            monitor.width as i32,
            monitor.height as i32,
        )
    });
    *SELECTED_RECT.lock().unwrap_or_else(|e| e.into_inner()) = rect;
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证显示器枚举结构体布局与主屏识别
    #[test]
    fn enumerate_monitors_returns_primary() {
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty(), "至少应枚举到一个显示器");
        assert!(monitors.iter().any(|monitor| monitor.primary), "应存在主显示器");
        for monitor in &monitors {
            assert!(monitor.width > 0 && monitor.height > 0);
            assert!(!monitor.name.is_empty(), "显示器设备名不应为空");
        }
        let primary = selected_monitor_index();
        assert!(primary >= 1 && primary <= monitors.len());
        assert!(selected_monitor_rect().is_some());
    }
}

/// 快速捕获器，持有复用的 DC 与 DIB 内存，可捕获任意指定显示器
pub struct FastCapture {
    screen_dc: WinHandle,
    mem_dc: WinHandle,
    bitmap: WinHandle,
    old_bitmap: WinHandle,
    bits: *mut u8,
    width: i32,
    height: i32,
    origin_x: i32,
    origin_y: i32,
    len: usize,
}

// 只在单个采集线程内使用，裸指针不跨线程共享数据
unsafe impl Send for FastCapture {}

impl FastCapture {
    /// 初始化主屏捕获器
    /// @returns {Result<FastCapture, String>} 捕获器或错误信息
    pub fn new_primary() -> Result<Self, String> {
        unsafe {
            let width = GetSystemMetrics(SM_CXSCREEN);
            let height = GetSystemMetrics(SM_CYSCREEN);
            if width <= 0 || height <= 0 {
                return Err("无法获取主屏尺寸".to_string());
            }
            Self::new_with_rect(0, 0, width, height)
        }
    }

    /// 按显示器序号（1 起始）初始化捕获器
    /// @param {usize} index 显示器序号
    /// @returns {Result<FastCapture, String>} 捕获器或错误信息
    pub fn new_monitor(index: usize) -> Result<Self, String> {
        let monitors = enumerate_monitors();
        let monitor = monitors
            .get(index.saturating_sub(1))
            .ok_or_else(|| format!("显示器 {} 不存在", index))?;
        if monitor.width == 0 || monitor.height == 0 {
            return Err("显示器尺寸无效".to_string());
        }
        Self::new_with_rect(
            monitor.left,
            monitor.top,
            monitor.width as i32,
            monitor.height as i32,
        )
    }

    /// 按虚拟桌面坐标与尺寸初始化捕获器
    /// @param {i32} origin_x 显示器左上角 X
    /// @param {i32} origin_y 显示器左上角 Y
    /// @param {i32} width 宽度
    /// @param {i32} height 高度
    /// @returns {Result<FastCapture, String>} 捕获器或错误信息
    fn new_with_rect(
        origin_x: i32,
        origin_y: i32,
        width: i32,
        height: i32,
    ) -> Result<Self, String> {
        unsafe {
            let screen_dc = GetDC(ptr::null_mut());
            if screen_dc.is_null() {
                return Err("获取屏幕 DC 失败".to_string());
            }

            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(ptr::null_mut(), screen_dc);
                return Err("创建内存 DC 失败".to_string());
            }

            let header = BitmapInfoHeader {
                size: size_of::<BitmapInfoHeader>() as u32,
                width,
                height: -height,
                planes: 1,
                bit_count: 32,
                compression: BI_RGB,
                size_image: 0,
                x_pels_per_meter: 0,
                y_pels_per_meter: 0,
                clr_used: 0,
                clr_important: 0,
            };
            let info = BitmapInfo {
                header,
                colors: [RgbQuad::default()],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bitmap = CreateDIBSection(
                mem_dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(mem_dc);
                ReleaseDC(ptr::null_mut(), screen_dc);
                return Err("创建 DIBSection 失败".to_string());
            }

            let old_bitmap = SelectObject(mem_dc, bitmap);
            CAPTURE_BACKEND.store(2, Ordering::Relaxed);
            Ok(Self {
                screen_dc,
                mem_dc,
                bitmap,
                old_bitmap,
                bits: bits as *mut u8,
                width,
                height,
                origin_x,
                origin_y,
                len: width as usize * height as usize * 4,
            })
        }
    }

    /// 获取捕获宽度（像素）
    /// @returns {i32} 宽度
    pub fn width(&self) -> i32 {
        self.width
    }

    /// 获取捕获高度（像素）
    /// @returns {i32} 高度
    pub fn height(&self) -> i32 {
        self.height
    }

    /// 抓取一帧主屏画面并叠加鼠标光标
    /// @returns {Result<&[u8], String>} 自上而下的 BGRA 像素切片
    pub fn capture(&mut self) -> Result<&[u8], String> {
        let ok = unsafe {
            BitBlt(
                self.mem_dc,
                0,
                0,
                self.width,
                self.height,
                self.screen_dc,
                self.origin_x,
                self.origin_y,
                SRCCOPY,
            )
        };
        if ok == 0 {
            return Err(format!(
                "BitBlt 抓屏失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        self.draw_cursor();
        Ok(unsafe { std::slice::from_raw_parts(self.bits, self.len) })
    }

    /// 将系统鼠标光标叠加到已抓取的内存位图上
    fn draw_cursor(&self) {
        unsafe {
            let mut info = CursorInfo {
                cb_size: size_of::<CursorInfo>() as u32,
                flags: 0,
                h_cursor: ptr::null_mut(),
                pt_screen_pos: Point { x: 0, y: 0 },
            };
            if GetCursorInfo(&mut info) == 0
                || info.h_cursor.is_null()
                || info.flags & CURSOR_SHOWING == 0
            {
                return;
            }

            let mut x = info.pt_screen_pos.x - self.origin_x;
            let mut y = info.pt_screen_pos.y - self.origin_y;
            let mut icon = IconInfo::default();
            if GetIconInfo(info.h_cursor, &mut icon) != 0 {
                x -= icon.x_hotspot as i32;
                y -= icon.y_hotspot as i32;
                if !icon.hbm_mask.is_null() {
                    DeleteObject(icon.hbm_mask);
                }
                if !icon.hbm_color.is_null() {
                    DeleteObject(icon.hbm_color);
                }
            }
            if x < -64 || y < -64 || x > self.width + 64 || y > self.height + 64 {
                return;
            }

            DrawIconEx(
                self.mem_dc,
                x,
                y,
                info.h_cursor,
                0,
                0,
                0,
                ptr::null_mut(),
                DI_NORMAL,
            );
        }
    }
}

impl Drop for FastCapture {
    /// 释放复用的 GDI 资源
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_null() {
                if !self.old_bitmap.is_null() {
                    SelectObject(self.mem_dc, self.old_bitmap);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
                DeleteDC(self.mem_dc);
            }
            if !self.screen_dc.is_null() {
                ReleaseDC(ptr::null_mut(), self.screen_dc);
            }
        }
    }
}
