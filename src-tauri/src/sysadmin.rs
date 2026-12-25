//! CMD 命令执行与简易任务管理器（结束 / 重启进程）。

use std::{
    io::Read,
    mem::size_of,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;

/// 隐藏子进程控制台窗口
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 单次命令最大输出字节数
const MAX_OUTPUT: usize = 32 * 1024;
/// 命令最大执行时长
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
/// 命令结束后输出当前目录的标记
const CWD_MARKER: &str = "__WK_CWD__";

/// 任务管理器进程条目
#[derive(Clone, Serialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub memory_mb: f32,
}

/// 从命令输出中分离当前目录标记行
/// @param {&str} output CMD 标准输出
/// @returns {(String, Option<String>)} 清理后的输出与新的工作目录
fn split_command_cwd(output: &str) -> (String, Option<String>) {
    let Some(pos) = output.rfind(CWD_MARKER) else {
        return (output.to_string(), None);
    };
    let marker_end = pos + CWD_MARKER.len();
    let Some(first_nl) = output[marker_end..].find('\n') else {
        return (output.to_string(), None);
    };
    let cwd_start = marker_end + first_nl + 1;
    let cwd_rest = &output[cwd_start..];
    let cwd_len = cwd_rest.find('\n').unwrap_or(cwd_rest.len());
    let cwd = cwd_rest[..cwd_len].trim().trim_matches('"').to_string();
    if cwd.is_empty() {
        return (output.to_string(), None);
    }
    let remove_end = if cwd_len < cwd_rest.len() {
        cwd_start + cwd_len + 1
    } else {
        output.len()
    };
    let mut rest = String::with_capacity(output.len());
    rest.push_str(&output[..pos]);
    rest.push_str(&output[remove_end..]);
    (rest, Some(cwd))
}

/// 将常见 Unix 风格命令名映射为 CMD 等价命令
/// @param {&str} token 命令名
/// @returns {Option<&'static str>} CMD 替换文本
fn map_unix_command(token: &str) -> Option<&'static str> {
    if token.eq_ignore_ascii_case("ls") {
        Some("dir")
    } else if token.eq_ignore_ascii_case("ll") {
        Some("dir /a")
    } else if token.eq_ignore_ascii_case("pwd") {
        Some("cd")
    } else if token.eq_ignore_ascii_case("cat") {
        Some("type")
    } else if token.eq_ignore_ascii_case("cp") {
        Some("copy /Y")
    } else if token.eq_ignore_ascii_case("mv") {
        Some("move /Y")
    } else if token.eq_ignore_ascii_case("rm") {
        Some("del /Q")
    } else {
        None
    }
}

