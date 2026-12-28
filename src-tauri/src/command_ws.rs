mod keyboard;

use std::collections::HashMap;
use std::net::IpAddr;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Extension, Json, Query,
    },
    http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode, Uri},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Router,
};
use enigo::*;
use futures_util::{stream::SplitSink, SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Semaphore};

use crate::capture::FastCapture;
use crate::h264_stream::{self, H264Config, H264Frame};
use crate::input;
use crate::screen_stream::{self, FrameData, StreamConfig};
use crate::utils::string_to_key;

/// 隐藏子进程控制台窗口的标志
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// HTTP 服务实际监听端口，0 表示尚未启动
static SERVER_PORT: AtomicU16 = AtomicU16::new(0);
/// HTTPS 服务实际监听端口，0 表示尚未启动
static HTTPS_PORT: AtomicU16 = AtomicU16::new(0);
/// 本地根 CA 证书 DER
static CA_CERT_DER: OnceLock<Vec<u8>> = OnceLock::new();
/// 本地根 CA 证书文件路径
static CA_CERT_PATH: OnceLock<PathBuf> = OnceLock::new();
/// 当前 HTTPS TLS 接受器（IP 变化后热替换证书）
static HTTPS_ACCEPTOR: OnceLock<RwLock<Option<tokio_rustls::TlsAcceptor>>> = OnceLock::new();
/// 当前服务器证书覆盖的 SAN 列表
static CERT_NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// 在线控制端统计（按来源 IP 去重）
static ONLINE_CLIENTS: OnceLock<Mutex<HashMap<IpAddr, u32>>> = OnceLock::new();

/// 获取在线控制端去重映射
/// @returns {&'static Mutex<HashMap<IpAddr, u32>>} IP 到连接数的映射
fn client_map() -> &'static Mutex<HashMap<IpAddr, u32>> {
    ONLINE_CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 当前在线控制端数量（按 IP 去重）
/// @returns {u32} 在线数量
pub fn online_client_count() -> u32 {
    client_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len() as u32
}

/// WebSocket 客户端在线状态守卫
struct ClientConnectionGuard {
    ip: IpAddr,
}

impl ClientConnectionGuard {
    /// 登记连接，新 IP 首次连接时通知原生界面
    /// @param {IpAddr} ip 客户端地址
    /// @param {bool} is_local 是否本机回环
    /// @returns {ClientConnectionGuard} 连接守卫
    fn register(ip: IpAddr, is_local: bool) -> Self {
        let added = {
            let mut map = client_map().lock().unwrap_or_else(|e| e.into_inner());
            let entry = map.entry(ip).or_insert(0);
            *entry = entry.saturating_add(1);
            if *entry == 1 {
                Some(map.len() as u32)
            } else {
                None
            }
        };
        if let Some(total) = added {
            let peer = if is_local {
                "本机预览".to_string()
            } else {
                ip.to_string()
            };
            crate::logging::info(&format!("控制端接入: {}（在线 {} 台）", peer, total));
            crate::native_ui::notify_clients_changed(total, true, &peer);
        }
        Self { ip }
    }
}

impl Drop for ClientConnectionGuard {
    /// 连接断开时更新在线数量
    fn drop(&mut self) {
        let removed = {
            let mut map = client_map().lock().unwrap_or_else(|e| e.into_inner());
            let mut removed = None;
            if let Some(count) = map.get_mut(&self.ip) {
                if *count <= 1 {
                    map.remove(&self.ip);
                    removed = Some(map.len() as u32);
                } else {
                    *count -= 1;
                }
            }
            removed
        };
        if let Some(total) = removed {
            crate::logging::info(&format!(
                "控制端断开: {}（在线 {} 台）",
                self.ip, total
            ));
            crate::native_ui::notify_clients_changed(total, false, "");
        }
    }
}

/// Web 服务端口信息
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPorts {
    pub http_port: u16,
    pub https_port: u16,
}

/// 默认 HTTP 端口
pub const DEFAULT_HTTP_PORT: u16 = 8765;
/// 默认 HTTPS 端口
pub const DEFAULT_HTTPS_PORT: u16 = 8766;
/// HTTPS 访问会话 Cookie 名称
const ACCESS_COOKIE: &str = "kb_access";
/// HTTP 访问会话 Cookie 名称（与 HTTPS 的 Secure Cookie 分开，避免 HTTP 无法覆盖 HTTPS 同名 Cookie）
const ACCESS_COOKIE_HTTP: &str = "kb_access_http";
/// 免访问码的公共路径（其余接口与控制页均需访问码）
const PUBLIC_PATHS: [&str; 5] = [
    "/",
    "/auth",
    "/cert.cer",
    "/assets/app.js",
    "/assets/app.css",
];

/// 判断请求路径是否为公共资源
/// @param {&str} path 请求路径
/// @returns {bool} 是否无需访问码
fn is_public_path(path: &str) -> bool {
    PUBLIC_PATHS.contains(&path)
}

/// 判断请求路径是否为需要访问码的页面
/// @param {&str} path 请求路径
/// @returns {bool} 是否为控制端页面
fn is_app_page(path: &str) -> bool {
    matches!(path, "/screen_stream" | "/keyboard" | "/cmd" | "/processes")
}

/// 访问控制配置
#[derive(Clone)]
struct AccessConfig {
    enabled: bool,
    pin: String,
    random_mode: bool,
}

static ACCESS_CONFIG: OnceLock<Mutex<AccessConfig>> = OnceLock::new();

/// 访问会话 Cookie 有效期（秒）
const ACCESS_SESSION_TTL_SECS: u64 = 12 * 3600;
/// 连续错误多少次后开始锁定访问码输入
const AUTH_FAIL_LIMIT: u32 = 5;
/// 登录失败记录保留时间
const AUTH_FAIL_WINDOW: Duration = Duration::from_secs(15 * 60);
/// 访问码输入最长锁定时长（秒）
const AUTH_LOCK_MAX_SECS: u64 = 300;
/// 截图接口最短调用间隔
const SCREENSHOT_MIN_INTERVAL: Duration = Duration::from_secs(1);
/// 单个连接允许同时执行的 CMD 命令上限
const MAX_CONCURRENT_COMMANDS: usize = 2;

/// 全局只读采集模式开关（开启后仅允许观看视频流）
static READ_ONLY: AtomicBool = AtomicBool::new(false);
/// 只读模式广播客户端表
static READ_ONLY_CLIENTS: OnceLock<Mutex<HashMap<u64, mpsc::UnboundedSender<WriterCmd>>>> =
    OnceLock::new();
/// WebSocket 客户端自增 ID
static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

/// 获取只读模式客户端表
/// @returns {&'static Mutex<HashMap<u64, mpsc::UnboundedSender<WriterCmd>>>} 客户端发送端映射
fn read_only_clients() -> &'static Mutex<HashMap<u64, mpsc::UnboundedSender<WriterCmd>>> {
    READ_ONLY_CLIENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 查询当前是否处于只读采集模式
/// @returns {bool} 是否只读
pub fn read_only_snapshot() -> bool {
    READ_ONLY.load(Ordering::Relaxed)
}

/// 切换只读采集模式并广播给所有在线客户端
/// @param {bool} enabled 是否开启只读
/// @returns {bool} 切换后的模式
fn set_read_only_mode(enabled: bool) -> bool {
    let previous = READ_ONLY.swap(enabled, Ordering::Relaxed);
    if previous != enabled {
        if enabled {
            input::release_all();
        }
        let message = json!({"type": "read_only", "readOnly": enabled}).to_string();
        let clients = read_only_clients()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for tx in clients.values() {
            let _ = tx.send(WriterCmd::Text(message.clone()));
        }
        crate::logging::info(&format!("只读采集模式: {}", if enabled { "开启" } else { "关闭" }));
    }
    enabled
}

/// 判断 HTTP 路径是否属于控制类接口
/// @param {&str} path 请求路径
/// @param {&Method} method 请求方法
/// @returns {bool} 只读模式下是否应拒绝
fn is_control_route(path: &str, method: &Method) -> bool {
    matches!(
        path,
        "/mouse_click"
            | "/lock_screen"
            | "/screen_shot"
            | "/shutdown"
            | "/cancel_shutdown"
            | "/start_stream_server"
            | "/stop_stream_server"
    ) || (path == "/keyboard" && method == Method::POST)
}

/// 已登录访问会话：Token 到过期时间
static ACCESS_SESSIONS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
/// 各来源 IP 的访问码失败状态
static AUTH_ATTEMPTS: OnceLock<Mutex<HashMap<IpAddr, AuthAttempt>>> = OnceLock::new();
/// 上次截图时间
static LAST_SCREENSHOT_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

/// 单个来源 IP 的访问码失败状态
struct AuthAttempt {
    failures: u32,
    locked_until: Instant,
    last_failure: Instant
}

/// 获取访问会话表
/// @returns {&'static Mutex<HashMap<String, Instant>>} 会话表
fn access_sessions() -> &'static Mutex<HashMap<String, Instant>> {
    ACCESS_SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 获取访问码失败状态表
/// @returns {&'static Mutex<HashMap<IpAddr, AuthAttempt>>} 失败状态表
fn auth_attempts() -> &'static Mutex<HashMap<IpAddr, AuthAttempt>> {
    AUTH_ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 使用系统密码学随机源填充字节缓冲
/// @param {&mut [u8]} bytes 目标缓冲区
/// @returns {bool} 是否成功
fn fill_secure_random(bytes: &mut [u8]) -> bool {
    use windows::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG
    };
    unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).is_ok() }
}

/// 生成随机会话令牌
/// @returns {Option<String>} 十六进制令牌；系统随机源失败返回 None
fn generate_session_token() -> Option<String> {
    let mut bytes = [0u8; 32];
    if !fill_secure_random(&mut bytes) {
        return None;
    }
    Some(bytes.iter().map(|byte| format!("{:02x}", byte)).collect())
}

/// 创建新的访问会话令牌
/// @returns {Option<String>} 会话令牌；随机源失败返回 None
fn issue_access_session() -> Option<String> {
    let token = generate_session_token()?;
    let now = Instant::now();
    let mut sessions = access_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    sessions.retain(|_, expires| *expires > now);
    sessions.insert(
        token.clone(),
        now + Duration::from_secs(ACCESS_SESSION_TTL_SECS)
    );
    Some(token)
}

/// 校验访问会话令牌是否有效
/// @param {&str} token Cookie 中的会话令牌
/// @returns {bool} 是否有效
fn access_session_valid(token: &str) -> bool {
    if token.is_empty() || token.len() > 128 {
        return false;
    }
    let now = Instant::now();
    let mut sessions = access_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    sessions.retain(|_, expires| *expires > now);
    sessions.contains_key(token)
}

/// 清空全部访问会话，使旧 Cookie 立即失效
fn clear_access_sessions() {
    access_sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// 按请求协议选择访问会话 Cookie 名称
/// @param {bool} secure 是否为 HTTPS 请求
/// @returns {&'static str} Cookie 名称
fn access_cookie_name(secure: bool) -> &'static str {
    if secure {
        ACCESS_COOKIE
    } else {
        ACCESS_COOKIE_HTTP
    }
}

