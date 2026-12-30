<p align="center">
  <img src="src-tauri/icons/icon.png" width="96" alt="Web_Keyboard icon" />
</p>

<h1 align="center">Web_Keyboard</h1>

<p align="center">
  Control your Windows PC's screen, mouse and keyboard from any browser on your LAN.<br/>
  Single exe (4.4 MB, or 1.5 MB UPX) · no install · no client app · no cloud.
</p>

<p align="center">
  <a href="https://keyboard.hugstars.top/en">Website &amp; live UI demo</a> ·
  <a href="https://github.com/HugStars/Web_Keyboard/releases/latest">Download</a> ·
  <a href="./VERSION.md">Changelog</a> ·
  <a href="./README.zh-CN.md">简体中文</a>
</p>

## Features

- **Single exe** — native Rust Win32 + GDI+, no WebView2; 4.4 MB uncompressed or ~1.5 MB UPX-compressed.
- **Nothing to install on the phone** — scan the QR code and control the PC from the browser.
- **Smooth streaming** — WebCodecs H.264 hardware codec over HTTPS with automatic MJPEG fallback; quality and 60 fps presets switch live.
- **Full control** — trackpad or direct touch, multi-monitor, fullscreen, floating resizable keyboard, read-only mode.
- **Built-in tools** — command line (persistent working directory, Unix aliases) and process manager.
- **Access control** — optional 6-digit code carried in the QR, random HttpOnly session cookie, per-IP rate limiting.
- **Autostart** — normal or admin (Task Scheduler), optional silent start; single instance, tray icon recovers after Explorer restarts.

## Quick start

1. Download from the [website](https://keyboard.hugstars.top/en) or [Releases](https://github.com/HugStars/Web_Keyboard/releases) and run it (Windows 10/11). Releases include `Web_Keyboard-uncompressed.exe` (4.4 MB, recommended — fewer antivirus false positives) and `Web_Keyboard.exe` (~1.5 MB, UPX-compressed).
2. Allow the firewall rule `Web_Keyboard` (local subnet only) if prompted.
3. On the same LAN, scan the QR code or open the address shown in the window.
4. Ports: HTTP `8765`, HTTPS `8766`; auto-increments if busy and shown in the status bar. HTTPS is recommended.

Full guide, UI demo and FAQ: [keyboard.hugstars.top/en/guide](https://keyboard.hugstars.top/en/guide).

## Notes

- LAN use only — do not expose the port to the public internet. HTTP is plaintext and uses MJPEG; prefer HTTPS.
- Logs: `%LOCALAPPDATA%\KeyBoard\logs\` · certificates: `%LOCALAPPDATA%\KeyBoard\https\`.
- Controlling elevated windows requires running as administrator (Windows UIPI). Do not tick "Run as administrator" in Compatibility properties — it breaks autostart.
- If the UPX build triggers an antivirus false positive, use the uncompressed build instead.

## Build

Requires Node.js + pnpm, Rust toolchain, Windows 10/11.

| Command | Purpose |
| --- | --- |
| `pnpm dev` | Build the web UI and run the desktop app |
| `pnpm test` | Build the frontend, then run `cargo test` |
| `pnpm build` | Build the release exe (uncompressed) |
| `pnpm build:upx` | Build and compress the exe with UPX |
| `pnpm web:build` | Build the frontend only |
| `pnpm web:dev` | Vite dev server on port `5180`, proxied to `127.0.0.1:8765` |

The release artifact is a single `Web_Keyboard.exe` with a fixed name; overwrite it to upgrade. If moved or renamed, re-enable autostart once in the app.

## License

[MITNC-1.0 (MIT + NO CLAUDE License)](./LICENSE) © 2024-2026 HugStars. Third-party dependencies remain under their respective licenses.
