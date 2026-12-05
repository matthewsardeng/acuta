use crate::d3d_interop::D3d11Nv12Producer;
use crate::schedule::HasPtsUs;
use encode::ffmpeg_ffi::{
    offsets, read_field, write_field, AVBufferRef, AVCodec, AVCodecContext, AVCodecParameters,
    AVFormatContext, AVFrame, AVPacket, AVRational, AVStream, FfmpegLib, AVERROR_EAGAIN,
    AVERROR_EOF, AVMEDIA_TYPE_VIDEO, AV_HWDEVICE_TYPE_D3D11VA, AV_NOPTS_VALUE, AV_PIX_FMT_D3D11,
    AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUV444P, AV_PIX_FMT_YUVJ420P,
    AV_PIX_FMT_YUVJ444P,
};
use encode::{create_video_d3d11_device, find_dxgi_adapter, EncodeError};
use std::ffi::{c_int, c_uint, c_void, CString};
use std::mem::ManuallyDrop;
use std::path::Path;
use std::ptr;
use std::sync::{mpsc, Mutex};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceChroma {
    Nv12,

    Yuv444,
}

pub(crate) struct SharedDecodeCtx<'a> {
    pub(crate) producer: &'a mut D3d11Nv12Producer,
    pub(crate) spare_slot: &'a mut Option<(usize, u64)>,
    pub(crate) return_tx: &'a mpsc::SyncSender<(usize, u64)>,
}

#[derive(Debug, Clone)]
pub struct DecodedSourceFrame {
    pub pts_us: u64,
    pub width: u32,
    pub height: u32,
    pub chroma: SourceChroma,

    pub y_plane: Vec<u8>,

    pub uv_plane: Vec<u8>,
}

impl HasPtsUs for DecodedSourceFrame {
    fn pts_us(&self) -> u64 {
        self.pts_us
    }
}

pub(crate) struct SharedSlotToken {
    pub(crate) slot: usize,
    pub(crate) decode_fence_val: u64,
    return_tx: Mutex<Option<mpsc::SyncSender<(usize, u64)>>>,
}

impl SharedSlotToken {
    pub(crate) fn new(
        slot: usize,
        decode_fence_val: u64,
        return_tx: mpsc::SyncSender<(usize, u64)>,
    ) -> Self {
        Self {
            slot,
            decode_fence_val,
            return_tx: Mutex::new(Some(return_tx)),
        }
    }

    pub(crate) fn release_with_fence(&self, pass0_done_val: u64) {
        if let Some(tx) = self
            .return_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send((self.slot, pass0_done_val));
        }
    }
}

impl Drop for SharedSlotToken {
    fn drop(&mut self) {
        if let Some(tx) = self
            .return_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send((self.slot, 0));
        }
    }
}

pub(crate) enum DecodedFrameItem {
    Cpu(DecodedSourceFrame),
    SharedNv12 { pts_us: u64, token: SharedSlotToken },
}

impl HasPtsUs for DecodedFrameItem {
    fn pts_us(&self) -> u64 {
        match self {
            Self::Cpu(f) => f.pts_us,
            Self::SharedNv12 { pts_us, .. } => *pts_us,
        }
    }
}

pub struct FfmpegVideoDecoder {
    ff: &'static FfmpegLib,
    fmt_ctx: *mut AVFormatContext,
    codec_ctx: *mut AVCodecContext,
    hw_device_ctx: *mut AVBufferRef,
    d3d11_device: Option<(ID3D11Device, ID3D11DeviceContext)>,
    pkt: *mut AVPacket,
    hw_frame: *mut AVFrame,
    sw_frame: *mut AVFrame,
    stream_index: c_int,
    stream_time_base: AVRational,
    width: u32,
    height: u32,
    using_d3d11va: bool,
    flushing: bool,
    eof: bool,
}

unsafe impl Send for FfmpegVideoDecoder {}

