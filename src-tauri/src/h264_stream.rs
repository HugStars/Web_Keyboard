//! WGC（Windows Graphics Capture）+ Media Foundation 硬件 H.264 编码的屏幕流。
//! 帧通过有界 mpsc 队列逐个客户端有序推送，避免 H.264 参考帧丢失。

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc as std_mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use tokio::sync::{mpsc as tokio_mpsc, watch, Mutex as AsyncMutex};
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    },
    Dxgi::Common::DXGI_SAMPLE_DESC,
};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
};

use crate::h264_encoder::{bgra_to_nv12, H264Encoder, H264StreamInfo};

/// 带协议头的 H.264 帧
pub struct H264Frame {
    /// 20 字节帧头 + AVCC 数据（帧头类型为 2）
    pub wire: Vec<u8>,
    /// 关键帧时携带最新 avcC 配置
    pub config: Option<Arc<H264StreamInfo>>,
}

/// H.264 流配置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct H264Config {
    pub fps: u32,
    pub quality: u8,
}

impl H264Config {
    /// 规整配置到可用范围
    /// @param {u32} fps 期望帧率
    /// @param {u8} quality 期望质量
    /// @returns {H264Config} 规整后的配置
    pub fn clamped(fps: u32, quality: u8) -> Self {
        Self {
            fps: fps.clamp(1, 60),
            quality: quality.clamp(20, 95),
        }
    }

    /// 按质量档位估算码率（bps）
    /// @returns {u32} 码率
    pub fn bitrate(&self) -> u32 {
        (self.quality as u32).clamp(20, 95) * 100_000
    }
}

struct H264Shared {
    fps: AtomicU32,
    quality: AtomicU32,
    ready_tx: watch::Sender<Option<Result<(), String>>>,
    error: Mutex<Option<String>>,
    encoder_name: Mutex<String>,
    capture_us: AtomicU64,
    convert_us: AtomicU64,
    encode_us: AtomicU64,
    frames: AtomicU64,
    seq: AtomicU32,
}

impl H264Shared {
    /// 读取当前热更新后的流配置
    /// @returns {H264Config} 当前配置
    fn config(&self) -> H264Config {
        H264Config {
            fps: self.fps.load(Ordering::Relaxed),
            quality: self.quality.load(Ordering::Relaxed) as u8,
        }
    }

    /// 热更新流配置（不重启 WGC 采集会话）
    /// @param {H264Config} config 新配置
    fn set_config(&self, config: H264Config) {
        self.fps.store(config.fps, Ordering::Relaxed);
        self.quality.store(config.quality as u32, Ordering::Relaxed);
    }
}

/// 交给编码线程的单帧 BGRA 数据
struct CapturedFrame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

