//! 原生 Win32 + GDI+ 桌面主界面。
//! 不依赖 WebView，负责展示二维码、控制地址、开机自启与后台运行入口。

use std::{
    ffi::c_void,
    mem::size_of,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering as AtomicOrdering},
        Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use qrcodegen::{QrCode, QrCodeEcc};
use windows::{
    core::{PCWSTR, BOOL},
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, GlobalFree, SetLastError, ERROR_ALREADY_EXISTS,
            ERROR_SUCCESS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Dwm::{
                DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
                DWM_BLURBEHIND, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWMSBT_TRANSIENTWINDOW,
                DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_SYSTEMBACKDROP_TYPE,
                DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            },
            Gdi::{
                BeginPaint, BitBlt, CreateBitmap, CreateCompatibleDC, CreateDIBSection,
                CreateRectRgn, DeleteDC, DeleteObject, EndPaint, GdiFlush, GetDC, GetStockObject,
                InvalidateRect, ReleaseDC, ScreenToClient, SelectObject, UpdateWindow, BITMAPINFO,
                BITMAPINFOHEADER, BI_RGB, BLACK_BRUSH, DIB_RGB_COLORS, HBRUSH, HGDIOBJ,
                PAINTSTRUCT, SRCCOPY,
            },
            GdiPlus::{
                GdipAddPathArc, GdipClosePathFigure, GdipCreateBitmapFromScan0, GdipCreateFont,
                GdipCreateFontFamilyFromName, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill,
                GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
                GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDeleteStringFormat,
                GdipDisposeImage, GdipDrawImageRect, GdipDrawPath, GdipDrawString, GdipFillEllipse,
                GdipFillPath, GdipFillRectangleI, GdipGetImageGraphicsContext, GdipMeasureString,
                GdipSetInterpolationMode, GdipSetPageUnit, GdipSetPixelOffsetMode,
                GdipSetSmoothingMode, GdipSetStringFormatAlign, GdipSetStringFormatFlags,
                GdipSetStringFormatLineAlign, GdipSetTextRenderingHint, FillModeWinding,
                FontStyleBold, FontStyleRegular, GpBitmap, GpBrush, GpFont, GpFontFamily,
                GpGraphics, GpImage, GpPath, InterpolationModeDefault,
                InterpolationModeHighQualityBicubic, PixelOffsetModeHalf, PixelOffsetModeHighQuality,
                PixelOffsetModeNone,
                RectF, SmoothingModeAntiAlias, Status, StringAlignment, StringAlignmentCenter,
                StringAlignmentNear, StringFormatFlagsNoWrap, TextRenderingHintAntiAliasGridFit,
                UnitPixel,
            },
        },
        NetworkManagement::IpHelper::{
            CancelMibChangeNotify2, NotifyIpInterfaceChange, NotifyUnicastIpAddressChange,
            MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW,
        },
        Networking::WinSock::AF_UNSPEC,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
            Threading::CreateMutexW,
        },
        UI::{
            Controls::MARGINS,
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
                NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, BringWindowToTop, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
                DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW,
                GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics, IsIconic,
                IsWindowVisible, KillTimer, LoadCursorW, LoadIconW, PostMessageW, PostQuitMessage,
                RegisterClassW, RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer,
                ShowWindow, TrackPopupMenu, TranslateMessage, HTCLIENT, HTCAPTION, ICONINFO,
                IDC_ARROW, IDC_HAND, IDI_APPLICATION, MF_STRING, MSG, SC_MAXIMIZE, SC_SIZE, SW_HIDE,
                SW_RESTORE, SW_SHOW, TPM_RETURNCMD, TPM_RIGHTBUTTON, WNDCLASSW, WM_ACTIVATE, WM_APP,
                WM_CHAR, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP,
                WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_PAINT,
                WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SYSCOMMAND, WM_THEMECHANGED,
                WM_TIMER, WS_EX_APPWINDOW, WS_POPUP,
            },
        },
    },
};

use crate::{autostart_task, command_reg, command_sys, command_ws};

#[link(name = "user32")]
extern "system" {
    fn SetProcessDPIAware() -> i32;
    fn GetDpiForSystem() -> u32;
}

/// 托盘图标回调消息
const WM_TRAYICON: u32 = WM_APP + 1;
/// WebSocket 在线设备变化消息
const WM_CLIENT_EVENT: u32 = WM_APP + 2;
/// 激活已运行主窗口消息
const WM_ACTIVATE_EXISTING: u32 = WM_APP + 3;
/// 管理员自启后台任务完成消息
const WM_AUTOSTART_DONE: u32 = WM_APP + 4;
/// 系统网络接口变化消息
const WM_NETWORK_CHANGED: u32 = WM_APP + 5;
/// 单实例互斥体名称（当前用户会话内唯一）
const SINGLE_INSTANCE_MUTEX: &str = "Local\\WebKeyBoardSingleInstance";
/// 主窗口注册类名
const WINDOW_CLASS_NAME: &str = "KeyBoardNativeWindow";
/// 自动后台倒计时定时器
const TIMER_COUNTDOWN: usize = 1;
/// Tab 选中背景过渡动画定时器
const TIMER_TAB: usize = 2;
/// HTTPS / HTTP Tab 过渡动画定时器
const TIMER_PROTOCOL: usize = 3;
/// 底部 notice 自动消失定时器
const TIMER_NOTICE: usize = 4;
/// 运行状态胶囊宽度变化时的主题按钮位置过渡定时器
const TIMER_THEME: usize = 5;
/// 访问码方式 Tab 滑块过渡定时器
const TIMER_ACCESS_MODE: usize = 6;
/// 托盘图标添加失败后的重试定时器
const TIMER_TRAY_RETRY: usize = 7;
/// 自启弹层与加载 Toast 的过渡动画定时器
const TIMER_AUTOSTART: usize = 8;
/// 网络变化防抖刷新定时器
const TIMER_NETWORK_REFRESH: usize = 9;
/// 自启方式弹出层左上角位置
const AUTOSTART_MENU_X: f32 = 148.0;
/// 自启方式弹出层顶部位置
const AUTOSTART_MENU_Y: f32 = 232.0;
/// 自启方式弹出层宽度
const AUTOSTART_MENU_W: f32 = 320.0;
/// 自启方式弹出层高度
const AUTOSTART_MENU_H: f32 = 214.0;
/// 普通自启选项行顶部位置
const AUTOSTART_OPTION_USER_Y: f32 = 264.0;
/// 管理员自启选项行顶部位置
const AUTOSTART_OPTION_ADMIN_Y: f32 = 316.0;
/// 自启选项行高度
const AUTOSTART_OPTION_HEIGHT: f32 = 48.0;
/// 静默自启行顶部位置
const AUTOSTART_SILENT_Y: f32 = 380.0;
/// 主题切换胶囊按钮宽度
const THEME_PILL_WIDTH: f32 = 124.0;
/// 主题切换胶囊与运行状态胶囊之间的间距
const THEME_STATUS_GAP: f32 = 10.0;
/// 底部协议与访问码胶囊高度
const FOOTER_PILL_HEIGHT: f32 = 26.0;
/// 等待界面初始化期间的在线设备事件
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// 当前托盘图标句柄
static TRAY_HICON: AtomicIsize = AtomicIsize::new(0);
/// 托盘图标是否已成功注册
static TRAY_ADDED: AtomicBool = AtomicBool::new(false);
static CLIENT_EVENT: Mutex<Option<(u32, Option<String>)>> = Mutex::new(None);
/// 后台管理员自启切换任务结果
static AUTOSTART_JOB_RESULT: Mutex<Option<Result<(), String>>> = Mutex::new(None);
/// 操作提示 Toast 触发代次（每次显示新提示时递增）
static NOTICE_GENERATION: AtomicU64 = AtomicU64::new(0);
/// 系统网络接口变化通知句柄，0 表示未监听
static NETWORK_NOTIFY_HANDLE: AtomicIsize = AtomicIsize::new(0);
/// 系统 IP 地址变化通知句柄，0 表示未监听
static ADDRESS_NOTIFY_HANDLE: AtomicIsize = AtomicIsize::new(0);
/// 托盘图标 ID
const TRAY_ICON_ID: u32 = 1;
/// 客户端逻辑宽度
const LOGICAL_WIDTH: f32 = 860.0;
/// 客户端逻辑高度
const LOGICAL_HEIGHT: f32 = 600.0;

/// 桌面主题模式
#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    /// 切换下一个主题模式
    /// @returns {ThemeMode} 下一模式
    fn next(self) -> Self {
        match self {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        }
    }

    /// 主题模式标签
    /// @returns {&'static str} 中文标签
    fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "跟随系统",
            ThemeMode::Light => "浅色",
            ThemeMode::Dark => "深色",
        }
    }

    /// 注册表存储值
    /// @returns {u32} 模式编码
    fn code(self) -> u32 {
        match self {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        }
    }

    /// 从注册表值恢复模式
    /// @param {u32} value 模式编码
    /// @returns {ThemeMode} 主题模式
    fn from_code(value: u32) -> Self {
        match value {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }
}

/// WashUI 命名的两套主题色板（浅色 / 深色）
#[derive(Clone, Copy, PartialEq)]
struct Theme {
    canvas: u32,
    surface: u32,
    text: u32,
    text_muted: u32,
    text_subtle: u32,
    line: u32,
    line_strong: u32,
    border: u32,
    field: u32,
    soft: u32,
    hover: u32,
    highlight: u32,
    highlight_hover: u32,
    on_highlight: u32,
    accent: u32,
    accent_soft: u32,
    accent_text: u32,
    danger: u32,
    danger_border: u32,
    danger_soft: u32,
    danger_hover: u32,
    danger_text: u32,
    qr_bg: u32,
    qr_fg: u32,
}

/// 浅色主题（WashUI tokens 的浅色调色板 + 磨砂玻璃透明度）
const LIGHT_THEME: Theme = Theme {
    canvas: 0xB3FFFFFF,
    surface: 0xCCF9F9F9,
    text: 0xFF1A1A1A,
    text_muted: 0x99000000,
    text_subtle: 0x8A000000,
    line: 0x12000000,
    line_strong: 0x22000000,
    border: 0xFFFFFFFF,
    field: 0x0D000000,
    soft: 0x07000000,
    hover: 0x09000000,
    highlight: 0xFF2B2B2B,
    highlight_hover: 0xFF333333,
    on_highlight: 0xFFFFFFFF,
    accent: 0xFF05CFA4,
    accent_soft: 0x1F05CFA4,
    accent_text: 0xFF0A9C7D,
    danger: 0xFFD4380D,
    danger_border: 0xBFD4380D,
    danger_soft: 0x12D4380D,
    danger_hover: 0x1FD4380D,
    danger_text: 0xFFD4380D,
    qr_bg: 0xFFFFFFFF,
    qr_fg: 0xFF1A1A1A,
};

/// 深色主题（WashUI tokens 的深色调色板 + 磨砂玻璃透明度）
const DARK_THEME: Theme = Theme {
    canvas: 0xB31E1E1E,
    surface: 0xCC1E1E1E,
    text: 0xFFF2F2F2,
    text_muted: 0x99FFFFFF,
    text_subtle: 0x8AFFFFFF,
    line: 0x17FFFFFF,
    line_strong: 0x29FFFFFF,
    border: 0x14FFFFFF,
    field: 0x0FFFFFFF,
    soft: 0x08FFFFFF,
    hover: 0x0DFFFFFF,
    highlight: 0xFFE8E8E8,
    highlight_hover: 0xFFD9D9D9,
    on_highlight: 0xFF141414,
    accent: 0xFF05CFA4,
    accent_soft: 0x2E05CFA4,
    accent_text: 0xFF3DD9A4,
    danger: 0xFFFF7875,
    danger_border: 0xBFFF7875,
    danger_soft: 0x1FFF7875,
    danger_hover: 0x2EFF7875,
    danger_text: 0xFFFF7875,
    qr_bg: 0xFF000000,
    qr_fg: 0xFFFFFFFF,
};

/// 二维码展示目标
#[derive(Clone, Copy, PartialEq, Eq)]
enum QrMode {
    Screen,
    Keyboard,
}

/// 访问协议
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProtocolMode {
    Https,
    Http,
}

/// 交互热区
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hot {
    None,
    Link,
    Theme,
    QrScreen,
    QrKeyboard,
    Https,
    Http,
    Autostart,
    AutostartMore,
    AutostartNormalOption,
    AutostartAdminOption,
    AutostartSilentOption,
    Background,
    Trust,
    Quit,
    Settings,
    PortHttp,
    PortHttps,
    PortHttpMinus,
    PortHttpPlus,
    PortHttpsMinus,
    PortHttpsPlus,
    PortReset,
    PortCancel,
    PortSave,
    AccessToggle,
    AccessModeRandom,
    AccessModeManual,
    AccessPin,
    AccessPinReset,
    CopyAccessPin,
}

/// 当前正在编辑的端口输入框
#[derive(Clone, Copy, PartialEq, Eq)]
enum PortField {
    Http,
    Https,
    AccessPin,
}

/// 等待完成的管理员自启切换动作
#[derive(Clone, Copy, PartialEq, Eq)]
enum AutostartPending {
    None,
    EnableAdmin,
    SwitchToAdmin,
    DisableAdmin,
    SwitchToUser,
}

/// 二维码点阵
struct QrView {
    size: i32,
    cells: Vec<bool>,
}

/// 桌面界面状态
struct AppState {
    scale: f32,
    screen_url_https: String,
    screen_url_http: String,
    keyboard_url_https: String,
    keyboard_url_http: String,
    http_port: u16,
    https_port: u16,
    exe_path: String,
    autostart: bool,
    admin_autostart: bool,
    silent_autostart: bool,
    autostart_menu_open: bool,
    autostart_menu_anim: f32,
    autostart_loading: bool,
    autostart_loading_tick: u32,
    autostart_loading_text: &'static str,
    autostart_pending: AutostartPending,
    countdown: Option<u32>,
    hot: Hot,
    message: Option<String>,
    notice: Option<String>,
    notice_anim: f32,
    notice_visible: bool,
    notice_ticks: u32,
    notice_generation: u64,
    service_error: Option<String>,
    qr_screen_https: Option<QrView>,
    qr_screen_http: Option<QrView>,
    qr_keyboard_https: Option<QrView>,
    qr_keyboard_http: Option<QrView>,
    qr_mode: QrMode,
    protocol: ProtocolMode,
    tab_anim: f32,
    protocol_anim: f32,
    theme_mode: ThemeMode,
    theme: Theme,
    cert_trusted: bool,
    settings_open: bool,
    settings_error: Option<String>,
    pref_http_port: u16,
    pref_https_port: u16,
    edit_http_port: String,
    edit_https_port: String,
    port_focus: Option<PortField>,
    port_replace: bool,
    access_enabled: bool,
    access_pin: String,
    access_random: bool,
    edit_access_enabled: bool,
    edit_access_random: bool,
    edit_access_pin: String,
    access_mode_anim: f32,
    connected_clients: u32,
    theme_x: f32,
    theme_target_x: f32,
    copy_pin_x: f32,
    copy_pin_w: f32,
}

impl AppState {
    /// 当前二维码展示对应的访问地址
    /// @returns {&str} 当前地址
    fn active_url(&self) -> &str {
        match (self.qr_mode, self.protocol) {
            (QrMode::Screen, ProtocolMode::Https) => &self.screen_url_https,
            (QrMode::Screen, ProtocolMode::Http) => &self.screen_url_http,
            (QrMode::Keyboard, ProtocolMode::Https) => &self.keyboard_url_https,
            (QrMode::Keyboard, ProtocolMode::Http) => &self.keyboard_url_http,
        }
    }

    /// 当前二维码展示对应的点阵
    /// @returns {Option<&QrView>} 二维码点阵
    fn active_qr(&self) -> Option<&QrView> {
        match (self.qr_mode, self.protocol) {
            (QrMode::Screen, ProtocolMode::Https) => self.qr_screen_https.as_ref(),
            (QrMode::Screen, ProtocolMode::Http) => self.qr_screen_http.as_ref(),
            (QrMode::Keyboard, ProtocolMode::Https) => self.qr_keyboard_https.as_ref(),
            (QrMode::Keyboard, ProtocolMode::Http) => self.qr_keyboard_http.as_ref(),
        }
    }
}

/// 原生界面启动参数
pub struct UiOptions {
    pub screen_url_https: String,
    pub screen_url_http: String,
    pub keyboard_url_https: String,
    pub keyboard_url_http: String,
    pub http_port: u16,
    pub https_port: u16,
    pub service_error: Option<String>,
    pub exe_path: String,
    pub autostart: bool,
    pub admin_autostart: bool,
    pub silent_autostart: bool,
    pub auto_hide: bool,
    pub start_hidden: bool,
    pub startup_warning: Option<String>,
}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

/// 线性混合两个 ARGB 颜色
/// @param {u32} from 起始颜色
/// @param {u32} to 目标颜色
/// @param {f32} t 混合比例 0..1
/// @returns {u32} 混合后的 ARGB 颜色
fn mix_color(from: u32, to: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |shift: u32| -> u32 {
        let a = ((from >> shift) & 0xFF) as f32;
        let b = ((to >> shift) & 0xFF) as f32;
        ((a + (b - a) * t).round() as u32 & 0xFF) << shift
    };
    mix(24) | mix(16) | mix(8) | mix(0)
}

/// 按比例缩放颜色的透明度
/// @param {u32} color 原始 ARGB 颜色
/// @param {f32} alpha 透明度比例 0..1
/// @returns {u32} 缩放透明度后的 ARGB 颜色
fn scale_alpha(color: u32, alpha: f32) -> u32 {
    let base = ((color >> 24) & 0xFF) as f32;
    let scaled = (base * alpha.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u32;
    (color & 0x00FF_FFFF) | (scaled << 24)
}

/// 应用图标 RGBA 预乘像素数据
struct IconRgba {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

/// 加载内置应用图标（转换为预乘 BGRA）
/// @returns {Option<&'static IconRgba>} 图标数据
fn app_icon_data() -> Option<&'static IconRgba> {
    static ICON: OnceLock<Option<IconRgba>> = OnceLock::new();
    ICON.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../icons/128x128@2x.png")).ok()?;
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for px in rgba.pixels() {
            let [r, g, b, a] = px.0;
            let alpha = a as u32;
            pixels.push(((b as u32 * alpha) / 255) as u8);
            pixels.push(((g as u32 * alpha) / 255) as u8);
            pixels.push(((r as u32 * alpha) / 255) as u8);
            pixels.push(a);
        }
        Some(IconRgba {
            width: width as i32,
            height: height as i32,
            pixels,
        })
    })
    .as_ref()
}

