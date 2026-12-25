//! Media Foundation 硬件 H.264 编码器与 BGRA->NV12 转换。
//! 输出 Annex B 样本会被转换为 AVCC，并从 SPS/PPS 生成 WebCodecs 需要的 avcC 描述。

use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use rayon::prelude::*;
use windows::{
    core::{GUID, HRESULT, Interface},
    Win32::{
        Media::MediaFoundation::{
            eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_High, IMFActivate, ICodecAPI,
            IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
            MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFStartup, MFTEnumEx,
            MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE,
            MFT_ENUM_FLAG_SORTANDFILTER, MFT_FRIENDLY_NAME_Attribute, MFT_OUTPUT_DATA_BUFFER,
            MFT_REGISTER_TYPE_INFO, MFMediaType_Video, MFSTARTUP_FULL, MFVideoFormat_H264,
            MFVideoFormat_NV12, MFVideoInterlace_Progressive, MF_E_NOTACCEPTING,
            MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
            MF_EVENT_FLAG_NO_WAIT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
            MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
            MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
            METransformHaveOutput, METransformNeedInput, MFT_MESSAGE_COMMAND_FLUSH,
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
            MFT_MESSAGE_NOTIFY_END_STREAMING, MFT_MESSAGE_NOTIFY_RELEASE_RESOURCES,
            MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFSampleExtension_CleanPoint,
            CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
            CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
            CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode,
        },
        System::{
            Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED},
            Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4},
        },
    },
};

/// H.264 流配置信息，发送给浏览器用于初始化 WebCodecs
#[derive(Clone)]
pub struct H264StreamInfo {
    pub codec: String,
    pub description: String,
    pub width: u16,
    pub height: u16,
}

/// 一帧编码结果
pub struct H264Packet {
    pub data: Vec<u8>,
    pub key: bool,
    pub config: Option<Arc<H264StreamInfo>>,
}

/// 将 BGRA 像素并行转换为 NV12（Y 平面 + 交错 UV 平面）
/// @param {&[u8]} src BGRA 源数据
/// @param {usize} width 宽度（偶数）
/// @param {usize} height 高度（偶数）
/// @param {&mut [u8]} dst NV12 输出缓冲区
pub fn bgra_to_nv12(src: &[u8], width: usize, height: usize, dst: &mut [u8]) {
    let y_len = width * height;
    let (y_plane, uv_plane) = dst.split_at_mut(y_len);
    let src_addr = src.as_ptr() as usize;
    let y_addr = y_plane.as_mut_ptr() as usize;
    let uv_addr = uv_plane.as_mut_ptr() as usize;

    (0..height / 2).into_par_iter().for_each(|pair| unsafe {
        let src_ptr = src_addr as *const u8;
        let y_ptr = y_addr as *mut u8;
        let uv_ptr = uv_addr as *mut u8;
        let row0 = src_ptr.add(pair * 2 * width * 4);
        let row1 = src_ptr.add((pair * 2 + 1) * width * 4);
        let y0_row = y_ptr.add(pair * 2 * width);
        let y1_row = y_ptr.add((pair * 2 + 1) * width);
        let uv_row = uv_ptr.add(pair * width);

        for x in (0..width).step_by(2) {
            let p00 = row0.add(x * 4);
            let p01 = row0.add((x + 1) * 4);
            let p10 = row1.add(x * 4);
            let p11 = row1.add((x + 1) * 4);

            let (b0, g0, r0) = (*p00, *p00.add(1), *p00.add(2));
            let (b1, g1, r1) = (*p01, *p01.add(1), *p01.add(2));
            let (b2, g2, r2) = (*p10, *p10.add(1), *p10.add(2));
            let (b3, g3, r3) = (*p11, *p11.add(1), *p11.add(2));

            *y0_row.add(x) = y_value(r0, g0, b0);
            *y0_row.add(x + 1) = y_value(r1, g1, b1);
            *y1_row.add(x) = y_value(r2, g2, b2);
            *y1_row.add(x + 1) = y_value(r3, g3, b3);

            let r = (r0 as u32 + r1 as u32 + r2 as u32 + r3 as u32 + 2) >> 2;
            let g = (g0 as u32 + g1 as u32 + g2 as u32 + g3 as u32 + 2) >> 2;
            let b = (b0 as u32 + b1 as u32 + b2 as u32 + b3 as u32 + 2) >> 2;
            let (u, v) = uv_values(r as i32, g as i32, b as i32);
            *uv_row.add(x) = u;
            *uv_row.add(x + 1) = v;
        }
    });
}