/// 构造访问会话 Cookie 响应头
/// @param {&str} token 会话令牌
/// @param {bool} secure 是否为 HTTPS 响应
/// @returns {String} Set-Cookie 值
fn access_cookie_header(token: &str, secure: bool) -> String {
    let mut value = format!(
        "{}={}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax",
        access_cookie_name(secure),
        token,
        ACCESS_SESSION_TTL_SECS
    );
    if secure {
        value.push_str("; Secure");
    }
    value
}

/// 标记当前请求由 HTTP 还是 HTTPS 监听器接收，避免信任可伪造的 Host 头
#[derive(Clone, Copy)]
struct RequestScheme(bool);

/// 写入协议标记后进入同源中间件
/// @param {bool} secure 是否来自 HTTPS 监听器
async fn origin_middleware_with_scheme<B>(
    mut req: Request<B>,
    next: Next<B>,
    secure: bool,
) -> Response {
    req.extensions_mut().insert(RequestScheme(secure));
    origin_middleware(req, next).await
}

/// HTTP 监听器使用的同源中间件
async fn origin_middleware_http<B>(req: Request<B>, next: Next<B>) -> Response {
    origin_middleware_with_scheme(req, next, false).await
}

/// HTTPS 监听器使用的同源中间件
async fn origin_middleware_https<B>(req: Request<B>, next: Next<B>) -> Response {
    origin_middleware_with_scheme(req, next, true).await
}

/// 查询来源 IP 剩余的访问码锁定时间
/// @param {IpAddr} ip 客户端地址
/// @returns {Option<u64>} 剩余秒数
fn auth_lock_remaining(ip: IpAddr) -> Option<u64> {
    let now = Instant::now();
    let mut attempts = auth_attempts()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    attempts.retain(|_, item| now.saturating_duration_since(item.last_failure) < AUTH_FAIL_WINDOW);
    let item = attempts.get(&ip)?;
    if item.locked_until > now {
        Some((item.locked_until - now).as_secs().max(1))
    } else {
        None
    }
}

/// 记录一次访问码错误，按失败次数指数退避锁定
/// @param {IpAddr} ip 客户端地址
/// @returns {Option<u64>} 本次触发锁定时的秒数
fn auth_record_failure(ip: IpAddr) -> Option<u64> {
    let now = Instant::now();
    let mut attempts = auth_attempts()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    attempts.retain(|_, item| now.saturating_duration_since(item.last_failure) < AUTH_FAIL_WINDOW);
    let entry = attempts.entry(ip).or_insert(AuthAttempt {
        failures: 0,
        locked_until: now,
        last_failure: now
    });
    entry.failures = entry.failures.saturating_add(1);
    entry.last_failure = now;
    if entry.failures < AUTH_FAIL_LIMIT {
        return None;
    }
    let steps = entry.failures - AUTH_FAIL_LIMIT;
    let factor = 1u64.checked_shl(steps.min(4)).unwrap_or(16);
    let seconds = (30 * factor).min(AUTH_LOCK_MAX_SECS);
    entry.locked_until = now + Duration::from_secs(seconds);
    Some(seconds)
}

/// 登录成功后清除来源 IP 的失败记录
/// @param {IpAddr} ip 客户端地址
fn auth_record_success(ip: IpAddr) {
    auth_attempts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&ip);
}

/// 使用系统密码学随机源生成 6 位访问码
/// @returns {Option<String>} 6 位数字访问码；随机源失败返回 None
fn generate_access_pin() -> Option<String> {
    const RANGE: u32 = 900_000;
    const LIMIT: u32 = u32::MAX - (u32::MAX % RANGE);
    for _ in 0..16 {
        let mut bytes = [0u8; 4];
        if !fill_secure_random(&mut bytes) {
            return None;
        }
        let value = u32::from_le_bytes(bytes);
        if value < LIMIT {
            return Some((100_000 + value % RANGE).to_string());
        }
    }
    None
}

/// 生成一个新的 6 位随机访问码
/// @returns {String} 6 位数字访问码；随机源异常时返回空字符串供上层校验拦截
pub fn random_access_pin() -> String {
    match generate_access_pin() {
        Some(pin) => pin,
        None => {
            crate::logging::error("生成随机访问码失败：系统随机源不可用");
            String::new()
        }
    }
}

/// 校验访问码格式（6 位数字）
/// @param {&str} pin 待校验访问码
/// @returns {bool} 是否合法
pub fn valid_access_pin(pin: &str) -> bool {
    pin.len() == 6 && pin.bytes().all(|b| b.is_ascii_digit())
}

/// 从注册表读取访问控制配置，缺失时生成并保存访问码
/// @returns {AccessConfig} 访问控制配置
fn load_access_config() -> AccessConfig {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let mut enabled = true;
    let mut random_mode = true;
    let mut pin = String::new();
    if let Ok(key) = hkcu.open_subkey(r"Software\WebKeyBoard") {
        if let Ok(value) = key.get_value::<u32, _>("AccessEnabled") {
            enabled = value != 0;
        }
        if let Ok(value) = key.get_value::<String, _>("AccessPinMode") {
            random_mode = value != "manual";
        }
        if let Ok(value) = key.get_value::<String, _>("AccessPin") {
            if valid_access_pin(&value) {
                pin = value;
            }
        }
    }
    if pin.is_empty() {
        match generate_access_pin() {
            Some(generated) => pin = generated,
            None => crate::logging::error("初始化访问码失败：系统随机源不可用"),
        }
    }
    let config = AccessConfig {
        enabled,
        pin,
        random_mode,
    };
    let _ = persist_access_config(&config);
    config
}

/// 写入访问控制配置到当前用户注册表
/// @param {&AccessConfig} config 访问控制配置
/// @returns {Result<(), String>} 保存结果
fn persist_access_config(config: &AccessConfig) -> Result<(), String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(r"Software\WebKeyBoard")
        .map_err(|e| format!("打开设置注册表失败: {}", e))?;
    key.set_value(
        "AccessEnabled",
        &(if config.enabled { 1u32 } else { 0u32 }),
    )
    .map_err(|e| format!("保存访问控制开关失败: {}", e))?;
    key.set_value("AccessPin", &config.pin)
        .map_err(|e| format!("保存访问码失败: {}", e))?;
    key.set_value(
        "AccessPinMode",
        &(if config.random_mode {
            "random".to_string()
        } else {
            "manual".to_string()
        }),
    )
    .map_err(|e| format!("保存访问码模式失败: {}", e))?;
    Ok(())
}

/// 获取访问控制配置内存缓存
/// @returns {&'static Mutex<AccessConfig>} 访问控制配置锁
fn access_config() -> &'static Mutex<AccessConfig> {
    ACCESS_CONFIG.get_or_init(|| Mutex::new(load_access_config()))
}

/// 读取当前访问控制状态
/// @returns {(bool, String, bool)} 是否启用、访问码、是否随机模式
pub fn access_snapshot() -> (bool, String, bool) {
    let guard = access_config()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    (guard.enabled, guard.pin.clone(), guard.random_mode)
}

/// 保存访问控制完整配置并持久化
/// @param {bool} enabled 是否启用
/// @param {bool} random_mode 是否随机模式
/// @param {&str} pin 6 位访问码
/// @returns {Result<(), String>} 保存结果
pub fn save_access_config(enabled: bool, random_mode: bool, pin: &str) -> Result<(), String> {
    let pin = pin.trim();
    if !valid_access_pin(pin) {
        return Err("访问码需为 6 位数字".to_string());
    }
    let next = AccessConfig {
        enabled,
        pin: pin.to_string(),
        random_mode,
    };
    let mut guard = access_config()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    persist_access_config(&next)?;
    *guard = next;
    // 访问码或访问控制配置变更后，旧会话 Cookie 立即失效
    clear_access_sessions();
    Ok(())
}

/// 为控制端地址附加当前访问码参数
/// @param {&str} url 原始访问地址
/// @returns {String} 附带访问码的访问地址
pub fn append_access_key(url: &str) -> String {
    let (enabled, pin, _) = access_snapshot();
    if !enabled || url.is_empty() {
        return url.to_string();
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{}{}k={}", url, separator, pin)
}

/// 根据局域网 IP 与端口构造屏幕 / 键盘访问地址
/// @param {&str} ip 局域网 IP
/// @param {u16} http_port HTTP 端口，0 表示未启用
/// @param {u16} https_port HTTPS 端口，0 表示未启用
/// @returns {(String, String, String, String)} 屏幕 HTTPS、屏幕 HTTP、键盘 HTTPS、键盘 HTTP
pub fn build_access_urls(
    ip: &str,
    http_port: u16,
    https_port: u16,
) -> (String, String, String, String) {
    if http_port == 0 && https_port == 0 {
        return (String::new(), String::new(), String::new(), String::new());
    }
    let http_base = format!("http://{}:{}", ip, http_port);
    let https_base = if https_port != 0 {
        format!("https://{}:{}", ip, https_port)
    } else {
        http_base.clone()
    };
    (
        format!("{}/screen_stream", https_base),
        format!("{}/screen_stream", http_base),
        format!("{}/keyboard", https_base),
        format!("{}/keyboard", http_base),
    )
}

/// 读取已保存的端口配置，非法或缺失时使用默认值
/// @returns {(u16, u16)} HTTP 与 HTTPS 端口
pub fn load_port_config() -> (u16, u16) {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey(r"Software\WebKeyBoard") else {
        return (DEFAULT_HTTP_PORT, DEFAULT_HTTPS_PORT);
    };
    let http = key
        .get_value::<u32, _>("HttpPort")
        .ok()
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| *value >= 1024)
        .unwrap_or(DEFAULT_HTTP_PORT);
    let https = key
        .get_value::<u32, _>("HttpsPort")
        .ok()
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| *value >= 1024)
        .unwrap_or(DEFAULT_HTTPS_PORT);
    if http == https {
        (http, DEFAULT_HTTPS_PORT)
    } else {
        (http, https)
    }
}

/// 保存端口配置到当前用户注册表
/// @param {u16} http HTTP 端口
/// @param {u16} https HTTPS 端口
/// @returns {Result<(), String>} 保存结果
pub fn save_port_config(http: u16, https: u16) -> Result<(), String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    if http < 1024 || https < 1024 {
        return Err("端口范围需在 1024 - 65535 之间".to_string());
    }
    if http == https {
        return Err("HTTP 与 HTTPS 端口不能相同".to_string());
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(r"Software\WebKeyBoard")
        .map_err(|e| format!("打开设置注册表失败: {}", e))?;
    key.set_value("HttpPort", &(http as u32))
        .map_err(|e| format!("保存 HTTP 端口失败: {}", e))?;
    key.set_value("HttpsPort", &(https as u32))
        .map_err(|e| format!("保存 HTTPS 端口失败: {}", e))?;
    Ok(())
}

/// 获取 HTTP 服务实际监听端口
/// @returns {u16} 实际端口，未启动时返回默认 8765
pub fn server_port() -> u16 {
    match SERVER_PORT.load(Ordering::Relaxed) {
        0 => 8765,
        port => port,
    }
}

/// 获取 HTTPS 服务实际监听端口
/// @returns {u16} 实际端口，未启动时返回默认 8766
pub fn https_port() -> u16 {
    match HTTPS_PORT.load(Ordering::Relaxed) {
        0 => 8766,
        port => port,
    }
}