/// 将字符串转为以 0 结尾的 UTF-16
/// @param {&str} text 输入字符串
/// @returns {Vec<u16>} UTF-16 缓冲区
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 复制字符串到固定长度 UTF-16 缓冲区
/// @param {&mut [u16]} dst 目标缓冲区
/// @param {&str} text 输入字符串
fn copy_wide_fixed(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let max = dst.len().saturating_sub(1);
    for (slot, code) in dst[..max].iter_mut().zip(text.encode_utf16()) {
        *slot = code;
    }
}

/// 初始化 GDI+
/// @returns {Result<(), String>} 初始化结果
fn init_gdiplus() -> Result<(), String> {
    let input = windows::Win32::Graphics::GdiPlus::GdiplusStartupInput {
        GdiplusVersion: 1,
        DebugEventCallback: 0,
        SuppressBackgroundThread: BOOL(0),
        SuppressExternalCodecs: BOOL(0),
    };
    let mut token = 0usize;
    let status = unsafe {
        windows::Win32::Graphics::GdiPlus::GdiplusStartup(
            &mut token,
            &input,
            null_mut(),
        )
    };
    if status == Status(0) {
        Ok(())
    } else {
        Err(format!("GDI+ 初始化失败: {}", status.0))
    }
}

/// 将 RGBA 像素转换为预乘 BGRA 的 HICON
/// @param {u32} width 宽度
/// @param {u32} height 高度
/// @param {&[u8]} rgba RGBA 像素数据
/// @returns {Option<HICON>} 图标句柄
unsafe fn create_hicon_from_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    let screen_dc = GetDC(None);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = null_mut();
    let color = match CreateDIBSection(
        Some(screen_dc),
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        None,
        0,
    ) {
        Ok(bitmap) if !bits.is_null() => bitmap,
        _ => {
            ReleaseDC(None, screen_dc);
            return None;
        }
    };
    ReleaseDC(None, screen_dc);
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (width * height * 4) as usize);
    for (dst, src) in pixels.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let alpha = src[3] as u32;
        dst[0] = ((src[2] as u32 * alpha) / 255) as u8;
        dst[1] = ((src[1] as u32 * alpha) / 255) as u8;
        dst[2] = ((src[0] as u32 * alpha) / 255) as u8;
        dst[3] = src[3];
    }
    let mask_stride = ((width + 15) / 16 * 2) as usize;
    let mask_bits = vec![0u8; mask_stride * height as usize];
    let mask = CreateBitmap(
        width as i32,
        height as i32,
        1,
        1,
        Some(mask_bits.as_ptr() as *const c_void),
    );
    let info = ICONINFO {
        fIcon: BOOL(1),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&info).ok();
    let _ = DeleteObject(HGDIOBJ(mask.0));
    let _ = DeleteObject(HGDIOBJ(color.0));
    icon
}

/// 从高分辨率内置 PNG 生成窗口/任务栏图标
/// @returns {Option<HICON>} 图标句柄
fn load_app_icon() -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    let rgba = image::load_from_memory(include_bytes!("../icons/128x128@2x.png"))
        .ok()?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    unsafe { create_hicon_from_rgba(width, height, rgba.as_raw()) }
}

/// 生成适配当前系统托盘尺寸的清晰小图标
/// @returns {Option<HICON>} 托盘图标句柄
fn load_tray_icon() -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    let image = image::load_from_memory(include_bytes!("../icons/tray.png"))
        .ok()?
        .to_rgba8();
    let system_size = unsafe {
        GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSMICON)
    };
    let target = if system_size >= 16 {
        system_size as u32
    } else {
        32
    };
    let resized = image::imageops::resize(
        &image,
        target,
        target,
        image::imageops::FilterType::Lanczos3,
    );
    unsafe { create_hicon_from_rgba(target, target, resized.as_raw()) }
}

/// GDI+ 绘图上下文封装
struct Canvas {
    g: *mut GpGraphics,
    family: *mut GpFontFamily,
    scale: f32,
    width: i32,
    height: i32,
}

impl Canvas {
    /// 绑定 GDI+ 位图绘图上下文并初始化绘图参数
    /// @param {*mut GpGraphics} g GDI+ 绘图上下文
    /// @param {f32} scale DPI 缩放
    /// @param {i32} width 位图物理宽度
    /// @param {i32} height 位图物理高度
    /// @returns {Canvas} 绘图上下文
    unsafe fn from_graphics(g: *mut GpGraphics, scale: f32, width: i32, height: i32) -> Self {
        let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        let _ = GdipSetPageUnit(g, UnitPixel);
        let family = create_font_family();
        Self {
            g,
            family,
            scale,
            width,
            height,
        }
    }

    /// 逻辑坐标转物理像素
    /// @param {f32} value 逻辑值
    /// @returns {f32} 物理像素
    fn p(&self, value: f32) -> f32 {
        value * self.scale
    }

    /// 创建圆角矩形路径
    unsafe fn round_path(&self, x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let x = self.p(x);
        let y = self.p(y);
        let w = self.p(w);
        let h = self.p(h);
        let r = self.p(r);
        let d = (r * 2.0).min(w).min(h);
        let mut path: *mut GpPath = null_mut();
        let _ = GdipCreatePath(FillModeWinding, &mut path);
        let _ = GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        let _ = GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        let _ = GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        let _ = GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        let _ = GdipClosePathFigure(path);
        path
    }

    /// 用半透明玻璃色填充整窗
    unsafe fn clear(&self, color: u32) {
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(color, &mut brush);
        let _ = GdipFillRectangleI(self.g, brush as *mut GpBrush, 0, 0, self.width, self.height);
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }

    /// 填充直角矩形
    unsafe fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(color, &mut brush);
        let _ = GdipFillRectangleI(
            self.g,
            brush as *mut GpBrush,
            self.p(x).round() as i32,
            self.p(y).round() as i32,
            self.p(w).round() as i32,
            self.p(h).round() as i32,
        );
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }

    /// 填充圆角矩形
    unsafe fn fill_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        let path = self.round_path(x, y, w, h, r);
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(color, &mut brush);
        let _ = GdipFillPath(self.g, brush as *mut GpBrush, path);
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
        let _ = GdipDeletePath(path);
    }

    /// 描边圆角矩形
    unsafe fn stroke_round(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        color: u32,
        width: f32,
    ) {
        let path = self.round_path(x, y, w, h, r);
        let mut pen = null_mut();
        let _ = GdipCreatePen1(color, self.p(width), UnitPixel, &mut pen);
        let _ = GdipDrawPath(self.g, pen, path);
        let _ = GdipDeletePen(pen);
        let _ = GdipDeletePath(path);
    }

    /// 绘制实心圆
    unsafe fn circle(&self, cx: f32, cy: f32, radius: f32, color: u32) {
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(color, &mut brush);
        let _ = GdipFillEllipse(
            self.g,
            brush as *mut GpBrush,
            self.p(cx - radius),
            self.p(cy - radius),
            self.p(radius * 2.0),
            self.p(radius * 2.0),
        );
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }

    /// 绘制单行文本
    #[allow(clippy::too_many_arguments)]
    unsafe fn text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        bold: bool,
        color: u32,
        align: StringAlignment,
    ) {
        if text.is_empty() || self.family.is_null() {
            return;
        }
        let mut font: *mut GpFont = null_mut();
        let style = if bold {
            FontStyleBold.0
        } else {
            FontStyleRegular.0
        };
        let font_px = self.p(size).round().max(1.0);
        let _ = GdipCreateFont(self.family, font_px, style, UnitPixel, &mut font);
        if font.is_null() {
            return;
        }
        let px = self.p(x).round();
        let py = self.p(y).round();
        let pw = self.p(w).round();
        let ph = self.p(h).round();
        let mut format = null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut format);
        let _ = GdipSetStringFormatFlags(format, StringFormatFlagsNoWrap.0);
        let _ = GdipSetStringFormatAlign(format, align);
        let _ = GdipSetStringFormatLineAlign(format, StringAlignmentNear);
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(color, &mut brush);
        let wide_text: Vec<u16> = text.encode_utf16().collect();
        let measure_rect = RectF {
            X: px,
            Y: py,
            Width: pw,
            Height: ph,
        };
        let mut bounds = RectF::default();
        let _ = GdipMeasureString(
            self.g,
            PCWSTR(wide_text.as_ptr()),
            wide_text.len() as i32,
            font,
            &measure_rect,
            format,
            &mut bounds,
            null_mut(),
            null_mut(),
        );
        let line_height = if bounds.Height > 1.0 {
            bounds.Height.ceil()
        } else {
            font_px
        };
        let rect = RectF {
            X: px,
            Y: py + ((ph - line_height) * 0.5).round(),
            Width: pw,
            Height: line_height,
        };
        // GDI+ 在 PixelOffsetModeHalf 下绘制文本会变成大面积半透明边缘而发虚，
        // 仅文本绘制临时切到 None 以获得清晰的网格拟合，绘制后恢复
        let _ = GdipSetPixelOffsetMode(self.g, PixelOffsetModeNone);
        let _ = GdipDrawString(
            self.g,
            PCWSTR(wide_text.as_ptr()),
            wide_text.len() as i32,
            font,
            &rect,
            format,
            brush as *const GpBrush,
        );
        let _ = GdipSetPixelOffsetMode(self.g, PixelOffsetModeHalf);
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
        let _ = GdipDeleteStringFormat(format);
        let _ = GdipDeleteFont(font);
    }

    /// 测量单行文本逻辑宽度
    unsafe fn measure(&self, text: &str, size: f32, bold: bool) -> f32 {
        if text.is_empty() || self.family.is_null() {
            return 0.0;
        }
        let mut font: *mut GpFont = null_mut();
        let style = if bold {
            FontStyleBold.0
        } else {
            FontStyleRegular.0
        };
        let font_px = self.p(size).round().max(1.0);
        let _ = GdipCreateFont(self.family, font_px, style, UnitPixel, &mut font);
        if font.is_null() {
            return 0.0;
        }
        let mut format = null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut format);
        let _ = GdipSetStringFormatFlags(format, StringFormatFlagsNoWrap.0);
        let wide_text: Vec<u16> = text.encode_utf16().collect();
        let layout = RectF {
            X: 0.0,
            Y: 0.0,
            Width: self.p(1000.0),
            Height: self.p(120.0),
        };
        let mut bounds = RectF::default();
        let _ = GdipMeasureString(
            self.g,
            PCWSTR(wide_text.as_ptr()),
            wide_text.len() as i32,
            font,
            &layout,
            format,
            &mut bounds,
            null_mut(),
            null_mut(),
        );
        let _ = GdipDeleteStringFormat(format);
        let _ = GdipDeleteFont(font);
        bounds.Width / self.scale
    }

    /// 绘制二维码点阵
    unsafe fn qr(
        &self,
        qr: &QrView,
        box_x: f32,
        box_y: f32,
        box_size: f32,
        padding: f32,
        dark_color: u32,
    ) {
        let modules = qr.size + 4;
        let avail = (self.p(box_size) - self.p(padding * 2.0)).floor().max(8.0);
        let module_px = (avail / modules as f32).floor().max(1.0) as i32;
        let total = module_px * modules;
        let start_x = self.p(box_x + box_size / 2.0).round() as i32 - total / 2;
        let start_y = self.p(box_y + box_size / 2.0).round() as i32 - total / 2;
        let mut brush = null_mut();
        let _ = GdipCreateSolidFill(dark_color, &mut brush);
        for row in 0..qr.size {
            for col in 0..qr.size {
                if !qr.cells[(row * qr.size + col) as usize] {
                    continue;
                }
                let x = start_x + (col + 2) * module_px;
                let y = start_y + (row + 2) * module_px;
                let _ = GdipFillRectangleI(
                    self.g,
                    brush as *mut GpBrush,
                    x,
                    y,
                    module_px,
                    module_px,
                );
            }
        }
        let _ = GdipDeleteBrush(brush as *mut GpBrush);
    }

    /// 绘制内置应用图标（高质量双三次缩放）
    unsafe fn icon(&self, x: f32, y: f32, size: f32) {
        let Some(icon) = app_icon_data() else {
            return;
        };
        let mut bitmap: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromScan0(
            icon.width,
            icon.height,
            icon.width * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            Some(icon.pixels.as_ptr()),
            &mut bitmap,
        ) != Status(0)
            || bitmap.is_null()
        {
            return;
        }
        let _ = GdipSetInterpolationMode(self.g, InterpolationModeHighQualityBicubic);
        let _ = GdipSetPixelOffsetMode(self.g, PixelOffsetModeHighQuality);
        let _ = GdipDrawImageRect(
            self.g,
            bitmap as *mut GpImage,
            self.p(x).round(),
            self.p(y).round(),
            self.p(size).round(),
            self.p(size).round(),
        );
        let _ = GdipSetInterpolationMode(self.g, InterpolationModeDefault);
        let _ = GdipSetPixelOffsetMode(self.g, PixelOffsetModeHalf);
        let _ = GdipDisposeImage(bitmap as *mut GpImage);
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.family.is_null() {
                let _ = GdipDeleteFontFamily(self.family);
            }
            if !self.g.is_null() {
                let _ = GdipDeleteGraphics(self.g);
            }
        }
    }
}

/// 创建支持中文的字体族
/// @returns {*mut GpFontFamily} GDI+ 字体族指针
unsafe fn create_font_family() -> *mut GpFontFamily {
    for name in ["Microsoft YaHei UI", "Microsoft YaHei", "SimHei", "Segoe UI"] {
        let wide_name = wide(name);
        let mut family: *mut GpFontFamily = null_mut();
        if GdipCreateFontFamilyFromName(PCWSTR(wide_name.as_ptr()), null_mut(), &mut family)
            == Status(0)
            && !family.is_null()
        {
            return family;
        }
    }
    null_mut()
}

/// 生成二维码点阵
/// @param {&str} text 二维码内容
/// @returns {Option<QrView>} 点阵数据
fn build_qr(text: &str) -> Option<QrView> {
    let code = QrCode::encode_text(text, QrCodeEcc::Low).ok()?;
    let size = code.size();
    let mut cells = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            cells.push(code.get_module(x, y));
        }
    }
    Some(QrView { size, cells })
}

/// 构建可选二维码（地址为空时返回 None）
/// @param {&str} url 二维码内容
/// @returns {Option<QrView>} 点阵数据
fn build_optional_qr(url: &str) -> Option<QrView> {
    if url.is_empty() {
        None
    } else {
        build_qr(url)
    }
}

/// 根据基础地址与当前访问控制配置生成二维码
/// @param {&str} base_url 不含访问码的基础地址
/// @returns {Option<QrView>} 点阵数据
fn qr_for_url(base_url: &str) -> Option<QrView> {
    build_optional_qr(&command_ws::append_access_key(base_url))
}

/// 按当前访问码重建全部二维码
/// @param {&mut AppState} state 界面状态
fn rebuild_qr_codes(state: &mut AppState) {
    let screen_https = qr_for_url(&state.screen_url_https);
    let screen_http = qr_for_url(&state.screen_url_http);
    let keyboard_https = qr_for_url(&state.keyboard_url_https);
    let keyboard_http = qr_for_url(&state.keyboard_url_http);
    state.qr_screen_https = screen_https;
    state.qr_screen_http = screen_http;
    state.qr_keyboard_https = keyboard_https;
    state.qr_keyboard_http = keyboard_http;
}

/// 将新地址写入界面状态并重建二维码，地址未变化时返回 false
/// @param {(String, String, String, String)} urls 屏幕 HTTPS、屏幕 HTTP、键盘 HTTPS、键盘 HTTP
/// @returns {bool} 地址是否发生变化
fn apply_access_urls(urls: (String, String, String, String)) -> bool {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let changed = guard.screen_url_https != urls.0
        || guard.screen_url_http != urls.1
        || guard.keyboard_url_https != urls.2
        || guard.keyboard_url_http != urls.3;
    if !changed {
        return false;
    }
    guard.screen_url_https = urls.0;
    guard.screen_url_http = urls.1;
    guard.keyboard_url_https = urls.2;
    guard.keyboard_url_http = urls.3;
    rebuild_qr_codes(&mut guard);
    true
}

/// 重新获取局域网 IP，地址变化时同步刷新访问地址、二维码与 HTTPS 证书
/// @returns {bool} 访问地址是否发生变化
fn refresh_access_info() -> bool {
    let ip = command_sys::get_local_ip();
    let (http_port, https_port) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (guard.http_port, guard.https_port)
    };
    if http_port == 0 && https_port == 0 {
        return false;
    }
    let urls = command_ws::build_access_urls(&ip, http_port, https_port);
    if !apply_access_urls(urls) {
        return false;
    }
    if let Err(err) = command_ws::refresh_https_certificate(&ip) {
        crate::logging::warn(&format!("刷新 HTTPS 证书失败: {}", err));
    }
    crate::logging::info(&format!("局域网 IP 已更新: {}", ip));
    true
}

/// 启动操作提示 Toast 的进入 / 停留 / 退出动画计时
fn arm_notice_timer() {
    NOTICE_GENERATION.fetch_add(1, AtomicOrdering::Relaxed);
    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(raw as *mut c_void);
        let _ = KillTimer(Some(hwnd), TIMER_NOTICE);
        let _ = SetTimer(Some(hwnd), TIMER_NOTICE, 16, None);
    }
}

/// 启动自启方式 Tab 的滑块与显隐过渡动画
fn arm_autostart_anim_timer() {
    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(raw as *mut c_void);
        let _ = SetTimer(Some(hwnd), TIMER_AUTOSTART, 16, None);
    }
}

/// 单实例互斥体句柄守卫，随进程存活保持占用
pub struct InstanceGuard {
    handle: HANDLE,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// 注册“任务栏重建”系统消息（Explorer 重启后用于恢复托盘图标）
/// @returns {u32} 消息 ID，失败返回 0
fn taskbar_created_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe {
        let name = wide("TaskbarCreated");
        RegisterWindowMessageW(PCWSTR(name.as_ptr()))
    })
}