/// 兼容映射常见 Unix 命令名为 CMD 命令（仅处理各命令段起始命令名，保留参数与引号）
/// @param {&str} command 用户输入的命令
/// @returns {String} 映射后的命令
fn map_unix_command_aliases(command: &str) -> String {
    let bytes = command.as_bytes();
    let mut out = String::with_capacity(command.len() + 16);
    let mut index = 0usize;
    let mut expect_command = true;
    while index < bytes.len() {
        let ch = command[index..].chars().next().unwrap();
        if expect_command && ch.is_whitespace() {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        if expect_command && bytes[index] != b'"' {
            let start = index;
            while index < bytes.len() {
                let byte = bytes[index];
                if byte >= 0x80 {
                    let next = command[index..].chars().next().unwrap();
                    if next.is_whitespace() {
                        break;
                    }
                    index += next.len_utf8();
                    continue;
                }
                if byte.is_ascii_whitespace()
                    || matches!(byte, b'&' | b'|' | b'<' | b'>' | b'(' | b')')
                {
                    break;
                }
                index += 1;
            }
            let token = &command[start..index];
            if let Some(replacement) = map_unix_command(token) {
                out.push_str(replacement);
            } else {
                out.push_str(token);
            }
            expect_command = false;
            continue;
        }
        if bytes[index] == b'"' {
            let start = index;
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'^' && index + 1 < bytes.len() {
                    index += 2;
                    continue;
                }
                if bytes[index] == b'"' {
                    index += 1;
                    break;
                }
                let next = command[index..].chars().next().unwrap();
                index += next.len_utf8();
            }
            out.push_str(&command[start..index]);
            expect_command = false;
            continue;
        }
        if bytes[index] == b'^' && index + 1 < bytes.len() {
            out.push('^');
            index += 1;
            let next = command[index..].chars().next().unwrap();
            out.push(next);
            index += next.len_utf8();
            continue;
        }
        if bytes[index] == b'&' || bytes[index] == b'|' {
            while index < bytes.len() && (bytes[index] == b'&' || bytes[index] == b'|') {
                out.push(bytes[index] as char);
                index += 1;
            }
            expect_command = true;
            continue;
        }
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// 为跨盘符的 cd / chdir 自动补全 /d，便于直接切换盘符与目录
/// @param {&str} command 用户输入的命令
/// @returns {String} 规范化后的命令
fn normalize_cd_command(command: &str) -> String {
    let trimmed = command.trim_start();
    let leading = command.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let mut index = usize::from(bytes.first() == Some(&b'@'));
    let token_start = index;
    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        index += 1;
    }
    let token = &trimmed[token_start..index];
    if !token.eq_ignore_ascii_case("cd") && !token.eq_ignore_ascii_case("chdir") {
        return command.to_string();
    }
    if index >= bytes.len() || !bytes[index].is_ascii_whitespace() {
        return command.to_string();
    }
    let token_end = index;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let arg_start = index;
    let arg = &trimmed[arg_start..];
    if arg.is_empty() {
        return command.to_string();
    }
    let arg_bytes = arg.as_bytes();
    if arg_bytes.first() == Some(&b'/')
        && arg_bytes.get(1).is_some_and(|b| *b == b'd' || *b == b'D')
        && arg_bytes
            .get(2)
            .is_none_or(|b| b.is_ascii_whitespace())
    {
        return command.to_string();
    }
    let path = arg.strip_prefix('"').unwrap_or(arg);
    let path_bytes = path.as_bytes();
    let is_drive_path = path_bytes.len() >= 2
        && path_bytes[0].is_ascii_alphabetic()
        && path_bytes[1] == b':';
    if !is_drive_path {
        return command.to_string();
    }
    let mut normalized = String::with_capacity(command.len() + 4);
    normalized.push_str(&command[..leading + token_end]);
    normalized.push_str(" /d ");
    normalized.push_str(&command[leading + arg_start..]);
    normalized
}

/// 包装用户命令，保留退出码并在结尾输出工作目录标记
/// @param {&str} command 已规范化的用户命令
/// @returns {String} 传给 cmd /C 的完整命令文本
fn wrap_command(command: &str) -> String {
    // 用户命令执行期间关闭延迟展开以保留感叹号，结束后恢复并记录退出码与工作目录
    format!(
        "chcp 65001>nul & setlocal DisableDelayedExpansion & {} & setlocal EnableDelayedExpansion & set __WK_ERR=!errorlevel! & echo {} & cd & exit /b !__WK_ERR!",
        command, CWD_MARKER
    )
}

/// 启动管道捕获线程，最多保留 MAX_OUTPUT 字节
/// @param {Option<Box<dyn Read + Send>>} reader 管道读取端
/// @returns {Arc<Mutex<Vec<u8>>>} 输出缓冲
fn spawn_pipe_capture(reader: Option<Box<dyn Read + Send>>) -> Arc<Mutex<Vec<u8>>> {
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let Some(mut reader) = reader else {
        return buf;
    };
    let target = buf.clone();
    thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut guard = target.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.len() < MAX_OUTPUT {
                        let remaining = MAX_OUTPUT - guard.len();
                        let take = remaining.min(n);
                        guard.extend_from_slice(&chunk[..take]);
                    }
                }
            }
        }
    });
    buf
}

/// 等待子进程结束，超时则终止
/// @param {&mut std::process::Child} child 子进程
/// @returns {(Option<std::process::ExitStatus>, bool)} 退出状态与是否超时
fn wait_with_timeout(
    child: &mut std::process::Child,
) -> (Option<std::process::ExitStatus>, bool) {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return (Some(status), false),
            Ok(None) => {
                if start.elapsed() >= COMMAND_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return (None, true);
                }
                thread::sleep(Duration::from_millis(30));
            }
            Err(_) => return (None, false),
        }
    }
}