/// 构建 HTTP/HTTPS 共用的路由
/// @param {bool} https 是否为 HTTPS 监听器
/// @returns {Router} Axum 路由
fn build_router_with_scheme(https: bool) -> Router {
    let router = Router::new()
        .route("/", get(root))
        .route("/screen_stream", get(get_spa))
        .route("/keyboard", get(get_keyboard).post(post_keyboard))
        .route("/cmd", get(get_spa))
        .route("/processes", get(get_spa))
        .route("/assets/app.js", get(get_app_js))
        .route("/assets/app.css", get(get_app_css))
        .route("/mouse_click", post(post_mouse_click))
        .route("/lock_screen", get(get_lock_screen).post(post_lock_screen))
        .route("/screen_shot", get(get_screen_shot))
        .route("/start_stream_server", get(start_stream_server))
        .route("/stop_stream_server", get(stop_stream_server))
        .route("/stream_heartbeat", get(stream_heartbeat))
        .route("/stream_stats", get(get_stream_stats))
        .route("/shutdown", get(get_shutdown).post(post_shutdown))
        .route("/cancel_shutdown", get(get_cancel_shutdown).post(post_cancel_shutdown))
        .route("/cert.cer", get(get_ca_cert))
        .route("/auth", get(auth_handler))
        .route("/ws", get(ws_handler));
    if https {
        router.layer(middleware::from_fn(origin_middleware_https))
    } else {
        router.layer(middleware::from_fn(origin_middleware_http))
    }
}

/// 构建默认 HTTP 路由（测试与 HTTP 监听器使用）
/// @returns {Router} Axum 路由
fn build_router() -> Router {
    build_router_with_scheme(false)
}

/// 启动 HTTP 与 HTTPS Web 服务并返回实际端口
/// @returns {Result<ServerPorts, String>} 成功返回端口信息
pub async fn web_server() -> Result<ServerPorts, String> {
    let existing = SERVER_PORT.load(Ordering::Relaxed);
    if existing != 0 {
        return Ok(ServerPorts {
            http_port: existing,
            https_port: https_port(),
        });
    }

    let (prefer_http, prefer_https) = load_port_config();
    let ((listener, port), (https_listener, https_listen_port)) =
        bind_http_and_https(prefer_http, prefer_https)?;
    let server = axum::Server::from_tcp(listener)
        .map_err(|e| format!("初始化 Web 服务失败: {}", e))?;
    SERVER_PORT.store(port, Ordering::Relaxed);
    HTTPS_PORT.store(https_listen_port, Ordering::Relaxed);
    println!("HTTP 服务已启动，监听 0.0.0.0:{}", port);

    let http_app = build_router();
    tokio::spawn(async move {
        if let Err(e) = server
            .serve(http_app.into_make_service_with_connect_info::<std::net::SocketAddr>())
            .await
        {
            eprintln!("HTTP 服务异常退出: {}", e);
        }
    });

    match start_https_server(https_listener, https_listen_port) {
        Ok(()) => println!("HTTPS 服务已启动，监听 0.0.0.0:{}", https_listen_port),
        Err(e) => {
            eprintln!("HTTPS 服务启动失败: {}", e);
            crate::logging::warn(&format!("HTTPS 服务启动失败: {}", e));
        }
    }

    Ok(ServerPorts {
        http_port: port,
        https_port: https_listen_port,
    })
}

/// 返回本地 CA 证书 DER 的下载响应
/// @returns {Result<Response, String>} 证书文件响应
async fn get_ca_cert() -> Result<Response, String> {
    let der = CA_CERT_DER
        .get()
        .ok_or_else(|| "HTTPS 证书尚未生成".to_string())?
        .clone();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-x509-ca-cert"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"KeyBoard-CA.cer\""),
    );
    Ok((headers, Bytes::from(der)).into_response())
}

/// 检测本地 CA 证书是否已安装到当前用户受信任根存储
/// @returns {bool} 已信任返回 true
pub fn is_ca_trusted() -> bool {
    let Some(der) = CA_CERT_DER.get() else {
        return false;
    };
    use windows::Win32::Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertOpenStore, CERT_CONTEXT,
        CERT_OPEN_STORE_FLAGS, CERT_QUERY_ENCODING_TYPE, CERT_STORE_PROV_SYSTEM_W,
        CERT_SYSTEM_STORE_CURRENT_USER,
    };
    let store_name: Vec<u16> = "Root\0".encode_utf16().collect();
    unsafe {
        let Ok(store) = CertOpenStore(
            CERT_STORE_PROV_SYSTEM_W,
            CERT_QUERY_ENCODING_TYPE(0x0001_0001),
            None,
            CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_CURRENT_USER),
            Some(store_name.as_ptr() as *const std::ffi::c_void),
        ) else {
            return false;
        };
        let mut context: *const CERT_CONTEXT = std::ptr::null();
        loop {
            let current = CertEnumCertificatesInStore(store, Some(context));
            if current.is_null() {
                break;
            }
            let cert = &*current;
            if cert.cbCertEncoded as usize == der.len() {
                let bytes = std::slice::from_raw_parts(cert.pbCertEncoded, der.len());
                if bytes == der.as_slice() {
                    let _ = CertCloseStore(Some(store), 0);
                    return true;
                }
            }
            context = current;
        }
        let _ = CertCloseStore(Some(store), 0);
    }
    false
}

/// 将本地 CA 证书安装到当前用户受信任根证书存储
/// @returns {Result<String, String>} 安装结果说明
pub fn trust_ca_certificate() -> Result<String, String> {
    let path = CA_CERT_PATH
        .get()
        .ok_or_else(|| "HTTPS 证书尚未生成".to_string())?;
    let status = Command::new("certutil")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-addstore", "-f", "-user", "Root"])
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("调用 certutil 失败: {}", e))?;
    if status.success() {
        Ok("已信任本地 CA 证书，请重启浏览器后重新打开链接".to_string())
    } else {
        Err(format!(
            "安装信任证书失败（退出码 {:?}）",
            status.code()
        ))
    }
}

/// HTTPS 证书目录
/// @returns {PathBuf} 本地证书目录
fn cert_storage_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("KeyBoard").join("https")
}

/// 读取或生成持久化本地 CA 与服务器证书
/// @param {&[String]} names 服务器证书 SAN 列表
/// @returns {Result<(Vec<u8>, Vec<u8>, Vec<u8>), String>} CA DER、服务器证书 DER、服务器私钥 DER
fn load_or_create_certificates(
    names: &[String],
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), String> {
    let dir = cert_storage_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建证书目录失败: {}", e))?;
    let ca_path = dir.join("ca_cert.der");
    let ca_key_path = dir.join("ca_key.der");
    let cert_path = dir.join("server_cert.der");
    let key_path = dir.join("server_key.der");
    let meta_path = dir.join("hosts.txt");
    let names_key = names.join("|");
    let _ = CA_CERT_PATH.set(ca_path.clone());

    let meta_matches = std::fs::read_to_string(&meta_path)
        .map(|meta| meta == names_key)
        .unwrap_or(false);
    let existing_ca = std::fs::read(&ca_path).ok().filter(|data| !data.is_empty());
    if meta_matches {
        if let (Some(ca), Ok(cert), Ok(key)) = (
            existing_ca.clone(),
            std::fs::read(&cert_path),
            std::fs::read(&key_path),
        ) {
            if !cert.is_empty() && !key.is_empty() {
                return Ok((ca, cert, key));
            }
        }
    }

    // IP 变化时优先复用原 CA 私钥重签服务器证书，避免手机已信任的 CA 失效
    let existing_ca_key = std::fs::read(&ca_key_path)
        .ok()
        .filter(|data| !data.is_empty());
    if let (Some(ca), Some(ca_key_der)) = (existing_ca, existing_ca_key) {
        match reissue_server_cert(names, &ca_key_der) {
            Ok((cert_der, key_der)) => {
                std::fs::write(&cert_path, &cert_der)
                    .map_err(|e| format!("写入服务器证书失败: {}", e))?;
                std::fs::write(&key_path, &key_der)
                    .map_err(|e| format!("写入服务器私钥失败: {}", e))?;
                std::fs::write(&meta_path, &names_key)
                    .map_err(|e| format!("写入证书元数据失败: {}", e))?;
                crate::logging::info(&format!(
                    "已复用本地 CA 重签 HTTPS 证书: {}",
                    names.join(", ")
                ));
                return Ok((ca, cert_der, key_der));
            }
            Err(err) => crate::logging::warn(&format!(
                "复用本地 CA 重签 HTTPS 证书失败，将重新生成 CA: {}",
                err
            )),
        }
    }

    let (ca_der, ca_key_der, cert_der, key_der) = generate_ca_and_server(names)?;
    std::fs::write(&ca_path, &ca_der).map_err(|e| format!("写入 CA 证书失败: {}", e))?;
    std::fs::write(&ca_key_path, &ca_key_der)
        .map_err(|e| format!("写入 CA 私钥失败: {}", e))?;
    std::fs::write(&cert_path, &cert_der)
        .map_err(|e| format!("写入服务器证书失败: {}", e))?;
    std::fs::write(&key_path, &key_der).map_err(|e| format!("写入服务器私钥失败: {}", e))?;
    std::fs::write(&meta_path, names_key).map_err(|e| format!("写入证书元数据失败: {}", e))?;
    Ok((ca_der, cert_der, key_der))
}

/// 构造本地 CA 证书参数
/// @returns {Result<rcgen::CertificateParams, String>} CA 参数
fn ca_cert_params() -> Result<rcgen::CertificateParams, String> {
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyUsagePurpose
    };

    let mut ca_params = CertificateParams::new(Vec::<String>::new())
        .map_err(|e| format!("初始化 CA 参数失败: {}", e))?;
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let mut ca_dn = DistinguishedName::new();
    ca_dn.push(DnType::CommonName, "Web KeyBoard Local CA");
    ca_dn.push(DnType::OrganizationName, "Web KeyBoard");
    ca_params.distinguished_name = ca_dn;
    ca_params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature
    ];
    Ok(ca_params)
}

/// 构造服务器证书参数
/// @param {&[String]} names 服务器证书 SAN 列表
/// @returns {Result<rcgen::CertificateParams, String>} 服务器证书参数
fn server_cert_params(names: &[String]) -> Result<rcgen::CertificateParams, String> {
    use rcgen::{
        CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose
    };

    let mut server_params = CertificateParams::new(names.to_vec())
        .map_err(|e| format!("初始化服务器证书参数失败: {}", e))?;
    let mut server_dn = DistinguishedName::new();
    server_dn.push(DnType::CommonName, "Web KeyBoard Local Server");
    server_params.distinguished_name = server_dn;
    server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    server_params.use_authority_key_identifier_extension = true;
    Ok(server_params)
}

/// 生成本地根 CA 和由其签发的服务器证书
/// @param {&[String]} names 服务器证书 SAN 列表
/// @returns {Result<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>), String>} CA 证书、CA 私钥、服务器证书、服务器私钥 DER
fn generate_ca_and_server(
    names: &[String],
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>), String> {
    use rcgen::KeyPair;

    let ca_params = ca_cert_params()?;
    let ca_key = KeyPair::generate().map_err(|e| format!("生成 CA 私钥失败: {}", e))?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .map_err(|e| format!("生成 CA 证书失败: {}", e))?;

    let server_params = server_cert_params(names)?;
    let server_key = KeyPair::generate().map_err(|e| format!("生成服务器私钥失败: {}", e))?;
    let server_cert = server_params
        .signed_by(&server_key, &ca_cert, &ca_key)
        .map_err(|e| format!("签发服务器证书失败: {}", e))?;

    Ok((
        ca_cert.der().to_vec(),
        ca_key.serialize_der(),
        server_cert.der().to_vec(),
        server_key.serialize_der(),
    ))
}

