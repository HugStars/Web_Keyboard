//! Windows 防火墙入站规则管理：release 版启动时维护局域网访问放行规则。

use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio}
};

/// 防火墙规则显示名
const RULE_NAME: &str = "Web_Keyboard";
/// 供 PowerShell 读取的目标程序路径环境变量
const EXE_ENV: &str = "WEB_KEYBOARD_FW_EXE";
/// 隐藏子进程控制台窗口
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 清理旧规则、阻止规则与历史同名规则
const PS_CLEAN_RULES: &str = r#"
$ErrorActionPreference = 'Stop'
$filters = @{}
Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | ForEach-Object { $filters[$_.InstanceID] = [string]$_.Program }
Get-NetFirewallRule -Direction Inbound -ErrorAction SilentlyContinue | ForEach-Object {
    $rule = $_
    $program = $filters[$rule.InstanceID]
    if (($program -and ($program -match '(?i)\\web_keyboard\.exe$')) -or ($rule.DisplayName -match '(?i)web[\s_-]?keyboard')) {
        Remove-NetFirewallRule -InputObject $rule
    }
}
"#;

/// 检测当前程序是否已有符合要求的入站放行规则
const PS_CHECK_RULES: &str = r#"
$exe = $env:WEB_KEYBOARD_FW_EXE
$filters = @{}
Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | ForEach-Object { $filters[$_.InstanceID] = [string]$_.Program }
$allowed = $false
$blocked = $false
Get-NetFirewallRule -Direction Inbound -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.Enabled -ne 'True') { return }
    $program = $filters[$_.InstanceID]
    if (-not $program -or ($program -ine $exe)) { return }
    if ($_.Action -eq 'Block') { $blocked = $true; return }
    if ($_.Action -ne 'Allow') { return }
    if ($_.Profile -ne 'Any') { return }
    $port = $_ | Get-NetFirewallPortFilter -ErrorAction SilentlyContinue
    $addr = $_ | Get-NetFirewallAddressFilter -ErrorAction SilentlyContinue
    if (-not $port -or -not $addr) { return }
    if (($port.Protocol -join ',') -ine 'TCP') { return }
    if (($port.LocalPort -join ',') -ine 'Any') { return }
    if (($addr.RemoteAddress -join ',') -ine 'LocalSubnet') { return }
    $allowed = $true
}
if ($allowed -and -not $blocked) { 'ok' } else { 'missing' }
"#;

/// 将 PowerShell 脚本编码为 UTF-16LE Base64，供 -EncodedCommand 使用
/// @param {&str} script PowerShell 脚本
/// @returns {String} Base64 编码文本
pub(crate) fn encode_powershell_command(script: &str) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut data = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        data.push((unit & 0xFF) as u8);
        data.push((unit >> 8) as u8);
    }
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// 执行 PowerShell 命令
/// @param {&str} script 要执行的脚本
/// @returns {Result<(bool, String, String), String>} 是否成功、标准输出、标准错误
fn run_powershell(script: &str) -> Result<(bool, String, String), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("获取当前程序路径失败: {}", e))?
        .to_string_lossy()
        .to_string();
    let encoded = encode_powershell_command(script);
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded
        ])
        .env(EXE_ENV, &exe)
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("调用 PowerShell 失败: {}", e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Ok((output.status.success(), stdout, stderr))
}

/// 清理相关入站规则并添加当前程序的局域网 TCP 放行规则
/// @returns {Result<String, String>} 执行结果说明
fn install_rules() -> Result<String, String> {
    let script = format!(
        "{}\n$ErrorActionPreference = 'Stop'\nNew-NetFirewallRule -DisplayName '{}' -Direction Inbound -Program $env:{} -Protocol TCP -RemoteAddress LocalSubnet -Action Allow -Profile Any -Enabled True | Out-Null\n",
        PS_CLEAN_RULES, RULE_NAME, EXE_ENV
    );
    let (ok, stdout, stderr) = run_powershell(&script)?;
    if !ok {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!("配置防火墙规则失败: {}", detail));
    }
    Ok(format!("已配置 Windows 防火墙规则: {}", RULE_NAME))
}