impl FfmpegVideoDecoder {
    pub fn open(video_path: &Path) -> Result<Self, EncodeError> {
        Self::open_with_adapter(video_path, None)
    }

    pub fn open_with_adapter(
        video_path: &Path,
        adapter_luid: Option<(i32, u32)>,
    ) -> Result<Self, EncodeError> {
        let ff = FfmpegLib::load()?;
        let path_str = video_path
            .to_str()
            .ok_or_else(|| EncodeError::InvalidConfig("non-UTF8 source video path".into()))?;
        let c_path =
            CString::new(path_str).map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;

        let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
        unsafe {
            let ret = (ff.avformat_open_input)(
                &mut fmt_ctx,
                c_path.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
            );
            ff.check("avformat_open_input", ret)?;
        }

        let mut dec = Self {
            ff,
            fmt_ctx,
            codec_ctx: ptr::null_mut(),
            hw_device_ctx: ptr::null_mut(),
            d3d11_device: None,
            pkt: ptr::null_mut(),
            hw_frame: ptr::null_mut(),
            sw_frame: ptr::null_mut(),
            stream_index: -1,
            stream_time_base: AVRational { num: 1, den: 1 },
            width: 0,
            height: 0,
            using_d3d11va: false,
            flushing: false,
            eof: false,
        };

        dec.init_stream_and_codec(adapter_luid)?;
        Ok(dec)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn using_d3d11va(&self) -> bool {
        self.using_d3d11va
    }

    pub fn d3d11_device(&self) -> Option<(&ID3D11Device, &ID3D11DeviceContext)> {
        self.d3d11_device.as_ref().map(|(d, c)| (d, c))
    }

    fn init_stream_and_codec(
        &mut self,
        adapter_luid: Option<(i32, u32)>,
    ) -> Result<(), EncodeError> {
        let ff = self.ff;
        unsafe {
            let ret = (ff.avformat_find_stream_info)(self.fmt_ctx, ptr::null_mut());
            ff.check("avformat_find_stream_info", ret)?;

            let mut decoder: *const AVCodec = ptr::null();
            let stream_idx =
                (ff.av_find_best_stream)(self.fmt_ctx, AVMEDIA_TYPE_VIDEO, -1, -1, &mut decoder, 0);
            if stream_idx < 0 || decoder.is_null() {
                return Err(EncodeError::Ffmpeg {
                    op: "av_find_best_stream",
                    code: stream_idx,
                    message: ff.err_string(stream_idx),
                });
            }
            self.stream_index = stream_idx;

            let fmt_ptr = self.fmt_ctx.cast::<c_void>();
            let nb_streams: c_uint = read_field(fmt_ptr, offsets::AVFORMATCTX_NB_STREAMS);
            let streams: *mut *mut AVStream = read_field(fmt_ptr, offsets::AVFORMATCTX_STREAMS);
            if streams.is_null() || (stream_idx as u32) >= nb_streams {
                return Err(EncodeError::Ffmpeg {
                    op: "avformat_streams",
                    code: -22,
                    message: "video stream index out of bounds".into(),
                });
            }

            let stream: *mut AVStream = *streams.add(stream_idx as usize);
            let stream_ptr = stream.cast::<c_void>();
            self.stream_time_base = read_field(stream_ptr, offsets::AVSTREAM_TIME_BASE);
            let codecpar: *const AVCodecParameters =
                read_field(stream_ptr, offsets::AVSTREAM_CODECPAR);

            if !self.try_open_codec(decoder, codecpar, true, adapter_luid)? {
                let opened_sw = self.try_open_codec(decoder, codecpar, false, None)?;
                if !opened_sw {
                    return Err(EncodeError::Ffmpeg {
                        op: "avcodec_open2(decoder)",
                        code: -1,
                        message: "failed to open both d3d11va and software decoder".into(),
                    });
                }
            }

            let ctx_ptr = self.codec_ctx.cast::<c_void>();
            let w: c_int = read_field(ctx_ptr, offsets::AVCODECCTX_WIDTH);
            let h: c_int = read_field(ctx_ptr, offsets::AVCODECCTX_HEIGHT);
            self.width = w.max(0) as u32;
            self.height = h.max(0) as u32;

            self.pkt = (ff.av_packet_alloc)();
            self.hw_frame = (ff.av_frame_alloc)();
            self.sw_frame = (ff.av_frame_alloc)();
            if self.pkt.is_null() || self.hw_frame.is_null() || self.sw_frame.is_null() {
                return Err(EncodeError::Ffmpeg {
                    op: "av_frame_alloc/av_packet_alloc",
                    code: -12,
                    message: "decoder frame/packet allocation failed".into(),
                });
            }
        }
        Ok(())
    }

    unsafe fn try_open_codec(
        &mut self,
        decoder: *const AVCodec,
        codecpar: *const AVCodecParameters,
        use_d3d11va: bool,
        adapter_luid: Option<(i32, u32)>,
    ) -> Result<bool, EncodeError> {
        let ff = self.ff;
        if !self.codec_ctx.is_null() {
            (ff.avcodec_free_context)(&mut self.codec_ctx);
        }
        if !self.hw_device_ctx.is_null() {
            (ff.av_buffer_unref)(&mut self.hw_device_ctx);
        }
        self.d3d11_device = None;
        self.using_d3d11va = false;

        self.codec_ctx = (ff.avcodec_alloc_context3)(decoder);
        if self.codec_ctx.is_null() {
            return Err(EncodeError::Ffmpeg {
                op: "avcodec_alloc_context3",
                code: -12,
                message: "out of memory".into(),
            });
        }

        let ret = (ff.avcodec_parameters_to_context)(self.codec_ctx, codecpar);
        ff.check("avcodec_parameters_to_context", ret)?;

        if use_d3d11va {
            let mut hw_ready = false;
            if let Some(luid) = adapter_luid {
                if let Some(adapter) = find_dxgi_adapter(Some(luid), None) {
                    if let Ok((dev, ctx)) = create_video_d3d11_device(Some(&adapter)) {
                        self.hw_device_ctx = (ff.av_hwdevice_ctx_alloc)(AV_HWDEVICE_TYPE_D3D11VA);
                        if !self.hw_device_ctx.is_null() {
                            let dev_ctx_data: *mut c_void = read_field(
                                self.hw_device_ctx.cast::<c_void>(),
                                offsets::AVBUFFERREF_DATA,
                            );
                            let hwctx: *mut c_void =
                                read_field(dev_ctx_data, offsets::AVHWDEVICECTX_HWCTX);
                            let raw_device = dev.clone().into_raw();
                            write_field::<*mut c_void>(
                                hwctx,
                                offsets::AVD3D11VADEVICECTX_DEVICE,
                                raw_device,
                            );
                            if (ff.av_hwdevice_ctx_init)(self.hw_device_ctx) == 0 {
                                self.d3d11_device = Some((dev, ctx));
                                hw_ready = true;
                            } else {
                                (ff.av_buffer_unref)(&mut self.hw_device_ctx);
                            }
                        }
                    }
                }
            }
            if !hw_ready {
                let hw_ret = (ff.av_hwdevice_ctx_create)(
                    &mut self.hw_device_ctx,
                    AV_HWDEVICE_TYPE_D3D11VA,
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                );
                hw_ready = hw_ret == 0 && !self.hw_device_ctx.is_null();
            }
            if hw_ready {
                let dev_ref = (ff.av_buffer_ref)(self.hw_device_ctx);
                write_field::<*mut AVBufferRef>(
                    self.codec_ctx.cast::<c_void>(),
                    offsets::AVCODECCTX_HW_DEVICE_CTX,
                    dev_ref,
                );
                self.using_d3d11va = true;
            } else {
                return Ok(false);
            }
        }

        let open_ret = (ff.avcodec_open2)(self.codec_ctx, decoder, ptr::null_mut());
        if open_ret < 0 {
            if use_d3d11va {
                self.d3d11_device = None;
                self.using_d3d11va = false;
                return Ok(false);
            }
            ff.check("avcodec_open2(decoder)", open_ret)?;
        }
        Ok(true)
    }

    pub fn next_frame(&mut self) -> Result<Option<DecodedSourceFrame>, EncodeError> {
        match self.next_frame_or_shared(None)? {
            Some(DecodedFrameItem::Cpu(f)) => Ok(Some(f)),
            Some(DecodedFrameItem::SharedNv12 { .. }) => unreachable!(),
            None => Ok(None),
        }
    }

    pub(crate) fn next_frame_or_shared(
        &mut self,
        mut shared: Option<SharedDecodeCtx<'_>>,
    ) -> Result<Option<DecodedFrameItem>, EncodeError> {
        if self.eof {
            return Ok(None);
        }
        let ff = self.ff;
        unsafe {
            loop {
                let recv = (ff.avcodec_receive_frame)(self.codec_ctx, self.hw_frame);
                if recv == 0 {
                    let item = if let Some(ctx) = shared.as_mut() {
                        if let Some(shared_item) = self.try_extract_shared_nv12(
                            ctx.producer,
                            ctx.spare_slot,
                            ctx.return_tx,
                        ) {
                            Ok(shared_item)
                        } else {
                            self.extract_current_frame().map(DecodedFrameItem::Cpu)
                        }
                    } else {
                        self.extract_current_frame().map(DecodedFrameItem::Cpu)
                    };
                    (ff.av_frame_unref)(self.hw_frame);
                    (ff.av_frame_unref)(self.sw_frame);
                    return item.map(Some);
                }
                if recv == AVERROR_EOF {
                    self.eof = true;
                    return Ok(None);
                }
                if recv != AVERROR_EAGAIN {
                    ff.check("avcodec_receive_frame", recv)?;
                }

                if self.flushing {
                    self.eof = true;
                    return Ok(None);
                }

                loop {
                    let read_ret = (ff.av_read_frame)(self.fmt_ctx, self.pkt);
                    if read_ret < 0 {
                        if read_ret == AVERROR_EOF {
                            self.flushing = true;
                            let send_ret = (ff.avcodec_send_packet)(self.codec_ctx, ptr::null());
                            if send_ret != AVERROR_EOF {
                                ff.check("avcodec_send_packet(flush)", send_ret)?;
                            }
                            break;
                        }
                        ff.check("av_read_frame", read_ret)?;
                    }

                    let pkt_stream: c_int =
                        read_field(self.pkt.cast::<c_void>(), offsets::AVPACKET_STREAM_INDEX);
                    if pkt_stream != self.stream_index {
                        (ff.av_packet_unref)(self.pkt);
                        continue;
                    }

                    let send_ret = (ff.avcodec_send_packet)(self.codec_ctx, self.pkt);
                    (ff.av_packet_unref)(self.pkt);
                    if send_ret != AVERROR_EAGAIN {
                        ff.check("avcodec_send_packet", send_ret)?;
                    }
                    break;
                }
            }
        }
    }

    unsafe fn try_extract_shared_nv12(
        &self,
        producer: &mut D3d11Nv12Producer,
        spare_slot: &mut Option<(usize, u64)>,
        return_tx: &mpsc::SyncSender<(usize, u64)>,
    ) -> Option<DecodedFrameItem> {
        let (slot, prev_pass0_val) = (*spare_slot)?;
        let hw_ptr = self.hw_frame.cast::<c_void>();
        let hw_fmt: c_int = read_field(hw_ptr, offsets::AVFRAME_FORMAT);
        if hw_fmt != AV_PIX_FMT_D3D11 {
            return None;
        }
        let data: [*mut c_void; 8] = read_field(hw_ptr, offsets::AVFRAME_DATA);
        let src_tex_raw = data[0];
        if src_tex_raw.is_null() {
            return None;
        }
        let slice_idx = data[1] as isize as u32;
        let src_tex: ManuallyDrop<ID3D11Texture2D> =
            ManuallyDrop::new(ID3D11Texture2D::from_raw(src_tex_raw));
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut desc);
        if desc.Format != DXGI_FORMAT_NV12
            || desc.Width < self.width
            || desc.Height < self.height
            || slice_idx >= desc.ArraySize
        {
            return None;
        }

        let raw_pts: i64 = read_field(hw_ptr, offsets::AVFRAME_PTS);
        let raw_ts = if raw_pts != AV_NOPTS_VALUE {
            raw_pts
        } else {
            let pkt_dts: i64 = read_field(hw_ptr, offsets::AVFRAME_PKT_DTS);
            if pkt_dts != AV_NOPTS_VALUE {
                pkt_dts
            } else {
                0
            }
        };
        let pts_us = rescale_ts_to_us(raw_ts, self.stream_time_base);

        let decode_fence_val = producer
            .copy_from_d3d11_slice(slot, prev_pass0_val, &src_tex, slice_idx)
            .ok()?;
        let _ = spare_slot.take();
        Some(DecodedFrameItem::SharedNv12 {
            pts_us,
            token: SharedSlotToken::new(slot, decode_fence_val, return_tx.clone()),
        })
    }