/// 使用已有 CA 私钥重新签发服务器证书，保留原 CA 不变
/// @param {&[String]} names 服务器证书 SAN 列表
/// @param {&[u8]} ca_key_der 已有 CA 私钥 DER
/// @returns {Result<(Vec<u8>, Vec<u8>), String>} 服务器证书、服务器私钥 DER
fn reissue_server_cert(
    names: &[String],
    ca_key_der: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), String> {
    use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256};
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ca_key_der.to_vec()));
    let ca_key = KeyPair::from_der_and_sign_algo(&key, &PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("读取已有 CA 私钥失败: {}", e))?;
    let ca_params = ca_cert_params()?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .map_err(|e| format!("恢复 CA 签发上下文失败: {}", e))?;

    let server_params = server_cert_params(names)?;
    let server_key = KeyPair::generate().map_err(|e| format!("生成服务器私钥失败: {}", e))?;
    let server_cert = server_params
        .signed_by(&server_key, &ca_cert, &ca_key)
        .map_err(|e| format!("签发服务器证书失败: {}", e))?;
    Ok((server_cert.der().to_vec(), server_key.serialize_der()))
}

/// 构造服务器证书覆盖的 SAN 列表
/// @param {&str} advertised_ip 界面展示使用的局域网 IP
/// @returns {Vec<String>} SAN 列表
fn certificate_names(advertised_ip: &str) -> Vec<String> {
    let mut names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    if !advertised_ip.is_empty()
        && advertised_ip != "127.0.0.1"
        && !names.iter().any(|name| name == advertised_ip)
    {
        names.push(advertised_ip.to_string());
    }
    if let Some(ip) = crate::utils::local_ip() {
        if ip != "127.0.0.1" && !names.contains(&ip) {
            names.push(ip);
        }
    }
    names
}

/// 根据服务器证书与私钥构建 TLS 接受器
/// @param {Vec<u8>} cert_der 服务器证书 DER
/// @param {Vec<u8>} key_bytes 服务器私钥 DER
/// @returns {Result<tokio_rustls::TlsAcceptor, String>} TLS 接受器
fn build_tls_acceptor(
    cert_der: Vec<u8>,
    key_bytes: Vec<u8>,
) -> Result<tokio_rustls::TlsAcceptor, String> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio_rustls::TlsAcceptor;

    let cert_der = CertificateDer::from(cert_der);
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_bytes));
    // 使用 ring 加密提供者，避免依赖进程级默认 provider
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("初始化 TLS 协议版本失败: {}", e))?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .map_err(|e| format!("初始化 TLS 配置失败: {}", e))?;
    tls_config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(tls_config)))
}

/// 刷新 HTTPS 服务器证书，SAN 变化时复用原 CA 重签并热替换 TLS 接受器
/// @param {&str} advertised_ip 当前界面展示的局域网 IP
/// @returns {Result<bool, String>} 是否重新签发了证书
pub fn refresh_https_certificate(advertised_ip: &str) -> Result<bool, String> {
    let Some(slot) = HTTPS_ACCEPTOR.get() else {
        return Ok(false);
    };
    let names = certificate_names(advertised_ip);
    {
        let current = CERT_NAMES.lock().unwrap_or_else(|e| e.into_inner());
        if *current == names {
            return Ok(false);
        }
    }
    let (ca_der, cert_der, key_bytes) = load_or_create_certificates(&names)?;
    let _ = CA_CERT_DER.set(ca_der);
    let acceptor = build_tls_acceptor(cert_der, key_bytes)?;
    *slot.write().unwrap_or_else(|e| e.into_inner()) = Some(acceptor);
    *CERT_NAMES.lock().unwrap_or_else(|e| e.into_inner()) = names;
    crate::logging::info(&format!(
        "已按当前 IP 更新 HTTPS 证书: {}",
        advertised_ip
    ));
    Ok(true)
}

/// 启动 HTTPS 服务（本地 CA 签发证书，仅用于局域网 WebCodecs 安全上下文）
/// @param {std::net::TcpListener} listener 已绑定的监听器
/// @param {u16} port 监听端口
/// @returns {Result<(), String>} 启动结果
fn start_https_server(
    listener: std::net::TcpListener,
    port: u16,
) -> Result<(), String> {
    let advertised_ip = crate::command_sys::get_local_ip();
    let names = certificate_names(&advertised_ip);
    let (ca_der, cert_der, key_bytes) = load_or_create_certificates(&names)?;
    let _ = CA_CERT_DER.set(ca_der);
    let acceptor = build_tls_acceptor(cert_der, key_bytes)?;
    *CERT_NAMES.lock().unwrap_or_else(|e| e.into_inner()) = names;
    let slot = HTTPS_ACCEPTOR.get_or_init(|| RwLock::new(None));
    *slot.write().unwrap_or_else(|e| e.into_inner()) = Some(acceptor);

    let listener = tokio::net::TcpListener::from_std(listener)
        .map_err(|e| format!("转换 HTTPS 监听器失败: {}", e))?;

    tokio::spawn(async move {
        let _ = port;
        loop {
            let (stream, addr) = match listener.accept().await {
                Ok(value) => value,
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    continue;
                }
            };
            let _ = stream.set_nodelay(true);
            let acceptor = HTTPS_ACCEPTOR.get().and_then(|slot| {
                let guard = slot.read().unwrap_or_else(|e| e.into_inner());
                guard.clone()
            });
            let Some(acceptor) = acceptor else {
                continue;
            };
            tokio::spawn(async move {
                let tls_stream = match acceptor.accept(stream).await {
                    Ok(value) => value,
                    Err(_) => return,
                };
                let app = build_router_with_scheme(true);
                let service = hyper::service::service_fn(
                    move |mut request: hyper::Request<hyper::Body>| {
                        let app = app.clone();
                        request.extensions_mut().insert(ConnectInfo(addr));
                        async move {
                            use tower::ServiceExt;
                            app.oneshot(request).await
                        }
                    },
                );
                let _ = hyper::server::conn::Http::new()
                    .serve_connection(tls_stream, service)
                    .with_upgrades()
                    .await;
            });
        }
    });
    Ok(())
}

/// 尝试在指定端口绑定 TCP 监听器
/// @param {u16} port 端口
/// @returns {Result<std::net::TcpListener, std::io::Error>} 监听器
fn bind_on(port: u16) -> std::io::Result<std::net::TcpListener> {
    let listener = std::net::TcpListener::bind(("0.0.0.0", port))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// 同时优先绑定 HTTP 与 HTTPS 首选端口，冲突时再各自顺延
/// @param {u16} prefer_http HTTP 首选端口
/// @param {u16} prefer_https HTTPS 首选端口
/// @returns {Result<((TcpListener, u16), (TcpListener, u16)), String>} 两组监听器与端口
fn bind_http_and_https(
    prefer_http: u16,
    prefer_https: u16,
) -> Result<
    (
        (std::net::TcpListener, u16),
        (std::net::TcpListener, u16),
    ),
    String,
> {
    let mut used = Vec::new();
    let mut http: Option<(std::net::TcpListener, u16)> = None;
    let mut https: Option<(std::net::TcpListener, u16)> = None;

    if prefer_http >= 1024 {
        match bind_on(prefer_http) {
            Ok(listener) => {
                used.push(prefer_http);
                http = Some((listener, prefer_http));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {}
            Err(err) => return Err(format!("绑定端口 {} 失败: {}", prefer_http, err)),
        }
    }
    if prefer_https >= 1024 && !used.contains(&prefer_https) {
        match bind_on(prefer_https) {
            Ok(listener) => {
                used.push(prefer_https);
                https = Some((listener, prefer_https));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {}
            Err(err) => return Err(format!("绑定端口 {} 失败: {}", prefer_https, err)),
        }
    }

    let http_pair = match http {
        Some(pair) => pair,
        None => {
            let pair = bind_preferred(prefer_http, &used)?;
            used.push(pair.1);
            pair
        }
    };
    let https_pair = match https {
        Some(pair) => pair,
        None => bind_preferred(prefer_https, &used)?,
    };
    Ok((http_pair, https_pair))
}

/// 优先绑定配置端口，被占用时向后寻找可用端口，最后交给系统分配
/// @param {u16} preferred 首选端口
/// @param {&[u16]} avoid 已被占用的端口列表
/// @returns {Result<(std::net::TcpListener, u16), String>} 监听器与实际端口
fn bind_preferred(
    preferred: u16,
    avoid: &[u16],
) -> Result<(std::net::TcpListener, u16), String> {
    let mut candidates: Vec<u16> = Vec::new();
    if preferred >= 1024 && !avoid.contains(&preferred) {
        candidates.push(preferred);
    }
    let mut next = preferred.max(1023) as u32 + 1;
    while next <= 65535 && candidates.len() < 80 {
        let port = next as u16;
        if !avoid.contains(&port) {
            candidates.push(port);
        }
        next += 1;
    }
    for port in 8765u16..=8795 {
        if !avoid.contains(&port) && !candidates.contains(&port) {
            candidates.push(port);
        }
    }

    let mut last_error = None;
    for port in candidates {
        match bind_on(port) {
            Ok(listener) => return Ok((listener, port)),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                last_error = Some(err);
            }
            Err(err) => return Err(format!("绑定端口 {} 失败: {}", port, err)),
        }
    }

    let listener = bind_on(0)
        .map_err(|e| format!("系统分配端口失败: {} ({:?})", e, last_error))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取监听端口失败: {}", e))?
        .port();
    Ok((listener, port))
}

/// 同源中间件：拒绝 Origin 与 Host 不一致的跨站请求
/// @param {Request<B>} req 原始请求
/// @param {Next<B>} next 后续处理
/// @returns {Response} 响应
async fn origin_middleware<B>(req: Request<B>, next: Next<B>) -> Response {
    if !origin_allowed(req.headers()) {
        let mut response = json_response(
            StatusCode::FORBIDDEN,
            json!({"ok": false, "error": "forbidden origin"}),
        );
        attach_common_headers(&mut response, false);
        return response;
    }
    let is_ws = req.uri().path() == "/ws";
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let query_key = query_param(req.uri(), "k");
    let peer = req
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0.ip());
    let secure = req
        .extensions()
        .get::<RequestScheme>()
        .map(|scheme| scheme.0)
        .unwrap_or(false);
    let access = access_snapshot();
    let protected = access.0 && !is_public_path(&path);
    let mut set_cookie_token: Option<String> = None;
    if protected {
        let cookie_ok = cookie_value(req.headers(), access_cookie_name(secure))
            .as_deref()
            .map(access_session_valid)
            .unwrap_or(false);
        let query_ok = !access.1.is_empty() && query_key.as_deref() == Some(access.1.as_str());
        if !cookie_ok && query_key.is_some() {
            if let Some(ip) = peer {
                if let Some(seconds) = auth_lock_remaining(ip) {
                    return auth_locked_http_response(seconds, &path, &method);
                }
                if query_ok {
                    auth_record_success(ip);
                } else {
                    auth_record_failure(ip);
                }
            }
        }
        if !cookie_ok && !query_ok {
            if method == Method::GET && is_app_page(&path) {
                let error = query_key
                    .as_ref()
                    .map(|_| "访问码不正确，请重新输入");
                let mut response = (
                    StatusCode::UNAUTHORIZED,
                    Html(access_prompt_html(&path, error)),
                )
                    .into_response();
                attach_common_headers(&mut response, false);
                return response;
            }
            let mut response = json_response(
                StatusCode::UNAUTHORIZED,
                json!({"ok": false, "error": "unauthorized"}),
            );
            attach_common_headers(&mut response, false);
            return response;
        }
        if query_ok {
            if method == Method::GET && !is_ws {
                // 访问码校验通过后立即 303 跳转，去掉地址栏中的 k 参数
                let location = strip_query_key(req.uri(), "k");
                let Some(token) = issue_access_session() else {
                    let mut response = json_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({"ok": false, "error": "session init failed"}),
                    );
                    attach_common_headers(&mut response, false);
                    return response;
                };
                let mut response = see_other(&location);
                if let Ok(cookie) = HeaderValue::from_str(&access_cookie_header(&token, secure)) {
                    response.headers_mut().append(header::SET_COOKIE, cookie);
                }
                attach_common_headers(&mut response, false);
                return response;
            }
            set_cookie_token = issue_access_session();
        }
    }
    if read_only_snapshot() && is_control_route(&path, &method) {
        let mut response = json_response(
            StatusCode::FORBIDDEN,
            json!({"ok": false, "error": "read-only mode"}),
        );
        attach_common_headers(&mut response, false);
        return response;
    }
    let mut response = next.run(req).await;
    if let Some(token) = set_cookie_token {
        if let Ok(cookie) = HeaderValue::from_str(&access_cookie_header(&token, secure)) {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
    }
    attach_common_headers(&mut response, is_ws);
    response
}

/// 构造 303 See Other 重定向响应
/// @param {&str} location 跳转地址
/// @returns {Response} 重定向响应
fn see_other(location: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
}

/// 去除 URI 查询串中的指定参数
/// @param {&Uri} uri 原始 URI
/// @param {&str} key 要移除的参数名
/// @returns {String} 清理后的站内路径
fn strip_query_key(uri: &Uri, key: &str) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && pair.split('=').next() != Some(key))
        .collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{}?{}", path, kept.join("&"))
    }
}