/// 查找并激活已运行的主窗口
/// @returns {bool} 是否找到并激活
pub fn activate_existing_window() -> bool {
    unsafe {
        let class_name = wide(WINDOW_CLASS_NAME);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(hwnd) = FindWindowW(PCWSTR(class_name.as_ptr()), PCWSTR::null()) {
                if !hwnd.0.is_null() {
                    let _ = PostMessageW(Some(hwnd), WM_ACTIVATE_EXISTING, WPARAM(0), LPARAM(0));
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    return true;
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

/// 获取单实例锁
/// @param {bool} wait_for_restart 是否为重启流程（等待旧实例释放互斥体）
/// @returns {Result<Option<InstanceGuard>, String>} 返回 None 表示已有实例在运行
pub fn acquire_single_instance(wait_for_restart: bool) -> Result<Option<InstanceGuard>, String> {
    unsafe {
        let mutex_name = wide(SINGLE_INSTANCE_MUTEX);
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            // 新建互斥体时系统不保证清理 last error，先显式归零避免误判已有实例
            SetLastError(ERROR_SUCCESS);
            let handle = CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr()))
                .map_err(|e| format!("创建单实例互斥体失败: {}", e))?;
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            if !exists {
                return Ok(Some(InstanceGuard { handle }));
            }
            let _ = CloseHandle(handle);
            if !wait_for_restart {
                let _ = activate_existing_window();
                return Ok(None);
            }
            if Instant::now() >= deadline {
                let _ = activate_existing_window();
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// 通知原生界面在线设备变化（由 WebSocket 连接线程调用）
/// @param {u32} count 当前在线去重设备数
/// @param {bool} connected 是否为新设备接入
/// @param {&str} peer 新接入设备标识
pub fn notify_clients_changed(count: u32, connected: bool, peer: &str) {
    let notice = if connected && !peer.is_empty() {
        Some(if peer == "本机预览" {
            "本机预览已连接".to_string()
        } else {
            format!("设备 {} 已连接（在线 {} 台）", peer, count)
        })
    } else {
        None
    };
    *CLIENT_EVENT.lock().unwrap_or_else(|e| e.into_inner()) = Some((count, notice));
    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw as *mut c_void)),
                WM_CLIENT_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// 向主窗口投递系统网络变化通知（由系统回调线程调用）
fn post_network_changed() {
    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let _ = PostMessageW(
            Some(HWND(raw as *mut c_void)),
            WM_NETWORK_CHANGED,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

/// 系统网络接口变化回调
/// @param {*const c_void} _context 调用方上下文
/// @param {*const MIB_IPINTERFACE_ROW} _row 发生变化的接口行
/// @param {MIB_NOTIFICATION_TYPE} _notification 通知类型
unsafe extern "system" fn network_interface_changed(
    _context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _notification: MIB_NOTIFICATION_TYPE,
) {
    post_network_changed();
}

/// 系统单播 IP 地址变化回调
/// @param {*const c_void} _context 调用方上下文
/// @param {*const MIB_UNICASTIPADDRESS_ROW} _row 发生变化的地址行
/// @param {MIB_NOTIFICATION_TYPE} _notification 通知类型
unsafe extern "system" fn unicast_address_changed(
    _context: *const c_void,
    _row: *const MIB_UNICASTIPADDRESS_ROW,
    _notification: MIB_NOTIFICATION_TYPE,
) {
    post_network_changed();
}

/// 注册系统网络接口变化通知
fn start_interface_watch() {
    if NETWORK_NOTIFY_HANDLE.load(AtomicOrdering::Relaxed) != 0 {
        return;
    }
    let mut handle = HANDLE(null_mut());
    let result = unsafe {
        NotifyIpInterfaceChange(
            AF_UNSPEC,
            Some(network_interface_changed),
            None,
            false,
            &mut handle,
        )
    };
    if result == ERROR_SUCCESS && !handle.0.is_null() {
        NETWORK_NOTIFY_HANDLE.store(handle.0 as isize, AtomicOrdering::Relaxed);
    } else {
        crate::logging::warn(&format!("启动网络接口变化监听失败: {}", result.0));
    }
}

/// 注册系统单播 IP 地址变化通知
fn start_address_watch() {
    if ADDRESS_NOTIFY_HANDLE.load(AtomicOrdering::Relaxed) != 0 {
        return;
    }
    let mut handle = HANDLE(null_mut());
    let result = unsafe {
        NotifyUnicastIpAddressChange(
            AF_UNSPEC,
            Some(unicast_address_changed),
            None,
            false,
            &mut handle,
        )
    };
    if result == ERROR_SUCCESS && !handle.0.is_null() {
        ADDRESS_NOTIFY_HANDLE.store(handle.0 as isize, AtomicOrdering::Relaxed);
    } else {
        crate::logging::warn(&format!("启动 IP 地址变化监听失败: {}", result.0));
    }
}

/// 开始监听系统网络接口与 IP 地址变化（平时不轮询，仅变化时通知主窗口）
fn start_network_watch() {
    start_interface_watch();
    start_address_watch();
    if NETWORK_NOTIFY_HANDLE.load(AtomicOrdering::Relaxed) != 0
        || ADDRESS_NOTIFY_HANDLE.load(AtomicOrdering::Relaxed) != 0
    {
        crate::logging::info("已开始监听系统网络变化");
    }
}

/// 取消单个系统网络变化通知句柄
/// @param {&AtomicIsize} slot 通知句柄槽位
fn cancel_network_notify(slot: &AtomicIsize) {
    let raw = slot.swap(0, AtomicOrdering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let _ = CancelMibChangeNotify2(HANDLE(raw as *mut c_void));
    }
}

/// 停止系统网络变化监听
fn stop_network_watch() {
    cancel_network_notify(&NETWORK_NOTIFY_HANDLE);
    cancel_network_notify(&ADDRESS_NOTIFY_HANDLE);
}

/// 读取全局界面状态
/// @returns {&'static Mutex<AppState>} 状态锁
fn state() -> &'static Mutex<AppState> {
    STATE.get().expect("界面状态尚未初始化")
}

/// 端口设置弹窗热区
/// @param {f32} x 逻辑 X
/// @param {f32} y 逻辑 Y
/// @returns {Hot} 热区
fn settings_hit_test(x: f32, y: f32) -> Hot {
    if y >= 184.0 && y <= 224.0 {
        if x >= 360.0 && x <= 480.0 {
            return Hot::PortHttp;
        }
        if x >= 490.0 && x <= 528.0 {
            return Hot::PortHttpMinus;
        }
        if x >= 532.0 && x <= 570.0 {
            return Hot::PortHttpPlus;
        }
    }
    if y >= 234.0 && y <= 274.0 {
        if x >= 360.0 && x <= 480.0 {
            return Hot::PortHttps;
        }
        if x >= 490.0 && x <= 528.0 {
            return Hot::PortHttpsMinus;
        }
        if x >= 532.0 && x <= 570.0 {
            return Hot::PortHttpsPlus;
        }
    }
    if y >= 310.0 && y <= 344.0 && x >= 500.0 && x <= 602.0 {
        return Hot::AccessToggle;
    }
    if y >= 350.0 && y <= 384.0 {
        if x >= 400.0 && x <= 501.0 {
            return Hot::AccessModeRandom;
        }
        if x >= 501.0 && x <= 602.0 {
            return Hot::AccessModeManual;
        }
    }
    if y >= 388.0 && y <= 424.0 {
        if x >= 330.0 && x <= 488.0 {
            return Hot::AccessPin;
        }
        if x >= 500.0 && x <= 602.0 {
            return Hot::AccessPinReset;
        }
    }
    if y >= 446.0 && y <= 482.0 {
        if x >= 258.0 && x <= 358.0 {
            return Hot::PortReset;
        }
        if x >= 370.0 && x <= 468.0 {
            return Hot::PortCancel;
        }
        if x >= 480.0 && x <= 602.0 {
            return Hot::PortSave;
        }
    }
    Hot::None
}

/// 自启方式弹出层内可点击项命中测试
/// @param {f32} x 逻辑 X
/// @param {f32} y 逻辑 Y
/// @returns {Option<Hot>} 命中的弹出层热区
fn autostart_menu_hit_test(x: f32, y: f32) -> Option<Hot> {
    if x < AUTOSTART_MENU_X + 8.0 || x > AUTOSTART_MENU_X + AUTOSTART_MENU_W - 8.0 {
        return None;
    }
    if y >= AUTOSTART_OPTION_USER_Y && y <= AUTOSTART_OPTION_USER_Y + AUTOSTART_OPTION_HEIGHT {
        return Some(Hot::AutostartNormalOption);
    }
    if y >= AUTOSTART_OPTION_ADMIN_Y && y <= AUTOSTART_OPTION_ADMIN_Y + AUTOSTART_OPTION_HEIGHT {
        return Some(Hot::AutostartAdminOption);
    }
    if y >= AUTOSTART_SILENT_Y && y <= AUTOSTART_MENU_Y + AUTOSTART_MENU_H - 16.0 {
        return Some(Hot::AutostartSilentOption);
    }
    None
}

/// 判断逻辑坐标是否位于自启方式弹出层卡片内
/// @param {f32} x 逻辑 X
/// @param {f32} y 逻辑 Y
/// @returns {bool} 是否位于卡片范围
fn point_in_autostart_menu(x: f32, y: f32) -> bool {
    x >= AUTOSTART_MENU_X
        && x <= AUTOSTART_MENU_X + AUTOSTART_MENU_W
        && y >= AUTOSTART_MENU_Y
        && y <= AUTOSTART_MENU_Y + AUTOSTART_MENU_H
}

/// 判断逻辑坐标命中的热区
/// @param {f32} x 逻辑 X
/// @param {f32} y 逻辑 Y
/// @param {&AppState} state 界面状态
/// @returns {Hot} 热区
fn hit_test(x: f32, y: f32, state: &AppState) -> Hot {
    if state.settings_open {
        return settings_hit_test(x, y);
    }
    if state.autostart_menu_open {
        if let Some(hot) = autostart_menu_hit_test(x, y) {
            return hot;
        }
        if point_in_autostart_menu(x, y) {
            return Hot::None;
        }
    }
    if state.access_enabled
        && state.copy_pin_w > 0.0
        && x >= state.copy_pin_x
        && x <= state.copy_pin_x + state.copy_pin_w
        && y >= 538.0
        && y <= 564.0
    {
        return Hot::CopyAccessPin;
    }
    if y >= 48.0
        && y <= 82.0
        && state.theme_x >= 0.0
        && x >= state.theme_x
        && x <= state.theme_x + THEME_PILL_WIDTH
    {
        return Hot::Theme;
    }
    if y >= 134.0 && y <= 168.0 {
        if x >= 604.0 && x <= 702.0 {
            return Hot::QrScreen;
        }
        if x >= 702.0 && x <= 800.0 {
            return Hot::QrKeyboard;
        }
    }
    if x >= 324.0 && x <= 796.0 && y >= 234.0 && y <= 292.0 {
        if y >= 249.0 && y <= 277.0 {
            if x >= 678.0 && x <= 734.0 {
                return Hot::Https;
            }
            if x >= 734.0 && x <= 790.0 {
                return Hot::Http;
            }
        }
        return Hot::Link;
    }
    if y >= 456.0 && y <= 498.0 {
        if x >= 148.0 && x <= 328.0 {
            if x >= 284.0 {
                return Hot::AutostartMore;
            }
            return Hot::Autostart;
        }
        if x >= 340.0 && x <= 520.0 {
            return Hot::Background;
        }
        if x >= 532.0 && x <= 712.0 {
            return Hot::Quit;
        }
    }
    if x >= 632.0 && x <= 736.0 && y >= 538.0 && y <= 564.0 {
        return Hot::Trust;
    }
    if x >= 744.0 && x <= 824.0 && y >= 538.0 && y <= 564.0 {
        return Hot::Settings;
    }
    Hot::None
}

/// 读取 Windows 系统主题（AppsUseLightTheme）
/// @returns {bool} 系统当前是否使用深色主题
fn system_prefers_dark() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") else {
        return false;
    };
    key.get_value::<u32, _>("AppsUseLightTheme")
        .map(|value| value == 0)
        .unwrap_or(false)
}

/// 读取上次选择的主题模式
/// @returns {ThemeMode} 主题模式
fn load_theme_mode() -> ThemeMode {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey(r"Software\WebKeyBoard") else {
        return ThemeMode::System;
    };
    let value = key.get_value::<u32, _>("ThemeMode").unwrap_or(0);
    ThemeMode::from_code(value)
}

/// 保存主题模式选择
/// @param {ThemeMode} mode 主题模式
fn save_theme_mode(mode: ThemeMode) {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok((key, _)) = hkcu.create_subkey(r"Software\WebKeyBoard") {
        let _ = key.set_value("ThemeMode", &mode.code());
    }
}

/// 根据主题模式解析最终使用的色板
/// @param {ThemeMode} mode 主题模式
/// @returns {(Theme, bool)} 色板与是否深色
fn resolve_theme(mode: ThemeMode) -> (Theme, bool) {
    let dark = match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => system_prefers_dark(),
    };
    if dark {
        (DARK_THEME, true)
    } else {
        (LIGHT_THEME, false)
    }
}

/// 更新系统背景材质与窗口浅色/深色模式
/// @param {HWND} hwnd 窗口句柄
/// @param {bool} dark 是否深色
unsafe fn apply_window_theme(hwnd: HWND, dark: bool) {
    let dark_mode: i32 = if dark { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark_mode as *const i32 as *const c_void,
        size_of::<i32>() as u32,
    );
    let border_color = DWMWA_COLOR_NONE;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border_color as *const u32 as *const c_void,
        size_of::<u32>() as u32,
    );
}

/// 启用 Windows 11 桌面亚克力材质与逐像素透明合成
/// @param {HWND} hwnd 窗口句柄
/// @param {bool} dark 是否深色
unsafe fn setup_backdrop(hwnd: HWND, dark: bool) {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

    // 单像素区域位于客户区外，仅用于让 DWM 读取窗口像素的 alpha 通道
    let region = CreateRectRgn(0, 0, -1, -1);
    let blur = DWM_BLURBEHIND {
        dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
        fEnable: BOOL(1),
        hRgnBlur: region,
        fTransitionOnMaximized: BOOL(0),
    };
    let _ = DwmEnableBlurBehindWindow(hwnd, &blur);
    let _ = DeleteObject(HGDIOBJ(region.0));

    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner as *const _ as *const c_void,
        size_of::<i32>() as u32,
    );
    let backdrop = DWMSBT_TRANSIENTWINDOW;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_SYSTEMBACKDROP_TYPE,
        &backdrop as *const _ as *const c_void,
        size_of::<i32>() as u32,
    );
    apply_window_theme(hwnd, dark);
}

/// 绘制完整场景（WashUI 浅色 / 深色磨砂主题）
/// @param {*mut GpGraphics} g GDI+ 预乘位图绘图上下文
/// @param {i32} width 位图物理宽度
/// @param {i32} height 位图物理高度
/// @param {&mut AppState} state 界面状态
unsafe fn draw_scene(g: *mut GpGraphics, width: i32, height: i32, state: &mut AppState) {
    let canvas = Canvas::from_graphics(g, state.scale, width, height);
    let theme = state.theme;

    canvas.clear(theme.canvas);
    draw_header(&canvas, theme, state);
    draw_qr_and_tabs(&canvas, theme, state);
    draw_link_and_actions(&canvas, theme, state);
    draw_footer(&canvas, theme, state);
    draw_autostart_menu(&canvas, theme, state);
    draw_settings_dialog(&canvas, theme, state);
    draw_notice_toast(&canvas, theme, state);
    draw_loading_toast(&canvas, theme, state);
}

/// 绘制顶部标题、主题胶囊与服务状态胶囊
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&mut AppState} state 界面状态
unsafe fn draw_header(canvas: &Canvas, theme: Theme, state: &mut AppState) {
    // 顶部标题区（无系统标题栏，本区域可拖动窗口）
    // 外边距统一为 36px：左/右/上/下与底部状态、连接设置保持一致
    canvas.icon(36.0, 36.0, 58.0);
    canvas.text(
        "Web",
        110.0,
        30.0,
        84.0,
        40.0,
        28.0,
        true,
        theme.accent_text,
        StringAlignmentNear,
    );
    let web_width = canvas.measure("Web", 28.0, true);
    canvas.text(
        "KeyBoard",
        110.0 + web_width + 4.0,
        30.0,
        230.0,
        40.0,
        28.0,
        true,
        theme.text,
        StringAlignmentNear,
    );
    canvas.text(
        "本地局域网屏幕控制",
        112.0,
        70.0,
        360.0,
        20.0,
        13.0,
        false,
        theme.text_muted,
        StringAlignmentNear,
    );

    // 运行状态标签：宽度按内容自适应，主题胶囊跟随其左边缘动态定位
    let service_ok = state.service_error.is_none();
    let chip_bg = if service_ok {
        theme.accent_soft
    } else {
        theme.danger_soft
    };
    let chip_fg = if service_ok {
        theme.accent_text
    } else {
        theme.danger_text
    };
    let chip_dot = if service_ok {
        theme.accent
    } else {
        theme.danger
    };
    let status_label = if service_ok {
        if state.connected_clients > 0 {
            format!("运行中 · {} 已连接", state.connected_clients)
        } else {
            "运行中".to_string()
        }
    } else {
        "服务异常".to_string()
    };
    let status_text_w = canvas.measure(&status_label, 12.0, true);
    let status_w = (status_text_w + 34.0).max(70.0);
    let status_x = 824.0 - status_w;
    let theme_target_x = status_x - THEME_STATUS_GAP - THEME_PILL_WIDTH;
    if state.theme_x < 0.0 {
        state.theme_x = theme_target_x;
        state.theme_target_x = theme_target_x;
    } else if (state.theme_target_x - theme_target_x).abs() > 0.05 {
        state.theme_target_x = theme_target_x;
    }
    if (state.theme_x - theme_target_x).abs() > 0.25 {
        let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
        if raw != 0 {
            let _ = SetTimer(
                Some(HWND(raw as *mut c_void)),
                TIMER_THEME,
                16,
                None,
            );
        }
    }

    // 主题切换（系统 / 浅色 / 深色）
    let theme_x = state.theme_x;
    let theme_hover = state.hot == Hot::Theme;
    canvas.fill_round(
        theme_x,
        48.0,
        THEME_PILL_WIDTH,
        34.0,
        17.0,
        if theme_hover {
            theme.hover
        } else {
            theme.surface
        },
    );
    canvas.stroke_round(
        theme_x,
        48.0,
        THEME_PILL_WIDTH,
        34.0,
        17.0,
        if theme_hover {
            theme.line_strong
        } else {
            theme.line
        },
        1.0,
    );
    let theme_label = format!("主题：{}", state.theme_mode.label());
    canvas.text(
        &theme_label,
        theme_x,
        48.0,
        THEME_PILL_WIDTH,
        34.0,
        12.0,
        false,
        if theme_hover {
            theme.text
        } else {
            theme.text_muted
        },
        StringAlignmentCenter,
    );

    // 服务状态胶囊
    canvas.fill_round(status_x, 48.0, status_w, 34.0, 17.0, chip_bg);
    canvas.circle(status_x + 13.0, 65.0, 4.0, chip_dot);
    canvas.text(
        &status_label,
        status_x + 22.0,
        48.0,
        status_w - 22.0,
        34.0,
        12.0,
        true,
        chip_fg,
        StringAlignmentNear,
    );
}

