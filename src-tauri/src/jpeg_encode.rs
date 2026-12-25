//! JPEG 编码：优先使用 Windows GDI+ 编码器（C++ 实现、速度快），失败时回退纯 Rust jpeg-encoder。

use std::{
    ffi::c_void,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};

const PIXEL_FORMAT_32BPP_RGB: u32 = 0x0002_2009;
const ENCODER_PARAMETER_LONG: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const CLSID_JPEG_ENCODER: Guid = Guid {
    data1: 0x557c_f401,
    data2: 0x1a04,
    data3: 0x11d3,
    data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e],
};

const GUID_QUALITY: Guid = Guid {
    data1: 0x1d5b_e4b5,
    data2: 0xfa4a,
    data3: 0x452d,
    data4: [0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb],
};

#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: *mut c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
struct EncoderParameter {
    guid: Guid,
    number_of_values: u32,
    parameter_type: u32,
    value: *mut c_void,
}

#[repr(C)]
struct EncoderParameters {
    count: u32,
    parameters: [EncoderParameter; 1],
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> i32;
    fn GdipCreateBitmapFromScan0(
        width: i32,
        height: i32,
        stride: i32,
        format: u32,
        scan0: *mut u8,
        bitmap: *mut *mut c_void,
    ) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipSaveImageToStream(
        image: *mut c_void,
        stream: *mut c_void,
        clsid_encoder: *const Guid,
        encoder_params: *const EncoderParameters,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CreateStreamOnHGlobal(
        hglobal: *mut c_void,
        delete_on_release: i32,
        stream: *mut *mut c_void,
    ) -> i32;
    fn GetHGlobalFromStream(stream: *mut c_void, hglobal: *mut *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalLock(hglobal: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hglobal: *mut c_void) -> i32;
    fn GlobalSize(hglobal: *mut c_void) -> usize;
}

/// 初始化 GDI+，进程内只执行一次
/// @returns {Result<(), String>} 初始化结果
fn ensure_gdiplus_started() -> Result<(), String> {
    static STATUS: OnceLock<Result<(), String>> = OnceLock::new();
    STATUS
        .get_or_init(|| unsafe {
            let input = GdiplusStartupInput {
                gdiplus_version: 1,
                debug_event_callback: ptr::null_mut(),
                suppress_background_thread: 0,
                suppress_external_codecs: 0,
            };
            let mut token = 0usize;
            let status = GdiplusStartup(&mut token, &input, ptr::null_mut());
            if status == 0 {
                Ok(())
            } else {
                Err(format!("GdiplusStartup 失败: {}", status))
            }
        })
        .clone()
}

/// 调用 COM Release 释放接口
/// @param {*mut c_void} object COM 对象指针
unsafe fn release_com(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let vtable = *(object as *mut *const *const c_void);
    let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtable.add(2));
    let _ = release(object);
}

/// 使用 GDI+ 将 BGRA 像素编码为 JPEG 并追加到输出
/// @param {&[u8]} pixels 自上而下 BGRA 像素
/// @param {u32} width 宽度
/// @param {u32} height 高度
/// @param {u8} quality JPEG 质量 1..=100
/// @param {&mut Vec<u8>} out 输出缓冲区
/// @returns {Result<(), String>} 编码结果
fn encode_gdiplus(
    pixels: &[u8],
    width: u32,
    height: u32,
    quality: u8,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    ensure_gdiplus_started()?;
    out.clear();

    unsafe {
        let mut bitmap: *mut c_void = ptr::null_mut();
        let status = GdipCreateBitmapFromScan0(
            width as i32,
            height as i32,
            (width * 4) as i32,
            PIXEL_FORMAT_32BPP_RGB,
            pixels.as_ptr() as *mut u8,
            &mut bitmap,
        );
        if status != 0 || bitmap.is_null() {
            return Err(format!("创建 GDI+ 位图失败: {}", status));
        }

        let mut stream: *mut c_void = ptr::null_mut();
        let hr = CreateStreamOnHGlobal(ptr::null_mut(), 1, &mut stream);
        if hr < 0 || stream.is_null() {
            GdipDisposeImage(bitmap);
            return Err(format!("创建内存流失败: 0x{:08X}", hr as u32));
        }

        let quality_value = quality.clamp(1, 100) as u32;
        let params = EncoderParameters {
            count: 1,
            parameters: [EncoderParameter {
                guid: GUID_QUALITY,
                number_of_values: 1,
                parameter_type: ENCODER_PARAMETER_LONG,
                value: &quality_value as *const u32 as *mut c_void,
            }],
        };

        let status = GdipSaveImageToStream(
            bitmap,
            stream,
            &CLSID_JPEG_ENCODER,
            &params as *const EncoderParameters,
        );
        GdipDisposeImage(bitmap);
        if status != 0 {
            release_com(stream);
            return Err(format!("GDI+ 编码 JPEG 失败: {}", status));
        }

        let mut hglobal: *mut c_void = ptr::null_mut();
        let hr = GetHGlobalFromStream(stream, &mut hglobal);
        if hr < 0 || hglobal.is_null() {
            release_com(stream);
            return Err(format!("读取内存流失败: 0x{:08X}", hr as u32));
        }

        let size = GlobalSize(hglobal);
        let data = GlobalLock(hglobal);
        if data.is_null() || size == 0 {
            if !data.is_null() {
                GlobalUnlock(hglobal);
            }
            release_com(stream);
            return Err("读取 JPEG 数据失败".to_string());
        }
        out.extend_from_slice(std::slice::from_raw_parts(data as *const u8, size));
        GlobalUnlock(hglobal);
        release_com(stream);

        if out.len() < 2 || out[0] != 0xFF || out[1] != 0xD8 {
            return Err("GDI+ 未返回有效 JPEG".to_string());
        }
        Ok(())
    }
}

/// 纯 Rust JPEG 兜底编码
/// @param {&[u8]} pixels 自上而下 BGRA 像素
/// @param {u32} width 宽度
/// @param {u32} height 高度
/// @param {u8} quality JPEG 质量
/// @param {&mut Vec<u8>} out 输出缓冲区
/// @returns {Result<(), String>} 编码结果
fn encode_rust(
    pixels: &[u8],
    width: u32,
    height: u32,
    quality: u8,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    out.clear();
    let encoder = jpeg_encoder::Encoder::new(out, quality.clamp(20, 95));
    encoder
        .encode(
            pixels,
            width as u16,
            height as u16,
            jpeg_encoder::ColorType::Bgra,
        )
        .map_err(|e| format!("JPEG 编码失败: {:?}", e))
}

/// 将 BGRA 像素编码为 JPEG，优先 GDI+，失败时自动回退
/// @param {&[u8]} pixels 自上而下 BGRA 像素
/// @param {u32} width 宽度
/// @param {u32} height 高度
/// @param {u8} quality JPEG 质量 1..=100
/// @param {&mut Vec<u8>} out 输出缓冲区
/// @returns {Result<(), String>} 编码结果
pub fn encode_bgra(
    pixels: &[u8],
    width: u32,
    height: u32,
    quality: u8,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if pixels.len() < width as usize * height as usize * 4 {
        return Err("图像数据长度不足".to_string());
    }

    match encode_gdiplus(pixels, width, height, quality, out) {
        Ok(()) => Ok(()),
        Err(error) => {
            static WARNED: AtomicBool = AtomicBool::new(false);
            if !WARNED.swap(true, Ordering::Relaxed) {
                eprintln!("[jpeg] GDI+ 编码不可用，回退 jpeg-encoder: {}", error);
            }
            encode_rust(pixels, width, height, quality, out)
        }
    }
}