/// 为响应附加安全与缓存响应头
/// @param {&mut Response} response 响应
/// @param {bool} is_ws 是否为 WebSocket 升级响应
fn attach_common_headers(response: &mut Response, is_ws: bool) {
    if is_ws {
        return;
    }
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; object-src 'none'; base-uri 'self'; form-action 'self'",
        ),
    );
}

/// 读取 URI 查询参数（不处理百分号编码，用于访问码等纯数字参数）
/// @param {&Uri} uri 请求 URI
/// @param {&str} key 参数名
/// @returns {Option<String>} 参数值
fn query_param(uri: &Uri, key: &str) -> Option<String> {
    let query = uri.query()?;
    for pair in query.split('&') {
        if let Some((name, value)) = pair.split_once('=') {
            if name == key {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// 从 Cookie 请求头读取指定键值
/// @param {&HeaderMap} headers 请求头
/// @param {&str} name Cookie 名
/// @returns {Option<String>} Cookie 值
fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(header::COOKIE) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for part in text.split(';') {
            if let Some((key, val)) = part.trim().split_once('=') {
                if key.trim() == name {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

/// 返回访问码输入页面
/// @param {&str} next 验证成功后的跳转路径
/// @param {Option<&str>} error 访问码错误提示
/// @returns {String} HTML 页面
fn access_prompt_html(next: &str, error: Option<&str>) -> String {
    let next = escape_html(next);
    let error = error
        .map(|message| format!("<p class=\"error\">{}</p>", escape_html(message)))
        .unwrap_or_default();
    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=1.0, user-scalable=no">
<title>Web KeyBoard · 访问验证</title>
<style>
* {{ box-sizing: border-box; }}
html, body {{ height: 100%; margin: 0; }}
body {{
    display: flex; align-items: center; justify-content: center;
    padding: 24px; color: #1a1a1a;
    font-family: "Microsoft YaHei UI", "Microsoft YaHei", system-ui, sans-serif;
    background: radial-gradient(circle at 20% 15%, #eef4fb 0%, #dbe7f4 55%, #cfdcec 100%);
}}
.card {{
    width: min(100%, 380px); padding: 28px 24px 24px; border-radius: 22px;
    background: rgba(255, 255, 255, .88); border: 1px solid rgba(255, 255, 255, .95);
    box-shadow: 0 18px 50px rgba(24, 44, 74, .16); backdrop-filter: blur(18px);
}}
h1 {{ margin: 0 0 6px; font-size: 22px; letter-spacing: .2px; }}
p.sub {{ margin: 0 0 20px; color: #5b6b80; font-size: 13px; line-height: 1.6; }}
input[name="k"] {{
    width: 100%; height: 48px; padding: 0 14px; border-radius: 14px;
    border: 1.5px solid rgba(20, 40, 70, .16); outline: none; background: #fff;
    font-size: 18px; font-weight: 600; letter-spacing: 4px; text-align: center;
    font-variant-numeric: tabular-nums;
}}
input[name="k"]::placeholder {{
    color: #8998ab; font-size: 13px; font-weight: 500; letter-spacing: 1px;
}}
input[name="k"]:focus {{ border-color: #05cfa4; box-shadow: 0 0 0 4px rgba(5, 207, 164, .16); }}
button {{
    width: 100%; height: 48px; margin-top: 14px; border: 0; border-radius: 14px;
    background: #2b2b2b; color: #fff; font-size: 15px; font-weight: 700; cursor: pointer;
}}
button:active {{ background: #3c3c3c; }}
.error {{ margin: 12px 0 0; color: #d4380d; font-size: 13px; }}
</style>
</head>
<body>
<form class="card" method="get" action="/auth">
    <h1>Web KeyBoard</h1>
    <p class="sub">该控制页已开启访问控制，请输入桌面端显示的 6 位访问码，或直接扫描桌面端二维码。</p>
    <input type="hidden" name="next" value="{next}">
    <input name="k" type="text" inputmode="numeric" pattern="[0-9]*" maxlength="6" autocomplete="off" autofocus placeholder="6 位访问码">
    <button type="submit">进入控制页</button>
    {error}
</form>
</body>
</html>"#
    )
}

/// 构造访问码被锁定时的响应
/// @param {&str} next 验证成功后的跳转路径
/// @param {u64} seconds 剩余锁定秒数
/// @returns {Response} 429 响应
fn auth_locked_response(next: &str, seconds: u64) -> Response {
    let message = format!("访问码错误次数过多，请 {} 秒后重试", seconds);
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Html(access_prompt_html(next, Some(&message))),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// 构造受保护接口的访问码锁定响应（页面返回提示，接口返回 JSON）
/// @param {u64} seconds 剩余锁定秒数
/// @param {&str} path 请求路径
/// @param {&Method} method 请求方法
/// @returns {Response} 429 响应
fn auth_locked_http_response(seconds: u64, path: &str, method: &Method) -> Response {
    let mut response = if *method == Method::GET && is_app_page(path) {
        let message = format!("访问码错误次数过多，请 {} 秒后重试", seconds);
        (
            StatusCode::TOO_MANY_REQUESTS,
            Html(access_prompt_html(path, Some(&message))),
        )
            .into_response()
    } else {
        json_response(
            StatusCode::TOO_MANY_REQUESTS,
            json!({"ok": false, "error": "too many attempts", "retry_after": seconds}),
        )
    };
    if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    attach_common_headers(&mut response, false);
    response
}

/// 校验访问码并写入会话 Cookie，成功后跳回原控制页面
/// @param {ConnectInfo<std::net::SocketAddr>} addr 客户端地址
/// @param {HeaderMap} headers 请求头
/// @param {Query<HashMap<String, String>>} params 查询参数 k 与 next
/// @returns {Response} 重定向或重新显示输入页
async fn auth_handler(
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    Extension(scheme): Extension<RequestScheme>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let next = safe_next(params.get("next").map(String::as_str));
    let (enabled, pin, _) = access_snapshot();
    if !enabled {
        return see_other(&next);
    }
    if pin.is_empty() {
        return json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"ok": false, "error": "access pin unavailable"}),
        );
    }
    let ip = addr.ip();
    if let Some(seconds) = auth_lock_remaining(ip) {
        return auth_locked_response(&next, seconds);
    }
    let input = params.get("k").map(|value| value.trim()).unwrap_or("");
    if input == pin {
        auth_record_success(ip);
        let Some(token) = issue_access_session() else {
            return json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"ok": false, "error": "session init failed"}),
            );
        };
        let mut response = see_other(&next);
        if let Ok(cookie) = HeaderValue::from_str(&access_cookie_header(&token, scheme.0)) {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
        return response;
    }
    let locked_seconds = auth_record_failure(ip);
    let message = if input.is_empty() {
        "请输入 6 位访问码".to_string()
    } else if let Some(seconds) = locked_seconds {
        format!(
            "访问码不正确，已连续错误 {} 次，请 {} 秒后重试",
            AUTH_FAIL_LIMIT, seconds
        )
    } else {
        "访问码不正确，请重新输入".to_string()
    };
    (
        StatusCode::UNAUTHORIZED,
        Html(access_prompt_html(&next, Some(&message))),
    )
        .into_response()
}

/// 过滤跳转路径，仅允许站内绝对路径
/// @param {Option<&str>} value 原始 next 参数
/// @returns {String} 安全跳转路径
fn safe_next(value: Option<&str>) -> String {
    match value {
        Some(path)
            if path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains('\\')
                && !path.contains('\r')
                && !path.contains('\n') =>
        {
            path.to_string()
        }
        _ => "/screen_stream".to_string(),
    }
}

/// 转义 HTML 特殊字符
/// @param {&str} text 原始文本
/// @returns {String} 转义后的文本
fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 校验 Origin 与 Host 同源，防止跨站脚本调用控制接口
/// @param {&HeaderMap} headers 请求头
/// @returns {bool} 是否同源或没有 Origin
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return true;
    };
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let origin_host = origin.split("://").nth(1).unwrap_or_default();
    origin_host.trim_end_matches('/').eq_ignore_ascii_case(host)
}

/// 构造 JSON 响应
/// @param {StatusCode} status HTTP 状态码
/// @param {Value} value JSON 内容
/// @returns {Response} HTTP 响应
fn json_response(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}

/// 根路径健康检查（不暴露内容）
/// @returns {StatusCode} 204 空响应
async fn root() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// 获取单页应用入口 HTML
/// @returns {Html<String>} 页面 HTML
async fn get_spa() -> Html<String> {
    Html(keyboard::INDEX_HTML.to_string())
}

/// 获取虚拟键盘页面（GET 与 SPA 通用入口）
/// @returns {Html<String>} 页面 HTML
async fn get_keyboard() -> Html<String> {
    Html(keyboard::INDEX_HTML.to_string())
}

/// 获取前端脚本
/// @returns {impl IntoResponse} JavaScript 内容
async fn get_app_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        keyboard::APP_JS,
    )
}

/// 获取前端样式
/// @returns {impl IntoResponse} CSS 内容
async fn get_app_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        keyboard::APP_CSS,
    )
}

/// 兼容旧版：通过 HTTP 发送组合键
/// @param {Json<KeyboardEvent>} model 按键名称列表
/// @returns {String} 旧版 JSON 响应
async fn post_keyboard(Json(model): Json<KeyboardEvent>) -> String {
    let parsed: Vec<Key> = model
        .keys
        .iter()
        .filter_map(|key| string_to_key(key))
        .collect();

    if parsed.is_empty() {
        return json!({"status": "error", "code": "0"}).to_string();
    }

    let mut enigo = Enigo::new();
    if parsed.len() > 1 {
        let (last, modifiers) = parsed.split_last().unwrap();
        for key in modifiers {
            enigo.key_down(*key);
        }
        enigo.key_click(*last);
        for key in modifiers.iter().rev() {
            enigo.key_up(*key);
        }
    } else {
        enigo.key_click(parsed[0]);
    }

    json!({"status": "success", "code": "1"}).to_string()
}

#[derive(Deserialize)]
struct KeyboardEvent {
    keys: Vec<String>,
}

/// 兼容旧版：鼠标左键单击当前位置
/// @returns {String} 旧版 JSON 响应
async fn post_mouse_click() -> String {
    input::mouse_button(0, true);
    input::mouse_button(0, false);
    json!({"status": "success", "code": "1"}).to_string()
}

/// 锁屏
/// @returns {String} 执行结果
fn lock_screen() -> String {
    println!("执行锁屏");
    let _ = Command::new("rundll32.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["user32.dll,LockWorkStation"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    json!({"status": "success", "code": "1"}).to_string()
}

/// 兼容 GET：锁屏
/// @returns {String} 执行结果
async fn get_lock_screen() -> String {
    lock_screen()
}

/// 兼容 POST：锁屏
/// @returns {String} 执行结果
async fn post_lock_screen() -> String {
    lock_screen()
}

/// 获取屏幕截图，返回 JPEG 图片
/// @returns {Result<Response, String>} JPEG 图片响应
async fn get_screen_shot() -> Result<Response, String> {
    println!("获取截图");
    {
        let now = Instant::now();
        let mut last = LAST_SCREENSHOT_AT
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(previous) = *last {
            if now.saturating_duration_since(previous) < SCREENSHOT_MIN_INTERVAL {
                let mut response = json_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    json!({"ok": false, "error": "screenshot too frequent"})
                );
                response.headers_mut().insert(
                    header::RETRY_AFTER,
                    HeaderValue::from_static("1")
                );
                return Ok(response);
            }
        }
        *last = Some(now);
    }
    let bytes = tokio::task::spawn_blocking(capture_screenshot_jpeg)
        .await
        .map_err(|e| format!("截图任务失败: {}", e))??;

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline; filename=\"screenshot.jpg\""),
    );

    Ok((headers, Bytes::from(bytes)).into_response())
}

/// 使用快速抓屏生成 JPEG 截图
/// @returns {Result<Vec<u8>, String>} JPEG 字节
fn capture_screenshot_jpeg() -> Result<Vec<u8>, String> {
    let mut capture = FastCapture::new_primary()?;
    let width = capture.width() as u32;
    let height = capture.height() as u32;
    let pixels = capture.capture()?;
    let mut bytes = Vec::with_capacity(256 * 1024);
    crate::jpeg_encode::encode_bgra(pixels, width, height, 85, &mut bytes)?;
    Ok(bytes)
}

/// 启动屏幕流（GET，带授权）
/// @param {Query<HashMap<String, String>>} params 可选 fps、quality
/// @returns {impl IntoResponse} JSON 结果
async fn start_stream_server(Query(params): Query<HashMap<String, String>>) -> Response {
    let fps = params
        .get("fps")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(30);
    let quality = params
        .get("quality")
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(60);
    let config = StreamConfig::clamped(fps, quality);

    match screen_stream::start_stream_server(config).await {
        Ok(url) => json_response(StatusCode::OK, json!({"success": true, "url": url})),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"success": false, "message": e}),
        ),
    }
}