/// 绘制二维码卡片、Tab 与右侧说明
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_qr_and_tabs(canvas: &Canvas, theme: Theme, state: &AppState) {
    let service_ok = state.service_error.is_none();
    // 二维码卡片
    canvas.fill_round(62.0, 142.0, 236.0, 236.0, 18.0, theme.qr_bg);
    canvas.stroke_round(62.0, 142.0, 236.0, 236.0, 18.0, theme.line, 1.0);
    if let Some(qr) = state.active_qr() {
        canvas.qr(qr, 62.0, 142.0, 236.0, 14.0, theme.qr_fg);
    } else {
        canvas.text(
            "暂无二维码",
            62.0,
            142.0,
            236.0,
            236.0,
            13.0,
            false,
            theme.text_muted,
            StringAlignmentCenter,
        );
    }

    // 屏幕控制 / 虚拟键盘 Tab（选中背景滑动过渡）
    let screen_selected = state.qr_mode == QrMode::Screen;
    canvas.fill_round(604.0, 134.0, 196.0, 34.0, 17.0, theme.soft);
    canvas.stroke_round(604.0, 134.0, 196.0, 34.0, 17.0, theme.line, 1.0);
    let indicator_x = 607.0 + state.tab_anim.clamp(0.0, 1.0) * 95.0;
    canvas.fill_round(indicator_x, 137.0, 95.0, 28.0, 14.0, theme.highlight);
    let screen_text_color = mix_color(
        theme.text_muted,
        theme.on_highlight,
        (1.0 - state.tab_anim).clamp(0.0, 1.0),
    );
    let keyboard_text_color = mix_color(
        theme.text_muted,
        theme.on_highlight,
        state.tab_anim.clamp(0.0, 1.0),
    );
    canvas.text(
        "屏幕控制",
        607.0,
        134.0,
        95.0,
        34.0,
        12.0,
        true,
        screen_text_color,
        StringAlignmentCenter,
    );
    canvas.text(
        "虚拟键盘",
        702.0,
        134.0,
        95.0,
        34.0,
        12.0,
        true,
        keyboard_text_color,
        StringAlignmentCenter,
    );

    // 右侧标题与说明
    canvas.fill_round(324.0, 140.0, 4.0, 20.0, 2.0, theme.accent);
    if service_ok {
        let heading = if screen_selected {
            "扫码控制这台电脑"
        } else {
            "扫码打开虚拟键盘"
        };
        canvas.text(
            heading,
            338.0,
            134.0,
            250.0,
            34.0,
            22.0,
            true,
            theme.text,
            StringAlignmentNear,
        );
        let (line1, line2) = if screen_selected {
            (
                "手机或另一台设备扫描左侧二维码，打开浏览器",
                "即可控制屏幕、鼠标与键盘。",
            )
        } else {
            (
                "手机扫描左侧二维码，打开在线虚拟键盘页面",
                "适合远程输入文字、密码或快捷键。",
            )
        };
        canvas.text(
            line1,
            338.0,
            174.0,
            456.0,
            22.0,
            14.0,
            false,
            theme.text_muted,
            StringAlignmentNear,
        );
        canvas.text(
            line2,
            338.0,
            198.0,
            456.0,
            22.0,
            14.0,
            false,
            theme.text_muted,
            StringAlignmentNear,
        );
    } else {
        canvas.text(
            "服务启动失败",
            338.0,
            134.0,
            250.0,
            34.0,
            22.0,
            true,
            theme.danger_text,
            StringAlignmentNear,
        );
        let error_text = state
            .service_error
            .as_deref()
            .unwrap_or("请检查端口占用后重试");
        canvas.text(
            error_text,
            338.0,
            174.0,
            456.0,
            44.0,
            14.0,
            false,
            theme.text_muted,
            StringAlignmentNear,
        );
    }
}

/// 绘制控制地址、协议切换、提示行与底部操作按钮
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_link_and_actions(canvas: &Canvas, theme: Theme, state: &AppState) {
    let service_ok = state.service_error.is_none();
    // 控制地址框 + HTTPS / HTTP 协议切换
    let link_hover = state.hot == Hot::Link;
    canvas.fill_round(324.0, 234.0, 472.0, 58.0, 12.0, theme.surface);
    if link_hover {
        canvas.fill_round(324.0, 234.0, 472.0, 58.0, 12.0, theme.hover);
    }
    canvas.stroke_round(
        324.0,
        234.0,
        472.0,
        58.0,
        12.0,
        if link_hover { theme.accent } else { theme.border },
        1.0,
    );
    if service_ok {
        let active_url = state.active_url();
        let display_url = if active_url.chars().count() > 48 {
            active_url.chars().take(49).collect::<String>()
        } else {
            active_url.to_string()
        };
        canvas.text(
            &display_url,
            338.0,
            234.0,
            332.0,
            58.0,
            14.0,
            true,
            theme.accent_text,
            StringAlignmentNear,
        );
        // HTTPS / HTTP Tab（较矮的选中背景滑动过渡）
        canvas.fill_round(678.0, 249.0, 112.0, 28.0, 14.0, theme.soft);
        canvas.stroke_round(678.0, 249.0, 112.0, 28.0, 14.0, theme.line, 1.0);
        let protocol_x = 681.0 + state.protocol_anim.clamp(0.0, 1.0) * 53.0;
        canvas.fill_round(protocol_x, 252.0, 53.0, 22.0, 11.0, theme.highlight);
        let https_color = mix_color(
            theme.text_muted,
            theme.on_highlight,
            (1.0 - state.protocol_anim).clamp(0.0, 1.0),
        );
        let http_color = mix_color(
            theme.text_muted,
            theme.on_highlight,
            state.protocol_anim.clamp(0.0, 1.0),
        );
        canvas.text(
            "HTTPS",
            681.0,
            249.0,
            53.0,
            28.0,
            10.5,
            true,
            https_color,
            StringAlignmentCenter,
        );
        canvas.text(
            "HTTP",
            734.0,
            249.0,
            53.0,
            28.0,
            10.5,
            true,
            http_color,
            StringAlignmentCenter,
        );
    } else {
        canvas.text(
            "服务未启动",
            338.0,
            234.0,
            444.0,
            58.0,
            14.0,
            true,
            theme.danger_text,
            StringAlignmentNear,
        );
    }

    // 提示行
    let hints = [
        "HTTPS 首次访问需信任证书，可点“信任证书”或切 HTTP",
        "60fps 使用 WGC + 硬件 H.264 编码",
        "WebCodecs 不可用时自动回退 MJPEG",
    ];
    for (index, hint) in hints.iter().enumerate() {
        let top = 306.0 + index as f32 * 27.0;
        canvas.circle(332.0, top + 11.0, 2.8, theme.accent);
        canvas.text(
            hint,
            346.0,
            top,
            430.0,
            22.0,
            13.0,
            false,
            theme.text_muted,
            StringAlignmentNear,
        );
    }

    // 底部操作区：开机自启（内嵌更多按钮）、后台运行、退出程序
    let autostart_active = state.autostart || state.admin_autostart;
    let autostart_hover = state.hot == Hot::Autostart;
    let autostart_label = if state.admin_autostart {
        "开机自启 · 管理员"
    } else if state.autostart {
        "开机自启 · 普通"
    } else {
        "开机自启"
    };
    if autostart_active {
        canvas.fill_round(
            148.0,
            456.0,
            180.0,
            42.0,
            21.0,
            if autostart_hover {
                theme.highlight_hover
            } else {
                theme.highlight
            },
        );
        canvas.stroke_round(148.0, 456.0, 180.0, 42.0, 21.0, theme.border, 1.0);
    } else {
        canvas.fill_round(148.0, 456.0, 180.0, 42.0, 21.0, theme.surface);
        if autostart_hover {
            canvas.fill_round(148.0, 456.0, 180.0, 42.0, 21.0, theme.hover);
        }
        canvas.stroke_round(148.0, 456.0, 180.0, 42.0, 21.0, theme.border, 1.0);
    }
    let autostart_text_color = if autostart_active {
        theme.on_highlight
    } else {
        theme.text
    };
    canvas.text(
        &autostart_label,
        156.0,
        456.0,
        130.0,
        42.0,
        12.5,
        true,
        autostart_text_color,
        StringAlignmentCenter,
    );
    let more_hover = state.hot == Hot::AutostartMore;
    let more_active = more_hover || state.autostart_menu_open;
    let more_cx = 304.0;
    let more_cy = 477.0;
    if more_active {
        let more_fill = if autostart_active {
            scale_alpha(
                theme.on_highlight,
                if more_hover { 0.24 } else { 0.20 },
            )
        } else {
            theme.hover
        };
        canvas.circle(more_cx, more_cy, 14.0, more_fill);
    }
    let more_dot_color = if autostart_active {
        theme.on_highlight
    } else if more_active {
        theme.text
    } else {
        theme.text_muted
    };
    for offset in [-6.0f32, 0.0, 6.0] {
        canvas.circle(more_cx + offset, more_cy, 1.8, more_dot_color);
    }

    let background_hover = state.hot == Hot::Background;
    canvas.fill_round(340.0, 456.0, 180.0, 42.0, 21.0, theme.surface);
    if background_hover {
        canvas.fill_round(340.0, 456.0, 180.0, 42.0, 21.0, theme.hover);
    }
    canvas.stroke_round(340.0, 456.0, 180.0, 42.0, 21.0, theme.border, 1.0);
    let background_label = match state.countdown {
        Some(seconds) => format!("后台运行 · {}s", seconds),
        None => "后台运行".to_string(),
    };
    canvas.text(
        &background_label,
        340.0,
        456.0,
        180.0,
        42.0,
        if state.countdown.is_some() { 12.0 } else { 13.0 },
        true,
        theme.text,
        StringAlignmentCenter,
    );

    let quit_hover = state.hot == Hot::Quit;
    canvas.fill_round(
        532.0,
        456.0,
        180.0,
        42.0,
        21.0,
        if quit_hover {
            theme.danger_hover
        } else {
            theme.danger_soft
        },
    );
    canvas.stroke_round(532.0, 456.0, 180.0, 42.0, 21.0, theme.danger_border, 1.0);
    canvas.text(
        "退出程序",
        532.0,
        456.0,
        180.0,
        42.0,
        13.0,
        true,
        theme.danger_text,
        StringAlignmentCenter,
    );
}

/// 绘制底部状态信息、证书信任与连接设置入口
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&mut AppState} state 界面状态
unsafe fn draw_footer(canvas: &Canvas, theme: Theme, state: &mut AppState) {
    // 底部状态信息
    state.copy_pin_x = 0.0;
    state.copy_pin_w = 0.0;
    if let Some(message) = &state.message {
        canvas.text(
            message,
            36.0,
            539.0,
            580.0,
            24.0,
            12.0,
            false,
            theme.danger_text,
            StringAlignmentNear,
        );
    } else {
        let draw_protocol_pill = |x: f32, label: &str, dot_color: u32| unsafe {
            let text_w = canvas.measure(label, 12.0, false);
            let width = text_w + 30.0;
            canvas.fill_round(x, 538.0, width, FOOTER_PILL_HEIGHT, 13.0, theme.surface);
            canvas.stroke_round(
                x,
                538.0,
                width,
                FOOTER_PILL_HEIGHT,
                13.0,
                theme.border,
                1.0,
            );
            canvas.circle(x + 12.0, 551.0, 3.0, dot_color);
            canvas.text(
                label,
                x + 20.0,
                538.0,
                text_w + 2.0,
                FOOTER_PILL_HEIGHT,
                12.0,
                false,
                theme.text_muted,
                StringAlignmentNear,
            );
            width
        };

        let https_label = format!("HTTPS {}", state.https_port);
        let http_label = format!("HTTP {}", state.http_port);
        let https_w = draw_protocol_pill(36.0, &https_label, theme.accent);
        let http_x = 36.0 + https_w + 6.0;
        let http_w = draw_protocol_pill(http_x, &http_label, theme.text_subtle);
        let access_x = http_x + http_w + 8.0;

        let (access_label, access_dot, access_text) = if state.access_enabled {
            ("访问控制已开启", theme.accent, theme.text_muted)
        } else {
            ("访问控制已关闭", theme.text_subtle, theme.text_subtle)
        };
        let access_text_w = canvas.measure(access_label, 12.0, false);
        let access_w = access_text_w + 30.0;
        canvas.fill_round(
            access_x,
            538.0,
            access_w,
            FOOTER_PILL_HEIGHT,
            13.0,
            theme.surface,
        );
        canvas.stroke_round(
            access_x,
            538.0,
            access_w,
            FOOTER_PILL_HEIGHT,
            13.0,
            theme.border,
            1.0,
        );
        canvas.circle(access_x + 12.0, 551.0, 3.0, access_dot);
        canvas.text(
            access_label,
            access_x + 20.0,
            538.0,
            access_text_w + 2.0,
            FOOTER_PILL_HEIGHT,
            12.0,
            false,
            access_text,
            StringAlignmentNear,
        );
        if state.access_enabled {
            let pin_x = access_x + access_w + 6.0;
            let pin_hover = state.hot == Hot::CopyAccessPin;
            let pin_label = format!("访问码 {}", state.access_pin);
            let pin_text_w = canvas.measure(&pin_label, 12.0, false);
            let pin_w = (pin_text_w + 26.0).max(90.0);
            state.copy_pin_x = pin_x;
            state.copy_pin_w = pin_w;
            canvas.fill_round(
                pin_x,
                538.0,
                pin_w,
                FOOTER_PILL_HEIGHT,
                13.0,
                if pin_hover { theme.hover } else { theme.surface },
            );
            canvas.stroke_round(
                pin_x,
                538.0,
                pin_w,
                FOOTER_PILL_HEIGHT,
                13.0,
                if pin_hover { theme.line_strong } else { theme.border },
                1.0,
            );
            canvas.text(
                &pin_label,
                pin_x,
                538.0,
                pin_w,
                FOOTER_PILL_HEIGHT,
                12.5,
                false,
                if pin_hover { theme.text } else { theme.text_muted },
                StringAlignmentCenter,
            );
        }
    }

    // 证书信任状态入口（连接设置左侧）
    let trust_hover = state.hot == Hot::Trust;
    canvas.fill_round(
        632.0,
        538.0,
        104.0,
        26.0,
        13.0,
        if trust_hover {
            theme.hover
        } else {
            theme.surface
        },
    );
    canvas.stroke_round(632.0, 538.0, 104.0, 26.0, 13.0, theme.border, 1.0);
    canvas.text(
        if state.cert_trusted {
            "证书已信任"
        } else {
            "信任证书"
        },
        632.0,
        538.0,
        104.0,
        26.0,
        13.0,
        false,
        if state.cert_trusted {
            theme.accent_text
        } else {
            theme.text_muted
        },
        StringAlignmentCenter,
    );

    // 连接设置入口（端口与访问控制）
    let settings_hover = state.hot == Hot::Settings;
    canvas.fill_round(
        744.0,
        538.0,
        80.0,
        26.0,
        13.0,
        if settings_hover {
            theme.hover
        } else {
            theme.surface
        },
    );
    canvas.stroke_round(744.0, 538.0, 80.0, 26.0, 13.0, theme.border, 1.0);
    canvas.text(
        "连接设置",
        744.0,
        538.0,
        80.0,
        26.0,
        13.0,
        false,
        if settings_hover {
            theme.text
        } else {
            theme.text_muted
        },
        StringAlignmentCenter,
    );
}

/// 绘制自启方式弹出层（普通自启 / 管理员自启 / 静默自启）
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_autostart_menu(canvas: &Canvas, theme: Theme, state: &AppState) {
    let progress = state.autostart_menu_anim.clamp(0.0, 1.0);
    if progress <= 0.01 {
        return;
    }
    let alpha = progress;
    let offset = (1.0 - progress) * 8.0;
    let menu_x = AUTOSTART_MENU_X;
    let menu_y = AUTOSTART_MENU_Y + offset;
    let menu_w = AUTOSTART_MENU_W;
    let menu_h = AUTOSTART_MENU_H;
    // 无阴影玻璃卡片：跟随主题的纯白边框
    canvas.fill_round(
        menu_x,
        menu_y,
        menu_w,
        menu_h,
        18.0,
        scale_alpha(theme.canvas, alpha * 0.92),
    );
    canvas.fill_round(
        menu_x,
        menu_y,
        menu_w,
        menu_h,
        18.0,
        scale_alpha(theme.surface, alpha),
    );
    canvas.stroke_round(
        menu_x,
        menu_y,
        menu_w,
        menu_h,
        18.0,
        scale_alpha(theme.border, alpha),
        1.0,
    );
    canvas.text(
        "开机自启方式",
        menu_x + 16.0,
        menu_y + 8.0,
        180.0,
        18.0,
        12.0,
        true,
        scale_alpha(theme.text_muted, alpha),
        StringAlignmentNear,
    );
    let row_x = menu_x + 8.0;
    let row_w = menu_w - 16.0;
    let radio_cx = row_x + row_w - 24.0;

    let user_y = AUTOSTART_OPTION_USER_Y + offset;
    let user_selected = state.autostart;
    if user_selected {
        canvas.fill_round(
            row_x,
            user_y,
            row_w,
            AUTOSTART_OPTION_HEIGHT,
            12.0,
            scale_alpha(theme.accent_soft, alpha),
        );
    }
    if state.hot == Hot::AutostartNormalOption {
        canvas.fill_round(
            row_x,
            user_y,
            row_w,
            AUTOSTART_OPTION_HEIGHT,
            12.0,
            scale_alpha(theme.hover, alpha),
        );
    }
    let user_title_color = if user_selected { theme.accent_text } else { theme.text };
    canvas.text(
        "普通自启",
        row_x + 12.0,
        user_y + 4.0,
        row_w - 64.0,
        20.0,
        13.0,
        true,
        scale_alpha(user_title_color, alpha),
        StringAlignmentNear,
    );
    canvas.text(
        "无需管理员权限，适合日常控制",
        row_x + 12.0,
        user_y + 24.0,
        row_w - 64.0,
        20.0,
        11.5,
        false,
        scale_alpha(theme.text_muted, alpha),
        StringAlignmentNear,
    );
    let user_radio_y = user_y + AUTOSTART_OPTION_HEIGHT / 2.0;
    canvas.circle(
        radio_cx,
        user_radio_y,
        8.0,
        scale_alpha(if user_selected { theme.accent_soft } else { theme.soft }, alpha),
    );
    canvas.stroke_round(
        radio_cx - 8.0,
        user_radio_y - 8.0,
        16.0,
        16.0,
        8.0,
        scale_alpha(if user_selected { theme.accent } else { theme.line_strong }, alpha),
        1.0,
    );
    if user_selected {
        canvas.circle(radio_cx, user_radio_y, 4.0, scale_alpha(theme.accent, alpha));
    }

    let admin_y = AUTOSTART_OPTION_ADMIN_Y + offset;
    let admin_selected = state.admin_autostart;
    if admin_selected {
        canvas.fill_round(
            row_x,
            admin_y,
            row_w,
            AUTOSTART_OPTION_HEIGHT,
            12.0,
            scale_alpha(theme.accent_soft, alpha),
        );
    }
    if state.hot == Hot::AutostartAdminOption {
        canvas.fill_round(
            row_x,
            admin_y,
            row_w,
            AUTOSTART_OPTION_HEIGHT,
            12.0,
            scale_alpha(theme.hover, alpha),
        );
    }
    let admin_title_color = if admin_selected { theme.accent_text } else { theme.text };
    canvas.text(
        "管理员自启",
        row_x + 12.0,
        admin_y + 4.0,
        row_w - 64.0,
        20.0,
        13.0,
        true,
        scale_alpha(admin_title_color, alpha),
        StringAlignmentNear,
    );
    canvas.text(
        "登录时以最高权限运行，可控制管理员窗口",
        row_x + 12.0,
        admin_y + 24.0,
        row_w - 64.0,
        20.0,
        11.5,
        false,
        scale_alpha(theme.text_muted, alpha),
        StringAlignmentNear,
    );
    let admin_radio_y = admin_y + AUTOSTART_OPTION_HEIGHT / 2.0;
    canvas.circle(
        radio_cx,
        admin_radio_y,
        8.0,
        scale_alpha(if admin_selected { theme.accent_soft } else { theme.soft }, alpha),
    );
    canvas.stroke_round(
        radio_cx - 8.0,
        admin_radio_y - 8.0,
        16.0,
        16.0,
        8.0,
        scale_alpha(if admin_selected { theme.accent } else { theme.line_strong }, alpha),
        1.0,
    );
    if admin_selected {
        canvas.circle(radio_cx, admin_radio_y, 4.0, scale_alpha(theme.accent, alpha));
    }

    canvas.fill_round(
        menu_x + 16.0,
        AUTOSTART_MENU_Y + 141.0 + offset,
        menu_w - 32.0,
        1.0,
        0.5,
        scale_alpha(theme.line, alpha),
    );

    let silent_y = AUTOSTART_SILENT_Y + offset;
    if state.hot == Hot::AutostartSilentOption {
        canvas.fill_round(
            row_x,
            silent_y,
            row_w,
            AUTOSTART_OPTION_HEIGHT,
            12.0,
            scale_alpha(theme.hover, alpha),
        );
    }
    canvas.text(
        "静默自启",
        row_x + 12.0,
        silent_y + 4.0,
        row_w - 70.0,
        20.0,
        13.0,
        true,
        scale_alpha(theme.text, alpha),
        StringAlignmentNear,
    );
    canvas.text(
        "登录时不显示主界面，直接隐藏到托盘",
        row_x + 12.0,
        silent_y + 24.0,
        row_w - 70.0,
        20.0,
        11.5,
        false,
        scale_alpha(theme.text_muted, alpha),
        StringAlignmentNear,
    );
    let track_x = row_x + row_w - 52.0;
    let track_y = silent_y + (AUTOSTART_OPTION_HEIGHT - 22.0) / 2.0;
    let track_color = if state.silent_autostart {
        scale_alpha(theme.accent, alpha)
    } else {
        scale_alpha(theme.line_strong, alpha)
    };
    canvas.fill_round(track_x, track_y, 38.0, 22.0, 11.0, track_color);
    let knob_cx = track_x + if state.silent_autostart { 27.0 } else { 11.0 };
    canvas.circle(knob_cx, track_y + 11.0, 8.0, scale_alpha(0xFFFFFFFF, alpha));
}