/// 可复用的 D3D11 回读纹理，避免每帧创建/销毁 staging 纹理
struct StagingTexture {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

/// WGC 采集线程，只负责限帧与拷贝像素，转换和编码都在独立线程执行
struct H264Capture {
    shared: Arc<H264Shared>,
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    staging: Option<StagingTexture>,
    frame_tx: Option<std_mpsc::SyncSender<CapturedFrame>>,
    free_rx: std_mpsc::Receiver<Vec<u8>>,
    spare: Option<Vec<u8>>,
    allocated: u8,
    worker_join: Option<std::thread::JoinHandle<()>>,
    last_frame_at: Instant,
    interval_us: i64,
    threshold_us: i64,
    budget_us: i64,
}

/// 记录采集或编码错误，供订阅等待与看门狗检测
/// @param {&H264Shared} shared 流共享状态
/// @param {String} message 错误描述
fn set_shared_error(shared: &H264Shared, message: String) {
    if let Ok(mut slot) = shared.error.lock() {
        *slot = Some(message);
    }
}

/// 编码线程主循环：初始化硬件编码器，完成 BGRA->NV12 转换并持续消费帧
/// 配置变化时优先动态调整码率，帧率变化只重建编码器，不重启 WGC 采集会话
/// @param {Arc<H264Shared>} shared 流共享状态
/// @param {std_mpsc::Receiver<CapturedFrame>} frame_rx 待转换编码帧接收端
/// @param {std_mpsc::SyncSender<Vec<u8>>} free_tx 归还复用 BGRA 缓冲区的通道
fn encode_worker(
    shared: Arc<H264Shared>,
    frame_rx: std_mpsc::Receiver<CapturedFrame>,
    free_tx: std_mpsc::SyncSender<Vec<u8>>,
) {
    let _com = crate::h264_encoder::init_thread_com();
    let mut encoder: Option<H264Encoder> = None;
    let mut nv12 = Vec::new();
    let mut width = 0u32;
    let mut height = 0u32;
    let mut active_config = H264Config { fps: 0, quality: 0 };
    let mut ready_sent = false;
    while let Ok(frame) = frame_rx.recv() {
        let target = shared.config();
        if let Some(active) = encoder.as_mut() {
            if target != active_config {
                if target.fps == active_config.fps {
                    match active.set_bitrate(target.bitrate()) {
                        Ok(()) => active_config = target,
                        Err(_) => encoder = None,
                    }
                } else {
                    encoder = None;
                }
            }
        }
        if encoder.is_none() {
            match H264Encoder::new(frame.width, frame.height, target.fps, target.bitrate()) {
                Ok(value) => {
                    *shared
                        .encoder_name
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = value.name().to_string();
                    width = frame.width;
                    height = frame.height;
                    nv12.resize(width as usize * height as usize * 3 / 2, 0);
                    encoder = Some(value);
                    active_config = target;
                    if !ready_sent {
                        ready_sent = true;
                        let _ = shared.ready_tx.send_replace(Some(Ok(())));
                    }
                }
                Err(err) => {
                    let message = format!("硬件 H.264 编码器不可用: {}", err);
                    set_shared_error(&shared, message.clone());
                    let _ = shared.ready_tx.send_replace(Some(Err(message)));
                    break;
                }
            }
        }

        if frame.width != width || frame.height != height {
            set_shared_error(&shared, "屏幕分辨率发生变化，重建 H.264 流".to_string());
            break;
        }
        let Some(active_encoder) = encoder.as_mut() else {
            break;
        };
        if H264_FORCE_KEY.swap(false, Ordering::Relaxed) {
            active_encoder.request_keyframe();
        }

        let convert_started = Instant::now();
        bgra_to_nv12(&frame.pixels, width as usize, height as usize, &mut nv12);
        shared.convert_us.store(
            convert_started.elapsed().as_micros() as u64,
            Ordering::Relaxed,
        );

        let encode_started = Instant::now();
        let packets = match active_encoder.encode_nv12(&nv12) {
            Ok(packets) => packets,
            Err(err) => {
                set_shared_error(&shared, format!("H.264 编码失败: {}", err));
                break;
            }
        };
        let encode_elapsed = encode_started.elapsed();
        shared.encode_us.store(
            encode_elapsed.as_micros() as u64,
            Ordering::Relaxed,
        );

        for packet in packets {
            let seq = shared
                .seq
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_add(1);
            let wire = build_h264_wire(
                seq,
                crate::utils::epoch_ms(),
                width as u16,
                height as u16,
                packet.key,
                &packet.data,
            );
            let encoded = Arc::new(H264Frame {
                wire,
                config: packet.config,
            });
            shared.frames.fetch_add(1, Ordering::Relaxed);
            fanout_frame(encoded);
        }
        let _ = free_tx.try_send(frame.pixels);
    }
}

impl Drop for H264Capture {
    /// 采集线程退出时关闭帧通道并等待编码线程结束，确保编码器与复用缓冲释放
    fn drop(&mut self) {
        self.frame_tx.take();
        if let Some(join) = self.worker_join.take() {
            let _ = join.join();
        }
        self.spare.take();
    }
}

impl GraphicsCaptureApiHandler for H264Capture {
    type Flags = Arc<H264Shared>;
    type Error = String;