/// 停止屏幕流（GET，带授权）
/// @returns {Response} JSON 结果
async fn stop_stream_server() -> Response {
    match screen_stream::stop_stream_server().await {
        Ok(_) => json_response(
            StatusCode::OK,
            json!({"success": true, "message": "Stream server stopped"}),
        ),
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"success": false, "message": e}),
        ),
    }
}

/// 查询屏幕流运行状态
/// @returns {Response} JSON 结果
async fn stream_heartbeat() -> Response {
    json_response(
        StatusCode::OK,
        json!({"running": screen_stream::is_stream_running() || h264_stream::is_running()}),
    )
}

/// 查询捕获后端与耗时统计，合并 JPEG 与 H.264 两路流状态
/// @returns {impl IntoResponse} JSON 结果
async fn get_stream_stats() -> impl IntoResponse {
    let jpeg_stats: Value = serde_json::from_str(&screen_stream::stats_json())
        .unwrap_or_else(|_| json!({"running": false, "backend": "gdi"}));
    let h264_stats: Value = serde_json::from_str(&h264_stream::stats_json().await)
        .unwrap_or_else(|_| json!({"running": false, "backend": "wgc"}));
    let h264_active = h264_stats["running"].as_bool().unwrap_or(false);
    let active = if h264_active {
        &h264_stats
    } else {
        &jpeg_stats
    };
    let payload = json!({
        "running": active["running"],
        "backend": active["backend"],
        "subscribers": active["subscribers"],
        "frames": active["frames"],
        "capture_ms": active["capture_ms"],
        "encode_ms": active["encode_ms"],
        "convert_ms": active["convert_ms"],
        "encoder": h264_stats["encoder"],
        "jpeg": jpeg_stats,
        "h264": h264_stats,
    });
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        payload.to_string(),
    )
}

/// 调度关机
/// @param {u32} seconds 延迟秒数
fn schedule_shutdown(seconds: u32) {
    let seconds = seconds.clamp(1, 86400).to_string();
    println!("{} 秒后关机", seconds);
    // 先取消已有计划，允许双击等场景覆盖之前的定时
    let _ = Command::new("shutdown")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-a"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("shutdown")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-s", "-t", &seconds])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// 取消关机
fn cancel_shutdown() {
    println!("取消关机");
    let _ = Command::new("shutdown")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-a"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[derive(Deserialize)]
struct ShotDownEvent {
    time: String,
}

/// 兼容 GET：定时关机
/// @param {Query<HashMap<String, String>>} params time 延迟秒数，默认 30
/// @returns {String} 执行结果
async fn get_shutdown(Query(params): Query<HashMap<String, String>>) -> String {
    let seconds = params
        .get("time")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(30);
    schedule_shutdown(seconds);
    json!({"status": "success", "code": "1"}).to_string()
}

/// 兼容 POST：定时关机
/// @param {Json<ShotDownEvent>} model 关机时间
/// @returns {String} 执行结果
async fn post_shutdown(Json(model): Json<ShotDownEvent>) -> String {
    let seconds = model.time.trim().parse::<u32>().unwrap_or(30);
    schedule_shutdown(seconds);
    json!({"status": "success", "code": "1"}).to_string()
}

/// 兼容 GET：取消关机
/// @returns {String} 执行结果
async fn get_cancel_shutdown() -> String {
    cancel_shutdown();
    json!({"status": "success", "code": "1"}).to_string()
}

/// 兼容 POST：取消关机
/// @returns {String} 执行结果
async fn post_cancel_shutdown() -> String {
    cancel_shutdown();
    json!({"status": "success", "code": "1"}).to_string()
}

/// 升级 WebSocket 连接
/// @param {WebSocketUpgrade} ws WebSocket 升级器
/// @param {ConnectInfo<std::net::SocketAddr>} addr 客户端地址
/// @returns {impl IntoResponse} 升级响应
async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
) -> impl IntoResponse {
    let is_local = is_local_client(addr.ip());
    ws.on_upgrade(move |socket| handle_socket(socket, is_local, addr.ip()))
}

/// 判断客户端是否来自被控电脑本机
/// 只信任真正的回环连接，避免热点 NAT 使其他设备源地址变成本机网卡 IP 而误判
/// @param {std::net::IpAddr} ip 客户端 IP
/// @returns {bool} 本机回环访问返回 true
fn is_local_client(ip: std::net::IpAddr) -> bool {
    ip.is_loopback()
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    MouseMove { x: u16, y: u16 },
    MouseButton { button: u8, down: bool },
    MouseDelta { dx: i16, dy: i16 },
    Wheel { delta: i16, horizontal: bool },
    Key { scan: u16, down: bool },
    Text { text: String },
    ReleaseAll,
    SubscribeVideo {
        fps: Option<u32>,
        quality: Option<u8>,
        codec: Option<String>,
    },
    UnsubscribeVideo,
    RequestKeyframe,
    Ping,
    RunCommand { id: u64, command: String },
    ListProcesses { id: u64 },
    EndProcess { id: u64, pid: u32 },
    RestartProcess { id: u64, pid: u32 },
    ListMonitors { id: u64 },
    SetMonitor { id: u64, index: usize },
    GetKeyboardState,
    SetReadOnly { id: u64, read_only: bool },
}

/// 视频订阅来源：兼容 MJPEG 与 WebCodecs H.264
enum VideoSource {
    Jpeg(watch::Receiver<Option<Arc<FrameData>>>),
    H264(mpsc::Receiver<Arc<H264Frame>>),
}

/// 写任务待发送的视频帧
enum VideoFrameMsg {
    Jpeg(Arc<FrameData>),
    H264(Arc<H264Frame>),
}

/// 发送给写任务的指令，视频帧不进入队列，避免慢客户端堆积延迟
enum WriterCmd {
    Text(String),
    SetVideo(Option<VideoSource>),
}

/// 等待下一帧视频数据；通道关闭时返回 None
/// @param {&mut VideoSource} source 视频订阅来源
/// @returns {Option<VideoFrameMsg>} 下一帧，通道结束返回 None
async fn next_video_frame(source: &mut VideoSource) -> Option<VideoFrameMsg> {
    match source {
        VideoSource::Jpeg(receiver) => loop {
            match receiver.changed().await {
                Ok(()) => {
                    if let Some(frame) = receiver.borrow_and_update().clone() {
                        return Some(VideoFrameMsg::Jpeg(frame));
                    }
                }
                Err(_) => return None,
            }
        },
        VideoSource::H264(receiver) => receiver.recv().await.map(VideoFrameMsg::H264),
    }
}