/// 整理命令输出、退出码与超时错误
/// @param {&str} out 标准输出
/// @param {&str} err 标准错误
/// @param {bool} timed_out 是否超时
/// @param {Option<std::process::ExitStatus>} status 退出状态
/// @returns {Result<String, String>} 输出文本或错误
fn format_command_result(
    out: &str,
    err: &str,
    timed_out: bool,
    status: Option<std::process::ExitStatus>,
) -> Result<String, String> {
    let mut text = String::new();
    if !out.is_empty() {
        text.push_str(out);
    }
    if !err.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(err);
    }
    if timed_out {
        let prefix = format!("命令执行超时（{} 秒）", COMMAND_TIMEOUT.as_secs());
        return Err(if text.is_empty() {
            prefix
        } else {
            format!("{}\n{}", prefix, text)
        });
    }
    let code = status.and_then(|s| s.code()).unwrap_or(-1);
    if text.is_empty() {
        text = if code == 0 {
            "(无输出)".to_string()
        } else {
            format!("(退出码 {})", code)
        };
    } else if code != 0 {
        text.push_str(&format!("\n[退出码 {}]", code));
    }
    Ok(text)
}

/// 执行 CMD 命令并返回合并输出，同时保留工作目录
/// @param {&str} command 命令文本
/// @param {&mut PathBuf} cwd 当前工作目录，命令内切换后同步更新
/// @returns {Result<String, String>} 输出文本或错误
pub fn run_command(command: &str, cwd: &mut PathBuf) -> Result<String, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("请输入要执行的命令".to_string());
    }
    if command.chars().count() > 2000 {
        return Err("命令过长（最多 2000 字符）".to_string());
    }
    if !cwd.is_dir() {
        *cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(r"C:\"));
    }
    let preview: String = command.chars().take(160).collect();
    let mapped = map_unix_command_aliases(command);
    crate::logging::info(&format!("执行 CMD 命令: {}", preview));
    let wrapped = wrap_command(&normalize_cd_command(&mapped));
    let mut child = Command::new("cmd.exe")
        .args(["/V:ON", "/D", "/S", "/C"])
        .raw_arg(&wrapped)
        .current_dir(&*cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("启动 cmd 失败: {}", e))?;

    let stdout_buf = spawn_pipe_capture(
        child.stdout.take().map(|reader| Box::new(reader) as Box<dyn Read + Send>),
    );
    let stderr_buf = spawn_pipe_capture(
        child.stderr.take().map(|reader| Box::new(reader) as Box<dyn Read + Send>),
    );
    let (status, timed_out) = wait_with_timeout(&mut child);
    // 给管道读取线程一点收尾时间
    thread::sleep(Duration::from_millis(40));

    let raw_out = decode_output(&stdout_buf.lock().unwrap_or_else(|e| e.into_inner()));
    let (cleaned_out, next_cwd) = split_command_cwd(&raw_out);
    if let Some(dir) = next_cwd {
        *cwd = PathBuf::from(dir);
    }
    let out = cleaned_out
        .trim_end()
        .trim_start_matches('\u{feff}')
        .to_string();
    let err = decode_output(&stderr_buf.lock().unwrap_or_else(|e| e.into_inner()))
        .trim_end()
        .to_string();
    format_command_result(&out, &err, timed_out, status)
}

/// 使用 Windows 代码页解码字节
/// @param {&[u8]} bytes 原始字节
/// @param {u32} code_page 代码页编号
/// @returns {Option<String>} 解码结果
fn decode_with_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    if bytes.is_empty() {
        return Some(String::new());
    }
    unsafe {
        let needed = MultiByteToWideChar(
            code_page,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            None,
        );
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            code_page,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        );
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        while wide.last() == Some(&0) {
            wide.pop();
        }
        Some(String::from_utf16_lossy(&wide))
    }
}