    /// 初始化 WGC 回调处理器并启动独立编码线程
    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let fps = ctx.flags.config().fps.max(1);
        let interval_us = (1_000_000.0 / fps as f64).round() as i64;
        let (frame_tx, frame_rx) = std_mpsc::sync_channel::<CapturedFrame>(1);
        let (free_tx, free_rx) = std_mpsc::sync_channel::<Vec<u8>>(2);
        let shared = ctx.flags;
        let d3d_device = ctx.device.clone();
        let d3d_context = ctx.device_context.clone();
        let worker_shared = shared.clone();
        let worker_join = std::thread::Builder::new()
            .name("h264-encode".to_string())
            .spawn(move || encode_worker(worker_shared, frame_rx, free_tx))
            .map_err(|e| format!("启动 H.264 编码线程失败: {}", e))?;
        Ok(Self {
            shared,
            d3d_device,
            d3d_context,
            staging: None,
            frame_tx: Some(frame_tx),
            free_rx,
            spare: None,
            allocated: 0,
            worker_join: Some(worker_join),
            last_frame_at: Instant::now(),
            interval_us,
            threshold_us: interval_us - interval_us / 6,
            budget_us: interval_us,
        })
    }

    /// 收到 WGC 新帧后限帧并拷贝 BGRA 像素投递给编码线程
    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if !has_active_subscribers() {
            return Ok(());
        }
        if self
            .shared
            .error
            .lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false)
        {
            return Ok(());
        }
        let now = Instant::now();
        let delta_us = now.duration_since(self.last_frame_at).as_micros() as i64;
        self.last_frame_at = now;
        let fps = self.shared.fps.load(Ordering::Relaxed).max(1);
        let interval_us = (1_000_000.0 / fps as f64).round() as i64;
        self.interval_us = interval_us;
        self.threshold_us = interval_us - interval_us / 6;
        self.budget_us = (self.budget_us + delta_us.max(0)).min(interval_us * 2);
        if self.budget_us < self.threshold_us {
            return Ok(());
        }
        self.budget_us -= interval_us;

        // 录像缓冲池上限 2 帧；编码线程尚未归还时直接跳过本帧，避免不断分配内存
        let pooled = match self.free_rx.try_recv() {
            Ok(buffer) => Some(buffer),
            Err(_) => self.spare.take(),
        };
        if pooled.is_none() && self.allocated >= 2 {
            return Ok(());
        }

        let capture_started = Instant::now();
        let raw_texture = unsafe { frame.as_raw_texture() };
        let mut raw_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { raw_texture.GetDesc(&mut raw_desc) };
        let width = raw_desc.Width;
        let height = raw_desc.Height;
        if width == 0 || height == 0 {
            return Ok(());
        }
        let expected = width as usize * height as usize * 4;
        let need_texture = match &self.staging {
            Some(staging) => staging.width != width || staging.height != height,
            None => true
        };
        if need_texture {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: raw_desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut texture: Option<ID3D11Texture2D> = None;
            unsafe {
                self.d3d_device
                    .CreateTexture2D(&staging_desc, None, Some(&mut texture))
                    .map_err(|e| format!("创建 H264 回读纹理失败: {}", e))?;
            }
            let Some(texture) = texture else {
                return Err("创建 H264 回读纹理失败: 返回空纹理".to_string());
            };
            self.staging = Some(StagingTexture {
                texture,
                width,
                height,
            });
        }

        let mut buffer = match pooled {
            Some(buffer) => buffer,
            None => {
                self.allocated += 1;
                Vec::new()
            }
        };
        if buffer.len() != expected {
            buffer.resize(expected, 0);
        }
        if let Some(staging) = self.staging.as_ref() {
            unsafe {
                self.d3d_context.CopyResource(&staging.texture, raw_texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                if let Err(err) =
                    self.d3d_context
                        .Map(&staging.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                {
                    return Err(format!("映射 H264 回读纹理失败: {}", err));
                }
                let src = mapped.pData as *const u8;
                let pitch = mapped.RowPitch as usize;
                let row_bytes = width as usize * 4;
                for row in 0..height as usize {
                    let src_row = std::slice::from_raw_parts(src.add(row * pitch), row_bytes);
                    let dst_start = row * row_bytes;
                    buffer[dst_start..dst_start + row_bytes].copy_from_slice(src_row);
                }
                self.d3d_context.Unmap(&staging.texture, 0);
            }
        }
        let capture_us = capture_started.elapsed().as_micros() as u64;
        self.shared
            .capture_us
            .store(capture_us, Ordering::Relaxed);

        let Some(tx) = self.frame_tx.as_ref() else {
            return Ok(());
        };
        match tx.try_send(CapturedFrame {
            width,
            height,
            pixels: buffer,
        }) {
            Ok(()) => {}
            Err(std_mpsc::TrySendError::Full(item)) => {
                self.spare = Some(item.pixels);
            }
            Err(std_mpsc::TrySendError::Disconnected(item)) => {
                self.spare = Some(item.pixels);
            }
        }
        Ok(())
    }

    /// 采集项关闭
    fn on_closed(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

struct H264Handle {
    shared: Arc<H264Shared>,
    stop: Arc<AtomicBool>,
    control: Option<CaptureControl<H264Capture, String>>,
    monitor: usize,
    ready_rx: watch::Receiver<Option<Result<(), String>>>,
}

static H264_STREAM: AsyncMutex<Option<H264Handle>> = AsyncMutex::const_new(None);
static H264_RUNNING: AtomicBool = AtomicBool::new(false);
static H264_SUBSCRIBERS: Mutex<Vec<tokio_mpsc::Sender<Arc<H264Frame>>>> = Mutex::new(Vec::new());
static H264_FORCE_KEY: AtomicBool = AtomicBool::new(false);

/// 清理已关闭的订阅者并判断是否还有活跃客户端
/// @returns {bool} 是否仍有订阅者
fn has_active_subscribers() -> bool {
    let mut list = H264_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    list.retain(|sender| !sender.is_closed());
    !list.is_empty()
}

/// 向所有 H.264 订阅者按顺序分发帧；过慢或已关闭的订阅者会被移除
/// @param {Arc<H264Frame>} frame 编码后的帧
fn fanout_frame(frame: Arc<H264Frame>) {
    let mut list = H264_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    list.retain(|sender| match sender.try_send(frame.clone()) {
        Ok(()) => true,
        Err(tokio_mpsc::error::TrySendError::Full(_)) => false,
        Err(tokio_mpsc::error::TrySendError::Closed(_)) => false,
    });
}

/// 订阅 H.264 屏幕流，必要时按配置启动或重启采集编码
/// @param {H264Config} config 流配置
/// @returns {Result<tokio_mpsc::Receiver<Arc<H264Frame>>, String>} 帧队列接收端
pub async fn subscribe_h264(
    config: H264Config,
) -> Result<tokio_mpsc::Receiver<Arc<H264Frame>>, String> {
    let config = H264Config::clamped(config.fps, config.quality);
    let monitor_index = crate::capture::selected_monitor_index();
    let mut guard = H264_STREAM.lock().await;
    let need_restart = match guard.as_ref() {
        Some(handle) => {
            handle.monitor != monitor_index
                || handle.stop.load(Ordering::Relaxed)
                || handle
                    .control
                    .as_ref()
                    .map(|control| control.is_finished())
                    .unwrap_or(true)
                || handle
                    .shared
                    .error
                    .lock()
                    .ok()
                    .and_then(|slot| slot.clone())
                    .is_some()
        }
        None => true,
    };

    let mut created = false;
    if need_restart {
        if let Some(handle) = guard.take() {
            stop_handle(handle).await;
            crate::utils::trim_working_set();
        }
        H264_RUNNING.store(false, Ordering::Relaxed);
        if let Err(err) = start_locked(&mut guard, config) {
            H264_SUBSCRIBERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            return Err(err);
        }
        created = true;
    } else if let Some(handle) = guard.as_ref() {
        if handle.shared.config() != config {
            handle.shared.set_config(config);
            println!(
                "[h264] 配置热更新 (fps: {}, bitrate: {} bps)，复用现有采集与编码会话",
                config.fps,
                config.bitrate()
            );
        }
    }

    let (sender, receiver) = tokio_mpsc::channel::<Arc<H264Frame>>(30);
    H264_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(sender);
    H264_FORCE_KEY.store(true, Ordering::Relaxed);

    if created {
        let mut ready_rx = match guard.as_ref() {
            Some(handle) => handle.ready_rx.clone(),
            None => return Err("H.264 流启动失败".to_string()),
        };
        let wait_result = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let state = ready_rx.borrow().clone();
                match state {
                    Some(Ok(())) => return Ok(()),
                    Some(Err(err)) => return Err(err),
                    None => {
                        if ready_rx.changed().await.is_err() {
                            return Err("H.264 采集线程已退出".to_string());
                        }
                    }
                }
            }
        })
        .await;
        let failure = match wait_result {
            Ok(Ok(())) => None,
            Ok(Err(err)) => Some(err),
            Err(_) => Some("等待 H.264 编码器初始化超时".to_string()),
        };
        if let Some(err) = failure {
            drop(receiver);
            H264_SUBSCRIBERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            if let Some(handle) = guard.take() {
                stop_handle(handle).await;
            }
            H264_RUNNING.store(false, Ordering::Relaxed);
            drop(guard);
            crate::utils::trim_working_set();
            return Err(err);
        }
    }

    Ok(receiver)
}

