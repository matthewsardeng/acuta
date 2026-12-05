#![allow(non_camel_case_types, non_snake_case, dead_code)]

use crate::encoder::EncodeError;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    AddDllDirectory, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_USER_DIRS,
};

pub const EXPECTED_AVUTIL_MAJOR: u32 = 60;
pub const EXPECTED_AVCODEC_MAJOR: u32 = 62;
pub const EXPECTED_AVFORMAT_MAJOR: u32 = 62;
pub const EXPECTED_SWRESAMPLE_MAJOR: u32 = 6;

pub const AV_SAMPLE_FMT_S16: c_int = 1;
pub const AV_SAMPLE_FMT_S32: c_int = 2;
pub const AV_SAMPLE_FMT_FLT: c_int = 3;
pub const AV_SAMPLE_FMT_FLTP: c_int = 8;
pub const AV_CHANNEL_ORDER_NATIVE: c_int = 1;
pub const SWR_FLAG_RESAMPLE: i64 = 1;

pub const AVMEDIA_TYPE_VIDEO: c_int = 0;
pub const AVMEDIA_TYPE_AUDIO: c_int = 1;

pub const AV_PIX_FMT_YUV420P: c_int = 0;
pub const AV_PIX_FMT_YUV444P: c_int = 5;
pub const AV_PIX_FMT_YUVJ420P: c_int = 12;
pub const AV_PIX_FMT_YUVJ444P: c_int = 14;
pub const AV_PIX_FMT_NV12: c_int = 23;
pub const AV_PIX_FMT_BGRA: c_int = 28;
pub const AV_PIX_FMT_D3D11: c_int = 171;

pub const AV_HWDEVICE_TYPE_QSV: c_int = 5;
pub const AV_HWDEVICE_TYPE_D3D11VA: c_int = 7;

pub const AV_CODEC_FLAG_GLOBAL_HEADER: c_int = 1 << 22;
pub const AVFMT_NOFILE: c_int = 1;
pub const AVIO_FLAG_WRITE: c_int = 2;
pub const AV_PKT_FLAG_KEY: c_int = 1;

pub const AV_PICTURE_TYPE_NONE: c_int = 0;
pub const AV_PICTURE_TYPE_I: c_int = 1;

pub const AVCOL_PRI_BT709: c_int = 1;
pub const AVCOL_TRC_BT709: c_int = 1;
pub const AVCOL_SPC_BT709: c_int = 1;
pub const AVCOL_RANGE_MPEG: c_int = 1;

pub const AV_OPT_SEARCH_CHILDREN: c_int = 1;
pub const AV_LOG_ERROR: c_int = 16;
pub const AV_LOG_FATAL: c_int = 8;

pub const AVERROR_EAGAIN: c_int = -11;
pub const AVERROR_EOF: c_int = -541_478_725;
pub const AV_NOPTS_VALUE: i64 = i64::MIN;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AVChannelLayout {
    pub order: c_int,
    pub nb_channels: c_int,
    pub mask: u64,
    pub opaque: *mut c_void,
}

const _: () = assert!(std::mem::size_of::<AVChannelLayout>() == 24);

