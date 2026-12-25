use std::ffi::c_void;

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        lp_operation: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show_cmd: i32
    ) -> *mut c_void;
}

/// 将字符串编码为以 0 结尾的 UTF-16
/// @param {&str} text 原始文本
/// @returns {Vec<u16>} UTF-16 缓冲区
fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 获取本机局域网 IP，失败时回退 127.0.0.1
/// @returns {String} 本机 IPv4 地址
pub fn get_local_ip() -> String {
    local_ipaddress::get().unwrap_or_else(|| "127.0.0.1".to_string())
}

/// 使用系统默认浏览器打开网址
/// @param {&str} url 要打开的网址
/// @returns {Result<(), String>} 是否成功调用系统 Shell
pub fn open_url_external(url: &str) -> Result<(), String> {
    let operation = wide_null("open");
    let file = wide_null(url);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1
        )
    };
    if result as isize <= 32 {
        Err(format!(
            "打开浏览器失败，ShellExecuteW 返回 {}",
            result as isize
        ))
    } else {
        Ok(())
    }
}

/// 以管理员身份启动当前程序并等待退出（首次配置防火墙规则时使用）
/// @param {&str} params 命令行参数
/// @returns {Result<(), String>} 提权进程成功完成返回 Ok
pub fn run_current_program_elevated_wait(params: &str) -> Result<(), String> {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::CloseHandle,
            System::{
                Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
                Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE}
            },
            UI::{
                Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
                WindowsAndMessaging::SW_HIDE
            }
        }
    };

    let exe = std::env::current_exe()
        .map_err(|e| format!("获取当前程序路径失败: {}", e))?
        .to_string_lossy()
        .to_string();
    let operation = wide_null("runas");
    let file = wide_null(&exe);
    let parameters = wide_null(params);
    let com_initialized = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok()
    };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(operation.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let result = unsafe { ShellExecuteExW(&mut info) };
    if let Err(err) = result {
        if com_initialized {
            unsafe {
                CoUninitialize();
            }
        }
        return Err(format!("请求管理员权限失败或已取消: {}", err.message()));
    }
    if info.hProcess.0.is_null() {
        if com_initialized {
            unsafe {
                CoUninitialize();
            }
        }
        return Err("提权进程未返回有效句柄".to_string());
    }
    let wait = unsafe { WaitForSingleObject(info.hProcess, INFINITE) };
    let mut exit_code = 0u32;
    let exit_ok = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) }.is_ok();
    let _ = unsafe { CloseHandle(info.hProcess) };
    if com_initialized {
        unsafe {
            CoUninitialize();
        }
    }
    if wait.0 == 0 && (!exit_ok || exit_code == 0) {
        Ok(())
    } else {
        Err(format!(
            "提权进程退出异常（wait={}, code={}）",
            wait.0, exit_code
        ))
    }
}