/// 删除当前程序相关的全部入站防火墙规则
/// @returns {Result<String, String>} 执行结果说明
fn remove_rules() -> Result<String, String> {
    let (ok, stdout, stderr) = run_powershell(PS_CLEAN_RULES)?;
    if !ok {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!("删除防火墙规则失败: {}", detail));
    }
    Ok("已清理 Windows 防火墙规则".to_string())
}

/// 查询当前程序是否存在可用的入站放行规则
/// @returns {Result<bool, String>} 是否存在可用放行规则
fn rule_status() -> Result<bool, String> {
    let (ok, stdout, stderr) = run_powershell(PS_CHECK_RULES)?;
    if !ok {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        return Err(format!("查询防火墙规则失败: {}", detail));
    }
    Ok(stdout
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("ok")))
}

/// 处理防火墙维护内部参数（安装/卸载/提权子进程）
/// @param {&[String]} args 启动参数
/// @returns {bool} 是否为内部维护参数（调用方应直接退出）
pub fn handle_cli_action(args: &[String]) -> bool {
    if args.iter().any(|arg| arg == "--install-firewall-rule") {
        match install_rules() {
            Ok(message) => crate::logging::info(&message),
            Err(err) => {
                crate::logging::error(&err);
                std::process::exit(1);
            }
        }
        return true;
    }
    if args.iter().any(|arg| arg == "--remove-firewall-rule") {
        match remove_rules() {
            Ok(message) => crate::logging::info(&message),
            Err(err) => {
                crate::logging::error(&err);
                std::process::exit(1);
            }
        }
        return true;
    }
    false
}

/// 快速检查系统中是否存在包含当前程序路径的 Web_Keyboard 规则
/// @returns {Option<bool>} true 存在、false 不存在、None 查询失败
fn rule_exists_fast() -> Option<bool> {
    let exe = std::env::current_exe()
        .ok()?
        .to_string_lossy()
        .to_lowercase();
    let output = Command::new("netsh.exe")
        .args(["advfirewall", "firewall", "show", "rule", "name=Web_Keyboard"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return Some(false);
    }
    let text = crate::sysadmin::decode_output(&output.stdout).to_lowercase();
    Some(text.contains(&exe))
}

/// 同步请求管理员权限配置防火墙规则并等待完成，失败时返回界面提示
/// @returns {Option<String>} 需要展示给用户的警告
fn prompt_elevated() -> Option<String> {
    match crate::command_sys::run_current_program_elevated_wait("--install-firewall-rule") {
        Ok(()) => None,
        Err(err) => {
            crate::logging::warn(&format!("请求管理员权限配置防火墙未完成: {}", err));
            Some("未获得管理员授权，防火墙规则未添加，局域网设备可能无法访问".to_string())
        }
    }
}

/// 启动时准备防火墙规则：缺少规则时在监听端口前同步完成提权安装，避免触发系统防火墙弹窗
/// @param {bool} skip 是否跳过（静默自启、内部参数等）
/// @returns {Option<String>} 需要展示给用户的警告
pub fn prepare_before_start(skip: bool) -> Option<String> {
    if skip || cfg!(debug_assertions) {
        return None;
    }
    match rule_exists_fast() {
        Some(true) => {
            // 规则存在时后台完整校验，清理路径不一致或历史阻止规则
            std::thread::spawn(|| match rule_status() {
                Ok(true) => {}
                Ok(false) => {
                    let _ = prompt_elevated();
                }
                Err(err) => crate::logging::warn(&err)
            });
            None
        }
        Some(false) | None => {
            crate::logging::warn("未检测到允许局域网访问的防火墙规则，正在请求管理员权限添加");
            prompt_elevated()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证脚本 UTF-16LE Base64 编码
    #[test]
    fn encode_powershell_utf16le() {
        assert_eq!(encode_powershell_command("A"), "QQA=");
        assert_eq!(encode_powershell_command("abc"), "YQBiAGMA");
    }
}
