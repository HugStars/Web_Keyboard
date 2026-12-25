use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE},
    RegKey,
};

/// 当前用户开机自启注册表路径（无需管理员权限）
const RUN_KEY_CURRENT_USER: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 旧版本使用的机器级开机自启路径（仅兼容读取与清理）
const RUN_KEY_LEGACY: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
/// 应用设置键
const SETTINGS_KEY: &str = r"Software\WebKeyBoard";
/// 开机自启注册表值名
const RUN_VALUE_NAME: &str = "Web_KeyBoard";
/// 静默自启参数
const ARG_SILENT: &str = "--silent-autostart";
/// 普通自启参数（显示窗口并自动隐藏）
const ARG_AUTOSTART: &str = "--autostart";
/// 当前用户 exe 兼容性标记键
const APP_COMPAT_LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
/// 旧式 32 位视图的兼容性标记键（兼容“为所有用户更改设置”的写入位置）
const APP_COMPAT_LAYERS_WOW: &str =
    r"Software\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
/// 兼容性设置导致开机自启失效时的提示文案
pub const RUNASADMIN_WARNING: &str = concat!(
    "检测到已勾选“以管理员身份运行此程序”，Windows 不会在开机自启时提升权限，",
    "Run 启动项会静默失败；请右键程序 → 属性 → 兼容性取消该勾选后重试"
);

/// 已登记的开机自启信息
pub struct AutostartEntry {
    pub path: String,
    pub silent: bool,
    pub has_args: bool,
}

/// 解析注册表中的启动命令行
/// @param {&str} raw Run 注册表原始值
/// @returns {AutostartEntry} 路径与参数信息
fn parse_command(raw: &str) -> AutostartEntry {
    let trimmed = raw.trim();
    let (path, rest) = if let Some(stripped) = trimmed.strip_prefix('"') {
        match stripped.find('"') {
            Some(index) => (
                stripped[..index].to_string(),
                stripped[index + 1..].trim().to_string(),
            ),
            None => (trimmed.to_string(), String::new()),
        }
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let suffix_silent = format!(" {}", ARG_SILENT);
        let suffix_normal = format!(" {}", ARG_AUTOSTART);
        if lower.ends_with(&suffix_silent) {
            (
                trimmed[..trimmed.len() - suffix_silent.len()].trim().to_string(),
                ARG_SILENT.to_string(),
            )
        } else if lower.ends_with(&suffix_normal) {
            (
                trimmed[..trimmed.len() - suffix_normal.len()].trim().to_string(),
                ARG_AUTOSTART.to_string(),
            )
        } else {
            (trimmed.to_string(), String::new())
        }
    };
    let silent = rest.contains(ARG_SILENT);
    let has_args = rest.contains(ARG_AUTOSTART) || silent;
    AutostartEntry {
        path,
        silent,
        has_args,
    }
}

/// 读取指定注册表视图中 exe 的兼容性标记
/// @param {RegKey} root 根键
/// @param {&str} subkey Layers 子键路径
/// @param {&str} path 可执行文件完整路径（即值名）
/// @returns {bool} 标记包含 RUNASADMIN 时返回 true
fn layer_has_run_as_admin(root: RegKey, subkey: &str, path: &str) -> bool {
    let Ok(key) = root.open_subkey(subkey) else {
        return false;
    };
    let Ok(raw) = key.get_value::<String, _>(path) else {
        return false;
    };
    raw.to_ascii_uppercase().contains("RUNASADMIN")
}

/// 判断可执行文件是否被兼容性设置要求“以管理员身份运行”
/// @param {&str} path 可执行文件完整路径
/// @returns {bool} HKCU 或 HKLM 任一视图设置了 RUNASADMIN 时返回 true
pub fn run_as_admin_compat_enabled(path: &str) -> bool {
    layer_has_run_as_admin(RegKey::predef(HKEY_CURRENT_USER), APP_COMPAT_LAYERS, path)
        || layer_has_run_as_admin(RegKey::predef(HKEY_LOCAL_MACHINE), APP_COMPAT_LAYERS, path)
        || layer_has_run_as_admin(RegKey::predef(HKEY_LOCAL_MACHINE), APP_COMPAT_LAYERS_WOW, path)
}

