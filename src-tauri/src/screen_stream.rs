//! 屏幕采集与视频帧分发。
//! 采集线程只保留最新一帧，通过 watch 通道分发给所有 WebSocket 订阅者，慢客户端自动丢旧帧。

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};

use tokio::sync::{watch, Mutex};

use crate::capture::FastCapture;
use crate::jpeg_encode;
use crate::utils::local_ip;

/// 二进制帧头长度
pub const FRAME_HEADER_LEN: usize = 20;
/// 视频帧消息类型
const FRAME_TYPE_VIDEO: u8 = 1;
/// 默认采集帧率
const DEFAULT_FPS: u32 = 30;
/// 默认 JPEG 质量
const DEFAULT_QUALITY: u8 = 60;

/// 屏幕流配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamConfig {
    pub fps: u32,
    pub quality: u8,
}

impl Default for StreamConfig {
    /// 默认 15fps / 质量 70
    /// @returns {StreamConfig} 默认配置
    fn default() -> Self {
        Self {
            fps: DEFAULT_FPS,
            quality: DEFAULT_QUALITY,
        }
    }
}

impl StreamConfig {
    /// 规整配置到可用范围
    /// @param {u32} fps 期望帧率
    /// @param {u8} quality 期望 JPEG 质量
    /// @returns {StreamConfig} 规整后的配置
    pub fn clamped(fps: u32, quality: u8) -> Self {
        Self {
            fps: fps.clamp(1, 60),
            quality: quality.clamp(20, 95),
        }
    }
}

/// 带协议头的视频帧
pub struct FrameData {
    /// 20 字节帧头 + JPEG 数据，可直接作为 WebSocket 二进制消息发送
    pub wire: Vec<u8>,
}

struct StreamHandle {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
    monitor: usize,
}

static STREAM: Mutex<Option<StreamHandle>> = Mutex::const_new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STREAM_FPS: AtomicU32 = AtomicU32::new(DEFAULT_FPS);
static STREAM_QUALITY: AtomicU32 = AtomicU32::new(DEFAULT_QUALITY as u32);
static FRAME_TX: OnceLock<watch::Sender<Option<Arc<FrameData>>>> = OnceLock::new();
static LAST_CAPTURE_US: AtomicU64 = AtomicU64::new(0);
static LAST_ENCODE_US: AtomicU64 = AtomicU64::new(0);
static FRAMES_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 全局帧序号，配置切换重启采集线程时也不重置，避免客户端当作旧帧丢弃
static FRAME_SEQ: AtomicU32 = AtomicU32::new(0);

/// 获取全局帧分发器
/// @returns {&'static watch::Sender<Option<Arc<FrameData>>>} watch 发送端
fn frame_sender() -> &'static watch::Sender<Option<Arc<FrameData>>> {
    FRAME_TX.get_or_init(|| watch::channel(None).0)
}

/// 启动或返回屏幕流地址（兼容旧接口）
/// @param {StreamConfig} config 流配置
/// @returns {Result<String, String>} 成功返回 WebSocket 地址
pub async fn start_stream_server(config: StreamConfig) -> Result<String, String> {
    let mut guard = STREAM.lock().await;
    ensure_started_locked(&mut guard, config).await?;
    Ok(stream_url())
}

/// 停止屏幕流采集线程
/// @returns {Result<(), String>} 未运行时返回错误
pub async fn stop_stream_server() -> Result<(), String> {
    let mut guard = STREAM.lock().await;
    let handle = guard.take().ok_or_else(|| "Stream server is not running".to_string())?;
    stop_handle(handle).await;
    RUNNING.store(false, Ordering::Relaxed);
    let _ = frame_sender().send_replace(None);
    drop(guard);
    crate::utils::trim_working_set();
    Ok(())
}

/// 订阅屏幕流，必要时按配置启动或重启采集
/// @param {StreamConfig} config 订阅要求的流配置
/// @returns {Result<watch::Receiver<Option<Arc<FrameData>>>, String>} 帧接收端
pub async fn subscribe_video(
    config: StreamConfig,
) -> Result<watch::Receiver<Option<Arc<FrameData>>>, String> {
    let mut guard = STREAM.lock().await;
    ensure_started_locked(&mut guard, config).await?;
    Ok(frame_sender().subscribe())
}

/// 查询屏幕流是否正在运行
/// @returns {bool} 是否运行中
pub fn is_stream_running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// 构造运行统计 JSON 字符串
/// @returns {String} 包含捕获后端、耗时与帧数
pub fn stats_json() -> String {
    let subscribers = frame_sender().receiver_count();
    format!(
        "{{\"running\":{},\"backend\":\"{}\",\"subscribers\":{},\"frames\":{},\"capture_ms\":{:.2},\"encode_ms\":{:.2}}}",
        is_stream_running(),
        crate::capture::backend_name(),
        subscribers,
        FRAMES_TOTAL.load(Ordering::Relaxed),
        LAST_CAPTURE_US.load(Ordering::Relaxed) as f64 / 1000.0,
        LAST_ENCODE_US.load(Ordering::Relaxed) as f64 / 1000.0
    )
}

