//! 简单文件日志：写入 `%LOCALAPPDATA%\KeyBoard\logs\KeyBoard.log`，超过 512KB 滚动为 `.old.log`。

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use windows::Win32::System::SystemInformation::GetLocalTime;

/// 单个日志文件大小上限
const MAX_LOG_BYTES: u64 = 512 * 1024;
static LOG_FILE: OnceLock<Mutex<Option<File>>> = OnceLock::new();

/// 日志目录路径
/// @returns {PathBuf} 日志目录
pub fn log_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("KeyBoard").join("logs")
}

/// 日志文件完整路径
/// @returns {PathBuf} 日志文件路径
pub fn log_path() -> PathBuf {
    log_dir().join("KeyBoard.log")
}

/// 安装 panic 日志钩子，异常时记录线程、位置与信息
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let message = if let Some(text) = info.payload().downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = info.payload().downcast_ref::<String>() {
            text.clone()
        } else {
            "unknown panic payload".to_string()
        };
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let line = format!(
            "[{}] [PANIC] thread '{}': {} ({})\n",
            timestamp(),
            thread_name,
            message,
            location
        );
        let dir = log_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("KeyBoard.log"))
        {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
        default_hook(info);
    }));
}

/// 初始化日志系统并记录启动信息
pub fn init() {
    install_panic_hook();
    let _ = LOG_FILE.get_or_init(|| Mutex::new(open_log()));
    info(&format!("==== Web KeyBoard v{} 启动 ====", env!("CARGO_PKG_VERSION")));
    info(&format!("日志文件: {}", log_path().display()));
}

/// 打开日志文件，过大时滚动旧日志
/// @returns {Option<File>} 日志文件句柄
fn open_log() -> Option<File> {
    let dir = log_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("KeyBoard.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            let old = dir.join("KeyBoard.old.log");
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&path, &old);
        }
    }
    OpenOptions::new().create(true).append(true).open(&path).ok()
}

/// 生成本地时间戳
/// @returns {String} 格式如 2026-01-01 12:00:00.000
fn timestamp() -> String {
    let now = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, now.wMilliseconds
    )
}

/// 向日志文件追加一行
/// @param {&str} level 日志级别
/// @param {&str} message 日志内容
fn write_line(level: &str, message: &str) {
    let line = format!("[{}] [{}] {}\n", timestamp(), level, message);
    let mutex = LOG_FILE.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = open_log();
    }
    if let Some(file) = guard.as_mut() {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

/// 写入普通信息日志
/// @param {&str} message 日志内容
pub fn info(message: &str) {
    write_line("INFO", message);
}

/// 写入警告日志
/// @param {&str} message 日志内容
pub fn warn(message: &str) {
    write_line("WARN", message);
}

/// 写入错误日志
/// @param {&str} message 日志内容
pub fn error(message: &str) {
    write_line("ERROR", message);
}