/// 切换显示器后停止当前 H.264 流，等待客户端重新订阅时在新显示器上启动
pub async fn reset_stream() {
    let mut guard = H264_STREAM.lock().await;
    if let Some(handle) = guard.take() {
        stop_handle(handle).await;
    }
    H264_RUNNING.store(false, Ordering::Relaxed);
    H264_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    crate::utils::trim_working_set();
}

/// 在持锁状态下启动 WGC+H.264 采集
/// @param {&mut Option<H264Handle>} guard 当前流句柄
/// @param {H264Config} config 流配置
/// @returns {Result<(), String>} 启动结果
fn start_locked(
    guard: &mut Option<H264Handle>,
    config: H264Config,
) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = watch::channel(None);
    let shared = Arc::new(H264Shared {
        fps: AtomicU32::new(config.fps),
        quality: AtomicU32::new(config.quality as u32),
        ready_tx,
        error: Mutex::new(None),
        encoder_name: Mutex::new(String::new()),
        capture_us: AtomicU64::new(0),
        convert_us: AtomicU64::new(0),
        encode_us: AtomicU64::new(0),
        frames: AtomicU64::new(0),
        seq: AtomicU32::new(0),
    });
    let monitor_index = crate::capture::selected_monitor_index();
    let monitor = Monitor::from_index(monitor_index)
        .map_err(|e| format!("获取显示器 {} 失败: {}", monitor_index, e))?;
    let settings = Settings::new(
        monitor,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        shared.clone(),
    );
    let control = H264Capture::start_free_threaded(settings)
        .map_err(|e| format!("启动 WGC 采集失败: {}", e))?;

    *guard = Some(H264Handle {
        shared,
        stop: stop.clone(),
        control: Some(control),
        monitor: monitor_index,
        ready_rx,
    });
    H264_RUNNING.store(true, Ordering::Relaxed);
    println!(
        "[h264] WGC 屏幕流已启动 (fps: {}, bitrate: {} bps)",
        config.fps,
        config.bitrate()
    );

    let watchdog_stop = stop;
    tokio::spawn(async move {
        let mut idle_ticks = 0u32;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if watchdog_stop.load(Ordering::Relaxed) {
                cleanup_stream(&watchdog_stop, false).await;
                break;
            }
            let (finished, failed) = {
                let guard = H264_STREAM.lock().await;
                match guard.as_ref() {
                    Some(h) if Arc::ptr_eq(&h.stop, &watchdog_stop) => {
                        let finished = h
                            .control
                            .as_ref()
                            .map(|control| control.is_finished())
                            .unwrap_or(true);
                        let failed = h
                            .shared
                            .error
                            .lock()
                            .map(|slot| slot.is_some())
                            .unwrap_or(false);
                        (finished, failed)
                    }
                    _ => (false, false),
                }
            };
            if finished || failed {
                cleanup_stream(&watchdog_stop, false).await;
                break;
            }
            if has_active_subscribers() {
                idle_ticks = 0;
            } else {
                idle_ticks += 1;
                if idle_ticks >= 3 {
                    if cleanup_stream(&watchdog_stop, true).await {
                        break;
                    }
                    idle_ticks = 0;
                }
            }
        }
    });

    Ok(())
}