/// 绘制顶部操作提示 Toast（复制、证书信任、保存设置等）
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_notice_toast(canvas: &Canvas, theme: Theme, state: &AppState) {
    if state.autostart_loading {
        return;
    }
    let Some(text) = state.notice.as_deref() else {
        return;
    };
    let progress = state.notice_anim.clamp(0.0, 1.0);
    if progress <= 0.01 {
        return;
    }
    let alpha = progress;
    let offset = -(1.0 - progress) * 12.0;
    let text_w = canvas.measure(text, 12.5, true);
    let width = (text_w + 72.0).clamp(170.0, 480.0);
    let x = (LOGICAL_WIDTH - width) / 2.0;
    let y = 22.0 + offset;
    let height = 38.0;
    canvas.fill_round(x, y, width, height, 19.0, scale_alpha(theme.canvas, alpha * 0.92));
    canvas.fill_round(x, y, width, height, 19.0, scale_alpha(theme.surface, alpha));
    canvas.stroke_round(x, y, width, height, 19.0, scale_alpha(theme.border, alpha), 1.0);
    canvas.circle(x + 22.0, y + height / 2.0, 11.0, scale_alpha(theme.accent_soft, alpha));
    canvas.text(
        "✓",
        x + 12.0,
        y,
        20.0,
        height,
        12.0,
        true,
        scale_alpha(theme.accent_text, alpha),
        StringAlignmentCenter,
    );
    canvas.text(
        text,
        x + 42.0,
        y,
        width - 54.0,
        height,
        12.5,
        true,
        scale_alpha(theme.text, alpha),
        StringAlignmentCenter,
    );
}

/// 绘制顶部加载 Toast（管理员自启切换过程）
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_loading_toast(canvas: &Canvas, theme: Theme, state: &AppState) {
    if !state.autostart_loading {
        return;
    }
    let dots = 1 + (state.autostart_loading_tick / 8) as usize % 3;
    let text = state.autostart_loading_text;
    let base_w = canvas.measure(text, 12.0, true);
    let dots_w = canvas.measure("...", 12.0, true);
    let width = (42.0 + base_w + 4.0 + dots_w + 16.0).clamp(240.0, 460.0);
    let x = (LOGICAL_WIDTH - width) / 2.0;
    let y = 22.0;
    let height = 34.0;
    canvas.fill_round(x, y, width, height, 17.0, theme.accent_soft);
    canvas.stroke_round(x, y, width, height, 17.0, scale_alpha(theme.accent, 0.6), 1.0);
    for index in 0..3 {
        let phase = ((state.autostart_loading_tick / 4) + index) % 3;
        let radius = if phase == 0 { 3.0 } else { 2.0 };
        let color = if phase == 0 {
            theme.accent
        } else {
            scale_alpha(theme.accent, 0.4)
        };
        canvas.circle(x + 18.0 + index as f32 * 7.0, y + height / 2.0, radius, color);
    }
    let label_x = x + 42.0;
    canvas.text(
        text,
        label_x,
        y,
        base_w + 2.0,
        height,
        12.0,
        true,
        theme.accent_text,
        StringAlignmentNear,
    );
    canvas.text(
        &".".repeat(dots),
        label_x + base_w + 2.0,
        y,
        dots_w,
        height,
        12.0,
        true,
        theme.accent_text,
        StringAlignmentNear,
    );
}

/// 绘制连接设置弹窗
/// @param {&Canvas} canvas 绘图上下文
/// @param {Theme} theme 当前主题
/// @param {&AppState} state 界面状态
unsafe fn draw_settings_dialog(canvas: &Canvas, theme: Theme, state: &AppState) {
    // 连接设置弹窗（端口与访问控制）
    if state.settings_open {
        let panel_bg = if state.theme.canvas == DARK_THEME.canvas {
            0xFF1E1E1E
        } else {
            0xFFF9F9F9
        };
        canvas.fill_rect(0.0, 0.0, 860.0, 600.0, 0x66000000);
        canvas.fill_round(230.0, 112.0, 400.0, 402.0, 20.0, panel_bg);
        canvas.stroke_round(230.0, 112.0, 400.0, 402.0, 20.0, theme.border, 1.0);
        canvas.text(
            "连接设置",
            258.0,
            126.0,
            344.0,
            30.0,
            18.0,
            true,
            theme.text,
            StringAlignmentNear,
        );
        canvas.text(
            "修改后保存 · 端口变更会自动重启",
            258.0,
            158.0,
            344.0,
            18.0,
            12.0,
            false,
            theme.text_muted,
            StringAlignmentNear,
        );

        let draw_port_row = |label: &str,
                             value: &str,
                             focus: bool,
                             top: f32,
                             minus_hover: bool,
                             plus_hover: bool|
         unsafe {
            let input_top = top + 3.0;
            canvas.text(
                label,
                258.0,
                input_top,
                96.0,
                34.0,
                14.0,
                false,
                theme.text,
                StringAlignmentNear,
            );
            canvas.fill_round(360.0, input_top, 120.0, 34.0, 10.0, theme.field);
            canvas.stroke_round(
                360.0,
                input_top,
                120.0,
                34.0,
                10.0,
                if focus { theme.accent } else { theme.line },
                if focus { 1.5 } else { 1.0 },
            );
            canvas.text(
                value,
                360.0,
                input_top,
                120.0,
                34.0,
                14.0,
                true,
                theme.text,
                StringAlignmentCenter,
            );
            canvas.fill_round(
                490.0,
                input_top,
                38.0,
                34.0,
                10.0,
                if minus_hover { theme.hover } else { theme.soft },
            );
            canvas.stroke_round(490.0, input_top, 38.0, 34.0, 10.0, theme.line, 1.0);
            canvas.text(
                "-",
                490.0,
                input_top,
                38.0,
                34.0,
                16.0,
                true,
                theme.text,
                StringAlignmentCenter,
            );
            canvas.fill_round(
                532.0,
                input_top,
                38.0,
                34.0,
                10.0,
                if plus_hover { theme.hover } else { theme.soft },
            );
            canvas.stroke_round(532.0, input_top, 38.0, 34.0, 10.0, theme.line, 1.0);
            canvas.text(
                "+",
                532.0,
                input_top,
                38.0,
                34.0,
                16.0,
                true,
                theme.text,
                StringAlignmentCenter,
            );
        };

        draw_port_row(
            "HTTP 端口",
            &state.edit_http_port,
            state.port_focus == Some(PortField::Http),
            184.0,
            state.hot == Hot::PortHttpMinus,
            state.hot == Hot::PortHttpPlus,
        );
        draw_port_row(
            "HTTPS 端口",
            &state.edit_https_port,
            state.port_focus == Some(PortField::Https),
            234.0,
            state.hot == Hot::PortHttpsMinus,
            state.hot == Hot::PortHttpsPlus,
        );

        if let Some(error) = &state.settings_error {
            canvas.text(
                error,
                258.0,
                282.0,
                344.0,
                22.0,
                12.0,
                false,
                theme.danger_text,
                StringAlignmentNear,
            );
        } else {
            canvas.text(
                "默认：HTTP 8765 / HTTPS 8766",
                258.0,
                282.0,
                344.0,
                22.0,
                12.0,
                false,
                theme.text_muted,
                StringAlignmentNear,
            );
        }

        // 访问控制开关（保存后生效）
        canvas.text(
            "访问控制",
            258.0,
            312.0,
            120.0,
            34.0,
            14.0,
            false,
            theme.text,
            StringAlignmentNear,
        );
        let access_hover = state.hot == Hot::AccessToggle;
        canvas.fill_round(
            500.0,
            310.0,
            102.0,
            34.0,
            17.0,
            if state.edit_access_enabled {
                theme.accent_soft
            } else {
                theme.soft
            },
        );
        if access_hover {
            canvas.fill_round(500.0, 310.0, 102.0, 34.0, 17.0, theme.hover);
        }
        canvas.stroke_round(500.0, 310.0, 102.0, 34.0, 17.0, theme.border, 1.0);
        canvas.text(
            if state.edit_access_enabled {
                "已开启"
            } else {
                "已关闭"
            },
            500.0,
            310.0,
            102.0,
            34.0,
            12.0,
            true,
            if state.edit_access_enabled {
                theme.accent_text
            } else {
                theme.text_muted
            },
            StringAlignmentCenter,
        );

        // 访问码方式：与顶部 Tab 一致的选中滑块样式
        canvas.text(
            "访问码方式",
            258.0,
            350.0,
            130.0,
            34.0,
            14.0,
            false,
            theme.text,
            StringAlignmentNear,
        );
        let mode_x = 400.0;
        let mode_y = 350.0;
        let mode_w = 202.0;
        let mode_h = 34.0;
        canvas.fill_round(mode_x, mode_y, mode_w, mode_h, 17.0, theme.soft);
        canvas.stroke_round(mode_x, mode_y, mode_w, mode_h, 17.0, theme.line, 1.0);
        let mode_anim = state.access_mode_anim.clamp(0.0, 1.0);
        let indicator_x = mode_x + 3.0 + mode_anim * 98.0;
        canvas.fill_round(indicator_x, mode_y + 3.0, 98.0, 28.0, 14.0, theme.highlight);
        let random_color = mix_color(theme.text_muted, theme.on_highlight, 1.0 - mode_anim);
        let manual_color = mix_color(theme.text_muted, theme.on_highlight, mode_anim);
        canvas.text(
            "随机生成",
            mode_x + 3.0,
            mode_y,
            98.0,
            mode_h,
            12.0,
            true,
            random_color,
            StringAlignmentCenter,
        );
        canvas.text(
            "手动输入",
            mode_x + 101.0,
            mode_y,
            98.0,
            mode_h,
            12.0,
            true,
            manual_color,
            StringAlignmentCenter,
        );

        // 访问码输入框与随机刷新
        canvas.text(
            "访问码",
            258.0,
            389.0,
            64.0,
            34.0,
            14.0,
            false,
            theme.text,
            StringAlignmentNear,
        );
        let pin_focus = state.port_focus == Some(PortField::AccessPin);
        canvas.fill_round(330.0, 389.0, 158.0, 34.0, 10.0, theme.field);
        canvas.stroke_round(
            330.0,
            389.0,
            158.0,
            34.0,
            10.0,
            if pin_focus {
                theme.accent
            } else {
                theme.line
            },
            if pin_focus { 1.5 } else { 1.0 },
        );
        canvas.text(
            &state.edit_access_pin,
            342.0,
            389.0,
            78.0,
            34.0,
            14.0,
            true,
            if state.edit_access_random {
                theme.accent_text
            } else {
                theme.text
            },
            StringAlignmentNear,
        );
        canvas.text(
            if state.edit_access_random {
                "随机"
            } else {
                "手动"
            },
            424.0,
            389.0,
            54.0,
            34.0,
            11.0,
            false,
            theme.text_muted,
            StringAlignmentCenter,
        );
        let pin_reset_hover = state.hot == Hot::AccessPinReset;
        canvas.fill_round(
            500.0,
            389.0,
            102.0,
            34.0,
            17.0,
            if pin_reset_hover {
                theme.hover
            } else {
                theme.soft
            },
        );
        canvas.stroke_round(500.0, 389.0, 102.0, 34.0, 17.0, theme.border, 1.0);
        canvas.text(
            "随机刷新",
            500.0,
            389.0,
            102.0,
            34.0,
            12.0,
            true,
            theme.text,
            StringAlignmentCenter,
        );

        let reset_hover = state.hot == Hot::PortReset;
        canvas.fill_round(
            258.0,
            446.0,
            100.0,
            36.0,
            18.0,
            if reset_hover { theme.hover } else { theme.soft },
        );
        canvas.stroke_round(258.0, 446.0, 100.0, 36.0, 18.0, theme.border, 1.0);
        canvas.text(
            "恢复默认",
            258.0,
            446.0,
            100.0,
            36.0,
            12.0,
            false,
            theme.text,
            StringAlignmentCenter,
        );
        let cancel_hover = state.hot == Hot::PortCancel;
        canvas.fill_round(
            370.0,
            446.0,
            98.0,
            36.0,
            18.0,
            if cancel_hover { theme.hover } else { theme.soft },
        );
        canvas.stroke_round(370.0, 446.0, 98.0, 36.0, 18.0, theme.border, 1.0);
        canvas.text(
            "取消",
            370.0,
            446.0,
            98.0,
            36.0,
            12.0,
            false,
            theme.text,
            StringAlignmentCenter,
        );
        let save_hover = state.hot == Hot::PortSave;
        canvas.fill_round(
            480.0,
            446.0,
            122.0,
            36.0,
            18.0,
            if save_hover {
                theme.highlight_hover
            } else {
                theme.highlight
            },
        );
        canvas.stroke_round(480.0, 446.0, 122.0, 36.0, 18.0, theme.border, 1.0);
        canvas.text(
            "保存",
            480.0,
            446.0,
            122.0,
            36.0,
            12.0,
            true,
            theme.on_highlight,
            StringAlignmentCenter,
        );
    }
}

/// 逐像素透明（预乘 alpha）位图的 GDI+ 像素格式
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;

/// 使用预乘 alpha 的 32 位 DIB 绘制并提交到窗口，供 DWM 与磨砂材质合成
/// @param {HWND} hwnd 窗口句柄
unsafe fn paint_window(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rect = RECT::default();
    let _ = GetClientRect(hwnd, &mut rect);
    let width = rect.right.max(1);
    let height = rect.bottom.max(1);

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = null_mut();
    let Ok(bitmap) = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
    else {
        let _ = EndPaint(hwnd, &ps);
        return;
    };
    let mem_dc = CreateCompatibleDC(Some(hdc));
    let old = SelectObject(mem_dc, HGDIOBJ(bitmap.0));

    let mut gp_bitmap: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromScan0(
        width,
        height,
        width * 4,
        PIXEL_FORMAT_32BPP_PARGB,
        Some(bits as *const u8),
        &mut gp_bitmap,
    ) == Status(0)
        && !gp_bitmap.is_null()
    {
        let mut graphics: *mut GpGraphics = null_mut();
        if GdipGetImageGraphicsContext(gp_bitmap as *mut GpImage, &mut graphics) == Status(0)
            && !graphics.is_null()
        {
            if let Ok(mut state) = state().lock() {
                draw_scene(graphics, width, height, &mut state);
            } else {
                let _ = GdipDeleteGraphics(graphics);
            }
        }
        let _ = GdipDisposeImage(gp_bitmap as *mut GpImage);
    }

    let _ = GdiFlush();
    let _ = BitBlt(hdc, 0, 0, width, height, Some(mem_dc), 0, 0, SRCCOPY);
    let _ = SelectObject(mem_dc, old);
    let _ = DeleteObject(HGDIOBJ(bitmap.0));
    let _ = DeleteDC(mem_dc);
    let _ = EndPaint(hwnd, &ps);
}

/// 请求重绘窗口
/// @param {HWND} hwnd 窗口句柄
unsafe fn repaint(hwnd: HWND) {
    let _ = InvalidateRect(Some(hwnd), None, false);
}

/// 显示主窗口并置于前台
/// @param {HWND} hwnd 窗口句柄
unsafe fn show_main_window(hwnd: HWND) {
    refresh_access_info();
    {
        let trusted = command_ws::is_ca_trusted();
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.cert_trusted = trusted;
    }
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = ShowWindow(hwnd, SW_RESTORE);
    let _ = BringWindowToTop(hwnd);
    let _ = SetForegroundWindow(hwnd);
    if !TRAY_ADDED.load(AtomicOrdering::Relaxed) {
        let _ = add_tray_icon(hwnd);
    }
    sync_system_theme(hwnd);
    repaint(hwnd);
    crate::logging::info("显示主界面");
}