/// WebSocket 写任务：发送文本并在视频源存在时转发最新帧
/// @param {SplitSink<WebSocket, Message>} sink 写端
/// @param {mpsc::UnboundedReceiver<WriterCmd>} cmd_rx 写指令通道
async fn run_socket_writer(
    mut sink: SplitSink<WebSocket, Message>,
    mut cmd_rx: mpsc::UnboundedReceiver<WriterCmd>,
) {
    let mut video_rx: Option<VideoSource> = None;
    loop {
        let mut current = video_rx.take();
        if let Some(source) = current.as_mut() {
            let mut keep_current = true;
            tokio::select! {
                cmd = cmd_rx.recv() => match cmd {
                    Some(WriterCmd::Text(text)) => {
                        if sink.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                    Some(WriterCmd::SetVideo(next)) => {
                        video_rx = next;
                        keep_current = false;
                    }
                    None => break,
                },
                frame = next_video_frame(source) => match frame {
                    Some(VideoFrameMsg::Jpeg(frame)) => {
                        if sink.send(Message::Binary(frame.wire.clone())).await.is_err() {
                            break;
                        }
                    }
                    Some(VideoFrameMsg::H264(frame)) => {
                        if let Some(config) = &frame.config {
                            let text = json!({
                                "type": "h264_config",
                                "codec": config.codec,
                                "description": config.description,
                                "width": config.width,
                                "height": config.height,
                            })
                            .to_string();
                            if sink.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                        if sink.send(Message::Binary(frame.wire.clone())).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        let stopped = json!({"type": "video_stopped", "reason": "ended"}).to_string();
                        let _ = sink.send(Message::Text(stopped)).await;
                        keep_current = false;
                    }
                }
            }
            if keep_current && video_rx.is_none() {
                video_rx = current;
            }
        } else {
            match cmd_rx.recv().await {
                Some(WriterCmd::Text(text)) => {
                    if sink.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                }
                Some(WriterCmd::SetVideo(next)) => video_rx = next,
                None => break,
            }
        }
    }
}

/// 默认命令工作目录（优先用户目录）
/// @returns {PathBuf} 工作目录
fn initial_command_cwd() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

/// 处理单个 WebSocket 连接：控制消息与视频订阅共用同一连接
/// @param {WebSocket} socket 已升级的 WebSocket
/// @param {bool} is_local 是否为被控电脑本机访问
/// @param {IpAddr} ip 客户端来源 IP
async fn handle_socket(socket: WebSocket, is_local: bool, ip: IpAddr) {
    let _client_guard = ClientConnectionGuard::register(ip, is_local);
    let (sink, mut stream) = socket.split();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<WriterCmd>();
    let command_cwd = Arc::new(Mutex::new(initial_command_cwd()));
    let command_slots = Arc::new(Semaphore::new(MAX_CONCURRENT_COMMANDS));
    let client_id = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
    read_only_clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(client_id, cmd_tx.clone());
    let writer = tokio::spawn(run_socket_writer(sink, cmd_rx));

    // 告知前端是否为本机访问，本机默认暂停输入以避免光标回环；同时带出命令提示符当前目录与只读状态
    let cwd_text = command_cwd
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_string_lossy()
        .to_string();
    send_json(
        &cmd_tx,
        json!({
            "type": "hello",
            "local": is_local,
            "cwd": cwd_text,
            "readOnly": read_only_snapshot()
        }),
    );

    while let Some(message) = stream.next().await {
        match message {
            Ok(Message::Text(text)) => {
                handle_client_text(&text, &cmd_tx, &command_cwd, &command_slots).await;
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }

    input::release_all();
    read_only_clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&client_id);
    drop(cmd_tx);
    let _ = writer.await;
}

/// 读取当前命令工作目录文本
/// @param {&Arc<Mutex<PathBuf>>} cwd_state 工作目录状态
/// @returns {String} 目录文本
fn cwd_text(cwd_state: &Arc<Mutex<PathBuf>>) -> String {
    cwd_state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_string_lossy()
        .to_string()
}

/// 启动命令执行任务（限制单连接并发数）
/// @param {u64} id 请求 ID
/// @param {String} command 命令文本
/// @param {mpsc::UnboundedSender<WriterCmd>} tx 写通道
/// @param {Arc<Mutex<PathBuf>>} cwd_state 工作目录状态
/// @param {Arc<Semaphore>} slots 并发信号量
fn spawn_run_command(
    id: u64,
    command: String,
    tx: mpsc::UnboundedSender<WriterCmd>,
    cwd_state: Arc<Mutex<PathBuf>>,
    slots: Arc<Semaphore>,
) {
    let permit = match slots.try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            let cwd = cwd_text(&cwd_state);
            send_json(
                &tx,
                json!({
                    "type": "cmd_result",
                    "id": id,
                    "ok": false,
                    "output": "命令执行过于频繁，请等待当前命令完成",
                    "cwd": cwd
                }),
            );
            return;
        }
    };
    tokio::spawn(async move {
        let _permit = permit;
        let cwd_state_for_task = cwd_state.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut cwd = cwd_state_for_task
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            crate::sysadmin::run_command(&command, &mut cwd)
        })
        .await;
        let (ok, output) = match result {
            Ok(Ok(text)) => (true, text),
            Ok(Err(err)) => (false, err),
            Err(err) => (false, format!("命令任务失败: {}", err)),
        };
        let cwd = cwd_text(&cwd_state);
        send_json(
            &tx,
            json!({"type": "cmd_result", "id": id, "ok": ok, "output": output, "cwd": cwd}),
        );
    });
}

/// 启动进程列表刷新任务
/// @param {u64} id 请求 ID
/// @param {mpsc::UnboundedSender<WriterCmd>} tx 写通道
fn spawn_list_processes(id: u64, tx: mpsc::UnboundedSender<WriterCmd>) {
    tokio::spawn(async move {
        match tokio::task::spawn_blocking(crate::sysadmin::list_processes).await {
            Ok(processes) => {
                send_json(
                    &tx,
                    json!({"type": "process_list", "id": id, "processes": processes}),
                );
            }
            Err(err) => send_json(
                &tx,
                json!({
                    "type": "process_list",
                    "id": id,
                    "processes": [],
                    "error": format!("获取进程列表失败: {}", err)
                }),
            ),
        }
    });
}

/// 启动结束进程任务
/// @param {u64} id 请求 ID
/// @param {u32} pid 进程 PID
/// @param {mpsc::UnboundedSender<WriterCmd>} tx 写通道
fn spawn_end_process(id: u64, pid: u32, tx: mpsc::UnboundedSender<WriterCmd>) {
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || crate::sysadmin::kill_process(pid)).await;
        let (ok, message) = match result {
            Ok(Ok(())) => (true, format!("已结束进程 {}", pid)),
            Ok(Err(err)) => (false, err),
            Err(err) => (false, format!("操作失败: {}", err)),
        };
        send_json(
            &tx,
            json!({
                "type": "process_action",
                "id": id,
                "action": "end",
                "pid": pid,
                "ok": ok,
                "message": message
            }),
        );
    });
}

/// 启动重启进程任务
/// @param {u64} id 请求 ID
/// @param {u32} pid 进程 PID
/// @param {mpsc::UnboundedSender<WriterCmd>} tx 写通道
fn spawn_restart_process(id: u64, pid: u32, tx: mpsc::UnboundedSender<WriterCmd>) {
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || crate::sysadmin::restart_process(pid)).await;
        let (ok, message) = match result {
            Ok(Ok(message)) => (true, message),
            Ok(Err(err)) => (false, err),
            Err(err) => (false, format!("操作失败: {}", err)),
        };
        send_json(
            &tx,
            json!({
                "type": "process_action",
                "id": id,
                "action": "restart",
                "pid": pid,
                "ok": ok,
                "message": message
            }),
        );
    });
}

/// 启动切换捕获显示器任务
/// @param {u64} id 请求 ID
/// @param {usize} index 显示器序号
/// @param {mpsc::UnboundedSender<WriterCmd>} tx 写通道
fn spawn_set_monitor(id: u64, index: usize, tx: mpsc::UnboundedSender<WriterCmd>) {
    tokio::spawn(async move {
        match crate::capture::set_selected_monitor(index) {
            Ok(()) => {
                crate::logging::info(&format!("切换捕获显示器: {}", index));
                let _ = crate::screen_stream::stop_stream_server().await;
                crate::h264_stream::reset_stream().await;
                send_json(
                    &tx,
                    json!({
                        "type": "monitor_changed",
                        "id": id,
                        "ok": true,
                        "index": index,
                        "monitors": monitor_list_json()
                    }),
                );
            }
            Err(err) => send_json(
                &tx,
                json!({
                    "type": "monitor_changed",
                    "id": id,
                    "ok": false,
                    "error": err
                }),
            ),
        }
    });
}

/// 处理视频订阅请求
/// @param {Option<u32>} fps 帧率
/// @param {Option<u8>} quality 画质
/// @param {Option<String>} codec 编码
/// @param {&mpsc::UnboundedSender<WriterCmd>} cmd_tx 写通道
async fn handle_subscribe_video(
    fps: Option<u32>,
    quality: Option<u8>,
    codec: Option<String>,
    cmd_tx: &mpsc::UnboundedSender<WriterCmd>,
) {
    let fps = fps.unwrap_or(30);
    let quality = quality.unwrap_or(60);
    if codec.as_deref() == Some("h264") {
        let config = H264Config::clamped(fps, quality);
        match h264_stream::subscribe_h264(config).await {
            Ok(receiver) => {
                send_json(
                    cmd_tx,
                    json!({
                        "type": "video_started",
                        "fps": config.fps,
                        "quality": config.quality,
                        "codec": "h264"
                    }),
                );
                let _ = cmd_tx.send(WriterCmd::SetVideo(Some(VideoSource::H264(receiver))));
            }
            Err(e) => send_json(
                cmd_tx,
                json!({"type": "error", "message": e, "codec": "h264"}),
            ),
        }
        return;
    }
    let config = StreamConfig::clamped(fps, quality);
    match screen_stream::subscribe_video(config).await {
        Ok(receiver) => {
            send_json(
                cmd_tx,
                json!({
                    "type": "video_started",
                    "fps": config.fps,
                    "quality": config.quality,
                    "codec": "jpeg"
                }),
            );
            let _ = cmd_tx.send(WriterCmd::SetVideo(Some(VideoSource::Jpeg(receiver))));
        }
        Err(e) => send_json(cmd_tx, json!({"type": "error", "message": e})),
    }
}

/// 发送键盘锁定状态
/// @param {&mpsc::UnboundedSender<WriterCmd>} cmd_tx 写通道
fn send_keyboard_state(cmd_tx: &mpsc::UnboundedSender<WriterCmd>) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
    };
    let caps = unsafe { GetAsyncKeyState(VK_CAPITAL.0 as i32) & 1 != 0 };
    let num = unsafe { GetAsyncKeyState(VK_NUMLOCK.0 as i32) & 1 != 0 };
    let scroll = unsafe { GetAsyncKeyState(VK_SCROLL.0 as i32) & 1 != 0 };
    send_json(
        cmd_tx,
        json!({
            "type": "keyboard_state",
            "caps": caps,
            "num": num,
            "scroll": scroll
        }),
    );
}