/// 获取当前屏幕流 WebSocket 地址
/// @returns {String} ws://ip:8765/ws
pub fn stream_url() -> String {
    let ip = local_ip().unwrap_or_else(|| "127.0.0.1".to_string());
    format!("ws://{}:{}/ws", ip, crate::command_ws::server_port())
}

/// 在持锁状态下确保采集线程以指定配置运行
/// @param {&mut Option<StreamHandle>} guard 当前流句柄
/// @param {StreamConfig} config 目标配置
/// @returns {Result<(), String>} 启动结果
async fn ensure_started_locked(
    guard: &mut Option<StreamHandle>,
    config: StreamConfig,
) -> Result<(), String> {
    let config = StreamConfig::clamped(config.fps, config.quality);
    let monitor = crate::capture::selected_monitor_index();
    let need_restart = match guard.as_ref() {
        Some(handle) => {
            handle.monitor != monitor
                || handle.stop.load(Ordering::Relaxed)
                || handle
                    .join
                    .as_ref()
                    .map(|join| join.is_finished())
                    .unwrap_or(true)
        }
        None => true,
    };

    if !need_restart {
        let previous_fps = STREAM_FPS.swap(config.fps, Ordering::Relaxed);
        let previous_quality =
            STREAM_QUALITY.swap(config.quality as u32, Ordering::Relaxed) as u8;
        if previous_fps != config.fps || previous_quality != config.quality {
            println!(
                "[stream] 配置热更新 (fps: {}, quality: {})，复用现有采集线程",
                config.fps, config.quality
            );
        }
        return Ok(());
    }

    if let Some(handle) = guard.take() {
        stop_handle(handle).await;
        crate::utils::trim_working_set();
    }

    STREAM_FPS.store(config.fps, Ordering::Relaxed);
    STREAM_QUALITY.store(config.quality as u32, Ordering::Relaxed);
    let tx = frame_sender().clone();
    let _ = tx.send_replace(None);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let join = std::thread::Builder::new()
        .name("screen-stream".to_string())
        .spawn(move || capture_loop(monitor, tx, thread_stop))
        .map_err(|e| format!("启动屏幕采集线程失败: {}", e))?;

    *guard = Some(StreamHandle {
        stop: stop.clone(),
        join: Some(join),
        monitor,
    });
    RUNNING.store(true, Ordering::Relaxed);
    println!(
        "[stream] 屏幕流已启动 (monitor: {}, fps: {}, quality: {})",
        monitor, config.fps, config.quality
    );

    // 无订阅者持续 1.5 秒后自动停止采集线程并释放 GDI/位图资源
    let watchdog_stop = stop;
    let watchdog_tx = frame_sender().clone();
    tokio::spawn(async move {
        let mut idle_ticks = 0u32;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if watchdog_stop.load(Ordering::Relaxed) {
                let _ = cleanup_stream(&watchdog_stop, false).await;
                break;
            }
            if watchdog_tx.receiver_count() == 0 {
                idle_ticks += 1;
                if idle_ticks >= 3 {
                    if cleanup_stream(&watchdog_stop, true).await {
                        break;
                    }
                    idle_ticks = 0;
                }
            } else {
                idle_ticks = 0;
            }
        }
    });

    Ok(())
}

/// 仅清理仍对应当前采集线程的流句柄
/// @param {&Arc<AtomicBool>} expected 启动时对应的停止标记
/// @param {bool} require_idle 是否要求当前确实没有订阅者
/// @returns {bool} 是否已完成清理
async fn cleanup_stream(expected: &Arc<AtomicBool>, require_idle: bool) -> bool {
    let mut guard = STREAM.lock().await;
    let is_current = match guard.as_ref() {
        Some(handle) => Arc::ptr_eq(&handle.stop, expected),
        None => false,
    };
    if !is_current {
        return false;
    }
    if require_idle && frame_sender().receiver_count() != 0 {
        return false;
    }

    if let Some(handle) = guard.take() {
        stop_handle(handle).await;
    }
    RUNNING.store(false, Ordering::Relaxed);
    let _ = frame_sender().send_replace(None);
    println!("[stream] 无订阅者或采集线程已结束，采集线程已停止并释放资源");
    drop(guard);
    crate::utils::trim_working_set();
    true
}


/// 停止并等待采集线程退出
/// @param {StreamHandle} handle 要停止的流句柄
async fn stop_handle(handle: StreamHandle) {
    handle.stop.store(true, Ordering::Relaxed);
    if let Some(join) = handle.join {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::task::spawn_blocking(move || {
                let _ = join.join();
            }),
        )
        .await;
    }
}