/// 计算 BT.601 limited range 亮度
/// @returns {u8} Y 分量
#[inline(always)]
fn y_value(r: u8, g: u8, b: u8) -> u8 {
    (((66 * r as i32 + 129 * g as i32 + 25 * b as i32 + 128) >> 8) + 16).clamp(0, 255) as u8
}

/// 计算 BT.601 limited range 色度
/// @returns {(u8, u8)} U、V 分量
#[inline(always)]
fn uv_values(r: i32, g: i32, b: i32) -> (u8, u8) {
    let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
    let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// 硬件 H.264 编码器封装
pub struct H264Encoder {
    activate: IMFActivate,
    mft: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: ICodecAPI,
    credits: u32,
    index: i64,
    fps: u32,
    width: u32,
    height: u32,
    key_next: bool,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    info: Option<Arc<H264StreamInfo>>,
    ready: VecDeque<H264Packet>,
    name: String,
}

/// 线程级 COM 初始化守卫，随线程结束自动释放引用
pub struct ComThreadGuard {
    initialized: bool
}

/// 在当前线程初始化 MTA COM
/// @returns {ComThreadGuard} 守卫析构时调用 CoUninitialize
pub fn init_thread_com() -> ComThreadGuard {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    ComThreadGuard { initialized }
}

impl Drop for ComThreadGuard {
    /// 配对 CoInitializeEx 释放当前线程 COM 引用
    fn drop(&mut self) {
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

/// 初始化 Media Foundation（进程内一次）
/// @returns {Result<(), String>} 初始化结果
fn ensure_mf() -> Result<(), String> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        MFStartup(
            windows::Win32::Media::MediaFoundation::MF_VERSION,
            MFSTARTUP_FULL,
        )
        .map_err(|e| format!("MFStartup 失败: {}", e))
    })
    .clone()
}

/// 构造 VARIANT 无符号整数
/// @param {u32} value 数值
/// @returns {VARIANT} VARIANT
fn variant_u32(value: u32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_UI4,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: VARIANT_0_0_0 { ulVal: value },
            }),
        },
    }
}

/// 设置编码器 CodecAPI 参数
/// @param {&ICodecAPI} codec 编码器接口
/// @param {&GUID} key 参数键
/// @param {u32} value 参数值
fn set_codec_u32(codec: &ICodecAPI, key: &GUID, value: u32) {
    let var = variant_u32(value);
    if let Err(e) = unsafe { codec.SetValue(key, &var) } {
        eprintln!("[h264] 设置编码参数失败: {}", e);
    }
}

/// 读取 MFT 友好名称
/// @param {&IMFActivate} activate MFT 激活对象
/// @returns {String} 名称
fn friendly_name(activate: &IMFActivate) -> String {
    let mut buffer = [0u16; 256];
    let mut len = 0u32;
    match unsafe {
        activate.GetString(
            &MFT_FRIENDLY_NAME_Attribute,
            &mut buffer,
            Some(&mut len),
        )
    } {
        Ok(()) => String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())]),
        Err(_) => "未知编码器".to_string(),
    }
}

/// 枚举可用的硬件 H.264 编码器 MFT
/// @returns {Vec<IMFActivate>} 编码器激活对象列表
fn enumerate_hardware_encoders() -> Vec<IMFActivate> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut activates: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0u32;
    unsafe {
        let _ = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &mut activates,
            &mut count,
        );
        if activates.is_null() || count == 0 {
            return Vec::new();
        }
        let list = std::slice::from_raw_parts(activates, count as usize)
            .iter()
            .filter_map(|item| item.clone())
            .collect();
        CoTaskMemFree(Some(activates as *const c_void));
        list
    }
}