/// 隐藏主窗口到托盘并取消倒计时
/// @param {HWND} hwnd 窗口句柄
unsafe fn hide_to_tray(hwnd: HWND, reason: &str) {
    crate::logging::info(&format!("隐藏主界面到托盘: {}", reason));
    let _ = KillTimer(Some(hwnd), TIMER_COUNTDOWN);
    if let Ok(mut guard) = state().lock() {
        guard.countdown = None;
        guard.hot = Hot::None;
    }
    if !TRAY_ADDED.load(AtomicOrdering::Relaxed) {
        let _ = add_tray_icon(hwnd);
    }
    let _ = ShowWindow(hwnd, SW_HIDE);
    crate::utils::trim_working_set();
}

/// 注册托盘图标
/// @param {HWND} hwnd 窗口句柄
/// @returns {bool} 是否注册成功
unsafe fn add_tray_icon(hwnd: HWND) -> bool {
    let raw = TRAY_HICON.load(AtomicOrdering::Relaxed);
    if raw == 0 {
        return false;
    }
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(raw as *mut c_void);
    copy_wide_fixed(&mut nid.szTip, "KeyBoard - 局域网屏幕控制");
    let added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
    if added {
        TRAY_ADDED.store(true, AtomicOrdering::Relaxed);
    }
    added
}

/// 确保托盘图标已注册，失败时启动重试定时器
/// @param {HWND} hwnd 窗口句柄
unsafe fn ensure_tray_icon(hwnd: HWND) {
    if add_tray_icon(hwnd) {
        let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY);
    } else {
        let _ = SetTimer(Some(hwnd), TIMER_TRAY_RETRY, 2000, None);
    }
}

/// 移除托盘图标
/// @param {HWND} hwnd 窗口句柄
unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    TRAY_ADDED.store(false, AtomicOrdering::Relaxed);
}

/// 请求重绘主窗口（供后台任务与弹层动画使用）
fn repaint_main_window() {
    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
    if raw != 0 {
        unsafe {
            repaint(HWND(raw as *mut c_void));
        }
    }
}

/// 打开自启方式弹出层
fn open_autostart_menu() {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.autostart_loading {
            return;
        }
        guard.autostart_menu_open = true;
    }
    arm_autostart_anim_timer();
}

/// 关闭自启方式弹出层
fn close_autostart_menu() {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if !guard.autostart_menu_open {
            return;
        }
        guard.autostart_menu_open = false;
    }
    arm_autostart_anim_timer();
}

/// 尝试开启普通开机自启（同步本地注册表写入）
/// @returns {Result<(), String>} 写入结果
fn try_enable_user_autostart() -> Result<(), String> {
    let (exe_path, silent) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (guard.exe_path.clone(), guard.silent_autostart)
    };
    if command_reg::run_as_admin_compat_enabled(&exe_path) {
        return Err(command_reg::RUNASADMIN_WARNING.to_string());
    }
    command_reg::set_silent_option(silent)
        .and_then(|_| command_reg::enable_autostart(&exe_path, silent))
}

/// 启动后台管理员自启切换任务并显示顶部加载 Toast
/// @param {AutostartPending} pending 待完成的切换动作
fn start_admin_job(pending: AutostartPending) {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.autostart_loading {
            return;
        }
        guard.autostart_loading = true;
        guard.autostart_loading_tick = 0;
        guard.autostart_loading_text = match pending {
            AutostartPending::EnableAdmin | AutostartPending::SwitchToAdmin => {
                "正在开启管理员自启，请确认管理员授权"
            }
            _ => "正在关闭管理员自启，请确认管理员授权",
        };
        guard.autostart_pending = pending;
        guard.autostart_menu_open = false;
        guard.message = None;
        guard.notice = None;
    }
    arm_autostart_anim_timer();
    repaint_main_window();
    let install = matches!(
        pending,
        AutostartPending::EnableAdmin | AutostartPending::SwitchToAdmin
    );
    std::thread::spawn(move || {
        let result = if install {
            autostart_task::install_elevated()
        } else {
            autostart_task::remove_elevated()
        };
        {
            let mut slot = AUTOSTART_JOB_RESULT
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *slot = Some(result);
        }
        let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    WM_AUTOSTART_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    });
}

/// 处理管理员自启后台任务完成结果
fn finish_admin_job() {
    let result = {
        let mut slot = AUTOSTART_JOB_RESULT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.take()
    };
    let Some(result) = result else {
        return;
    };
    let (pending, exe_path, silent) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.autostart_pending,
            guard.exe_path.clone(),
            guard.silent_autostart,
        )
    };
    let mut error_text: Option<String> = None;
    let mut notice_text: Option<String> = None;
    let mut set_autostart: Option<bool> = None;
    let mut set_admin: Option<bool> = None;
    match result {
        Ok(()) => match pending {
            AutostartPending::EnableAdmin => {
                set_admin = Some(true);
                set_autostart = Some(false);
                notice_text = Some("已开启管理员自启（登录时以管理员权限启动）".to_string());
            }
            AutostartPending::SwitchToAdmin => {
                if let Err(err) = command_reg::disable_autostart() {
                    crate::logging::warn(&format!("清理普通开机自启项失败: {}", err));
                }
                set_admin = Some(true);
                set_autostart = Some(false);
                notice_text = Some("已从普通自启切换为管理员自启".to_string());
            }
            AutostartPending::DisableAdmin => {
                set_admin = Some(false);
                notice_text = Some("管理员自启已关闭".to_string());
            }
            AutostartPending::SwitchToUser => {
                set_admin = Some(false);
                let enabled = command_reg::set_silent_option(silent)
                    .and_then(|_| command_reg::enable_autostart(&exe_path, silent));
                match enabled {
                    Ok(()) => {
                        set_autostart = Some(true);
                        notice_text = Some("已从管理员自启切换为普通自启".to_string());
                    }
                    Err(err) => {
                        set_autostart = Some(false);
                        error_text = Some(err);
                    }
                }
            }
            AutostartPending::None => {}
        },
        Err(err) => error_text = Some(err),
    }
    let has_notice = notice_text.is_some();
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.autostart_loading = false;
        guard.autostart_loading_tick = 0;
        guard.autostart_loading_text = "";
        guard.autostart_pending = AutostartPending::None;
        if let Some(value) = set_autostart {
            guard.autostart = value;
        }
        if let Some(value) = set_admin {
            guard.admin_autostart = value;
        }
        if let Some(err) = error_text {
            guard.message = Some(err);
            guard.notice = None;
        } else {
            guard.message = None;
            guard.notice = notice_text;
        }
    }
    arm_autostart_anim_timer();
    if has_notice {
        arm_notice_timer();
    }
}

/// 点击主按钮切换当前自启模式（关闭 / 开启普通自启 / 关闭管理员自启）
fn toggle_autostart() {
    let (active, admin_active, loading) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.autostart,
            guard.admin_autostart,
            guard.autostart_loading,
        )
    };
    if loading {
        return;
    }
    if active {
        let result = command_reg::disable_autostart();
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(()) => {
                guard.autostart = false;
                guard.message = None;
                guard.notice = Some("普通自启已关闭".to_string());
                drop(guard);
                arm_notice_timer();
            }
            Err(err) => {
                guard.message = Some(err);
                guard.notice = None;
            }
        }
        return;
    }
    if admin_active {
        start_admin_job(AutostartPending::DisableAdmin);
        return;
    }
    let result = try_enable_user_autostart();
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    match result {
        Ok(()) => {
            guard.autostart = true;
            guard.admin_autostart = false;
            guard.message = None;
            guard.notice = Some("已开启普通自启".to_string());
            drop(guard);
            arm_notice_timer();
        }
        Err(err) => {
            guard.message = Some(err);
            guard.notice = None;
        }
    }
}

/// 从自启方式弹出层选择普通自启
fn select_user_autostart() {
    let (active, admin_active, loading) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.autostart,
            guard.admin_autostart,
            guard.autostart_loading,
        )
    };
    if loading {
        return;
    }
    if active {
        close_autostart_menu();
        return;
    }
    let exe_path = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.exe_path.clone()
    };
    if command_reg::run_as_admin_compat_enabled(&exe_path) {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.autostart_menu_open = false;
        guard.message = Some(command_reg::RUNASADMIN_WARNING.to_string());
        guard.notice = None;
        drop(guard);
        arm_autostart_anim_timer();
        return;
    }
    if admin_active {
        start_admin_job(AutostartPending::SwitchToUser);
        return;
    }
    let result = try_enable_user_autostart();
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.autostart_menu_open = false;
    let mut show_notice = false;
    match result {
        Ok(()) => {
            guard.autostart = true;
            guard.admin_autostart = false;
            guard.message = None;
            guard.notice = Some("已开启普通自启".to_string());
            show_notice = true;
        }
        Err(err) => {
            guard.message = Some(err);
            guard.notice = None;
        }
    }
    drop(guard);
    arm_autostart_anim_timer();
    if show_notice {
        arm_notice_timer();
    }
}

/// 从自启方式弹出层选择管理员自启
fn select_admin_autostart() {
    let (active, admin_active, loading) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.autostart,
            guard.admin_autostart,
            guard.autostart_loading,
        )
    };
    if loading {
        return;
    }
    if admin_active {
        close_autostart_menu();
        return;
    }
    let exe_path = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.exe_path.clone()
    };
    if command_reg::run_as_admin_compat_enabled(&exe_path) {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.autostart_menu_open = false;
        guard.message = Some(command_reg::RUNASADMIN_WARNING.to_string());
        guard.notice = None;
        drop(guard);
        arm_autostart_anim_timer();
        return;
    }
    let pending = if active {
        AutostartPending::SwitchToAdmin
    } else {
        AutostartPending::EnableAdmin
    };
    start_admin_job(pending);
}

/// 切换静默自启选项，已开启自启时同步更新启动命令
fn toggle_silent_autostart() {
    let (active, exe_path, current) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (guard.autostart, guard.exe_path.clone(), guard.silent_autostart)
    };
    let next = !current;
    let result = if next && active && command_reg::run_as_admin_compat_enabled(&exe_path) {
        Err(command_reg::RUNASADMIN_WARNING.to_string())
    } else {
        command_reg::set_silent_option(next).and_then(|_| {
            if active {
                command_reg::enable_autostart(&exe_path, next)
            } else {
                Ok(())
            }
        })
    };
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    match result {
        Ok(()) => {
            guard.silent_autostart = next;
            guard.message = None;
            guard.notice = Some(if next {
                "静默自启已开启".to_string()
            } else {
                "静默自启已关闭".to_string()
            });
            arm_notice_timer();
        }
        Err(err) => guard.message = Some(err),
    }
}

/// 切换设置面板中的访问控制开关（点击保存后生效）
fn toggle_access_edit() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.edit_access_enabled = !guard.edit_access_enabled;
    guard.settings_error = None;
}

/// 切换设置面板中的访问码模式（随机模式会生成新的随机码）
/// @param {bool} random 是否随机模式
fn set_access_mode_edit(random: bool) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if guard.edit_access_random == random {
        return;
    }
    guard.edit_access_random = random;
    if random {
        guard.edit_access_pin = command_ws::random_access_pin();
        guard.port_focus = None;
        guard.port_replace = false;
    }
    guard.settings_error = None;
}

/// 在设置面板中随机刷新访问码（并切到随机模式）
fn randomize_access_pin_edit() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.edit_access_random = true;
    guard.edit_access_pin = command_ws::random_access_pin();
    guard.port_focus = None;
    guard.port_replace = false;
    guard.settings_error = None;
}

/// 聚焦设置面板中的访问码输入框，输入即切换为手动模式
fn focus_access_pin_input() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.edit_access_random = false;
    guard.port_focus = Some(PortField::AccessPin);
    guard.port_replace = true;
    guard.settings_error = None;
}

/// 打开连接设置面板并载入当前配置
fn open_port_settings() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.settings_open = true;
    guard.edit_http_port = guard.pref_http_port.to_string();
    guard.edit_https_port = guard.pref_https_port.to_string();
    guard.edit_access_enabled = guard.access_enabled;
    guard.edit_access_random = guard.access_random;
    guard.access_mode_anim = if guard.access_random { 0.0 } else { 1.0 };
    guard.edit_access_pin = guard.access_pin.clone();
    guard.port_focus = None;
    guard.port_replace = false;
    guard.settings_error = None;
}

/// 关闭连接设置面板
fn close_port_settings() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.settings_open = false;
    guard.port_focus = None;
    guard.port_replace = false;
    guard.settings_error = None;
}

/// 调整端口输入框数值
/// @param {PortField} field 目标输入框
/// @param {i32} delta 增量
fn adjust_port_input(field: PortField, delta: i32) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let current = match field {
        PortField::Http => guard
            .edit_http_port
            .parse::<i32>()
            .unwrap_or(guard.pref_http_port as i32),
        PortField::Https => guard
            .edit_https_port
            .parse::<i32>()
            .unwrap_or(guard.pref_https_port as i32),
        PortField::AccessPin => return,
    };
    let next = (current + delta).clamp(1024, 65535).to_string();
    match field {
        PortField::Http => guard.edit_http_port = next,
        PortField::Https => guard.edit_https_port = next,
        PortField::AccessPin => return,
    }
    guard.port_focus = Some(field);
    guard.port_replace = true;
    guard.settings_error = None;
}

/// 处理设置面板字符输入
/// @param {u32} code UTF-16 字符
/// @returns {bool} 是否已处理
fn handle_port_char(code: u32) -> bool {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if !guard.settings_open {
        return false;
    }
    if code == 0x1B {
        guard.settings_open = false;
        guard.port_focus = None;
        guard.port_replace = false;
        guard.settings_error = None;
        return true;
    }
    if code == 0x0D {
        drop(guard);
        save_port_settings();
        return true;
    }
    let Some(field) = guard.port_focus else {
        return true;
    };
    if code == 0x08 {
        let mut http = guard.edit_http_port.clone();
        let mut https = guard.edit_https_port.clone();
        let mut pin = guard.edit_access_pin.clone();
        let replace = guard.port_replace;
        let buffer = match field {
            PortField::Http => &mut http,
            PortField::Https => &mut https,
            PortField::AccessPin => &mut pin,
        };
        if replace {
            buffer.clear();
        } else {
            buffer.pop();
        }
        match field {
            PortField::Http => guard.edit_http_port = http,
            PortField::Https => guard.edit_https_port = https,
            PortField::AccessPin => {
                guard.edit_access_pin = pin;
                guard.edit_access_random = false;
            }
        }
        guard.port_replace = false;
        guard.settings_error = None;
        return true;
    }
    if (b'0' as u32..=b'9' as u32).contains(&code) {
        let mut http = guard.edit_http_port.clone();
        let mut https = guard.edit_https_port.clone();
        let mut pin = guard.edit_access_pin.clone();
        let replace = guard.port_replace;
        let max_len = if field == PortField::AccessPin { 6 } else { 5 };
        let buffer = match field {
            PortField::Http => &mut http,
            PortField::Https => &mut https,
            PortField::AccessPin => &mut pin,
        };
        if replace {
            buffer.clear();
        }
        if buffer.len() < max_len {
            buffer.push(char::from_u32(code).unwrap_or('0'));
        }
        match field {
            PortField::Http => guard.edit_http_port = http,
            PortField::Https => guard.edit_https_port = https,
            PortField::AccessPin => {
                guard.edit_access_pin = pin;
                guard.edit_access_random = false;
            }
        }
        guard.port_replace = false;
        guard.settings_error = None;
    }
    true
}

/// 校验并保存连接设置（端口变更会自动重启，仅访问码变更即时生效）
fn save_port_settings() {
    let (
        http_text,
        https_text,
        edit_enabled,
        edit_random,
        edit_pin,
        pref_http,
        pref_https,
        exe_path,
    ) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.edit_http_port.clone(),
            guard.edit_https_port.clone(),
            guard.edit_access_enabled,
            guard.edit_access_random,
            guard.edit_access_pin.clone(),
            guard.pref_http_port,
            guard.pref_https_port,
            guard.exe_path.clone(),
        )
    };
    let parse_port = |text: &str, label: &str| -> Result<u16, String> {
        let value = text
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("{} 端口格式不正确", label))?;
        if value < 1024 {
            return Err(format!("{} 端口需在 1024 - 65535 之间", label));
        }
        Ok(value)
    };
    let result = (|| -> Result<(u16, u16, bool, String), String> {
        let http = parse_port(&http_text, "HTTP")?;
        let https = parse_port(&https_text, "HTTPS")?;
        if http == https {
            return Err("HTTP 与 HTTPS 端口不能相同".to_string());
        }
        let pin = edit_pin.trim().to_string();
        if !command_ws::valid_access_pin(&pin) {
            return Err("访问码需为 6 位数字".to_string());
        }
        let ports_changed = http != pref_http || https != pref_https;
        if ports_changed {
            command_ws::save_port_config(http, https)?;
        }
        command_ws::save_access_config(edit_enabled, edit_random, &pin)?;
        Ok((http, https, ports_changed, pin))
    })();
    match result {
        Ok((http, https, ports_changed, pin)) => {
            {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.access_enabled = edit_enabled;
                guard.access_random = edit_random;
                guard.access_pin = pin;
                rebuild_qr_codes(&mut guard);
                guard.settings_error = None;
                guard.message = None;
                guard.port_focus = None;
                guard.port_replace = false;
                if ports_changed {
                    guard.pref_http_port = http;
                    guard.pref_https_port = https;
                    guard.settings_open = false;
                    guard.notice = Some("端口已保存，正在重启软件…".to_string());
                } else {
                    guard.settings_open = false;
                    guard.notice = Some(if guard.access_enabled {
                        "连接设置已保存，访问控制即时生效".to_string()
                    } else {
                        "连接设置已保存，访问控制已关闭".to_string()
                    });
                }
            }
            crate::logging::info(&format!(
                "保存连接设置: 访问控制={}, 访问码模式={}{}",
                if edit_enabled { "开启" } else { "关闭" },
                if edit_random { "随机" } else { "手动" },
                if ports_changed {
                    format!("，端口 HTTP {} / HTTPS {}，正在重启程序", http, https)
                } else {
                    String::new()
                }
            ));
            if !ports_changed {
                arm_notice_timer();
                return;
            }
            let spawn_result = if exe_path.is_empty() {
                Err("无法获取程序路径".to_string())
            } else {
                std::process::Command::new(&exe_path)
                    .arg("--restart")
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| format!("自动重启失败: {}", e))
            };
            match spawn_result {
                Ok(()) => {
                    let raw = MAIN_HWND.load(AtomicOrdering::Relaxed);
                    if raw != 0 {
                        unsafe {
                            let _ = DestroyWindow(HWND(raw as *mut c_void));
                        }
                    } else {
                        std::process::exit(0);
                    }
                }
                Err(err) => {
                    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                    guard.settings_open = true;
                    guard.settings_error = Some(format!("设置已保存，但{}", err));
                    guard.notice = None;
                }
            }
        }
        Err(err) => {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            guard.settings_error = Some(err);
        }
    }
}