/// 自动识别命令输出编码（UTF-16LE / UTF-8 / 当前系统 OEM 或 ANSI 代码页）
/// @param {&[u8]} bytes 子进程原始输出
/// @returns {String} 解码后的文本
pub(crate) fn decode_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    // UTF-16LE：奇数位出现较多 0 字节（ASCII 为主的 UTF-16LE 文本）
    if bytes.len() >= 4 && bytes.len() % 2 == 0 {
        let units = bytes.len() / 2;
        let odd_nulls = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        let even_nulls = bytes.iter().step_by(2).filter(|&&b| b == 0).count();
        if odd_nulls >= 2 && odd_nulls > even_nulls * 2 && odd_nulls * 2 >= units {
            let wide: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            return String::from_utf16_lossy(&wide);
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    use windows::Win32::Globalization::{CP_ACP, CP_OEMCP};
    if let Some(text) = decode_with_code_page(bytes, CP_OEMCP) {
        return text;
    }
    if let Some(text) = decode_with_code_page(bytes, CP_ACP) {
        return text;
    }
    String::from_utf8_lossy(bytes).to_string()
}

/// 将以 0 结尾的 UTF-16 缓冲区转换为字符串
/// @param {&[u16]} buf 缓冲区
/// @returns {String} 字符串
fn utf16_buf_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 读取进程工作集内存（MB）
/// @param {u32} pid 进程 PID
/// @returns {f32} 内存占用，读取失败返回 0
unsafe fn process_memory_mb(pid: u32) -> f32 {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return 0.0;
    };
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let ok = K32GetProcessMemoryInfo(handle, &mut counters, counters.cb);
    let _ = CloseHandle(handle);
    if ok.as_bool() {
        (counters.WorkingSetSize as f64 / 1_048_576.0) as f32
    } else {
        0.0
    }
}

/// 枚举当前所有进程，按内存占用降序排列
/// @returns {Vec<ProcessEntry>} 进程列表
pub fn list_processes() -> Vec<ProcessEntry> {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
    };
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return list;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                let name = utf16_buf_to_string(&entry.szExeFile);
                let memory_mb = (process_memory_mb(pid) * 10.0).round() / 10.0;
                list.push(ProcessEntry {
                    pid,
                    name,
                    memory_mb,
                });
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    list.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    list
}

/// 获取进程可执行文件完整路径
/// @param {u32} pid 进程 PID
/// @returns {Result<PathBuf, String>} 可执行路径
unsafe fn process_exe_path(pid: u32) -> Result<PathBuf, String> {
    use windows::{
        core::PWSTR,
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        .map_err(|e| format!("打开进程失败（可能权限不足）: {}", e))?;
    let mut buffer = vec![0u16; 32768];
    let mut size = buffer.len() as u32;
    let result = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buffer.as_mut_ptr()),
        &mut size,
    );
    let _ = CloseHandle(handle);
    result.map_err(|e| format!("获取进程路径失败: {}", e))?;
    Ok(PathBuf::from(String::from_utf16_lossy(
        &buffer[..size as usize],
    )))
}

/// 结束指定进程
/// @param {u32} pid 进程 PID
/// @returns {Result<(), String>} 操作结果
pub fn kill_process(pid: u32) -> Result<(), String> {
    if pid <= 4 {
        return Err("不能结束系统关键进程".to_string());
    }
    if pid == std::process::id() {
        return Err("不能结束当前控制软件进程".to_string());
    }
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE},
    };
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| format!("无法结束进程 {}（权限不足或进程不存在）: {}", pid, e))?;
        let result = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        if result.is_ok() {
            crate::logging::info(&format!("已结束进程 PID {}", pid));
        }
        result.map_err(|e| format!("结束进程失败: {}", e))
    }
}