/// 构造媒体类型
/// @param {u32} width 宽
/// @param {u32} height 高
/// @param {u32} fps 帧率
/// @param {GUID} subtype 子类型
/// @param {u32} bitrate 码率
/// @returns {Result<IMFMediaType, String>} 媒体类型
fn make_media_type(
    width: u32,
    height: u32,
    fps: u32,
    subtype: GUID,
    bitrate: u32,
) -> Result<IMFMediaType, String> {
    unsafe {
        let media_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {}", e))?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("设置主类型失败: {}", e))?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &subtype)
            .map_err(|e| format!("设置子类型失败: {}", e))?;
        media_type
            .SetUINT32(
                &MF_MT_INTERLACE_MODE,
                MFVideoInterlace_Progressive.0 as u32,
            )
            .map_err(|e| format!("设置扫描方式失败: {}", e))?;
        media_type
            .SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64)
            .map_err(|e| format!("设置分辨率失败: {}", e))?;
        media_type
            .SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)
            .map_err(|e| format!("设置帧率失败: {}", e))?;
        media_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)
            .map_err(|e| format!("设置像素比例失败: {}", e))?;
        if subtype == MFVideoFormat_H264 {
            media_type
                .SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                .map_err(|e| format!("设置码率失败: {}", e))?;
            media_type
                .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)
                .map_err(|e| format!("设置 Profile 失败: {}", e))?;
        }
        Ok(media_type)
    }
}