/// 将局域网地址改写为本机回环预览地址，保留原有端口
/// @param {&str} url 原始访问地址
/// @returns {String} 使用 127.0.0.1 且保留端口的本机预览地址
fn local_preview_url(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let authority_start = scheme_end + 3;
    let rest = &url[authority_start..];
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let port = if authority.starts_with('[') {
        authority
            .rfind(']')
            .and_then(|index| authority[index + 1..].strip_prefix(':'))
            .filter(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
    } else {
        authority
            .rsplit_once(':')
            .map(|(_, port)| port)
            .filter(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
    };
    match port {
        Some(port) => format!("{}127.0.0.1:{}{}", &url[..authority_start], port, path),
        None => format!("{}127.0.0.1{}", &url[..authority_start], path),
    }
}

/// 打开当前控制地址（本机通过回环地址打开，避免被热点 NAT 误判）
fn open_current_url() {
    let url = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.active_url().to_string()
    };
    if url.is_empty() {
        return;
    }
    let preview_url = command_ws::append_access_key(&local_preview_url(&url));
    match command_sys::open_url_external(&preview_url) {
        Ok(()) => {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            guard.message = None;
        }
        Err(err) => {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            guard.message = Some(err);
        }
    }
}

/// 安装本地 CA 到当前用户受信任根存储
fn trust_certificate() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    match command_ws::trust_ca_certificate() {
        Ok(message) => {
            guard.cert_trusted = command_ws::is_ca_trusted();
            guard.notice = Some(if guard.cert_trusted {
                message
            } else {
                "证书已安装，但未检测到信任状态，请重新打开软件确认".to_string()
            });
            guard.message = None;
            arm_notice_timer();
        }
        Err(err) => {
            guard.notice = None;
            guard.message = Some(err);
        }
    }
}

/// 循环切换主题：跟随系统 → 浅色 → 深色
/// @param {HWND} hwnd 窗口句柄
unsafe fn cycle_theme(hwnd: HWND) {
    let dark = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        let mode = guard.theme_mode.next();
        let (theme, dark) = resolve_theme(mode);
        guard.theme_mode = mode;
        guard.theme = theme;
        save_theme_mode(mode);
        dark
    };
    apply_window_theme(hwnd, dark);
    repaint(hwnd);
}

/// 系统主题变化时，在“跟随系统”模式下同步原生界面主题
/// @param {HWND} hwnd 窗口句柄
unsafe fn sync_system_theme(hwnd: HWND) {
    let updated = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.theme_mode != ThemeMode::System {
            None
        } else {
            let (theme, dark) = resolve_theme(ThemeMode::System);
            if guard.theme == theme {
                None
            } else {
                guard.theme = theme;
                Some(dark)
            }
        }
    };
    if let Some(dark) = updated {
        apply_window_theme(hwnd, dark);
        repaint(hwnd);
    }
}

/// 取消开机自启触发的自动隐藏倒计时
/// @param {HWND} hwnd 窗口句柄
/// @returns {bool} 是否取消了正在进行的倒计时
unsafe fn cancel_auto_hide(hwnd: HWND) -> bool {
    let canceled = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.countdown.is_some() {
            guard.countdown = None;
            true
        } else {
            false
        }
    };
    if canceled {
        let _ = KillTimer(Some(hwnd), TIMER_COUNTDOWN);
    }
    canceled
}

/// 将文本写入系统剪贴板
/// @param {HWND} hwnd 剪贴板所有者窗口
/// @param {&str} text 要复制的文本
/// @returns {Result<(), String>} 写入结果
unsafe fn write_clipboard_text(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * size_of::<u16>();
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes)
        .map_err(|e| format!("分配剪贴板内存失败: {}", e))?;
    let ptr = GlobalLock(mem);
    if ptr.is_null() {
        let _ = GlobalFree(Some(mem));
        return Err("锁定剪贴板内存失败".to_string());
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
    let _ = GlobalUnlock(mem);
    if let Err(err) = OpenClipboard(Some(hwnd)) {
        let _ = GlobalFree(Some(mem));
        return Err(format!("打开剪贴板失败: {}", err));
    }
    let result = (|| -> Result<(), String> {
        EmptyClipboard().map_err(|e| format!("清空剪贴板失败: {}", e))?;
        SetClipboardData(13, Some(HANDLE(mem.0)))
            .map_err(|e| format!("写入剪贴板失败: {}", e))?;
        Ok(())
    })();
    let _ = CloseClipboard();
    if result.is_err() {
        let _ = GlobalFree(Some(mem));
    }
    result
}

/// 复制当前访问码并显示底部提示
/// @param {HWND} hwnd 窗口句柄
unsafe fn copy_access_pin(hwnd: HWND) {
    let pin = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.access_pin.clone()
    };
    match write_clipboard_text(hwnd, &pin) {
        Ok(()) => {
            {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.notice = Some("访问码已复制到剪贴板".to_string());
                guard.message = None;
            }
            arm_notice_timer();
            repaint(hwnd);
        }
        Err(err) => {
            {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.message = Some(format!("复制访问码失败: {}", err));
                guard.notice = None;
            }
            repaint(hwnd);
        }
    }
}

/// 复制当前显示的访问地址并给出底部提示
/// @param {HWND} hwnd 窗口句柄
unsafe fn copy_active_url(hwnd: HWND) {
    let url = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.active_url().to_string()
    };
    match write_clipboard_text(hwnd, &url) {
        Ok(()) => {
            {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.notice = Some("控制地址已复制到剪贴板".to_string());
                guard.message = None;
            }
            arm_notice_timer();
            repaint(hwnd);
        }
        Err(err) => {
            {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.message = Some(format!("复制地址失败: {}", err));
                guard.notice = None;
            }
            repaint(hwnd);
        }
    }
}

/// 处理左键点击热区
/// @param {HWND} hwnd 窗口句柄
/// @param {i32} x 客户区物理 X
/// @param {i32} y 客户区物理 Y
/// 聚焦端口输入框
/// @param {PortField} field 目标输入框
unsafe fn focus_port_edit(field: PortField) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.port_focus = Some(field);
    guard.port_replace = true;
    guard.settings_error = None;
}

/// 重置端口编辑值
unsafe fn reset_port_edit() {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.edit_http_port = command_ws::DEFAULT_HTTP_PORT.to_string();
    guard.edit_https_port = command_ws::DEFAULT_HTTPS_PORT.to_string();
    guard.port_focus = None;
    guard.port_replace = false;
    guard.settings_error = None;
}

/// 切换二维码目标并启动滑块动画
/// @param {HWND} hwnd 窗口句柄
/// @param {QrMode} mode 目标模式
unsafe fn select_qr_mode(hwnd: HWND, mode: QrMode) {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.qr_mode = mode;
    }
    SetTimer(Some(hwnd), TIMER_TAB, 16, None);
    repaint(hwnd);
}

/// 切换访问协议并启动滑块动画
/// @param {HWND} hwnd 窗口句柄
/// @param {ProtocolMode} mode 目标协议
unsafe fn select_protocol(hwnd: HWND, mode: ProtocolMode) {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.protocol = mode;
    }
    SetTimer(Some(hwnd), TIMER_PROTOCOL, 16, None);
    repaint(hwnd);
}

/// 切换访问码方式并启动 Tab 滑块动画
/// @param {HWND} hwnd 窗口句柄
/// @param {Hot} hot 点击热区
unsafe fn handle_access_mode_click(hwnd: HWND, hot: Hot) {
    match hot {
        Hot::AccessModeRandom => set_access_mode_edit(true),
        Hot::AccessModeManual => set_access_mode_edit(false),
        Hot::AccessPin => focus_access_pin_input(),
        Hot::AccessPinReset => randomize_access_pin_edit(),
        _ => unreachable!(),
    }
    SetTimer(Some(hwnd), TIMER_ACCESS_MODE, 16, None);
    repaint(hwnd);
}

/// 处理左键点击热区
/// @param {HWND} hwnd 窗口句柄
/// @param {i32} x 客户区物理 X
/// @param {i32} y 客户区物理 Y
unsafe fn handle_click(hwnd: HWND, x: i32, y: i32) {
    // 任意点击视为用户交互，取消自启倒计时自动隐藏
    let _ = cancel_auto_hide(hwnd);
    let (logical_x, logical_y, menu_open) = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        (
            x as f32 / guard.scale,
            y as f32 / guard.scale,
            guard.autostart_menu_open,
        )
    };
    if menu_open {
        if let Some(menu_hot) = autostart_menu_hit_test(logical_x, logical_y) {
            match menu_hot {
                Hot::AutostartNormalOption => {
                    select_user_autostart();
                    repaint(hwnd);
                }
                Hot::AutostartAdminOption => {
                    select_admin_autostart();
                    repaint(hwnd);
                }
                Hot::AutostartSilentOption => {
                    toggle_silent_autostart();
                    repaint(hwnd);
                }
                _ => {}
            }
            return;
        }
        if point_in_autostart_menu(logical_x, logical_y) {
            return;
        }
        close_autostart_menu();
        repaint(hwnd);
        return;
    }
    let hot = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        hit_test(logical_x, logical_y, &guard)
    };
    match hot {
        Hot::Link => {
            open_current_url();
            repaint(hwnd);
        }
        Hot::Theme => cycle_theme(hwnd),
        Hot::QrScreen => select_qr_mode(hwnd, QrMode::Screen),
        Hot::QrKeyboard => select_qr_mode(hwnd, QrMode::Keyboard),
        Hot::Https => select_protocol(hwnd, ProtocolMode::Https),
        Hot::Http => select_protocol(hwnd, ProtocolMode::Http),
        Hot::Autostart => {
            toggle_autostart();
            repaint(hwnd);
        }
        Hot::AutostartMore => {
            open_autostart_menu();
            repaint(hwnd);
        }
        Hot::Background => hide_to_tray(hwnd, "点击后台运行"),
        Hot::Trust => {
            trust_certificate();
            repaint(hwnd);
        }
        Hot::Quit => {
            let _ = DestroyWindow(hwnd);
        }
        Hot::Settings => {
            open_port_settings();
            repaint(hwnd);
        }
        Hot::PortHttp => {
            focus_port_edit(PortField::Http);
            repaint(hwnd);
        }
        Hot::PortHttps => {
            focus_port_edit(PortField::Https);
            repaint(hwnd);
        }
        Hot::PortHttpMinus => {
            adjust_port_input(PortField::Http, -1);
            repaint(hwnd);
        }
        Hot::PortHttpPlus => {
            adjust_port_input(PortField::Http, 1);
            repaint(hwnd);
        }
        Hot::PortHttpsMinus => {
            adjust_port_input(PortField::Https, -1);
            repaint(hwnd);
        }
        Hot::PortHttpsPlus => {
            adjust_port_input(PortField::Https, 1);
            repaint(hwnd);
        }
        Hot::PortReset => {
            reset_port_edit();
            repaint(hwnd);
        }
        Hot::PortCancel => {
            close_port_settings();
            repaint(hwnd);
        }
        Hot::PortSave => {
            save_port_settings();
            repaint(hwnd);
        }
        Hot::AccessToggle => {
            toggle_access_edit();
            repaint(hwnd);
        }
        hot @ (Hot::AccessModeRandom
        | Hot::AccessModeManual
        | Hot::AccessPin
        | Hot::AccessPinReset) => handle_access_mode_click(hwnd, hot),
        Hot::CopyAccessPin => {
            copy_access_pin(hwnd);
        }
        Hot::AutostartNormalOption
        | Hot::AutostartAdminOption
        | Hot::AutostartSilentOption
        | Hot::None => {}
    }
}

