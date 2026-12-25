//! 管理员权限开机自启：通过任务计划程序在用户登录时以最高权限启动程序。

use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio}
};

/// 任务计划名称
const TASK_NAME: &str = "Web_Keyboard_Autostart";
/// 供 PowerShell 读取的目标程序路径环境变量
const EXE_ENV: &str = "WEB_KEYBOARD_AUTOSTART_EXE";
/// 隐藏子进程控制台窗口
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 提权安装管理员自启任务参数
const ARG_INSTALL: &str = "--install-autostart-task";
/// 提权删除管理员自启任务参数
const ARG_REMOVE: &str = "--remove-autostart-task";

/// 创建管理员登录自启任务（登录触发、最高权限、长期运行）
const PS_INSTALL_TASK: &str = r#"
$ProgressPreference = 'SilentlyContinue'
$ErrorActionPreference = 'Stop'
$exe = $env:WEB_KEYBOARD_AUTOSTART_EXE
$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute $exe -Argument '--autostart'
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds 0) -MultipleInstances IgnoreNew
Register-ScheduledTask -TaskName 'Web_Keyboard_Autostart' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null
"#;

/// 删除管理员登录自启任务（不存在时视为成功）
const PS_REMOVE_TASK: &str = r#"
$ProgressPreference = 'SilentlyContinue'
$task = $null
try {
    $task = Get-ScheduledTask -TaskName 'Web_Keyboard_Autostart' -ErrorAction Stop
} catch {
    $task = $null
}
if ($task) {
    Unregister-ScheduledTask -TaskName 'Web_Keyboard_Autostart' -Confirm:$false -ErrorAction Stop
}
"#;

/// 执行隐藏窗口的 PowerShell 脚本
/// @param {&str} script 要执行的脚本
/// @returns {Result<(bool, String, String), String>} 是否成功、标准输出、标准错误
fn run_powershell(script: &str) -> Result<(bool, String, String), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("获取当前程序路径失败: {}", e))?
        .to_string_lossy()
        .to_string();
    let encoded = crate::firewall::encode_powershell_command(script);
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

/// 查询管理员自启任务是否存在
/// @returns {bool} 存在返回 true
pub fn task_exists() -> bool {
    Command::new("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// 当前进程内创建管理员自启任务（需要管理员权限）
/// @returns {Result<(), String>} 创建结果
fn install_task() -> Result<(), String> {
    let (ok, stdout, stderr) = run_powershell(PS_INSTALL_TASK)?;
    if ok {
        Ok(())
    } else {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        Err(format!("创建管理员自启任务失败: {}", detail))
    }
}

/// 当前进程内删除管理员自启任务（需要管理员权限）
/// @returns {Result<(), String>} 删除结果
fn remove_task() -> Result<(), String> {
    let (ok, stdout, stderr) = run_powershell(PS_REMOVE_TASK)?;
    if ok {
        Ok(())
    } else {
        let detail = if stderr.is_empty() { stdout } else { stderr };
        Err(format!("删除管理员自启任务失败: {}", detail))
    }
}

/// 通过 UAC 提权创建管理员自启任务
/// @returns {Result<(), String>} 创建结果
pub fn install_elevated() -> Result<(), String> {
    crate::command_sys::run_current_program_elevated_wait(ARG_INSTALL).map_err(|err| {
        crate::logging::warn(&format!("请求管理员权限安装自启任务失败: {}", err));
        "未获得管理员授权，管理员自启未开启".to_string()
    })
}

/// 通过 UAC 提权删除管理员自启任务
/// @returns {Result<(), String>} 删除结果
pub fn remove_elevated() -> Result<(), String> {
    crate::command_sys::run_current_program_elevated_wait(ARG_REMOVE).map_err(|err| {
        crate::logging::warn(&format!("请求管理员权限移除自启任务失败: {}", err));
        "未获得管理员授权，管理员自启未关闭".to_string()
    })
}

/// 处理管理员自启任务维护内部参数（提权子进程入口）
/// @param {&[String]} args 启动参数
/// @returns {bool} 是否为内部维护参数（调用方应直接退出）
pub fn handle_cli_action(args: &[String]) -> bool {
    if args.iter().any(|arg| arg == ARG_INSTALL) {
        match install_task() {
            Ok(()) => crate::logging::info("已创建管理员开机自启任务"),
            Err(err) => {
                crate::logging::error(&err);
                std::process::exit(1);
            }
        }
        return true;
    }
    if args.iter().any(|arg| arg == ARG_REMOVE) {
        match remove_task() {
            Ok(()) => crate::logging::info("已删除管理员开机自启任务"),
            Err(err) => {
                crate::logging::error(&err);
                std::process::exit(1);
            }
        }
        return true;
    }
    false
}