/// 读取已配置的开机自启信息，优先当前用户，其次兼容旧机器级配置
/// @returns {Option<AutostartEntry>} 启动项信息
pub fn get_autostart() -> Option<AutostartEntry> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(RUN_KEY_CURRENT_USER) {
        if let Ok(raw) = key.get_value::<String, _>(RUN_VALUE_NAME) {
            return Some(parse_command(&raw));
        }
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey(RUN_KEY_LEGACY).ok()?;
    key.get_value::<String, _>(RUN_VALUE_NAME)
        .ok()
        .map(|raw| parse_command(&raw))
}

/// 读取旧版本写入的机器级开机自启项（只读）
/// @returns {Option<String>} 旧版启动命令行，不存在返回 None
pub fn legacy_autostart_command() -> Option<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = hklm.open_subkey(RUN_KEY_LEGACY).ok()?;
    key.get_value::<String, _>(RUN_VALUE_NAME).ok()
}

/// 清理旧版本写入的机器级开机自启项
/// @returns {Result<Option<String>, String>} 返回被删除的旧命令；无权限时返回错误
pub fn cleanup_legacy_autostart() -> Result<Option<String>, String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = match hklm.open_subkey_with_flags(RUN_KEY_LEGACY, KEY_READ | KEY_WRITE) {
        Ok(key) => key,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("打开旧版机器级开机自启项失败: {}", err)),
    };
    let raw = match key.get_value::<String, _>(RUN_VALUE_NAME) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("读取旧版机器级开机自启项失败: {}", err)),
    };
    key.delete_value(RUN_VALUE_NAME)
        .map_err(|err| format!("删除旧版机器级开机自启项失败: {}", err))?;
    Ok(Some(raw))
}

/// 写入开机自启命令到当前用户注册表（不需要管理员权限）
/// @param {&str} path 当前程序完整路径
/// @param {bool} silent 是否静默自启（不显示主界面）
/// @returns {Result<(), String>} 写入结果
pub fn enable_autostart(path: &str, silent: bool) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(RUN_KEY_CURRENT_USER)
        .map_err(|e| format!("打开开机自启注册表失败: {}", e))?;
    let arg = if silent { ARG_SILENT } else { ARG_AUTOSTART };
    let command = format!("\"{}\" {}", path, arg);
    key.set_value(RUN_VALUE_NAME, &command)
        .map_err(|e| format!("写入开机自启失败: {}", e))?;
    // 旧版本可能写入过 32 位 HKLM Run 项，能清理时一并清理，避免开机启动两个版本
    let _ = cleanup_legacy_autostart();
    Ok(())
}

/// 删除开机自启项（当前用户 + 兼容清理旧机器级配置）
/// @returns {Result<(), String>} 删除结果
pub fn disable_autostart() -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey_with_flags(RUN_KEY_CURRENT_USER, KEY_WRITE) {
        match key.delete_value(RUN_VALUE_NAME) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("删除开机自启失败: {}", err)),
        }
    }
    let _ = cleanup_legacy_autostart();
    Ok(())
}

/// 读取静默自启偏好设置
/// @returns {bool} 是否静默自启
pub fn get_silent_option() -> bool {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey(SETTINGS_KEY)
        .ok()
        .and_then(|key| key.get_value::<u32, _>("SilentAutostart").ok())
        .map(|value| value != 0)
        .unwrap_or(false)
}

/// 保存静默自启偏好设置
/// @param {bool} silent 是否静默自启
/// @returns {Result<(), String>} 保存结果
pub fn set_silent_option(silent: bool) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(SETTINGS_KEY)
        .map_err(|e| format!("打开设置注册表失败: {}", e))?;
    key.set_value("SilentAutostart", &(if silent { 1u32 } else { 0u32 }))
        .map_err(|e| format!("保存静默自启设置失败: {}", e))
}