impl H264Encoder {
    /// 创建硬件 H.264 编码器，自动尝试可用编码器
    /// @param {u32} width 宽
    /// @param {u32} height 高
    /// @param {u32} fps 目标帧率
    /// @param {u32} bitrate 目标码率 bps
    /// @returns {Result<H264Encoder, String>} 编码器或错误
    pub fn new(width: u32, height: u32, fps: u32, bitrate: u32) -> Result<Self, String> {
        if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
            return Err("H.264 编码要求宽高为非零偶数".to_string());
        }
        let _com = init_thread_com();
        ensure_mf()?;
        let encoders = enumerate_hardware_encoders();
        if encoders.is_empty() {
            return Err("未找到硬件 H.264 编码器".to_string());
        }
        let mut last_error = String::new();
        for activate in encoders {
            let name = friendly_name(&activate);
            match Self::from_activate(&activate, &name, width, height, fps, bitrate) {
                Ok(encoder) => return Ok(encoder),
                Err(e) => {
                    last_error = format!("{}: {}", name, e);
                }
            }
        }
        Err(last_error)
    }

    /// 从激活对象创建编码器
    fn from_activate(
        activate: &IMFActivate,
        name: &str,
        width: u32,
        height: u32,
        fps: u32,
        bitrate: u32,
    ) -> Result<Self, String> {
        unsafe {
            let mft: IMFTransform = activate
                .ActivateObject()
                .map_err(|e| format!("激活编码器失败: {}", e))?;
            let attrs = mft.GetAttributes().map_err(|e| format!("获取属性失败: {}", e))?;
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                attrs
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                    .map_err(|e| format!("解锁异步编码器失败: {}", e))?;
            }

            let out_type = make_media_type(width, height, fps, MFVideoFormat_H264, bitrate)?;
            mft.SetOutputType(0, &out_type, 0)
                .map_err(|e| format!("SetOutputType: {}", e))?;
            let in_type = make_media_type(width, height, fps, MFVideoFormat_NV12, bitrate)?;
            mft.SetInputType(0, &in_type, 0)
                .map_err(|e| format!("SetInputType: {}", e))?;

            let codec: ICodecAPI = mft.cast().map_err(|e| format!("获取 ICodecAPI 失败: {}", e))?;
            set_codec_u32(
                &codec,
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_CBR.0 as u32,
            );
            set_codec_u32(&codec, &CODECAPI_AVEncCommonMeanBitRate, bitrate);
            set_codec_u32(&codec, &CODECAPI_AVEncMPVDefaultBPictureCount, 0);
            set_codec_u32(&codec, &CODECAPI_AVEncMPVGOPSize, 120);
            let low_latency = VARIANT {
                Anonymous: VARIANT_0 {
                    Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 {
                        vt: VT_BOOL,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: VARIANT_0_0_0 {
                            boolVal: windows::Win32::Foundation::VARIANT_BOOL(-1),
                        },
                    }),
                },
            };
            let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &low_latency);

            let events: IMFMediaEventGenerator = mft
                .cast()
                .map_err(|e| format!("获取事件接口失败: {}", e))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| format!("BEGIN_STREAMING: {}", e))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| format!("START_OF_STREAM: {}", e))?;

            println!("[h264] 使用硬件编码器: {}", name);
            Ok(Self {
                activate: activate.clone(),
                mft,
                events,
                codec,
                credits: 0,
                index: 0,
                fps,
                width,
                height,
                key_next: false,
                sps: None,
                pps: None,
                info: None,
                ready: VecDeque::new(),
                name: name.to_string(),
            })
        }
    }

    /// 编码器名称
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 请求下一帧输出关键帧
    pub fn request_keyframe(&mut self) {
        self.key_next = true;
    }

    /// 运行时更新目标码率（不重建编码器）
    /// @param {u32} bitrate 目标码率（bps）
    /// @returns {Result<(), String>} 设置结果
    pub fn set_bitrate(&mut self, bitrate: u32) -> Result<(), String> {
        let var = variant_u32(bitrate);
        unsafe {
            self.codec
                .SetValue(&CODECAPI_AVEncCommonMeanBitRate, &var)
                .map_err(|e| format!("更新码率失败: {}", e))
        }
    }

    /// 构造并刷新 avcC 配置信息
    fn refresh_info(&mut self) {
        let (Some(sps), Some(pps)) = (&self.sps, &self.pps) else {
            return;
        };
        if sps.len() < 4 {
            return;
        }
        let mut avcc = Vec::with_capacity(16 + sps.len() + pps.len());
        avcc.push(1);
        avcc.push(sps[1]);
        avcc.push(sps[2]);
        avcc.push(sps[3]);
        avcc.push(0xFF);
        avcc.push(0xE1);
        avcc.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avcc.extend_from_slice(sps);
        avcc.push(1);
        avcc.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avcc.extend_from_slice(pps);
        let codec = format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3]);
        let description = avcc
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect::<String>();
        self.info = Some(Arc::new(H264StreamInfo {
            codec,
            description,
            width: self.width as u16,
            height: self.height as u16,
        }));
    }

    /// 处理一帧 Annex B 输出，转换为 AVCC 并提取 SPS/PPS
    fn convert_output(&mut self, data: Vec<u8>, clean_point: bool) -> Option<H264Packet> {
        let nals = split_annex_b(&data);
        if nals.is_empty() {
            return None;
        }
        let mut avcc = Vec::with_capacity(data.len() + 16);
        let mut key = clean_point;
        let mut config_changed = false;
        for nal in nals {
            if nal.is_empty() {
                continue;
            }
            let nal_type = nal[0] & 0x1F;
            match nal_type {
                7 => {
                    if self.sps.as_deref() != Some(nal) {
                        self.sps = Some(nal.to_vec());
                        config_changed = true;
                    }
                    continue;
                }
                8 => {
                    if self.pps.as_deref() != Some(nal) {
                        self.pps = Some(nal.to_vec());
                        config_changed = true;
                    }
                    continue;
                }
                9 => continue,
                5 => key = true,
                _ => {}
            }
            avcc.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            avcc.extend_from_slice(nal);
        }
        if config_changed {
            self.refresh_info();
        }
        if avcc.is_empty() {
            return None;
        }
        let config = if key { self.info.clone() } else { None };
        Some(H264Packet {
            data: avcc,
            key,
            config,
        })
    }

    /// 拉取一个输出样本
    fn pull_sample(&mut self) -> Result<Option<(Vec<u8>, bool)>, String> {
        unsafe {
            loop {
                let mut buffer = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    ..Default::default()
                }];
                let mut status = 0u32;
                match self.mft.ProcessOutput(0, &mut buffer, &mut status) {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        // 流格式变化后需设置新输出类型，等待下一个 HaveOutput 事件再取样本
                        let media_type = self
                            .mft
                            .GetOutputAvailableType(0, 0)
                            .map_err(|err| format!("GetOutputAvailableType: {}", err))?;
                        self.mft
                            .SetOutputType(0, &media_type, 0)
                            .map_err(|err| format!("重新设置输出类型失败: {}", err))?;
                        return Ok(None);
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) => return Err(format!("ProcessOutput 失败: {}", e)),
                }
                let sample = std::mem::ManuallyDrop::take(&mut buffer[0].pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buffer[0].pEvents);
                let Some(sample) = sample else {
                    return Ok(None);
                };
                let clean = sample
                    .GetUINT32(&MFSampleExtension_CleanPoint)
                    .unwrap_or(0)
                    != 0;
                let data = sample_bytes(&sample)?;
                return Ok(Some((data, clean)));
            }
        }
    }

    /// 泵送编码器事件
    fn pump_events(&mut self) -> Result<(), String> {
        unsafe {
            loop {
                match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Ok(event) => {
                        let ty = event
                            .GetType()
                            .map_err(|e| format!("读取事件类型失败: {}", e))?;
                        if ty == METransformNeedInput.0 as u32 {
                            self.credits += 1;
                        } else if ty == METransformHaveOutput.0 as u32 {
                            if let Some((data, clean)) = self.pull_sample()? {
                                if let Some(packet) = self.convert_output(data, clean) {
                                    self.ready.push_back(packet);
                                }
                            }
                        } else if ty == 1 {
                            let status = event.GetStatus().unwrap_or(HRESULT(0));
                            return Err(format!("编码器错误事件: {:?}", status));
                        }
                    }
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(format!("GetEvent 失败: {}", e)),
                }
            }
        }
        Ok(())
    }

    /// 编码一帧 NV12 数据
    /// @param {&[u8]} nv12 NV12 像素
    /// @returns {Result<Vec<H264Packet>, String>} 输出包
    pub fn encode_nv12(&mut self, nv12: &[u8]) -> Result<Vec<H264Packet>, String> {
        unsafe {
            let mut packets = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(2);

            self.pump_events()?;
            while let Some(packet) = self.ready.pop_front() {
                packets.push(packet);
            }
            loop {
                self.pump_events()?;
                while let Some(packet) = self.ready.pop_front() {
                    packets.push(packet);
                }
                if self.credits > 0 {
                    break;
                }
                if Instant::now() > deadline {
                    return Err("等待编码器输入许可超时".to_string());
                }
                std::thread::sleep(Duration::from_millis(1));
            }

            let duration = 10_000_000 / self.fps.max(1) as i64;
            let sample = make_sample(self.width, self.height, self.index * duration, duration, nv12)?;
            if self.key_next {
                let _ = self
                    .codec
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &variant_u32(1));
                self.key_next = false;
            }

            let mut submitted = false;
            while !submitted {
                if self.credits == 0 {
                    self.pump_events()?;
                    if self.credits == 0 {
                        if Instant::now() > deadline {
                            return Err("等待编码器输入许可超时".to_string());
                        }
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                }
                match self.mft.ProcessInput(0, &sample, 0) {
                    Ok(()) => {
                        self.credits = self.credits.saturating_sub(1);
                        submitted = true;
                    }
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        self.credits = 0;
                        self.pump_events()?;
                    }
                    Err(e) => return Err(format!("ProcessInput 失败: {}", e)),
                }
            }
            self.index += 1;

            let output_deadline = Instant::now() + Duration::from_millis(200);
            loop {
                self.pump_events()?;
                while let Some(packet) = self.ready.pop_front() {
                    packets.push(packet);
                }
                if !packets.is_empty() || Instant::now() > output_deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }

            Ok(packets)
        }
    }
}