impl Default for AVChannelLayout {
    fn default() -> Self {
        Self {
            order: 0,
            nb_channels: 0,
            mask: 0,
            opaque: std::ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub struct SwrContext {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AVRational {
    pub num: c_int,
    pub den: c_int,
}

#[repr(C)]
pub struct AVBufferRef {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVCodec {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVCodecContext {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVCodecParameters {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVDictionary {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVFormatContext {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVOutputFormat {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVIOContext {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVStream {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVFrame {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVPacket {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVBitStreamFilter {
    _private: [u8; 0],
}
#[repr(C)]
pub struct AVBSFContext {
    _private: [u8; 0],
}

pub mod offsets {
    pub const AVBUFFERREF_DATA: usize = 8;

    pub const AVHWDEVICECTX_HWCTX: usize = 16;
    pub const AVD3D11VADEVICECTX_DEVICE: usize = 0;
    pub const AVD3D11VADEVICECTX_DEVICE_CONTEXT: usize = 8;

    pub const AVHWFRAMESCTX_HWCTX: usize = 24;
    pub const AVHWFRAMESCTX_INITIAL_POOL_SIZE: usize = 56;
    pub const AVHWFRAMESCTX_FORMAT: usize = 60;
    pub const AVHWFRAMESCTX_SW_FORMAT: usize = 64;
    pub const AVHWFRAMESCTX_WIDTH: usize = 68;
    pub const AVHWFRAMESCTX_HEIGHT: usize = 72;

    pub const AVD3D11VAFRAMESCTX_BIND_FLAGS: usize = 8;
    pub const AVD3D11VAFRAMESCTX_MISC_FLAGS: usize = 12;

    pub const AVCODECCTX_PRIV_DATA: usize = 32;
    pub const AVCODECCTX_BIT_RATE: usize = 56;
    pub const AVCODECCTX_FLAGS: usize = 64;
    pub const AVCODECCTX_TIME_BASE: usize = 84;
    pub const AVCODECCTX_FRAMERATE: usize = 100;
    pub const AVCODECCTX_WIDTH: usize = 112;
    pub const AVCODECCTX_HEIGHT: usize = 116;
    pub const AVCODECCTX_PIX_FMT: usize = 136;
    pub const AVCODECCTX_COLOR_PRIMARIES: usize = 144;
    pub const AVCODECCTX_COLOR_TRC: usize = 148;
    pub const AVCODECCTX_COLORSPACE: usize = 152;
    pub const AVCODECCTX_COLOR_RANGE: usize = 156;
    pub const AVCODECCTX_MAX_B_FRAMES: usize = 200;
    pub const AVCODECCTX_GOP_SIZE: usize = 332;
    pub const AVCODECCTX_SAMPLE_RATE: usize = 344;
    pub const AVCODECCTX_SAMPLE_FMT: usize = 348;
    pub const AVCODECCTX_CH_LAYOUT: usize = 352;
    pub const AVCODECCTX_FRAME_SIZE: usize = 376;
    pub const AVCODECCTX_INITIAL_PADDING: usize = 396;
    pub const AVCODECCTX_RC_BUFFER_SIZE: usize = 448;
    pub const AVCODECCTX_RC_MAX_RATE: usize = 464;
    pub const AVCODECCTX_HW_FRAMES_CTX: usize = 552;
    pub const AVCODECCTX_HW_DEVICE_CTX: usize = 560;

    pub const AVFRAME_DATA: usize = 0;
    pub const AVFRAME_LINESIZE: usize = 64;
    pub const AVFRAME_WIDTH: usize = 104;
    pub const AVFRAME_HEIGHT: usize = 108;
    pub const AVFRAME_NB_SAMPLES: usize = 112;
    pub const AVFRAME_FORMAT: usize = 116;
    pub const AVFRAME_PICT_TYPE: usize = 120;
    pub const AVFRAME_PTS: usize = 136;
    pub const AVFRAME_PKT_DTS: usize = 144;
    pub const AVFRAME_SAMPLE_RATE: usize = 180;
    pub const AVFRAME_COLOR_RANGE: usize = 280;
    pub const AVFRAME_COLOR_PRIMARIES: usize = 284;
    pub const AVFRAME_COLOR_TRC: usize = 288;
    pub const AVFRAME_COLORSPACE: usize = 292;
    pub const AVFRAME_CH_LAYOUT: usize = 384;

    pub const AVPACKET_PTS: usize = 8;
    pub const AVPACKET_DTS: usize = 16;
    pub const AVPACKET_SIZE: usize = 32;
    pub const AVPACKET_STREAM_INDEX: usize = 36;
    pub const AVPACKET_FLAGS: usize = 40;
    pub const AVPACKET_DURATION: usize = 64;

    pub const AVFORMATCTX_OFORMAT: usize = 16;
    pub const AVFORMATCTX_PB: usize = 32;
    pub const AVFORMATCTX_NB_STREAMS: usize = 44;
    pub const AVFORMATCTX_STREAMS: usize = 48;
    pub const AVOUTPUTFORMAT_FLAGS: usize = 44;

    pub const AVSTREAM_INDEX: usize = 8;
    pub const AVSTREAM_CODECPAR: usize = 16;
    pub const AVSTREAM_TIME_BASE: usize = 32;
    pub const AVSTREAM_AVG_FRAME_RATE: usize = 88;

    pub const AVBSFCTX_PRIV_DATA: usize = 16;
    pub const AVBSFCTX_PAR_IN: usize = 24;
    pub const AVBSFCTX_PAR_OUT: usize = 32;
    pub const AVBSFCTX_TIME_BASE_IN: usize = 40;
    pub const AVBSFCTX_TIME_BASE_OUT: usize = 48;
}

#[inline]
pub unsafe fn read_field<T: Copy>(base: *const c_void, byte_offset: usize) -> T {
    let ptr = base.cast::<u8>().add(byte_offset).cast::<T>();
    ptr.read()
}

#[inline]
pub unsafe fn write_field<T>(base: *mut c_void, byte_offset: usize, val: T) {
    let ptr = base.cast::<u8>().add(byte_offset).cast::<T>();
    ptr.write(val);
}

pub struct FfmpegLib {
    pub dll_dir: PathBuf,
    pub version_info: String,
    _avutil: HMODULE,
    _avcodec: HMODULE,
    _avformat: HMODULE,
    _swresample: HMODULE,

    pub avutil_version: unsafe extern "C" fn() -> c_uint,
    pub av_version_info: unsafe extern "C" fn() -> *const c_char,
    pub av_log_set_level: unsafe extern "C" fn(level: c_int),
    pub av_strerror: unsafe extern "C" fn(errnum: c_int, errbuf: *mut c_char, size: usize) -> c_int,
    pub av_dict_set: unsafe extern "C" fn(
        pm: *mut *mut AVDictionary,
        key: *const c_char,
        value: *const c_char,
        flags: c_int,
    ) -> c_int,
    pub av_dict_free: unsafe extern "C" fn(m: *mut *mut AVDictionary),
    pub av_opt_set: unsafe extern "C" fn(
        obj: *mut c_void,
        name: *const c_char,
        val: *const c_char,
        search_flags: c_int,
    ) -> c_int,
    pub av_opt_set_int: unsafe extern "C" fn(
        obj: *mut c_void,
        name: *const c_char,
        val: i64,
        search_flags: c_int,
    ) -> c_int,
    pub av_channel_layout_default:
        unsafe extern "C" fn(ch_layout: *mut AVChannelLayout, nb_channels: c_int),
    pub av_channel_layout_copy:
        unsafe extern "C" fn(dst: *mut AVChannelLayout, src: *const AVChannelLayout) -> c_int,
    pub av_channel_layout_uninit: unsafe extern "C" fn(ch_layout: *mut AVChannelLayout),
    pub av_buffer_ref: unsafe extern "C" fn(buf: *const AVBufferRef) -> *mut AVBufferRef,
    pub av_buffer_unref: unsafe extern "C" fn(buf: *mut *mut AVBufferRef),
    pub av_frame_alloc: unsafe extern "C" fn() -> *mut AVFrame,
    pub av_frame_free: unsafe extern "C" fn(frame: *mut *mut AVFrame),
    pub av_frame_unref: unsafe extern "C" fn(frame: *mut AVFrame),
    pub av_frame_get_buffer: unsafe extern "C" fn(frame: *mut AVFrame, align: c_int) -> c_int,
    pub av_frame_make_writable: unsafe extern "C" fn(frame: *mut AVFrame) -> c_int,
    pub av_hwdevice_ctx_alloc: unsafe extern "C" fn(device_type: c_int) -> *mut AVBufferRef,
    pub av_hwdevice_ctx_init: unsafe extern "C" fn(ref_ctx: *mut AVBufferRef) -> c_int,
    pub av_hwdevice_ctx_create: unsafe extern "C" fn(
        device_ctx: *mut *mut AVBufferRef,
        device_type: c_int,
        device: *const c_char,
        opts: *mut AVDictionary,
        flags: c_int,
    ) -> c_int,
    pub av_hwframe_ctx_alloc:
        unsafe extern "C" fn(device_ctx: *mut AVBufferRef) -> *mut AVBufferRef,
    pub av_hwframe_ctx_init: unsafe extern "C" fn(ref_ctx: *mut AVBufferRef) -> c_int,
    pub av_hwframe_get_buffer: unsafe extern "C" fn(
        hwframe_ctx: *mut AVBufferRef,
        frame: *mut AVFrame,
        flags: c_int,
    ) -> c_int,
    pub av_hwframe_transfer_data:
        unsafe extern "C" fn(dst: *mut AVFrame, src: *const AVFrame, flags: c_int) -> c_int,

    pub avcodec_version: unsafe extern "C" fn() -> c_uint,
    pub avcodec_find_encoder_by_name: unsafe extern "C" fn(name: *const c_char) -> *const AVCodec,
    pub avcodec_alloc_context3: unsafe extern "C" fn(codec: *const AVCodec) -> *mut AVCodecContext,
    pub avcodec_free_context: unsafe extern "C" fn(avctx: *mut *mut AVCodecContext),
    pub avcodec_open2: unsafe extern "C" fn(
        avctx: *mut AVCodecContext,
        codec: *const AVCodec,
        options: *mut *mut AVDictionary,
    ) -> c_int,
    pub avcodec_send_frame:
        unsafe extern "C" fn(avctx: *mut AVCodecContext, frame: *const AVFrame) -> c_int,
    pub avcodec_receive_packet:
        unsafe extern "C" fn(avctx: *mut AVCodecContext, avpkt: *mut AVPacket) -> c_int,
    pub avcodec_send_packet:
        unsafe extern "C" fn(avctx: *mut AVCodecContext, avpkt: *const AVPacket) -> c_int,
    pub avcodec_receive_frame:
        unsafe extern "C" fn(avctx: *mut AVCodecContext, frame: *mut AVFrame) -> c_int,
    pub avcodec_flush_buffers: unsafe extern "C" fn(avctx: *mut AVCodecContext),
    pub avcodec_parameters_from_context:
        unsafe extern "C" fn(par: *mut AVCodecParameters, codec: *const AVCodecContext) -> c_int,
    pub avcodec_parameters_to_context:
        unsafe extern "C" fn(codec: *mut AVCodecContext, par: *const AVCodecParameters) -> c_int,
    pub avcodec_parameters_copy:
        unsafe extern "C" fn(dst: *mut AVCodecParameters, src: *const AVCodecParameters) -> c_int,
    pub av_packet_alloc: unsafe extern "C" fn() -> *mut AVPacket,
    pub av_packet_free: unsafe extern "C" fn(pkt: *mut *mut AVPacket),
    pub av_packet_unref: unsafe extern "C" fn(pkt: *mut AVPacket),
    pub av_packet_rescale_ts:
        unsafe extern "C" fn(pkt: *mut AVPacket, tb_src: AVRational, tb_dst: AVRational),
    pub av_bsf_get_by_name: unsafe extern "C" fn(name: *const c_char) -> *const AVBitStreamFilter,
    pub av_bsf_alloc: unsafe extern "C" fn(
        filter: *const AVBitStreamFilter,
        ctx: *mut *mut AVBSFContext,
    ) -> c_int,
    pub av_bsf_init: unsafe extern "C" fn(ctx: *mut AVBSFContext) -> c_int,
    pub av_bsf_send_packet:
        unsafe extern "C" fn(ctx: *mut AVBSFContext, pkt: *mut AVPacket) -> c_int,
    pub av_bsf_receive_packet:
        unsafe extern "C" fn(ctx: *mut AVBSFContext, pkt: *mut AVPacket) -> c_int,
    pub av_bsf_free: unsafe extern "C" fn(ctx: *mut *mut AVBSFContext),

    pub avformat_version: unsafe extern "C" fn() -> c_uint,
    pub avformat_open_input: unsafe extern "C" fn(
        ps: *mut *mut AVFormatContext,
        url: *const c_char,
        fmt: *const c_void,
        options: *mut *mut AVDictionary,
    ) -> c_int,
    pub avformat_find_stream_info:
        unsafe extern "C" fn(ic: *mut AVFormatContext, options: *mut *mut AVDictionary) -> c_int,
    pub av_find_best_stream: unsafe extern "C" fn(
        ic: *mut AVFormatContext,
        media_type: c_int,
        wanted_stream_nb: c_int,
        related_stream: c_int,
        decoder_ret: *mut *const AVCodec,
        flags: c_int,
    ) -> c_int,
    pub av_read_frame: unsafe extern "C" fn(s: *mut AVFormatContext, pkt: *mut AVPacket) -> c_int,
    pub avformat_close_input: unsafe extern "C" fn(s: *mut *mut AVFormatContext),
    pub avformat_alloc_output_context2: unsafe extern "C" fn(
        ctx: *mut *mut AVFormatContext,
        oformat: *const AVOutputFormat,
        format_name: *const c_char,
        filename: *const c_char,
    ) -> c_int,
    pub avformat_free_context: unsafe extern "C" fn(s: *mut AVFormatContext),
    pub avformat_new_stream:
        unsafe extern "C" fn(s: *mut AVFormatContext, c: *const AVCodec) -> *mut AVStream,
    pub avio_open:
        unsafe extern "C" fn(s: *mut *mut AVIOContext, url: *const c_char, flags: c_int) -> c_int,
    pub avio_closep: unsafe extern "C" fn(s: *mut *mut AVIOContext) -> c_int,
    pub avio_flush: unsafe extern "C" fn(s: *mut AVIOContext),
    pub avformat_write_header:
        unsafe extern "C" fn(s: *mut AVFormatContext, options: *mut *mut AVDictionary) -> c_int,
    pub av_write_frame: unsafe extern "C" fn(s: *mut AVFormatContext, pkt: *mut AVPacket) -> c_int,
    pub av_interleaved_write_frame:
        unsafe extern "C" fn(s: *mut AVFormatContext, pkt: *mut AVPacket) -> c_int,
    pub av_write_trailer: unsafe extern "C" fn(s: *mut AVFormatContext) -> c_int,

    pub swresample_version: unsafe extern "C" fn() -> c_uint,
    pub swr_alloc_set_opts2: unsafe extern "C" fn(
        ps: *mut *mut SwrContext,
        out_ch_layout: *const AVChannelLayout,
        out_sample_fmt: c_int,
        out_sample_rate: c_int,
        in_ch_layout: *const AVChannelLayout,
        in_sample_fmt: c_int,
        in_sample_rate: c_int,
        log_offset: c_int,
        log_ctx: *mut c_void,
    ) -> c_int,
    pub swr_init: unsafe extern "C" fn(s: *mut SwrContext) -> c_int,
    pub swr_convert: unsafe extern "C" fn(
        s: *mut SwrContext,
        out: *const *mut u8,
        out_count: c_int,
        in_buf: *const *const u8,
        in_count: c_int,
    ) -> c_int,
    pub swr_get_out_samples: unsafe extern "C" fn(s: *mut SwrContext, in_samples: c_int) -> c_int,
    pub swr_get_delay: unsafe extern "C" fn(s: *mut SwrContext, base: i64) -> i64,
    pub swr_set_compensation: unsafe extern "C" fn(
        s: *mut SwrContext,
        sample_delta: c_int,
        compensation_distance: c_int,
    ) -> c_int,
    pub swr_free: unsafe extern "C" fn(s: *mut *mut SwrContext),
}

unsafe impl Send for FfmpegLib {}
unsafe impl Sync for FfmpegLib {}

static FFMPEG_INSTANCE: OnceLock<Result<FfmpegLib, String>> = OnceLock::new();

impl FfmpegLib {
    pub fn load() -> Result<&'static Self, EncodeError> {
        let res = FFMPEG_INSTANCE.get_or_init(Self::load_uncached);
        match res {
            Ok(lib) => Ok(lib),
            Err(msg) => Err(EncodeError::FfmpegNotFound(msg.clone())),
        }
    }

    pub fn err_string(&self, code: c_int) -> String {
        let mut buf = [0u8; 256];
        unsafe {
            (self.av_strerror)(code, buf.as_mut_ptr().cast::<c_char>(), buf.len());
            CStr::from_ptr(buf.as_ptr().cast::<c_char>())
                .to_string_lossy()
                .into_owned()
        }
    }

    pub fn check(&self, op: &'static str, code: c_int) -> Result<(), EncodeError> {
        if code < 0 {
            Err(EncodeError::Ffmpeg {
                op,
                code,
                message: self.err_string(code),
            })
        } else {
            Ok(())
        }
    }

    pub unsafe fn opt_set(
        &self,
        obj: *mut c_void,
        key: &str,
        val: &str,
        flags: c_int,
    ) -> Result<(), EncodeError> {
        let c_key = CString::new(key).map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;
        let c_val = CString::new(val).map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;
        let ret = (self.av_opt_set)(obj, c_key.as_ptr(), c_val.as_ptr(), flags);
        self.check("av_opt_set", ret)
    }

    pub unsafe fn dict_set(
        &self,
        dict: &mut *mut AVDictionary,
        key: &str,
        val: &str,
    ) -> Result<(), EncodeError> {
        let c_key = CString::new(key).map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;
        let c_val = CString::new(val).map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;
        let ret = (self.av_dict_set)(dict, c_key.as_ptr(), c_val.as_ptr(), 0);
        self.check("av_dict_set", ret)
    }

    fn load_uncached() -> Result<Self, String> {
        let dll_dir = discover_ffmpeg_bin_dir()?;
        let wide_dir = to_wide_null(dll_dir.as_os_str());
        unsafe {
            let _ = AddDllDirectory(PCWSTR(wide_dir.as_ptr()));
        }

        let avutil = load_dll(&dll_dir.join("avutil-60.dll"))?;
        let avcodec = load_dll(&dll_dir.join("avcodec-62.dll"))?;
        let avformat = load_dll(&dll_dir.join("avformat-62.dll"))?;
        let swresample = load_dll(&dll_dir.join("swresample-6.dll"))?;

        macro_rules! sym {
            ($module:expr, $name:literal, $ty:ty) => {{
                let cname = concat!($name, "\0");
                let proc_ptr =
                    unsafe { GetProcAddress($module, windows::core::PCSTR(cname.as_ptr())) }
                        .ok_or_else(|| format!("missing FFmpeg symbol {}", $name))?;
                unsafe {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(proc_ptr)
                }
            }};
        }

        let avutil_version = sym!(avutil, "avutil_version", unsafe extern "C" fn() -> c_uint);
        let avcodec_version = sym!(avcodec, "avcodec_version", unsafe extern "C" fn() -> c_uint);
        let avformat_version = sym!(
            avformat,
            "avformat_version",
            unsafe extern "C" fn() -> c_uint
        );
        let swresample_version = sym!(
            swresample,
            "swresample_version",
            unsafe extern "C" fn() -> c_uint
        );

        let util_maj = (unsafe { avutil_version() }) >> 16;
        let codec_maj = (unsafe { avcodec_version() }) >> 16;
        let fmt_maj = (unsafe { avformat_version() }) >> 16;
        let swr_maj = (unsafe { swresample_version() }) >> 16;
        if util_maj != EXPECTED_AVUTIL_MAJOR
            || codec_maj != EXPECTED_AVCODEC_MAJOR
            || fmt_maj != EXPECTED_AVFORMAT_MAJOR
            || swr_maj != EXPECTED_SWRESAMPLE_MAJOR
        {
            return Err(format!(
                "FFmpeg ABI mismatch: expected avutil={EXPECTED_AVUTIL_MAJOR}/avcodec={EXPECTED_AVCODEC_MAJOR}/avformat={EXPECTED_AVFORMAT_MAJOR}/swresample={EXPECTED_SWRESAMPLE_MAJOR}, got {util_maj}/{codec_maj}/{fmt_maj}/{swr_maj}"
            ));
        }

        let av_version_info = sym!(
            avutil,
            "av_version_info",
            unsafe extern "C" fn() -> *const c_char
        );
        let version_info = unsafe {
            let ptr = av_version_info();
            if ptr.is_null() {
                "unknown".to_string()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };

        let av_log_set_level = sym!(avutil, "av_log_set_level", unsafe extern "C" fn(c_int));
        unsafe {
            av_log_set_level(AV_LOG_ERROR);
        }

        Ok(Self {
            dll_dir,
            version_info,
            _avutil: avutil,
            _avcodec: avcodec,
            _avformat: avformat,
            _swresample: swresample,
            avutil_version,
            av_version_info,
            av_log_set_level,
            av_strerror: sym!(
                avutil,
                "av_strerror",
                unsafe extern "C" fn(c_int, *mut c_char, usize) -> c_int
            ),
            av_dict_set: sym!(
                avutil,
                "av_dict_set",
                unsafe extern "C" fn(
                    *mut *mut AVDictionary,
                    *const c_char,
                    *const c_char,
                    c_int,
                ) -> c_int
            ),
            av_dict_free: sym!(
                avutil,
                "av_dict_free",
                unsafe extern "C" fn(*mut *mut AVDictionary)
            ),
            av_opt_set: sym!(
                avutil,
                "av_opt_set",
                unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int) -> c_int
            ),
            av_opt_set_int: sym!(
                avutil,
                "av_opt_set_int",
                unsafe extern "C" fn(*mut c_void, *const c_char, i64, c_int) -> c_int
            ),
            av_channel_layout_default: sym!(
                avutil,
                "av_channel_layout_default",
                unsafe extern "C" fn(*mut AVChannelLayout, c_int)
            ),
            av_channel_layout_copy: sym!(
                avutil,
                "av_channel_layout_copy",
                unsafe extern "C" fn(*mut AVChannelLayout, *const AVChannelLayout) -> c_int
            ),
            av_channel_layout_uninit: sym!(
                avutil,
                "av_channel_layout_uninit",
                unsafe extern "C" fn(*mut AVChannelLayout)
            ),
            av_buffer_ref: sym!(
                avutil,
                "av_buffer_ref",
                unsafe extern "C" fn(*const AVBufferRef) -> *mut AVBufferRef
            ),
            av_buffer_unref: sym!(
                avutil,
                "av_buffer_unref",
                unsafe extern "C" fn(*mut *mut AVBufferRef)
            ),
            av_frame_alloc: sym!(
                avutil,
                "av_frame_alloc",
                unsafe extern "C" fn() -> *mut AVFrame
            ),
            av_frame_free: sym!(
                avutil,
                "av_frame_free",
                unsafe extern "C" fn(*mut *mut AVFrame)
            ),
            av_frame_unref: sym!(avutil, "av_frame_unref", unsafe extern "C" fn(*mut AVFrame)),
            av_frame_get_buffer: sym!(
                avutil,
                "av_frame_get_buffer",
                unsafe extern "C" fn(*mut AVFrame, c_int) -> c_int
            ),
            av_frame_make_writable: sym!(
                avutil,
                "av_frame_make_writable",
                unsafe extern "C" fn(*mut AVFrame) -> c_int
            ),
            av_hwdevice_ctx_alloc: sym!(
                avutil,
                "av_hwdevice_ctx_alloc",
                unsafe extern "C" fn(c_int) -> *mut AVBufferRef
            ),
            av_hwdevice_ctx_init: sym!(
                avutil,
                "av_hwdevice_ctx_init",
                unsafe extern "C" fn(*mut AVBufferRef) -> c_int
            ),
            av_hwdevice_ctx_create: sym!(
                avutil,
                "av_hwdevice_ctx_create",
                unsafe extern "C" fn(
                    *mut *mut AVBufferRef,
                    c_int,
                    *const c_char,
                    *mut AVDictionary,
                    c_int,
                ) -> c_int
            ),
            av_hwframe_ctx_alloc: sym!(
                avutil,
                "av_hwframe_ctx_alloc",
                unsafe extern "C" fn(*mut AVBufferRef) -> *mut AVBufferRef
            ),
            av_hwframe_ctx_init: sym!(
                avutil,
                "av_hwframe_ctx_init",
                unsafe extern "C" fn(*mut AVBufferRef) -> c_int
            ),
            av_hwframe_get_buffer: sym!(
                avutil,
                "av_hwframe_get_buffer",
                unsafe extern "C" fn(*mut AVBufferRef, *mut AVFrame, c_int) -> c_int
            ),
            av_hwframe_transfer_data: sym!(
                avutil,
                "av_hwframe_transfer_data",
                unsafe extern "C" fn(*mut AVFrame, *const AVFrame, c_int) -> c_int
            ),
            avcodec_version,
            avcodec_find_encoder_by_name: sym!(
                avcodec,
                "avcodec_find_encoder_by_name",
                unsafe extern "C" fn(*const c_char) -> *const AVCodec
            ),
            avcodec_alloc_context3: sym!(
                avcodec,
                "avcodec_alloc_context3",
                unsafe extern "C" fn(*const AVCodec) -> *mut AVCodecContext
            ),
            avcodec_free_context: sym!(
                avcodec,
                "avcodec_free_context",
                unsafe extern "C" fn(*mut *mut AVCodecContext)
            ),
            avcodec_open2: sym!(
                avcodec,
                "avcodec_open2",
                unsafe extern "C" fn(
                    *mut AVCodecContext,
                    *const AVCodec,
                    *mut *mut AVDictionary,
                ) -> c_int
            ),
            avcodec_send_frame: sym!(
                avcodec,
                "avcodec_send_frame",
                unsafe extern "C" fn(*mut AVCodecContext, *const AVFrame) -> c_int
            ),
            avcodec_receive_packet: sym!(
                avcodec,
                "avcodec_receive_packet",
                unsafe extern "C" fn(*mut AVCodecContext, *mut AVPacket) -> c_int
            ),
            avcodec_send_packet: sym!(
                avcodec,
                "avcodec_send_packet",
                unsafe extern "C" fn(*mut AVCodecContext, *const AVPacket) -> c_int
            ),
            avcodec_receive_frame: sym!(
                avcodec,
                "avcodec_receive_frame",
                unsafe extern "C" fn(*mut AVCodecContext, *mut AVFrame) -> c_int
            ),
            avcodec_flush_buffers: sym!(
                avcodec,
                "avcodec_flush_buffers",
                unsafe extern "C" fn(*mut AVCodecContext)
            ),
            avcodec_parameters_from_context: sym!(
                avcodec,
                "avcodec_parameters_from_context",
                unsafe extern "C" fn(*mut AVCodecParameters, *const AVCodecContext) -> c_int
            ),
            avcodec_parameters_to_context: sym!(
                avcodec,
                "avcodec_parameters_to_context",
                unsafe extern "C" fn(*mut AVCodecContext, *const AVCodecParameters) -> c_int
            ),
            avcodec_parameters_copy: sym!(
                avcodec,
                "avcodec_parameters_copy",
                unsafe extern "C" fn(*mut AVCodecParameters, *const AVCodecParameters) -> c_int
            ),
            av_packet_alloc: sym!(
                avcodec,
                "av_packet_alloc",
                unsafe extern "C" fn() -> *mut AVPacket
            ),
            av_packet_free: sym!(
                avcodec,
                "av_packet_free",
                unsafe extern "C" fn(*mut *mut AVPacket)
            ),
            av_packet_unref: sym!(
                avcodec,
                "av_packet_unref",
                unsafe extern "C" fn(*mut AVPacket)
            ),
            av_packet_rescale_ts: sym!(
                avcodec,
                "av_packet_rescale_ts",
                unsafe extern "C" fn(*mut AVPacket, AVRational, AVRational)
            ),
            av_bsf_get_by_name: sym!(
                avcodec,
                "av_bsf_get_by_name",
                unsafe extern "C" fn(*const c_char) -> *const AVBitStreamFilter
            ),
            av_bsf_alloc: sym!(
                avcodec,
                "av_bsf_alloc",
                unsafe extern "C" fn(*const AVBitStreamFilter, *mut *mut AVBSFContext) -> c_int
            ),
            av_bsf_init: sym!(
                avcodec,
                "av_bsf_init",
                unsafe extern "C" fn(*mut AVBSFContext) -> c_int
            ),
            av_bsf_send_packet: sym!(
                avcodec,
                "av_bsf_send_packet",
                unsafe extern "C" fn(*mut AVBSFContext, *mut AVPacket) -> c_int
            ),
            av_bsf_receive_packet: sym!(
                avcodec,
                "av_bsf_receive_packet",
                unsafe extern "C" fn(*mut AVBSFContext, *mut AVPacket) -> c_int
            ),
            av_bsf_free: sym!(
                avcodec,
                "av_bsf_free",
                unsafe extern "C" fn(*mut *mut AVBSFContext)
            ),
            avformat_version,
            avformat_open_input: sym!(
                avformat,
                "avformat_open_input",
                unsafe extern "C" fn(
                    *mut *mut AVFormatContext,
                    *const c_char,
                    *const c_void,
                    *mut *mut AVDictionary,
                ) -> c_int
            ),
            avformat_find_stream_info: sym!(
                avformat,
                "avformat_find_stream_info",
                unsafe extern "C" fn(*mut AVFormatContext, *mut *mut AVDictionary) -> c_int
            ),
            av_find_best_stream: sym!(
                avformat,
                "av_find_best_stream",
                unsafe extern "C" fn(
                    *mut AVFormatContext,
                    c_int,
                    c_int,
                    c_int,
                    *mut *const AVCodec,
                    c_int,
                ) -> c_int
            ),
            av_read_frame: sym!(
                avformat,
                "av_read_frame",
                unsafe extern "C" fn(*mut AVFormatContext, *mut AVPacket) -> c_int
            ),
            avformat_close_input: sym!(
                avformat,
                "avformat_close_input",
                unsafe extern "C" fn(*mut *mut AVFormatContext)
            ),
            avformat_alloc_output_context2: sym!(
                avformat,
                "avformat_alloc_output_context2",
                unsafe extern "C" fn(
                    *mut *mut AVFormatContext,
                    *const AVOutputFormat,
                    *const c_char,
                    *const c_char,
                ) -> c_int
            ),
            avformat_free_context: sym!(
                avformat,
                "avformat_free_context",
                unsafe extern "C" fn(*mut AVFormatContext)
            ),
            avformat_new_stream: sym!(
                avformat,
                "avformat_new_stream",
                unsafe extern "C" fn(*mut AVFormatContext, *const AVCodec) -> *mut AVStream
            ),
            avio_open: sym!(
                avformat,
                "avio_open",
                unsafe extern "C" fn(*mut *mut AVIOContext, *const c_char, c_int) -> c_int
            ),
            avio_closep: sym!(
                avformat,
                "avio_closep",
                unsafe extern "C" fn(*mut *mut AVIOContext) -> c_int
            ),
            avio_flush: sym!(
                avformat,
                "avio_flush",
                unsafe extern "C" fn(*mut AVIOContext)
            ),
            avformat_write_header: sym!(
                avformat,
                "avformat_write_header",
                unsafe extern "C" fn(*mut AVFormatContext, *mut *mut AVDictionary) -> c_int
            ),
            av_write_frame: sym!(
                avformat,
                "av_write_frame",
                unsafe extern "C" fn(*mut AVFormatContext, *mut AVPacket) -> c_int
            ),
            av_interleaved_write_frame: sym!(
                avformat,
                "av_interleaved_write_frame",
                unsafe extern "C" fn(*mut AVFormatContext, *mut AVPacket) -> c_int
            ),
            av_write_trailer: sym!(
                avformat,
                "av_write_trailer",
                unsafe extern "C" fn(*mut AVFormatContext) -> c_int
            ),
            swresample_version,
            swr_alloc_set_opts2: sym!(
                swresample,
                "swr_alloc_set_opts2",
                unsafe extern "C" fn(
                    *mut *mut SwrContext,
                    *const AVChannelLayout,
                    c_int,
                    c_int,
                    *const AVChannelLayout,
                    c_int,
                    c_int,
                    c_int,
                    *mut c_void,
                ) -> c_int
            ),
            swr_init: sym!(
                swresample,
                "swr_init",
                unsafe extern "C" fn(*mut SwrContext) -> c_int
            ),
            swr_convert: sym!(
                swresample,
                "swr_convert",
                unsafe extern "C" fn(
                    *mut SwrContext,
                    *const *mut u8,
                    c_int,
                    *const *const u8,
                    c_int,
                ) -> c_int
            ),
            swr_get_out_samples: sym!(
                swresample,
                "swr_get_out_samples",
                unsafe extern "C" fn(*mut SwrContext, c_int) -> c_int
            ),
            swr_get_delay: sym!(
                swresample,
                "swr_get_delay",
                unsafe extern "C" fn(*mut SwrContext, i64) -> i64
            ),
            swr_set_compensation: sym!(
                swresample,
                "swr_set_compensation",
                unsafe extern "C" fn(*mut SwrContext, c_int, c_int) -> c_int
            ),
            swr_free: sym!(
                swresample,
                "swr_free",
                unsafe extern "C" fn(*mut *mut SwrContext)
            ),
        })
    }
}

fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn load_dll(path: &Path) -> Result<HMODULE, String> {
    let wide = to_wide_null(path.as_os_str());
    unsafe {
        LoadLibraryExW(
            PCWSTR(wide.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
                | LOAD_LIBRARY_SEARCH_USER_DIRS
                | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
    }
    .map_err(|e| format!("LoadLibraryExW({}) failed: {e}", path.display()))
}

fn has_ffmpeg_dlls(dir: &Path) -> bool {
    dir.join("avcodec-62.dll").is_file()
        && dir.join("avformat-62.dll").is_file()
        && dir.join("avutil-60.dll").is_file()
        && dir.join("swresample-6.dll").is_file()
}

pub fn discover_ffmpeg_bin_dir() -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(env_dir) = std::env::var("RECORDER_FFMPEG_DIR") {
        let p = PathBuf::from(env_dir);
        candidates.push(p.clone());
        candidates.push(p.join("bin"));
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("ffmpeg"));
            candidates.push(parent.join("ffmpeg").join("bin"));
        }
    }

    for start in [
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
        std::env::current_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        for ancestor in start.ancestors().take(5) {
            candidates.push(ancestor.join("vendor").join("ffmpeg").join("bin"));
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for entry in std::env::split_paths(&path_var) {
            candidates.push(entry);
        }
    }

    for dir in &candidates {
        if has_ffmpeg_dlls(dir) {
            return Ok(dir.clone());
        }
    }

    Err(format!(
        "could not locate FFmpeg 8.0.1 DLLs (avcodec-62.dll, avformat-62.dll, avutil-60.dll). \
         Run `powershell -File tools/vendor-ffmpeg.ps1` or set RECORDER_FFMPEG_DIR. Searched {} paths.",
        candidates.len()
    ))
}