/// 采集线程主循环：无人订阅时休眠，有订阅时按热更新后的帧率与质量采集画面
/// @param {usize} monitor 显示器序号
/// @param {watch::Sender<Option<Arc<FrameData>>>} tx 帧分发器
/// @param {Arc<AtomicBool>} stop 停止标记
fn capture_loop(
    monitor: usize,
    tx: watch::Sender<Option<Arc<FrameData>>>,
    stop: Arc<AtomicBool>,
) {
    let mut capture = match FastCapture::new_monitor(monitor) {
        Ok(capture) => capture,
        Err(e) => {
            eprintln!("[stream] 初始化显示器 {} 捕获失败: {}", monitor, e);
            stop.store(true, Ordering::Relaxed);
            return;
        }
    };

    let width = capture.width() as u32;
    let height = capture.height() as u32;
    let mut jpeg_buf: Vec<u8> = Vec::with_capacity(512 * 1024);
    let mut next_frame = Instant::now();
    let mut active_fps = STREAM_FPS.load(Ordering::Relaxed).max(1);

    println!(
        "[stream] 采集线程启动，显示器 {} {}x{}，目标 {}fps / 质量 {}",
        monitor,
        width,
        height,
        active_fps,
        STREAM_QUALITY.load(Ordering::Relaxed)
    );

    while !stop.load(Ordering::Relaxed) {
        if tx.receiver_count() == 0 {
            std::thread::sleep(Duration::from_millis(80));
            next_frame = Instant::now();
            continue;
        }

        let fps = STREAM_FPS.load(Ordering::Relaxed).max(1);
        let quality = STREAM_QUALITY.load(Ordering::Relaxed).min(255) as u8;
        if fps != active_fps {
            active_fps = fps;
            next_frame = Instant::now();
        }
        let interval = Duration::from_millis(1000 / fps.max(1) as u64);

        let capture_started = Instant::now();
        let captured = capture.capture();
        let capture_us = capture_started.elapsed().as_micros() as u64;
        LAST_CAPTURE_US.store(capture_us, Ordering::Relaxed);
        match captured {
            Ok(pixels) => {
                let frame_width = width as u16;
                let frame_height = height as u16;
                let encode_started = Instant::now();
                let encode_result = jpeg_encode::encode_bgra(
                    pixels,
                    width,
                    height,
                    quality,
                    &mut jpeg_buf,
                );
                LAST_ENCODE_US.store(
                    encode_started.elapsed().as_micros() as u64,
                    Ordering::Relaxed,
                );
                match encode_result {
                    Ok(()) => {
                        let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
                        let wire = build_frame_wire(
                            seq,
                            crate::utils::epoch_ms(),
                            frame_width,
                            frame_height,
                            quality,
                            &jpeg_buf,
                        );
                        let frame = Arc::new(FrameData { wire });
                        let _ = tx.send_replace(Some(frame));
                        FRAMES_TOTAL.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        eprintln!("[stream] {}", e);
                    }
                }
            }
            Err(e) => {
                eprintln!("[stream] 屏幕采集失败: {}", e);
            }
        }

        if stop.load(Ordering::Relaxed) {
            break;
        }

        next_frame += interval;
        let now = Instant::now();
        if next_frame <= now {
            next_frame = now;
        } else {
            std::thread::sleep(next_frame - now);
        }
    }

    let _ = tx.send_replace(None);
    println!("[stream] 采集线程退出");
}

/// 组装视频帧协议头与 JPEG 载荷
/// @param {u32} seq 帧序号
/// @param {u64} captured_at_ms 采集时间（Unix 毫秒）
/// @param {u16} width 画面宽度
/// @param {u16} height 画面高度
/// @param {u8} quality JPEG 质量
/// @param {&[u8]} jpeg JPEG 字节
/// @returns {Vec<u8>} 完整二进制消息
fn build_frame_wire(
    seq: u32,
    captured_at_ms: u64,
    width: u16,
    height: u16,
    quality: u8,
    jpeg: &[u8],
) -> Vec<u8> {
    let mut wire = Vec::with_capacity(FRAME_HEADER_LEN + jpeg.len());
    wire.push(FRAME_TYPE_VIDEO);
    wire.extend_from_slice(&seq.to_be_bytes());
    wire.extend_from_slice(&captured_at_ms.to_be_bytes());
    wire.extend_from_slice(&width.to_be_bytes());
    wire.extend_from_slice(&height.to_be_bytes());
    wire.push(quality);
    // bit0 表示关键帧，JPEG 每帧都可独立解码
    wire.push(0x01);
    wire.push(0);
    debug_assert_eq!(wire.len(), FRAME_HEADER_LEN);
    wire.extend_from_slice(jpeg);
    wire
}

