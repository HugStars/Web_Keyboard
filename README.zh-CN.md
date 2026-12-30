<p align="center">
  <img src="src-tauri/icons/icon.png" width="96" alt="Web_Keyboard 图标" />
</p>

<h1 align="center">Web_Keyboard</h1>

<p align="center">
  用局域网内任意设备的浏览器，控制这台 Windows 电脑的屏幕、鼠标和键盘。<br/>
  单个 exe（4.4 MB，或 UPX 压缩约 1.5 MB）· 免安装 · 手机端无客户端 · 全程局域网。
</p>

<p align="center">
  <a href="https://keyboard.hugstars.top/">官网 &amp; 在线界面模拟</a> ·
  <a href="https://github.com/HugStars/Web_Keyboard/releases/latest">下载</a> ·
  <a href="./VERSION.md">版本记录</a> ·
  <a href="./README.md">English</a>
</p>

## 功能特性

- **单个 exe** — 原生 Rust Win32 + GDI+，不依赖 WebView2；未压缩 4.4 MB，UPX 压缩约 1.5 MB。
- **手机不用装 App** — 扫二维码，浏览器即控制端。
- **画面清晰流畅** — HTTPS 下优先 WebCodecs H.264 硬件编解码，自动回退 MJPEG；多档画质与 60 帧可热切换。
- **完整控制** — 触控板 / 直接触控、多显示器切换、全屏、可拖动缩放的悬浮虚拟键盘、只读采集模式。
- **内置工具** — 命令行（保留工作目录、支持 Unix 命令别名）与进程管理。
- **访问控制** — 可选 6 位访问码并自动写入二维码，随机 HttpOnly 会话 Cookie，按 IP 对错误次数限流。
- **开机自启** — 普通 / 管理员两种自启互斥，支持静默启动；单实例运行，资源管理器重启后托盘图标自动恢复。

## 快速开始

1. 从[官网](https://keyboard.hugstars.top/)或 [GitHub Releases](https://github.com/HugStars/Web_Keyboard/releases) 下载并运行（Windows 10/11）。Release 提供两个文件：`Web_Keyboard-uncompressed.exe`（4.4 MB，推荐，杀毒软件误报更少）和 `Web_Keyboard.exe`（约 1.5 MB，UPX 压缩）。
2. 如提示，请允许添加入站防火墙规则 `Web_Keyboard`（仅本地子网）。
3. 手机或另一台电脑连接同一局域网，扫描主界面二维码或打开所示地址。
4. 默认端口：HTTP `8765`、HTTPS `8766`，被占用时自动顺延并显示在状态栏。推荐使用 HTTPS。

完整说明、界面模拟与常见问题见[官网](https://keyboard.hugstars.top/guide)。

## 注意事项

- 仅限局域网使用，请勿把端口暴露到公网。HTTP 为明文传输且使用 MJPEG，推荐 HTTPS。
- 日志：`%LOCALAPPDATA%\KeyBoard\logs\` · 证书：`%LOCALAPPDATA%\KeyBoard\https\`。
- 控制管理员权限窗口需以管理员身份运行（受 Windows UIPI 限制）。请勿在 exe 的「属性 → 兼容性」中勾选「以管理员身份运行此程序」，否则会导致自启失效。
- UPX 压缩版若被杀毒软件误报，请改用未压缩版。

## 从源码构建

需要 Node.js + pnpm、Rust 工具链、Windows 10/11。

| 命令 | 作用 |
| --- | --- |
| `pnpm dev` | 构建前端并运行桌面端 |
| `pnpm test` | 构建前端后运行 `cargo test` |
| `pnpm build` | 构建 release exe（未压缩） |
| `pnpm build:upx` | 构建并用 UPX 压缩 exe |
| `pnpm web:build` | 只构建前端 |
| `pnpm web:dev` | Vite 开发服务器（`5180`，代理到 `127.0.0.1:8765`） |

发布产物只有单个固定文件名的 `Web_Keyboard.exe`，覆盖即可升级；若移动或重命名 exe，请在程序内重新开启一次自启。

## 许可协议

[MITNC-1.0（MIT + NO CLAUDE License）](./LICENSE) © 2024-2026 HugStars。第三方依赖遵循各自许可协议。