    unsafe fn extract_current_frame(&mut self) -> Result<DecodedSourceFrame, EncodeError> {
        let ff = self.ff;
        let hw_ptr = self.hw_frame.cast::<c_void>();

        let raw_pts: i64 = read_field(hw_ptr, offsets::AVFRAME_PTS);
        let raw_ts = if raw_pts != AV_NOPTS_VALUE {
            raw_pts
        } else {
            let pkt_dts: i64 = read_field(hw_ptr, offsets::AVFRAME_PKT_DTS);
            if pkt_dts != AV_NOPTS_VALUE {
                pkt_dts
            } else {
                0
            }
        };
        let pts_us = rescale_ts_to_us(raw_ts, self.stream_time_base);

        let hw_fmt: c_int = read_field(hw_ptr, offsets::AVFRAME_FORMAT);
        let active_frame = if hw_fmt == AV_PIX_FMT_D3D11 {
            (ff.av_frame_unref)(self.sw_frame);
            let tr = (ff.av_hwframe_transfer_data)(self.sw_frame, self.hw_frame, 0);
            ff.check("av_hwframe_transfer_data", tr)?;
            self.sw_frame
        } else {
            self.hw_frame
        };

        let frame_ptr = active_frame.cast::<c_void>();
        let width: c_int = read_field(frame_ptr, offsets::AVFRAME_WIDTH);
        let height: c_int = read_field(frame_ptr, offsets::AVFRAME_HEIGHT);
        let fmt: c_int = read_field(frame_ptr, offsets::AVFRAME_FORMAT);
        let data: [*const u8; 8] = read_field(frame_ptr, offsets::AVFRAME_DATA);
        let linesize: [c_int; 8] = read_field(frame_ptr, offsets::AVFRAME_LINESIZE);

        let w = width.max(0) as usize;
        let h = height.max(0) as usize;
        if w == 0 || h == 0 || data[0].is_null() {
            return Err(EncodeError::Ffmpeg {
                op: "decode_frame",
                code: -22,
                message: format!("invalid decoded frame {w}x{h} fmt={fmt}"),
            });
        }

        let y_stride = linesize[0].max(0) as usize;
        let mut y_plane = vec![0u8; w * h];
        for row in 0..h {
            ptr::copy_nonoverlapping(
                data[0].add(row * y_stride),
                y_plane.as_mut_ptr().add(row * w),
                w,
            );
        }

        let (chroma, uv_plane) = match fmt {
            AV_PIX_FMT_NV12 => {
                let uv_h = h / 2;
                let uv_w_bytes = (w / 2) * 2;
                let uv_stride = linesize[1].max(0) as usize;
                let mut uv = vec![0u8; uv_w_bytes * uv_h];
                for row in 0..uv_h {
                    ptr::copy_nonoverlapping(
                        data[1].add(row * uv_stride),
                        uv.as_mut_ptr().add(row * uv_w_bytes),
                        uv_w_bytes,
                    );
                }
                (SourceChroma::Nv12, uv)
            }
            AV_PIX_FMT_YUV420P | AV_PIX_FMT_YUVJ420P => {
                let uv_w = w / 2;
                let uv_h = h / 2;
                let u_stride = linesize[1].max(0) as usize;
                let v_stride = linesize[2].max(0) as usize;
                let mut uv = vec![0u8; uv_w * 2 * uv_h];
                for row in 0..uv_h {
                    let u_row = std::slice::from_raw_parts(data[1].add(row * u_stride), uv_w);
                    let v_row = std::slice::from_raw_parts(data[2].add(row * v_stride), uv_w);
                    let dst_row = &mut uv[row * uv_w * 2..(row + 1) * uv_w * 2];
                    for col in 0..uv_w {
                        dst_row[col * 2] = u_row[col];
                        dst_row[col * 2 + 1] = v_row[col];
                    }
                }
                (SourceChroma::Nv12, uv)
            }
            AV_PIX_FMT_YUV444P | AV_PIX_FMT_YUVJ444P => {
                let u_stride = linesize[1].max(0) as usize;
                let v_stride = linesize[2].max(0) as usize;
                let mut uv = vec![0u8; w * 2 * h];
                for row in 0..h {
                    let u_row = std::slice::from_raw_parts(data[1].add(row * u_stride), w);
                    let v_row = std::slice::from_raw_parts(data[2].add(row * v_stride), w);
                    let dst_row = &mut uv[row * w * 2..(row + 1) * w * 2];
                    for col in 0..w {
                        dst_row[col * 2] = u_row[col];
                        dst_row[col * 2 + 1] = v_row[col];
                    }
                }
                (SourceChroma::Yuv444, uv)
            }
            other => {
                return Err(EncodeError::Ffmpeg {
                    op: "decode_pix_fmt",
                    code: -22,
                    message: format!("unsupported decoded pixel format {other}"),
                });
            }
        };

        Ok(DecodedSourceFrame {
            pts_us,
            width: w as u32,
            height: h as u32,
            chroma,
            y_plane,
            uv_plane,
        })
    }
}

fn rescale_ts_to_us(ts: i64, tb: AVRational) -> u64 {
    if ts <= 0 || tb.num <= 0 || tb.den <= 0 {
        return 0;
    }
    let num = i128::from(ts) * i128::from(tb.num) * 1_000_000;
    let den = i128::from(tb.den);
    ((num + den / 2) / den).max(0) as u64
}

impl Drop for FfmpegVideoDecoder {
    fn drop(&mut self) {
        let ff = self.ff;
        unsafe {
            if !self.pkt.is_null() {
                (ff.av_packet_free)(&mut self.pkt);
            }
            if !self.hw_frame.is_null() {
                (ff.av_frame_free)(&mut self.hw_frame);
            }
            if !self.sw_frame.is_null() {
                (ff.av_frame_free)(&mut self.sw_frame);
            }
            if !self.codec_ctx.is_null() {
                (ff.avcodec_free_context)(&mut self.codec_ctx);
            }
            if !self.hw_device_ctx.is_null() {
                (ff.av_buffer_unref)(&mut self.hw_device_ctx);
            }
            if !self.fmt_ctx.is_null() {
                (ff.avformat_close_input)(&mut self.fmt_ctx);
            }
        }
    }
}