/// 弹出托盘右键菜单
/// @param {HWND} hwnd 窗口句柄
unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let visible = IsWindowVisible(hwnd).as_bool();
    let toggle_text = wide(if visible {
        "隐藏到后台"
    } else {
        "打开主界面"
    });
    let quit_text = wide("退出程序");
    let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(toggle_text.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, 2, PCWSTR(quit_text.as_ptr()));
    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    let _ = SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD,
        point.x,
        point.y,
        Some(0),
        hwnd,
        None,
    );
    let _ = PostMessageW(Some(hwnd), 0, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    match command.0 as u32 {
        1 => {
            if visible {
                hide_to_tray(hwnd, "托盘菜单隐藏");
            } else {
                show_main_window(hwnd);
            }
        }
        2 => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

/// 从 lParam 提取客户区鼠标坐标
/// @param {LPARAM} lparam 消息参数
/// @returns {(i32, i32)} X、Y 坐标
fn lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let value = lparam.0;
    let x = (value & 0xFFFF) as u16 as i16 as i32;
    let y = ((value >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

/// 更新鼠标悬停状态
/// @param {HWND} hwnd 窗口句柄
/// @param {i32} x 客户区物理 X
/// @param {i32} y 客户区物理 Y
unsafe fn update_hover(hwnd: HWND, x: i32, y: i32) {
    let changed = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        let hot = hit_test(x as f32 / guard.scale, y as f32 / guard.scale, &guard);
        if guard.hot == hot {
            false
        } else {
            guard.hot = hot;
            true
        }
    };
    if changed {
        repaint(hwnd);
    }
}

/// 处理窗口定时器（倒计时与界面过渡动画）
/// @param {HWND} hwnd 窗口句柄
/// @param {usize} timer_id 定时器 ID
unsafe fn handle_window_timer(hwnd: HWND, timer_id: usize) {
    if timer_id == TIMER_COUNTDOWN {
        let mut should_hide = false;
        {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(seconds) = guard.countdown {
                if seconds > 1 {
                    guard.countdown = Some(seconds - 1);
                } else {
                    guard.countdown = None;
                    should_hide = true;
                }
            }
        }
        if should_hide {
            hide_to_tray(hwnd, "自启倒计时结束");
        } else {
            repaint(hwnd);
        }
    } else if timer_id == TIMER_TAB {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let target = if guard.qr_mode == QrMode::Keyboard {
                1.0f32
            } else {
                0.0f32
            };
            let delta = target - guard.tab_anim;
            if delta.abs() <= 0.012 {
                guard.tab_anim = target;
                true
            } else {
                guard.tab_anim += delta * 0.28;
                false
            }
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_TAB);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_PROTOCOL {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let target = if guard.protocol == ProtocolMode::Http {
                1.0f32
            } else {
                0.0f32
            };
            let delta = target - guard.protocol_anim;
            if delta.abs() <= 0.012 {
                guard.protocol_anim = target;
                true
            } else {
                guard.protocol_anim += delta * 0.28;
                false
            }
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_PROTOCOL);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_THEME {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let target = guard.theme_target_x;
            if target < 0.0 {
                true
            } else {
                let delta = target - guard.theme_x;
                if delta.abs() <= 0.25 {
                    guard.theme_x = target;
                    true
                } else {
                    guard.theme_x += delta * 0.24;
                    false
                }
            }
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_THEME);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_ACCESS_MODE {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let target = if guard.edit_access_random {
                0.0f32
            } else {
                1.0f32
            };
            let delta = target - guard.access_mode_anim;
            if delta.abs() <= 0.012 {
                guard.access_mode_anim = target;
                true
            } else {
                guard.access_mode_anim += delta * 0.28;
                false
            }
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_ACCESS_MODE);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_AUTOSTART {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let target = if guard.autostart_menu_open { 1.0f32 } else { 0.0f32 };
            let delta = target - guard.autostart_menu_anim;
            if delta.abs() <= 0.012 {
                guard.autostart_menu_anim = target;
            } else {
                guard.autostart_menu_anim += delta * 0.28;
            }
            if guard.autostart_loading {
                guard.autostart_loading_tick = guard.autostart_loading_tick.wrapping_add(1);
            }
            (target - guard.autostart_menu_anim).abs() <= 0.012 && !guard.autostart_loading
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_AUTOSTART);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_NOTICE {
        let finished = {
            let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
            let generation = NOTICE_GENERATION.load(AtomicOrdering::Relaxed);
            if generation != guard.notice_generation {
                guard.notice_generation = generation;
                if guard.notice.is_some() {
                    guard.notice_visible = true;
                    guard.notice_ticks = 0;
                }
            }
            let target = if guard.notice_visible && guard.notice.is_some() {
                1.0f32
            } else {
                0.0f32
            };
            let delta = target - guard.notice_anim;
            if delta.abs() <= 0.012 {
                guard.notice_anim = target;
            } else {
                guard.notice_anim += delta * 0.28;
            }
            if guard.notice_visible && guard.notice.is_some() {
                guard.notice_ticks = guard.notice_ticks.saturating_add(1);
                if guard.notice_ticks >= 145 {
                    guard.notice_visible = false;
                }
            }
            let finished =
                !guard.notice_visible && (target - guard.notice_anim).abs() <= 0.012;
            if finished {
                guard.notice = None;
                guard.notice_anim = 0.0;
                guard.notice_ticks = 0;
            }
            finished
        };
        if finished {
            let _ = KillTimer(Some(hwnd), TIMER_NOTICE);
        }
        repaint(hwnd);
    } else if timer_id == TIMER_TRAY_RETRY {
        if add_tray_icon(hwnd) {
            let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY);
        }
    } else if timer_id == TIMER_NETWORK_REFRESH {
        let _ = KillTimer(Some(hwnd), TIMER_NETWORK_REFRESH);
        if refresh_access_info() {
            repaint(hwnd);
        }
    }
}

/// 窗口消息处理
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = taskbar_created_message();
    if taskbar_created != 0 && msg == taskbar_created {
        ensure_tray_icon(hwnd);
        return LRESULT(0);
    }
    match msg {
        WM_ACTIVATE => {
            // * 从其它窗口切回前台时刷新局域网地址
            if (wparam.0 & 0xFFFF) != 0 && refresh_access_info() {
                repaint(hwnd);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ACTIVATE_EXISTING => {
            show_main_window(hwnd);
            LRESULT(0)
        }
        WM_NETWORK_CHANGED => {
            // 防抖：合并连续的接口变化通知后再统一刷新
            SetTimer(Some(hwnd), TIMER_NETWORK_REFRESH, 600, None);
            LRESULT(0)
        }
        WM_AUTOSTART_DONE => {
            finish_admin_job();
            repaint(hwnd);
            LRESULT(0)
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_NCHITTEST => {
            let (screen_x, screen_y) = lparam_xy(lparam);
            let mut point = POINT {
                x: screen_x,
                y: screen_y,
            };
            let _ = ScreenToClient(hwnd, &mut point);
            let (hot, logical_x, logical_y, settings_open, menu_open) = {
                let guard = state().lock().unwrap_or_else(|e| e.into_inner());
                let lx = point.x as f32 / guard.scale;
                let ly = point.y as f32 / guard.scale;
                (
                    hit_test(lx, ly, &guard),
                    lx,
                    ly,
                    guard.settings_open,
                    guard.autostart_menu_open,
                )
            };
            let draggable = if menu_open {
                // 自启方式弹层打开时保持客户端点击，点击弹层外区域可关闭弹层
                false
            } else if settings_open {
                // 连接设置打开时：面板以外的遮罩区域可拖动窗口
                logical_x < 230.0 || logical_x > 630.0 || logical_y < 112.0 || logical_y > 514.0
            } else {
                // 主界面：除交互热区与二维码区域外，其余空白/文字区域均可拖动窗口
                let on_qr = logical_x >= 62.0
                    && logical_x <= 298.0
                    && logical_y >= 142.0
                    && logical_y <= 378.0;
                hot == Hot::None && !on_qr
            };
            if draggable {
                LRESULT(HTCAPTION as isize)
            } else {
                LRESULT(HTCLIENT as isize)
            }
        }
        WM_NCLBUTTONDBLCLK => LRESULT(0),
        WM_SYSCOMMAND => {
            let command = wparam.0 & 0xFFF0;
            if command == SC_MAXIMIZE as usize || command == SC_SIZE as usize {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            sync_system_theme(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            paint_window(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = lparam_xy(lparam);
            update_hover(hwnd, x, y);
            LRESULT(0)
        }
        WM_CHAR => {
            if handle_port_char(wparam.0 as u32) {
                repaint(hwnd);
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYDOWN => {
            let escape = wparam.0 & 0xFF == 0x1B;
            if escape {
                let (settings_open, menu_open, loading) = {
                    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
                    (
                        guard.settings_open,
                        guard.autostart_menu_open,
                        guard.autostart_loading,
                    )
                };
                if menu_open {
                    close_autostart_menu();
                    repaint(hwnd);
                } else if !loading {
                    if settings_open {
                        close_port_settings();
                        repaint(hwnd);
                    } else {
                        // Esc 等同于点击“后台运行”，隐藏到托盘
                        hide_to_tray(hwnd, "按下 Esc");
                    }
                }
                LRESULT(0)
            } else {
                if cancel_auto_hide(hwnd) {
                    repaint(hwnd);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_LBUTTONUP => {
            let (x, y) = lparam_xy(lparam);
            handle_click(hwnd, x, y);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = lparam_xy(lparam);
            let hot = {
                let guard = state().lock().unwrap_or_else(|e| e.into_inner());
                hit_test(x as f32 / guard.scale, y as f32 / guard.scale, &guard)
            };
            if hot == Hot::Link {
                let _ = cancel_auto_hide(hwnd);
                copy_active_url(hwnd);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hit = (lparam.0 & 0xFFFF) as u32;
            if hit == windows::Win32::UI::WindowsAndMessaging::HTCLIENT {
                let mut point = POINT::default();
                let _ = GetCursorPos(&mut point);
                let _ = ScreenToClient(hwnd, &mut point);
                let hot = {
                    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
                    hit_test(
                        point.x as f32 / guard.scale,
                        point.y as f32 / guard.scale,
                        &guard,
                    )
                };
                let cursor_name = if hot == Hot::None { IDC_ARROW } else { IDC_HAND };
                if let Ok(cursor) = LoadCursorW(None, cursor_name) {
                    SetCursor(Some(cursor));
                    return LRESULT(1);
                }
            } else {
                let changed = {
                    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                    if guard.hot == Hot::None {
                        false
                    } else {
                        guard.hot = Hot::None;
                        true
                    }
                };
                if changed {
                    repaint(hwnd);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER => {
            handle_window_timer(hwnd, wparam.0);
            LRESULT(0)
        }
        WM_TRAYICON => {
            match lparam.0 as u32 {
                WM_LBUTTONUP => show_main_window(hwnd),
                WM_RBUTTONUP => show_tray_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLIENT_EVENT => {
            let event = CLIENT_EVENT
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            let mut cleared_notice = false;
            if let Some((count, notice)) = event {
                let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
                guard.connected_clients = count;
                if let Some(text) = notice {
                    guard.notice = Some(text);
                    guard.message = None;
                    cleared_notice = true;
                }
            }
            if cleared_notice {
                arm_notice_timer();
            }
            repaint(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            hide_to_tray(hwnd, "收到关闭消息");
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TIMER_COUNTDOWN);
            let _ = KillTimer(Some(hwnd), TIMER_TAB);
            let _ = KillTimer(Some(hwnd), TIMER_PROTOCOL);
            let _ = KillTimer(Some(hwnd), TIMER_NOTICE);
            let _ = KillTimer(Some(hwnd), TIMER_THEME);
            let _ = KillTimer(Some(hwnd), TIMER_ACCESS_MODE);
            let _ = KillTimer(Some(hwnd), TIMER_AUTOSTART);
            let _ = KillTimer(Some(hwnd), TIMER_TRAY_RETRY);
            let _ = KillTimer(Some(hwnd), TIMER_NETWORK_REFRESH);
            stop_network_watch();
            MAIN_HWND.store(0, AtomicOrdering::Relaxed);
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 启动原生主窗口与消息循环
/// @param {UiOptions} options 初始信息
/// @returns {Result<(), String>} 运行结果
pub fn run(options: UiOptions) -> Result<(), String> {
    unsafe {
        SetProcessDPIAware();
    }
    let dpi = unsafe { GetDpiForSystem() };
    let scale = if dpi >= 72 {
        (dpi as f32 / 96.0).clamp(1.0, 3.0)
    } else {
        1.0
    };
    init_gdiplus()?;
    let (access_enabled, access_pin, access_random) = command_ws::access_snapshot();
    let qr_screen_https = qr_for_url(&options.screen_url_https);
    let qr_screen_http = qr_for_url(&options.screen_url_http);
    let qr_keyboard_https = qr_for_url(&options.keyboard_url_https);
    let qr_keyboard_http = qr_for_url(&options.keyboard_url_http);
    let connected_clients = command_ws::online_client_count();
    let countdown = if options.auto_hide { Some(3) } else { None };
    let theme_mode = load_theme_mode();
    let (theme, dark_theme) = resolve_theme(theme_mode);
    let (pref_http_port, pref_https_port) = command_ws::load_port_config();
    let start_hidden = options.start_hidden;
    STATE
        .set(Mutex::new(AppState {
            scale,
            screen_url_https: options.screen_url_https,
            screen_url_http: options.screen_url_http,
            keyboard_url_https: options.keyboard_url_https,
            keyboard_url_http: options.keyboard_url_http,
            http_port: options.http_port,
            https_port: options.https_port,
            exe_path: options.exe_path,
            autostart: options.autostart,
            admin_autostart: options.admin_autostart,
            silent_autostart: options.silent_autostart,
            autostart_menu_open: false,
            autostart_menu_anim: 0.0,
            autostart_loading: false,
            autostart_loading_tick: 0,
            autostart_loading_text: "",
            autostart_pending: AutostartPending::None,
            countdown,
            hot: Hot::None,
            message: options.startup_warning,
            notice: None,
            notice_anim: 0.0,
            notice_visible: false,
            notice_ticks: 0,
            notice_generation: 0,
            service_error: options.service_error,
            qr_screen_https,
            qr_screen_http,
            qr_keyboard_https,
            qr_keyboard_http,
            qr_mode: QrMode::Screen,
            protocol: ProtocolMode::Https,
            tab_anim: 0.0,
            protocol_anim: 0.0,
            theme_mode,
            theme,
            cert_trusted: command_ws::is_ca_trusted(),
            settings_open: false,
            settings_error: None,
            pref_http_port,
            pref_https_port,
            edit_http_port: String::new(),
            edit_https_port: String::new(),
            port_focus: None,
            port_replace: false,
            access_enabled,
            access_pin: access_pin.clone(),
            access_random,
            edit_access_enabled: access_enabled,
            edit_access_random: access_random,
            edit_access_pin: access_pin,
            access_mode_anim: if access_random { 0.0 } else { 1.0 },
            connected_clients,
            theme_x: -1.0,
            theme_target_x: -1.0,
            copy_pin_x: 0.0,
            copy_pin_w: 0.0,
        }))
        .map_err(|_| "界面状态重复初始化".to_string())?;

    unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| format!("获取模块句柄失败: {}", e))?;
        let icon = load_app_icon();
        let hicon = match icon {
            Some(icon) => icon,
            None => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        };
        let tray_icon = load_tray_icon().unwrap_or(hicon);
        let class_name = wide(WINDOW_CLASS_NAME);
        let window_title = wide("Web KeyBoard");
        let cursor = LoadCursorW(None, IDC_ARROW).map_err(|e| format!("加载光标失败: {}", e))?;
        let wc = WNDCLASSW {
            style: windows::Win32::UI::WindowsAndMessaging::CS_HREDRAW
                | windows::Win32::UI::WindowsAndMessaging::CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: windows::Win32::Foundation::HINSTANCE(instance.0),
            hIcon: hicon,
            hCursor: cursor,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
        };
        RegisterClassW(&wc);

        let style = WS_POPUP;
        let ex_style = WS_EX_APPWINDOW;
        let window_w = (LOGICAL_WIDTH * scale).round() as i32;
        let window_h = (LOGICAL_HEIGHT * scale).round() as i32;
        let screen_w = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN);
        let screen_h = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN);
        let x = ((screen_w - window_w) / 2).max(0);
        let y = ((screen_h - window_h) / 2).max(0);
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(window_title.as_ptr()),
            style,
            x,
            y,
            window_w,
            window_h,
            None,
            None,
            Some(windows::Win32::Foundation::HINSTANCE(instance.0)),
            None,
        )
        .map_err(|e| format!("创建窗口失败: {}", e))?;
        MAIN_HWND.store(hwnd.0 as isize, AtomicOrdering::Relaxed);
        start_network_watch();
        if CLIENT_EVENT
            .lock()
            .map(|mut guard| guard.take().is_some())
            .unwrap_or(false)
        {
            let _ = PostMessageW(Some(hwnd), WM_CLIENT_EVENT, WPARAM(0), LPARAM(0));
        }

        if !hicon.is_invalid() {
            let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
                Some(WPARAM(windows::Win32::UI::WindowsAndMessaging::ICON_BIG as usize)),
                Some(LPARAM(hicon.0 as isize)),
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::WM_SETICON,
                Some(WPARAM(windows::Win32::UI::WindowsAndMessaging::ICON_SMALL as usize)),
                Some(LPARAM(hicon.0 as isize)),
            );
        }

        setup_backdrop(hwnd, dark_theme);

        TRAY_HICON.store(tray_icon.0 as isize, AtomicOrdering::Relaxed);
        ensure_tray_icon(hwnd);
        if start_hidden {
            // 静默自启：窗口保持隐藏，只驻留托盘并收缩工作集
            crate::utils::trim_working_set();
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);
            if countdown.is_some() {
                SetTimer(Some(hwnd), TIMER_COUNTDOWN, 1000, None);
            }
        }

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{
        CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HGDIOBJ,
    };

    /// 离屏绘制检查，确认 GDI+ 场景、二维码、两套磨砂主题与透明通道都能正常落像素
    #[test]
    fn render_scene_offscreen() {
        unsafe {
            assert!(init_gdiplus().is_ok());
            assert!(load_app_icon().is_some(), "应用图标生成失败");
            assert!(load_tray_icon().is_some(), "托盘图标生成失败");
            let width = 860i32;
            let height = 600i32;
            let screen_dc = GetDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(
                Some(screen_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )
            .expect("CreateDIBSection failed");
            ReleaseDC(None, screen_dc);
            let screen_https = "https://192.168.1.100:8767/screen_stream".to_string();
            let screen_http = "http://192.168.1.100:8766/screen_stream".to_string();
            let keyboard_https = "https://192.168.1.100:8767/keyboard".to_string();
            let keyboard_http = "http://192.168.1.100:8766/keyboard".to_string();
            let qr_screen_https = build_qr(&screen_https);
            let qr_screen_http = build_qr(&screen_http);
            let qr_keyboard_https = build_qr(&keyboard_https);
            let qr_keyboard_http = build_qr(&keyboard_http);
            assert!(
                qr_screen_https.is_some()
                    && qr_screen_http.is_some()
                    && qr_keyboard_https.is_some()
                    && qr_keyboard_http.is_some()
            );
            let mut state = AppState {
                scale: 1.0,
                screen_url_https: screen_https,
                screen_url_http: screen_http,
                keyboard_url_https: keyboard_https,
                keyboard_url_http: keyboard_http,
                http_port: 8766,
                https_port: 8767,
                exe_path: String::new(),
                autostart: true,
                admin_autostart: false,
                silent_autostart: false,
                autostart_menu_open: false,
                autostart_menu_anim: 0.0,
                autostart_loading: false,
                autostart_loading_tick: 0,
                autostart_loading_text: "",
                autostart_pending: AutostartPending::None,
                countdown: Some(3),
                hot: Hot::Link,
                message: None,
                notice: None,
                notice_anim: 0.0,
                notice_visible: false,
                notice_ticks: 0,
                notice_generation: 0,
                service_error: None,
                qr_screen_https,
                qr_screen_http,
                qr_keyboard_https,
                qr_keyboard_http,
                qr_mode: QrMode::Screen,
                protocol: ProtocolMode::Https,
                tab_anim: 0.0,
                protocol_anim: 0.0,
                theme_mode: ThemeMode::Light,
                theme: LIGHT_THEME,
                cert_trusted: false,
                settings_open: false,
                settings_error: None,
                pref_http_port: 8765,
                pref_https_port: 8766,
                edit_http_port: String::new(),
                edit_https_port: String::new(),
                port_focus: None,
                port_replace: false,
                access_enabled: true,
                access_pin: "123456".to_string(),
                access_random: true,
                edit_access_enabled: true,
                edit_access_random: true,
                edit_access_pin: "123456".to_string(),
                access_mode_anim: 0.0,
                connected_clients: 0,
                theme_x: -1.0,
                theme_target_x: -1.0,
                copy_pin_x: 0.0,
                copy_pin_w: 0.0,
            };

            let draw = |state: &mut AppState| {
                std::ptr::write_bytes(bits as *mut u8, 0, (width * height * 4) as usize);
                let mut gp_bitmap: *mut GpBitmap = null_mut();
                assert_eq!(
                    GdipCreateBitmapFromScan0(
                        width,
                        height,
                        width * 4,
                        PIXEL_FORMAT_32BPP_PARGB,
                        Some(bits as *const u8),
                        &mut gp_bitmap,
                    ),
                    Status(0)
                );
                let mut graphics: *mut GpGraphics = null_mut();
                assert_eq!(
                    GdipGetImageGraphicsContext(gp_bitmap as *mut GpImage, &mut graphics),
                    Status(0)
                );
                draw_scene(graphics, width, height, state);
                let _ = GdipDisposeImage(gp_bitmap as *mut GpImage);
                let _ = GdiFlush();
            };

            draw(&mut state);
            let pixels = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
            let pixel = |x: i32, y: i32| -> (u8, u8, u8, u8) {
                let index = ((y * width + x) * 4) as usize;
                (
                    pixels[index + 2],
                    pixels[index + 1],
                    pixels[index],
                    pixels[index + 3],
                )
            };
            let bg = pixel(5, 5);
            assert!(bg.3 >= 150 && bg.3 < 210, "浅色玻璃透明度异常: {:?}", bg);
            assert_eq!(pixel(815, 400), bg, "居中卡片背景应已移除");
            let white = pixel(80, 200);
            assert_eq!(white, (255, 255, 255, 255), "二维码白底异常");
            let primary = pixel(156, 478);
            assert_eq!(primary, (43, 43, 43, 255), "浅色主按钮应为 highlight");
            let danger = pixel(554, 478);
            assert!(
                danger.3 > 160 && danger.0 > danger.1 && danger.1 > danger.2,
                "浅色危险按钮异常: {:?}",
                danger
            );
            let mut dark_modules = 0;
            for y in 165..370 {
                for x in 80..280 {
                    let p = pixel(x, y);
                    if p.0 < 80 && p.1 < 80 && p.2 < 80 && p.3 > 200 {
                        dark_modules += 1;
                    }
                }
            }
            assert!(dark_modules > 100, "二维码未落像素: {}", dark_modules);
            let mut title_pixels = 0;
            for y in 20..62 {
                for x in 112..380 {
                    let p = pixel(x, y);
                    if p.3 > 200 && p.0 < 160 {
                        title_pixels += 1;
                    }
                }
            }
            assert!(title_pixels > 80, "浅色标题文字未落像素: {}", title_pixels);

            state.theme_mode = ThemeMode::Dark;
            state.theme = DARK_THEME;
            draw(&mut state);
            let bg_dark = pixel(5, 5);
            assert!(bg_dark.3 >= 150 && bg_dark.3 < 210, "深色玻璃透明度异常: {:?}", bg_dark);
            assert_eq!(pixel(815, 400), bg_dark, "深色居中卡片背景应已移除");
            assert_eq!(pixel(80, 200), (0, 0, 0, 255), "深色二维码黑底异常");
            let mut light_modules = 0;
            for y in 165..370 {
                for x in 80..280 {
                    let p = pixel(x, y);
                    if p.0 > 200 && p.1 > 200 && p.2 > 200 && p.3 > 200 {
                        light_modules += 1;
                    }
                }
            }
            assert!(
                light_modules > 100,
                "深色二维码白色方块未落像素: {}",
                light_modules
            );
            let primary_dark = pixel(156, 478);
            assert_eq!(
                primary_dark,
                (232, 232, 232, 255),
                "深色主按钮应为 highlight"
            );
            let danger_dark = pixel(554, 478);
            assert!(
                danger_dark.3 > 160 && danger_dark.0 > danger_dark.1,
                "深色危险按钮异常: {:?}",
                danger_dark
            );
            let mut title_dark = 0;
            for y in 20..62 {
                for x in 112..380 {
                    let p = pixel(x, y);
                    if p.3 > 200 && (p.0 > 120 || p.1 > 120) {
                        title_dark += 1;
                    }
                }
            }
            assert!(title_dark > 80, "深色标题文字未落像素: {}", title_dark);
            state.settings_open = true;
            state.edit_http_port = "8765".to_string();
            state.edit_https_port = "8766".to_string();
            draw(&mut state);
            let panel = pixel(500, 200);
            assert!(panel.3 > 200 && panel.0 < 80, "端口设置弹窗未绘制: {:?}", panel);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
    }

    /// 本机预览地址改写需保留端口与路径，HTTPS/HTTP 均适用
    #[test]
    fn local_preview_url_keeps_port() {
        assert_eq!(
            local_preview_url("http://192.168.137.1:8765/screen_stream"),
            "http://127.0.0.1:8765/screen_stream"
        );
        assert_eq!(
            local_preview_url("https://10.127.144.65:8766/keyboard"),
            "https://127.0.0.1:8766/keyboard"
        );
        assert_eq!(
            local_preview_url("http://192.168.1.2/screen_stream"),
            "http://127.0.0.1/screen_stream"
        );
        assert_eq!(local_preview_url("not-a-url"), "not-a-url");
    }
}