/// 结束并重新启动指定进程（以原可执行文件路径启动，不保留原命令行参数）
/// @param {u32} pid 进程 PID
/// @returns {Result<String, String>} 操作说明
pub fn restart_process(pid: u32) -> Result<String, String> {
    if pid <= 4 {
        return Err("不能重启系统关键进程".to_string());
    }
    if pid == std::process::id() {
        return Err("不能在任务管理器里重启当前控制软件进程".to_string());
    }
    let path = unsafe { process_exe_path(pid)? };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("进程")
        .to_string();
    kill_process(pid)?;
    thread::sleep(Duration::from_millis(200));
    let mut command = Command::new(&path);
    if let Some(dir) = path.parent() {
        command.current_dir(dir);
    }
    let child = command
        .spawn()
        .map_err(|e| format!("进程 {} 已结束，但重新启动失败: {}", name, e))?;
    crate::logging::info(&format!(
        "已重启进程 {}（原 PID {} -> 新 PID {}）",
        name,
        pid,
        child.id()
    ));
    Ok(format!("已重启 {}（新 PID {}）", name, child.id()))
}


#[cfg(test)]
mod tests {
    use super::*;

    /// 验证命令输出编码识别：UTF-8 / UTF-16LE / GBK
    #[test]
    fn decode_output_handles_encodings() {
        assert_eq!(decode_output("本地连接".as_bytes()), "本地连接");
        let utf16: Vec<u8> = "OK 测试"
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(decode_output(&utf16), "OK 测试");
        let gbk = [0xB1, 0xBE, 0xB5, 0xD8, 0xC1, 0xAC, 0xBD, 0xD3];
        assert_eq!(
            decode_with_code_page(&gbk, 936).as_deref(),
            Some("本地连接")
        );
    }

    /// 验证常见 Unix 命令别名映射为 CMD 命令
    #[test]
    fn map_unix_aliases_to_cmd() {
        assert_eq!(map_unix_command_aliases("ls"), "dir");
        assert_eq!(map_unix_command_aliases("ll C:\\"), "dir /a C:\\");
        assert_eq!(map_unix_command_aliases("pwd"), "cd");
        assert_eq!(map_unix_command_aliases("cat \"a b.txt\""), "type \"a b.txt\"");
        assert_eq!(map_unix_command_aliases("cp a.txt b.txt"), "copy /Y a.txt b.txt");
        assert_eq!(map_unix_command_aliases("cd D:\\ & ls"), "cd D:\\ & dir");
        assert_eq!(map_unix_command_aliases("echo ls && cat x"), "echo ls && type x");
        assert_eq!(
            map_unix_command_aliases("echo \"a & ls\""),
            "echo \"a & ls\""
        );
    }

    /// 验证工作目录标记可从输出中剥离
    #[test]
    fn split_command_cwd_marker() {
        let raw = "hello\r\n__WK_CWD__\r\nD:\\work dir\r\n";
        let (output, cwd) = split_command_cwd(raw);
        assert_eq!(output.trim(), "hello");
        assert_eq!(cwd.as_deref(), Some("D:\\work dir"));
        let (output, cwd) = split_command_cwd("plain output");
        assert_eq!(output, "plain output");
        assert!(cwd.is_none());
    }

    /// 验证 cd 后工作目录保留到下一条命令，并保留用户命令中的感叹号
    #[test]
    fn run_command_persists_cwd() {
        assert_eq!(
            normalize_cd_command(r#"cd D:\work"#),
            r#"cd /d D:\work"#
        );
        assert_eq!(
            normalize_cd_command(r#"chdir "D:\work dir""#),
            r#"chdir /d "D:\work dir""#
        );
        assert_eq!(
            normalize_cd_command(r#"cd /d D:\work"#),
            r#"cd /d D:\work"#
        );
        assert_eq!(
            normalize_cd_command(r#"echo D:\work"#),
            r#"echo D:\work"#
        );
        let mut cwd = std::env::temp_dir();
        let out = run_command(r#"cd "C:\Program Files" & echo hello!"#, &mut cwd).unwrap();
        assert!(out.contains("hello!"));
        assert_eq!(cwd, PathBuf::from(r"C:\Program Files"));
        let out = run_command("cd", &mut cwd).unwrap();
        assert_eq!(out.trim(), r"C:\Program Files");
        run_command("cd C:\\Windows", &mut cwd).unwrap();
        assert_eq!(cwd, PathBuf::from(r"C:\Windows"));
    }
}