/// 处理客户端文本消息
/// @param {&str} text 文本 JSON
/// @param {&mpsc::UnboundedSender<WriterCmd>} cmd_tx 写任务指令通道
/// @param {&Arc<Mutex<PathBuf>>} command_cwd 当前连接的命令工作目录
/// @param {&Arc<Semaphore>} command_slots 当前连接的命令并发信号量
async fn handle_client_text(
    text: &str,
    cmd_tx: &mpsc::UnboundedSender<WriterCmd>,
    command_cwd: &Arc<Mutex<PathBuf>>,
    command_slots: &Arc<Semaphore>,
) {
    let message: ClientMsg = match serde_json::from_str(text) {
        Ok(message) => message,
        Err(e) => {
            send_json(
                cmd_tx,
                json!({"type": "error", "message": format!("invalid message: {}", e)}),
            );
            return;
        }
    };

    let read_only = read_only_snapshot();
    if read_only
        && !matches!(
            message,
            ClientMsg::SubscribeVideo { .. }
                | ClientMsg::UnsubscribeVideo
                | ClientMsg::RequestKeyframe
                | ClientMsg::Ping
                | ClientMsg::SetReadOnly { .. }
        )
    {
        return;
    }

    match message {
        ClientMsg::MouseMove { x, y } => input::mouse_move(x, y),
        ClientMsg::MouseButton { button, down } => input::mouse_button(button, down),
        ClientMsg::MouseDelta { dx, dy } => input::mouse_delta(dx, dy),
        ClientMsg::Wheel { delta, horizontal } => input::wheel(delta, horizontal),
        ClientMsg::Key { scan, down } => input::key(scan, down),
        ClientMsg::Text { text } => {
            if text.len() <= 8192 {
                input::text(&text);
            }
        }
        ClientMsg::ReleaseAll => input::release_all(),
        ClientMsg::SubscribeVideo { fps, quality, codec } => {
            handle_subscribe_video(fps, quality, codec, cmd_tx).await;
        }
        ClientMsg::UnsubscribeVideo => {
            let _ = cmd_tx.send(WriterCmd::SetVideo(None));
            send_json(cmd_tx, json!({"type": "video_stopped"}));
        }
        ClientMsg::RequestKeyframe => h264_stream::request_keyframe(),
        ClientMsg::Ping => send_json(cmd_tx, json!({"type": "pong"})),
        ClientMsg::RunCommand { id, command } => {
            spawn_run_command(id, command, cmd_tx.clone(), command_cwd.clone(), command_slots.clone());
        }
        ClientMsg::ListProcesses { id } => spawn_list_processes(id, cmd_tx.clone()),
        ClientMsg::EndProcess { id, pid } => spawn_end_process(id, pid, cmd_tx.clone()),
        ClientMsg::RestartProcess { id, pid } => spawn_restart_process(id, pid, cmd_tx.clone()),
        ClientMsg::ListMonitors { id } => {
            let monitors = monitor_list_json();
            send_json(
                cmd_tx,
                json!({
                    "type": "monitor_list",
                    "id": id,
                    "current": crate::capture::selected_monitor_index(),
                    "monitors": monitors
                }),
            );
        }
        ClientMsg::SetMonitor { id, index } => spawn_set_monitor(id, index, cmd_tx.clone()),
        ClientMsg::GetKeyboardState => send_keyboard_state(cmd_tx),
        ClientMsg::SetReadOnly { id, read_only } => {
            let value = set_read_only_mode(read_only);
            send_json(
                cmd_tx,
                json!({"type": "read_only", "id": id, "readOnly": value}),
            );
        }
    }
}

/// 构造显示器列表 JSON
/// @returns {serde_json::Value} 显示器数组
fn monitor_list_json() -> Value {
    let monitors: Vec<Value> = crate::capture::enumerate_monitors()
        .into_iter()
        .map(|monitor| {
            json!({
                "index": monitor.index,
                "name": monitor.name,
                "width": monitor.width,
                "height": monitor.height,
                "primary": monitor.primary
            })
        })
        .collect();
    Value::Array(monitors)
}

/// 向客户端发送 JSON 文本消息
/// @param {&mpsc::UnboundedSender<WriterCmd>} cmd_tx 写任务指令通道
/// @param {Value} value JSON 内容
fn send_json(cmd_tx: &mpsc::UnboundedSender<WriterCmd>, value: Value) {
    let _ = cmd_tx.send(WriterCmd::Text(value.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 访问会话相关测试串行执行，避免清空会话互相影响
    static ACCESS_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// 访问地址按最新 IP 与端口重建，HTTPS 未启用时回退 HTTP
    #[test]
    fn access_urls_follow_current_ip_and_ports() {
        let (screen_https, screen_http, keyboard_https, keyboard_http) =
            build_access_urls("192.168.1.20", 8765, 8766);
        assert_eq!(screen_https, "https://192.168.1.20:8766/screen_stream");
        assert_eq!(screen_http, "http://192.168.1.20:8765/screen_stream");
        assert_eq!(keyboard_https, "https://192.168.1.20:8766/keyboard");
        assert_eq!(keyboard_http, "http://192.168.1.20:8765/keyboard");
        let (screen_https, screen_http, _, _) = build_access_urls("10.0.0.8", 8765, 0);
        assert_eq!(screen_https, "http://10.0.0.8:8765/screen_stream");
        assert_eq!(screen_http, "http://10.0.0.8:8765/screen_stream");
        assert_eq!(
            build_access_urls("127.0.0.1", 0, 0),
            (String::new(), String::new(), String::new(), String::new())
        );
    }

    /// 验证本地 CA 与服务器证书生成、重签与签名链路
    #[test]
    fn generate_ca_and_server_cert_chain() {
        let names = vec!["localhost".to_string(), "127.0.0.1".to_string()];
        let (ca, ca_key, cert, key) =
            generate_ca_and_server(&names).expect("生成证书链失败");
        assert!(!ca.is_empty());
        assert!(!ca_key.is_empty());
        assert!(!cert.is_empty());
        assert!(!key.is_empty());
        assert_ne!(ca, cert);
        let (next_cert, next_key) =
            reissue_server_cert(&names, &ca_key).expect("复用 CA 重签失败");
        assert!(!next_cert.is_empty());
        assert!(!next_key.is_empty());
        assert_ne!(cert, next_cert);
    }

    /// 热点 NAT 后局域网设备可能显示为本机 IP，只有回环地址才视为本机
    #[test]
    fn local_client_only_loopback() {
        assert!(is_local_client("127.0.0.1".parse().unwrap()));
        assert!(is_local_client("::1".parse().unwrap()));
        assert!(!is_local_client("192.168.137.10".parse().unwrap()));
        assert!(!is_local_client("10.127.144.65".parse().unwrap()));
    }

    /// 访问控制基础函数：访问码格式、跳转过滤、查询参数与 Cookie 解析
    #[test]
    fn access_helpers_validate_input() {
        assert!(valid_access_pin("123456"));
        assert!(!valid_access_pin("12345"));
        assert!(!valid_access_pin("12345a"));
        let generated_pin = generate_access_pin().expect("生成访问码失败");
        assert!(valid_access_pin(&generated_pin));
        assert_eq!(safe_next(Some("/screen_stream")), "/screen_stream");
        assert_eq!(safe_next(Some("//evil.example")), "/screen_stream");
        assert_eq!(safe_next(Some("https://evil.example")), "/screen_stream");
        assert_eq!(escape_html("<a&b>"), "&lt;a&amp;b&gt;");
        let uri: Uri = "/ws?k=123456&x=1".parse().unwrap();
        assert_eq!(query_param(&uri, "k"), Some("123456".to_string()));
        let app_uri: Uri = "/keyboard?k=123456&embed=1".parse().unwrap();
        assert_eq!(strip_query_key(&app_uri, "k"), "/keyboard?embed=1");
        let cookie = access_cookie_header("token", true);
        assert!(cookie.starts_with("kb_access="));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("Secure"));
        assert!(cookie.contains("Max-Age=43200"));
        let http_cookie = access_cookie_header("token", false);
        assert!(http_cookie.starts_with("kb_access_http="));
        assert!(!http_cookie.contains("Secure"));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("foo=1; kb_access=123456"),
        );
        assert_eq!(
            cookie_value(&headers, ACCESS_COOKIE),
            Some("123456".to_string())
        );
        assert!(is_control_route("/mouse_click", &Method::POST));
        assert!(is_control_route("/keyboard", &Method::POST));
        assert!(!is_control_route("/keyboard", &Method::GET));
        assert!(is_control_route("/screen_shot", &Method::GET));
        assert!(!is_control_route("/assets/app.js", &Method::GET));
    }

    /// 访问会话随访问码保存而失效
    #[test]
    fn access_sessions_invalidate() {
        let _guard = ACCESS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let token = issue_access_session().expect("生成会话令牌失败");
        assert!(access_session_valid(&token));
        assert!(!access_session_valid(""));
        clear_access_sessions();
        assert!(!access_session_valid(&token));
    }

    /// 验证 URL 访问码 303 清理、会话 Cookie、安全响应头与 URL 错误尝试限流
    #[tokio::test]
    async fn access_redirect_cookie_and_headers() {
        use tower::ServiceExt;

        let (enabled, pin, _) = access_snapshot();
        if !enabled {
            return;
        }
        let _guard = ACCESS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_access_sessions();
        let addr: std::net::SocketAddr = "192.0.2.77:45678".parse().unwrap();
        let mut request = Request::builder()
            .method("GET")
            .uri(format!("/screen_stream?k={}&embed=1", pin))
            .header(header::HOST, "192.168.1.2:8765")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(addr));
        let response = build_router().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers().get(header::LOCATION).unwrap(),
            "/screen_stream?embed=1"
        );
        assert_eq!(
            response.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        assert!(response.headers().get(header::CONTENT_SECURITY_POLICY).is_some());
        let set_cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(!set_cookie.contains("Secure"));
        let token = set_cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix(&format!("{}=", access_cookie_name(false)))
            .unwrap()
            .to_string();
        assert_ne!(token, pin);

        let mut follow = Request::builder()
            .method("GET")
            .uri("/screen_stream?embed=1")
            .header(header::HOST, "192.168.1.2:8765")
            .header(
                header::COOKIE,
                format!("{}={}", access_cookie_name(false), token)
            )
            .body(axum::body::Body::empty())
            .unwrap();
        follow.extensions_mut().insert(ConnectInfo(addr));
        let response = build_router().oneshot(follow).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = hyper::body::to_bytes(response.into_body()).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("<div id=\"app\">"));

        let wrong = if pin == "000000" { "111111" } else { "000000" };
        let bad_addr: std::net::SocketAddr = "192.0.2.78:45678".parse().unwrap();
        for attempt in 0..=AUTH_FAIL_LIMIT {
            let mut bad = Request::builder()
                .method("GET")
                .uri(format!("/keyboard?k={}", wrong))
                .header(header::HOST, "192.168.1.2:8765")
                .body(axum::body::Body::empty())
                .unwrap();
            bad.extensions_mut().insert(ConnectInfo(bad_addr));
            let response = build_router().oneshot(bad).await.unwrap();
            if attempt < AUTH_FAIL_LIMIT {
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            } else {
                assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            }
        }
        auth_record_success(bad_addr.ip());
        clear_access_sessions();

        // HTTPS 路由应签发 Secure Cookie，且不受 Host 头中的端口影响
        let mut secure_req = Request::builder()
            .method("GET")
            .uri(format!("/screen_stream?k={}&embed=1", pin))
            .header(header::HOST, "192.168.1.2:8765")
            .body(axum::body::Body::empty())
            .unwrap();
        secure_req.extensions_mut().insert(ConnectInfo(addr));
        let response = build_router_with_scheme(true)
            .oneshot(secure_req)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let secure_cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(secure_cookie.starts_with("kb_access="));
        assert!(secure_cookie.contains("Secure"));
        clear_access_sessions();
    }

    /// 连续错误访问码后按 IP 锁定并在成功后解除
    #[test]
    fn auth_rate_limit_locks_after_failures() {
        let ip: IpAddr = "192.0.2.10".parse().unwrap();
        auth_record_success(ip);
        for _ in 0..(AUTH_FAIL_LIMIT - 1) {
            assert_eq!(auth_record_failure(ip), None);
        }
        assert_eq!(auth_record_failure(ip), Some(30));
        assert!(auth_lock_remaining(ip).is_some());
        auth_record_success(ip);
        assert_eq!(auth_lock_remaining(ip), None);
    }
}
