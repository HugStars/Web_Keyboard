// ! 关闭在 Windows 启动时显示的控制台黑窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart_task;
mod capture;
mod command_reg;
mod command_sys;
mod command_ws;
mod firewall;
mod h264_encoder;
mod h264_stream;
mod input;
mod jpeg_encode;
mod logging;
mod native_ui;
mod screen_stream;
mod sysadmin;
mod utils;

/// 启动 Web 服务并打开原生桌面界面
fn main() {
    logging::init();
    let args: Vec<String> = std::env::args().collect();
    logging::info(&format!("启动参数: {:?}", args));
    if firewall::handle_cli_action(&args) {
        return;
    }
    if autostart_task::handle_cli_action(&args) {
        return;
    }
    let restart_launch = args.iter().any(|arg| arg == "--restart");
    let _instance_guard = match native_ui::acquire_single_instance(restart_launch) {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            logging::info("检测到已有实例，已激活现有窗口并退出当前进程");
            return;
        }
        Err(err) => {
            logging::error(&err);
            eprintln!("{}", err);
            return;
        }
    };
    let skip_firewall = args
        .iter()
        .any(|arg| arg == "--silent-autostart" || arg == "--autostart");
    let mut startup_warning = firewall::prepare_before_start(skip_firewall);

    // 旧版本在 32 位 HKLM Run 项写入过 Web_KeyBoard，会在开机时启动旧程序并弹出界面
    if let Some(old_command) = command_reg::legacy_autostart_command() {
        match command_reg::cleanup_legacy_autostart() {
            Ok(Some(_)) => logging::info("已清理旧版机器级开机自启项"),
            Ok(None) => {}
            Err(err) => {
                let warning = format!(
                    "检测到旧版开机自启项仍在生效（{}），开机可能启动旧版界面；请以管理员身份删除 HKLM 的 Web_KeyBoard 自启项：{}",
                    old_command, err
                );
                logging::error(&warning);
                startup_warning = Some(match startup_warning {
                    Some(previous) => format!("{}；{}", previous, warning),
                    None => warning
                });
            }
        }
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            let text = format!("初始化异步运行时失败: {}", err);
            logging::error(&text);
            eprintln!("{}", text);
            return;
        }
    };

    let server_result = runtime.block_on(command_ws::web_server());
    let (
        http_port,
        https_port,
        screen_url_https,
        screen_url_http,
        keyboard_url_https,
        keyboard_url_http,
        service_error,
    ) = match server_result {
        Ok(ports) => {
            logging::info(&format!(
                "Web 服务已启动: HTTP {} / HTTPS {}",
                ports.http_port, ports.https_port
            ));
            let ip = command_sys::get_local_ip();
            let http_base = format!("http://{}:{}", ip, ports.http_port);
            let https_base = if ports.https_port != 0 {
                format!("https://{}:{}", ip, ports.https_port)
            } else {
                String::new()
            };
            let screen_https = if https_base.is_empty() {
                format!("{}/screen_stream", http_base)
            } else {
                format!("{}/screen_stream", https_base)
            };
            let keyboard_https = if https_base.is_empty() {
                format!("{}/keyboard", http_base)
            } else {
                format!("{}/keyboard", https_base)
            };
            (
                ports.http_port,
                ports.https_port,
                screen_https,
                format!("{}/screen_stream", http_base),
                keyboard_https,
                format!("{}/keyboard", http_base),
                None,
            )
        }
        Err(err) => {
            logging::error(&format!("Web 服务启动失败: {}", err));
            (
                0,
                0,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                Some(format!("Web 服务启动失败: {}", err)),
            )
        }
    };

    let exe_path = std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default();
    let autostart_launch = args.iter().any(|arg| {
        arg == "--silent-autostart" || arg == "--autostart"
    });
    let autostart_entry = command_reg::get_autostart();
    let is_same_app = |entry_path: &str| -> bool {
        if entry_path.eq_ignore_ascii_case(&exe_path) {
            return true;
        }
        let old_name = std::path::Path::new(entry_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let new_name = std::path::Path::new(&exe_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        new_name.eq_ignore_ascii_case("Web_Keyboard.exe") && old_name.eq_ignore_ascii_case("KeyBoard.exe")
    };
    let mut autostart = autostart_entry
        .as_ref()
        .map(|entry| is_same_app(&entry.path))
        .unwrap_or(false);
    let mut silent_autostart = command_reg::get_silent_option();
    if autostart {
        if let Some(entry) = &autostart_entry {
            if !entry.has_args || !entry.path.eq_ignore_ascii_case(&exe_path) {
                // 旧版本只写入了路径或仍指向 KeyBoard.exe，补全参数并迁移到新可执行文件
                let _ = command_reg::enable_autostart(&exe_path, silent_autostart);
            }
            // 兼容旧 Run 项以 --silent-autostart 保存静默偏好、但设置值缺失的情况
            if !silent_autostart && entry.silent {
                let _ = command_reg::set_silent_option(true);
                silent_autostart = true;
            }
        }
    }
    let admin_autostart = autostart_task::task_exists();
    if autostart && admin_autostart {
        match command_reg::disable_autostart() {
            Ok(()) => {
                autostart = false;
                logging::info("检测到管理员自启任务，已清理重复的普通开机自启项");
            }
            Err(err) => logging::warn(&format!("清理重复的普通开机自启项失败: {}", err))
        }
    }
    let silent_launch = autostart_launch && silent_autostart;
    if command_reg::run_as_admin_compat_enabled(&exe_path) {
        let warning = command_reg::RUNASADMIN_WARNING.to_string();
        logging::warn(&warning);
        startup_warning = Some(match startup_warning {
            Some(previous) => format!("{}；{}", previous, warning),
            None => warning
        });
    }
    let options = native_ui::UiOptions {
        screen_url_https,
        screen_url_http,
        keyboard_url_https,
        keyboard_url_http,
        http_port,
        https_port,
        service_error,
        exe_path,
        autostart,
        admin_autostart,
        silent_autostart,
        auto_hide: autostart_launch && !silent_launch,
        start_hidden: silent_launch,
        startup_warning,
    };

    if let Err(err) = native_ui::run(options) {
        logging::error(&format!("启动原生界面失败: {}", err));
        eprintln!("启动原生界面失败: {}", err);
    }
    logging::info("程序退出");
    runtime.shutdown_background();
}