/// 仅清理仍对应当前采集的 H.264 流
/// @param {&Arc<AtomicBool>} expected 启动时的停止标记引用
/// @param {bool} require_idle 是否要求当前确实没有订阅者
/// @returns {bool} 是否完成清理
async fn cleanup_stream(expected: &Arc<AtomicBool>, require_idle: bool) -> bool {
    let mut guard = H264_STREAM.lock().await;
    let is_current = guard
        .as_ref()
        .map(|handle| Arc::ptr_eq(&handle.stop, expected))
        .unwrap_or(false);
    if !is_current {
        return false;
    }
    if require_idle && has_active_subscribers() {
        return false;
    }
    if let Some(handle) = guard.take() {
        if let Some(error) = handle
            .shared
            .error
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            eprintln!("[h264] 采集线程错误: {}", error);
        }
        stop_handle(handle).await;
    }
    H264_RUNNING.store(false, Ordering::Relaxed);
    H264_SUBSCRIBERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    println!("[h264] 无订阅者或采集结束，WGC/H.264 流已停止并释放资源");
    drop(guard);
    crate::utils::trim_working_set();
    true
}


/// 停止并等待采集线程退出
/// @param {H264Handle} handle 待停止句柄
async fn stop_handle(mut handle: H264Handle) {
    handle.stop.store(true, Ordering::Relaxed);
    if let Some(control) = handle.control.take() {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = control.stop();
        })
        .await;
    }
}