impl Drop for H264Encoder {
    /// 通知硬件编码器结束流并释放 MFT/GPU 会话资源
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self
                .mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_RELEASE_RESOURCES, 0);
            // 通知激活对象关闭硬件编码器并释放驱动资源，避免多次启停后资源累积
            let _ = self.activate.ShutdownObject();
        }
    }
}

/// 拆分 Annex B 码流为 NAL 单元
/// @param {&[u8]} data Annex B 数据
/// @returns {Vec<&[u8]>} NAL 列表（不含起始码）
fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    // 记录 (起始码起点, NAL 起点)
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push((i, i + 3));
                i += 3;
                continue;
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, i + 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }

    let mut units = Vec::with_capacity(starts.len());
    for (index, &(_prefix, start)) in starts.iter().enumerate() {
        let end = if index + 1 < starts.len() {
            starts[index + 1].0
        } else {
            data.len()
        };
        let mut unit_end = end;
        while unit_end > start && data[unit_end - 1] == 0 {
            unit_end -= 1;
        }
        if unit_end > start {
            units.push(&data[start..unit_end]);
        }
    }
    units
}

/// 从样本提取字节
/// @param {&IMFSample} sample 样本
/// @returns {Result<Vec<u8>, String>} 数据
fn sample_bytes(sample: &IMFSample) -> Result<Vec<u8>, String> {
    unsafe {
        let buffer: IMFMediaBuffer = sample
            .ConvertToContiguousBuffer()
            .map_err(|e| format!("ConvertToContiguousBuffer: {}", e))?;
        let mut ptr_data = ptr::null_mut();
        let mut len = 0u32;
        buffer
            .Lock(&mut ptr_data, None, Some(&mut len))
            .map_err(|e| format!("Lock 输出缓冲失败: {}", e))?;
        let data = std::slice::from_raw_parts(ptr_data, len as usize).to_vec();
        let _ = buffer.Unlock();
        Ok(data)
    }
}

