//! 构建脚本：为 Web_Keyboard.exe 嵌入 Windows VERSIONINFO 版本信息
//! 仅使用 Windows SDK 自带的 rc.exe，不引入额外编译依赖。

use std::{
    env,
    fs,
    path::{Path, PathBuf},
    process::Command
};

/// 解析 Cargo 版本号为四位版本号
/// @param {&str} version 语义化版本
/// @returns {String} 逗号分隔的四段版本
fn version_quad(version: &str) -> String {
    let mut parts = version
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .take(4)
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect::<Vec<_>>();
    while parts.len() < 4 {
        parts.push(0);
    }
    format!("{},{},{},{}", parts[0], parts[1], parts[2], parts[3])
}

/// 转义 .rc 字符串中的引号与反斜杠
/// @param {&str} text 原始文本
/// @returns {String} 可放入 .rc 的文本
fn rc_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 查找 Windows SDK 的 rc.exe
/// @returns {Option<PathBuf>} 找到的资源编译器路径
fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("RC_EXE") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(output) = Command::new("rc.exe").arg("/?").output() {
        if output.status.success() || !output.stderr.is_empty() || !output.stdout.is_empty() {
            return Some(PathBuf::from("rc.exe"));
        }
    }
    let mut roots = Vec::new();
    for key in ["WindowsSdkDir", "UniversalCRTSdkDir"] {
        if let Ok(value) = env::var(key) {
            if !value.is_empty() {
                roots.push(PathBuf::from(value));
            }
        }
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10"));
    let mut versions = Vec::new();
    for root in roots {
        let bin_dir = root.join("bin");
        let Ok(entries) = fs::read_dir(&bin_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path().join("x64").join("rc.exe");
            if candidate.is_file() {
                versions.push(candidate);
            }
        }
    }
    versions.sort();
    if let Ok(version) = env::var("WindowsSDKVersion") {
        let trimmed = version.trim_end_matches('\\');
        if let Some(found) = versions.iter().find(|path| {
            path.to_string_lossy().contains(trimmed)
        }) {
            return Some(found.clone());
        }
    }
    versions.pop()
}

/// 生成 VERSIONINFO 资源脚本
/// @param {&str} version 版本号
/// @param {&str} authors 作者
/// @param {&str} description 文件说明
/// @returns {String} .rc 文件内容
fn build_rc_content(version: &str, authors: &str, description: &str) -> String {
    let quad = version_quad(version);
    let file_description = rc_escape(description);
    let company = rc_escape(authors);
    let product_version = rc_escape(version);
    format!(
        "\u{feff}#pragma code_page(65001)\n\
         1 ICON \"icon.ico\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {quad}\n\
         PRODUCTVERSION {quad}\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"080404B0\"\n\
             BEGIN\n\
               VALUE \"CompanyName\", \"{company}\"\n\
               VALUE \"FileDescription\", \"{file_description}\"\n\
               VALUE \"FileVersion\", \"{product_version}\"\n\
               VALUE \"InternalName\", \"Web_Keyboard\"\n\
               VALUE \"LegalCopyright\", \"Copyright (C) 2026 HugStars. All rights reserved.\"\n\
               VALUE \"OriginalFilename\", \"Web_Keyboard.exe\"\n\
               VALUE \"ProductName\", \"Web KeyBoard\"\n\
               VALUE \"ProductVersion\", \"{product_version}\"\n\
               VALUE \"Comments\", \"https://github.com/HugStars/Web_Keyboard\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x0804, 1200\n\
           END\n\
         END\n"
    )
}

/// 构建入口：编译并链接版本信息资源
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let authors = env::var("CARGO_PKG_AUTHORS").unwrap_or_else(|_| "HugStars".to_string());
    let description = env::var("CARGO_PKG_DESCRIPTION")
        .unwrap_or_else(|_| "Web KeyBoard 局域网屏幕与虚拟键盘控制".to_string());
    let author = authors
        .split(':')
        .next()
        .unwrap_or("HugStars")
        .trim()
        .to_string();
    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=未找到 Windows SDK rc.exe，跳过可执行文件版本信息");
        return;
    };
    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let rc_path = out_dir.join("web_keyboard_version.rc");
    let res_path = out_dir.join("web_keyboard_version.res");
    let icon_name = if target_env == "msvc" && target_os == "windows" {
        "icon.ico"
    } else {
        ""
    };
    if !icon_name.is_empty() {
        let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
        let icon_src = PathBuf::from(manifest_dir).join("icons").join("icon.ico");
        let icon_dst = out_dir.join("icon.ico");
        if let Err(err) = fs::copy(&icon_src, &icon_dst) {
            println!("cargo:warning=复制应用图标资源失败: {}", err);
            return;
        }
    }
    let content = build_rc_content(&version, &author, &description);
    if let Err(err) = fs::write(&rc_path, content) {
        println!("cargo:warning=写入版本资源脚本失败: {}", err);
        return;
    }
    let output = match Command::new(&rc_exe)
        .current_dir(&out_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            println!("cargo:warning=调用 rc.exe 失败: {}", err);
            return;
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        println!("cargo:warning=rc.exe 编译版本资源失败: {}{}", stdout, stderr);
        return;
    }
    if Path::new(&res_path).is_file() {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