/// 请求编码器下一帧输出关键帧
pub fn request_keyframe() {
    H264_FORCE_KEY.store(true, Ordering::Relaxed);
}

/// 查询 H.264 屏幕流是否运行中
/// @returns {bool} 是否运行
pub fn is_running() -> bool {
    H264_RUNNING.load(Ordering::Relaxed)
}

/// 构造 H.264 流统计 JSON
/// @returns {String} 统计信息
pub async fn stats_json() -> String {
    let guard = H264_STREAM.lock().await;
    let subscribers = H264_SUBSCRIBERS
        .lock()
        .map(|mut list| {
            list.retain(|sender| !sender.is_closed());
            list.len()
        })
        .unwrap_or(0);
    match guard.as_ref() {
        Some(handle) => {
            let name = handle
                .shared
                .encoder_name
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            format!(
                "{{\"running\":{},\"backend\":\"wgc\",\"encoder\":\"{}\",\"subscribers\":{},\"frames\":{},\"capture_ms\":{:.2},\"convert_ms\":{:.2},\"encode_ms\":{:.2}}}",
                H264_RUNNING.load(Ordering::Relaxed),
                name.replace('\\', "\\\\").replace('"', "\\\""),
                subscribers,
                handle.shared.frames.load(Ordering::Relaxed),
                handle.shared.capture_us.load(Ordering::Relaxed) as f64 / 1000.0,
                handle.shared.convert_us.load(Ordering::Relaxed) as f64 / 1000.0,
                handle.shared.encode_us.load(Ordering::Relaxed) as f64 / 1000.0
            )
        }
        None => format!(
            "{{\"running\":false,\"backend\":\"wgc\",\"encoder\":\"\",\"subscribers\":{},\"frames\":0,\"capture_ms\":0,\"convert_ms\":0,\"encode_ms\":0}}",
            subscribers
        ),
    }
}

/// 构造 20 字节 H.264 帧头与 AVCC 载荷
/// @param {u32} seq 序号
/// @param {u64} captured_at_ms 采集时间
/// @param {u16} width 宽
/// @param {u16} height 高
/// @param {bool} key 是否关键帧
/// @param {&[u8]} payload AVCC 数据
/// @returns {Vec<u8>} 可发送的二进制消息
fn build_h264_wire(
    seq: u32,
    captured_at_ms: u64,
    width: u16,
    height: u16,
    key: bool,
    payload: &[u8],
) -> Vec<u8> {
    let mut wire = Vec::with_capacity(20 + payload.len());
    wire.push(2);
    wire.extend_from_slice(&seq.to_be_bytes());
    wire.extend_from_slice(&captured_at_ms.to_be_bytes());
    wire.extend_from_slice(&width.to_be_bytes());
    wire.extend_from_slice(&height.to_be_bytes());
    wire.push(0);
    wire.push(if key { 0x01 } else { 0x00 });
    wire.push(0);
    debug_assert_eq!(wire.len(), 20);
    wire.extend_from_slice(payload);
    wire
}