/// 构造带 NV12 数据的 MF 样本
/// @param {u32} width 宽
/// @param {u32} height 高
/// @param {i64} time 时间戳
/// @param {i64} duration 时长
/// @param {&[u8]} nv12 像素
/// @returns {Result<IMFSample, String>} 样本
fn make_sample(
    width: u32,
    height: u32,
    time: i64,
    duration: i64,
    nv12: &[u8],
) -> Result<IMFSample, String> {
    unsafe {
        let expected = width as usize * height as usize * 3 / 2;
        if nv12.len() < expected {
            return Err("NV12 数据长度不足".to_string());
        }
        let buffer: IMFMediaBuffer =
            MFCreateMemoryBuffer(expected as u32).map_err(|e| format!("MFCreateMemoryBuffer: {}", e))?;
        let mut ptr_data = ptr::null_mut();
        buffer
            .Lock(&mut ptr_data, None, None)
            .map_err(|e| format!("Lock 输入缓冲失败: {}", e))?;
        ptr::copy_nonoverlapping(nv12.as_ptr(), ptr_data, expected);
        buffer
            .Unlock()
            .map_err(|e| format!("Unlock 输入缓冲失败: {}", e))?;
        buffer
            .SetCurrentLength(expected as u32)
            .map_err(|e| format!("设置输入长度失败: {}", e))?;
        let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {}", e))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|e| format!("AddBuffer: {}", e))?;
        sample
            .SetSampleTime(time)
            .map_err(|e| format!("SetSampleTime: {}", e))?;
        sample
            .SetSampleDuration(duration)
            .map_err(|e| format!("SetSampleDuration: {}", e))?;
        Ok(sample)
    }
}
