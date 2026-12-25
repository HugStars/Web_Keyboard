# Web KeyBoard | 局域网内的虚拟键盘

用手机或局域网内任意设备的浏览器，远程控制电脑的屏幕、鼠标与虚拟键盘。

- 官网：[https://keyboard.hugstars.top](https://keyboard.hugstars.top)
- 版本记录：[VERSION.md](./VERSION.md)

<p align="center">
    <a href="https://keyboard.hugstars.top">
        <strong style="color: #0d7a43; font-weight: 700;">完整使用方法、各功能说明、界面效果模拟与在线演示请前往官网查看；官网提供新版控制端的前端模拟界面，可以先在线体验再下载。</strong>
    </a>
</p>

## 核心特性

- 原生桌面端：`Rust Win32 + GDI+` 单文件实现，不依赖 WebView2；控制端为 `Vue 3 + Vite` 自研界面，采用 WashUI 设计令牌与磨砂风格
- 屏幕控制：支持触控板 / 直接触控、多显示器切换、全屏控制、悬浮虚拟键盘与可拖动/缩放键盘窗
- 清晰流畅：HTTPS 下优先使用 `WebCodecs H.264` 硬件编解码，不支持时自动回退 MJPEG；提供省流 / 流畅 / 标准 / 高清 / 60 帧画质档位并支持热切换
- 只读采集模式：一键开启后仅可观看共享画面，所有控制入口隐藏并在服务端拦截控制消息
- 工具箱：内置命令行（持久工作目录、常用 Unix 命令别名映射）与进程管理（搜索、排序、结束/重启进程）
- 开机自启：普通自启（当前用户 HKCU Run）与管理员自启（任务计划程序，最高权限运行）互斥切换，支持静默自启
- 访问控制：6 位访问码、随机会话 Cookie、按 IP 失败限流；支持本地 HTTPS 证书信任
- 体验细节：访问本机时默认暂停输入避免光标回环；单实例运行、重复启动激活已有窗口；托盘图标在 Explorer 重启后自动恢复
- 单文件发布：仅生成一个约 1.46 MB 的 release `Web_Keyboard.exe`（UPX `--best --lzma` 压缩）

## 快速开始

1. 从 [官网](https://keyboard.hugstars.top) 或 [GitHub Release](https://github.com/HugStars/Web_Keyboard/releases) 下载 `Web_Keyboard.exe` 并运行（Windows 10/11）。
2. 首次手动启动如提示管理员权限，请允许程序添加入站防火墙规则（规则名 `Web_Keyboard`，仅允许本地子网访问）。
3. 手机或另一台电脑连接同一局域网，扫描主界面二维码或访问主界面显示的地址即可打开控制端页面。
4. 默认端口：HTTP `8765`、HTTPS `8766`；端口冲突时会自动顺延。推荐使用 HTTPS，首次访问需信任本地证书。

更详细的操作步骤、权限说明、常见问题与界面模拟请查看官网。

## 日志与安全说明

- 日志：`%LOCALAPPDATA%\KeyBoard\logs\KeyBoard.log`（超过 512KB 滚动为 `KeyBoard.old.log`）
- 证书：`%LOCALAPPDATA%\KeyBoard\https\`；本机 IP 变化时会复用原 CA 重签服务器证书
- 访问控制仅用于局域网内防护，请勿将端口暴露到公网；HTTP 为明文传输并降级为 MJPEG，推荐 HTTPS
- 普通权限运行时受 Windows UIPI 限制，无法向管理员权限窗口发送模拟输入；需要控制此类窗口时请以管理员身份运行（或在自启弹层中选择“管理员自启”）
- 请勿在 exe 的“属性 → 兼容性”中勾选“以管理员身份运行此程序”，该标记会导致 Run 项自启失效并阻止开启管理员自启

## 构建命令

- 开发运行：`pnpm dev`（`pnpm web:build && cargo run --manifest-path src-tauri/Cargo.toml`）
- 测试：`pnpm test`（先构建前端 `web-dist`，再运行 `cargo test --manifest-path src-tauri/Cargo.toml`）
- 打包发布：`pnpm build`（`pnpm web:build && cargo build --release ... && compress-upx.ps1`）
- 仅构建前端：`pnpm web:build`（输出到 `src-tauri/src/command_ws/web-dist/`）
- 前端开发服务器：`pnpm web:dev`（Vite 默认 `5180`，代理接口到本机 `127.0.0.1:8765`，需先手动运行桌面端服务）

发布产物仅保留单文件 `src-tauri\target\release\Web_Keyboard.exe`（固定文件名，不带版本后缀），不再生成安装包。覆盖同目录同名文件即可升级，设置、自启项与兼容性配置继续沿用；若移动或重命名了 exe，请在程序内重新开启一次开机自启。

## 已知问题

#### 软件无法打开或打开闪退

原生桌面端不依赖 WebView2；请确认系统为 Windows 10/11 并安装了 Intel/AMD/NVIDIA 显卡驱动（硬件 H.264 不可用时自动回退 MJPEG）。若无法控制管理员权限窗口或锁屏界面，请尝试以管理员身份运行本软件。

#### 控制端口被占用

HTTP / HTTPS 首选端口被其他程序占用时会自动向后顺延寻找可用端口，实际监听端口会显示在桌面端底部状态栏。

## License

本项目采用 [MITNC-1.0（MIT + NO CLAUDE License）](./LICENSE) 协议；完整条款与适用说明见 [LICENSE](./LICENSE)。

MITNC-1.0 © [2024-2026] [HugStars]

Copyright (c) 2024-2026 HugStars. Third-party dependencies remain under their respective licenses.
