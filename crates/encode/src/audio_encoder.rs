use crate::encoder::EncodeError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const OPUS_SAMPLE_RATE: u32 = 48_000;

pub const DEFAULT_STEREO_OPUS_BITRATE_BPS: u32 = 128_000;

pub const DEFAULT_MONO_OPUS_BITRATE_BPS: u32 = 64_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEncodeConfig {
    pub input_sample_rate: u32,
    pub input_channels: u16,

    pub output_channels: u16,
    pub bitrate_bps: u32,
    pub output_path: PathBuf,
}

impl AudioEncodeConfig {
    pub fn from_input(input_sample_rate: u32, input_channels: u16, output_path: PathBuf) -> Self {
        let output_channels = if input_channels <= 1 { 1 } else { 2 };
        let bitrate_bps = if output_channels == 1 {
            DEFAULT_MONO_OPUS_BITRATE_BPS
        } else {
            DEFAULT_STEREO_OPUS_BITRATE_BPS
        };
        Self {
            input_sample_rate,
            input_channels,
            output_channels,
            bitrate_bps,
            output_path,
        }
    }

    pub fn stereo(input_sample_rate: u32, input_channels: u16, output_path: PathBuf) -> Self {
        Self {
            input_sample_rate,
            input_channels,
            output_channels: 2,
            bitrate_bps: DEFAULT_STEREO_OPUS_BITRATE_BPS,
            output_path,
        }
    }

    pub fn mono(input_sample_rate: u32, input_channels: u16, output_path: PathBuf) -> Self {
        Self {
            input_sample_rate,
            input_channels,
            output_channels: 1,
            bitrate_bps: DEFAULT_MONO_OPUS_BITRATE_BPS,
            output_path,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEncodeStats {
    pub input_frames: u64,
    pub output_frames_48k: u64,
    pub packets_written: u64,
    pub bytes_written: u64,
    pub output_sample_rate: u32,
    pub output_channels: u16,
}

pub trait AudioEncoder {
    fn encode_interleaved_f32(&mut self, samples: &[f32]) -> Result<u64, EncodeError>;

    fn encode_silence_48k(&mut self, frames_48k: usize) -> Result<u64, EncodeError>;

    fn set_drift_compensation(
        &mut self,
        sample_delta: i32,
        distance_samples: i32,
    ) -> Result<(), EncodeError>;

    fn finish(&mut self) -> Result<AudioEncodeStats, EncodeError>;

    fn stats(&self) -> AudioEncodeStats;
}

#[cfg(target_os = "windows")]
mod windows_opus {
    use super::*;
    use crate::ffmpeg_ffi::{
        offsets, read_field, write_field, AVChannelLayout, AVCodecContext, AVFormatContext,
        AVFrame, AVPacket, AVRational, AVStream, FfmpegLib, SwrContext, AVERROR_EAGAIN,
        AVERROR_EOF, AVFMT_NOFILE, AVIO_FLAG_WRITE, AV_CODEC_FLAG_GLOBAL_HEADER, AV_SAMPLE_FMT_FLT,
        SWR_FLAG_RESAMPLE,
    };
    use std::ffi::{c_int, c_void, CString};
    use std::ptr;

    pub struct FfmpegOpusEncoder {
        lib: &'static FfmpegLib,
        config: AudioEncodeConfig,
        codec_ctx: *mut AVCodecContext,
        fmt_ctx: *mut AVFormatContext,
        stream: *mut AVStream,
        swr: *mut SwrContext,
        frame: *mut AVFrame,
        packet: *mut AVPacket,
        out_ch_layout: AVChannelLayout,
        frame_size: usize,
        next_pts_48k: i64,
        fifo: Vec<f32>,
        fifo_read_idx: usize,
        resample_scratch: Vec<f32>,
        stats: AudioEncodeStats,
        finished: bool,
    }

    unsafe impl Send for FfmpegOpusEncoder {}

    impl FfmpegOpusEncoder {
        pub fn new(config: AudioEncodeConfig) -> Result<Self, EncodeError> {
            if config.input_sample_rate == 0 || config.input_channels == 0 {
                return Err(EncodeError::InvalidConfig(format!(
                    "invalid input audio format {} Hz / {} ch",
                    config.input_sample_rate, config.input_channels
                )));
            }
            if config.output_channels != 1 && config.output_channels != 2 {
                return Err(EncodeError::InvalidConfig(format!(
                    "Opus output_channels must be 1 or 2, got {}",
                    config.output_channels
                )));
            }

            if let Some(parent) = config.output_path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| EncodeError::Io(format!("create_dir_all failed: {e}")))?;
                }
            }

            let lib = FfmpegLib::load()?;
            let codec_name = CString::new("libopus").unwrap();
            let codec = unsafe { (lib.avcodec_find_encoder_by_name)(codec_name.as_ptr()) };
            if codec.is_null() {
                return Err(EncodeError::NoWorkingEncoder(
                    "FFmpeg libopus encoder not found".to_string(),
                ));
            }

            let codec_ctx = unsafe { (lib.avcodec_alloc_context3)(codec) };
            if codec_ctx.is_null() {
                return Err(EncodeError::Ffmpeg {
                    op: "avcodec_alloc_context3",
                    code: -12,
                    message: "failed to allocate Opus AVCodecContext".to_string(),
                });
            }

            let mut out_ch_layout = AVChannelLayout::default();
            let mut in_ch_layout = AVChannelLayout::default();
            unsafe {
                (lib.av_channel_layout_default)(
                    &mut out_ch_layout,
                    c_int::from(config.output_channels),
                );
                (lib.av_channel_layout_default)(
                    &mut in_ch_layout,
                    c_int::from(config.input_channels),
                );
            }

            let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
            let mut swr: *mut SwrContext = ptr::null_mut();
            let mut frame: *mut AVFrame = ptr::null_mut();
            let mut packet: *mut AVPacket = ptr::null_mut();

            let init_res: Result<(*mut AVStream, usize), EncodeError> = (|| unsafe {
                let ctx_ptr = codec_ctx.cast::<c_void>();
                write_field::<c_int>(
                    ctx_ptr,
                    offsets::AVCODECCTX_SAMPLE_RATE,
                    OPUS_SAMPLE_RATE as c_int,
                );
                write_field::<c_int>(ctx_ptr, offsets::AVCODECCTX_SAMPLE_FMT, AV_SAMPLE_FMT_FLT);
                write_field::<i64>(
                    ctx_ptr,
                    offsets::AVCODECCTX_BIT_RATE,
                    i64::from(config.bitrate_bps),
                );
                write_field::<AVRational>(
                    ctx_ptr,
                    offsets::AVCODECCTX_TIME_BASE,
                    AVRational {
                        num: 1,
                        den: OPUS_SAMPLE_RATE as c_int,
                    },
                );
                let flags = read_field::<c_int>(ctx_ptr, offsets::AVCODECCTX_FLAGS);
                write_field::<c_int>(
                    ctx_ptr,
                    offsets::AVCODECCTX_FLAGS,
                    flags | AV_CODEC_FLAG_GLOBAL_HEADER,
                );

                let ctx_ch_ptr = ctx_ptr
                    .cast::<u8>()
                    .add(offsets::AVCODECCTX_CH_LAYOUT)
                    .cast::<AVChannelLayout>();
                lib.check(
                    "av_channel_layout_copy(codec_ctx)",
                    (lib.av_channel_layout_copy)(ctx_ch_ptr, &out_ch_layout),
                )?;

                let priv_data = read_field::<*mut c_void>(ctx_ptr, offsets::AVCODECCTX_PRIV_DATA);
                if !priv_data.is_null() {
                    let _ = lib.opt_set(priv_data, "application", "audio", 0);
                    let _ = lib.opt_set(priv_data, "vbr", "on", 0);
                }

                lib.check(
                    "avcodec_open2(libopus)",
                    (lib.avcodec_open2)(codec_ctx, codec, ptr::null_mut()),
                )?;

                let raw_frame_size = read_field::<c_int>(ctx_ptr, offsets::AVCODECCTX_FRAME_SIZE);
                let frame_size = if raw_frame_size > 0 {
                    raw_frame_size as usize
                } else {
                    960
                };

                let fmt_name = CString::new("opus").unwrap();
                let path_str = config.output_path.to_str().ok_or_else(|| {
                    EncodeError::InvalidConfig("output_path is not valid UTF-8".to_string())
                })?;
                let c_path = CString::new(path_str)
                    .map_err(|e| EncodeError::InvalidConfig(e.to_string()))?;

                lib.check(
                    "avformat_alloc_output_context2(opus)",
                    (lib.avformat_alloc_output_context2)(
                        &mut fmt_ctx,
                        ptr::null(),
                        fmt_name.as_ptr(),
                        c_path.as_ptr(),
                    ),
                )?;

                let stream = (lib.avformat_new_stream)(fmt_ctx, ptr::null());
                if stream.is_null() {
                    return Err(EncodeError::Ffmpeg {
                        op: "avformat_new_stream",
                        code: -12,
                        message: "failed to create Opus stream".to_string(),
                    });
                }

                write_field::<AVRational>(
                    stream.cast::<c_void>(),
                    offsets::AVSTREAM_TIME_BASE,
                    AVRational {
                        num: 1,
                        den: OPUS_SAMPLE_RATE as c_int,
                    },
                );
                let codecpar = read_field::<*mut crate::ffmpeg_ffi::AVCodecParameters>(
                    stream.cast::<c_void>(),
                    offsets::AVSTREAM_CODECPAR,
                );
                lib.check(
                    "avcodec_parameters_from_context(opus)",
                    (lib.avcodec_parameters_from_context)(codecpar, codec_ctx),
                )?;

                let oformat = read_field::<*const crate::ffmpeg_ffi::AVOutputFormat>(
                    fmt_ctx.cast::<c_void>(),
                    offsets::AVFORMATCTX_OFORMAT,
                );
                let ofmt_flags = if oformat.is_null() {
                    0
                } else {
                    read_field::<c_int>(oformat.cast::<c_void>(), offsets::AVOUTPUTFORMAT_FLAGS)
                };
                if (ofmt_flags & AVFMT_NOFILE) == 0 {
                    let pb_ptr = fmt_ctx
                        .cast::<u8>()
                        .add(offsets::AVFORMATCTX_PB)
                        .cast::<*mut crate::ffmpeg_ffi::AVIOContext>();
                    lib.check(
                        "avio_open(opus)",
                        (lib.avio_open)(pb_ptr, c_path.as_ptr(), AVIO_FLAG_WRITE),
                    )?;
                }

                lib.check(
                    "avformat_write_header(opus)",
                    (lib.avformat_write_header)(fmt_ctx, ptr::null_mut()),
                )?;

                lib.check(
                    "swr_alloc_set_opts2",
                    (lib.swr_alloc_set_opts2)(
                        &mut swr,
                        &out_ch_layout,
                        AV_SAMPLE_FMT_FLT,
                        OPUS_SAMPLE_RATE as c_int,
                        &in_ch_layout,
                        AV_SAMPLE_FMT_FLT,
                        config.input_sample_rate as c_int,
                        0,
                        ptr::null_mut(),
                    ),
                )?;
                let c_flags = CString::new("flags").unwrap();
                lib.check(
                    "av_opt_set_int(swr.flags=SWR_FLAG_RESAMPLE)",
                    (lib.av_opt_set_int)(
                        swr.cast::<c_void>(),
                        c_flags.as_ptr(),
                        SWR_FLAG_RESAMPLE,
                        0,
                    ),
                )?;
                lib.check("swr_init", (lib.swr_init)(swr))?;

                frame = (lib.av_frame_alloc)();
                packet = (lib.av_packet_alloc)();
                if frame.is_null() || packet.is_null() {
                    return Err(EncodeError::Ffmpeg {
                        op: "av_frame_alloc/av_packet_alloc",
                        code: -12,
                        message: "failed to allocate audio frame or packet".to_string(),
                    });
                }

                Ok((stream, frame_size))
            })();

            unsafe {
                (lib.av_channel_layout_uninit)(&mut in_ch_layout);
            }

            let (stream, frame_size) = match init_res {
                Ok(v) => v,
                Err(err) => {
                    unsafe {
                        if !packet.is_null() {
                            (lib.av_packet_free)(&mut packet);
                        }
                        if !frame.is_null() {
                            (lib.av_frame_free)(&mut frame);
                        }
                        if !swr.is_null() {
                            (lib.swr_free)(&mut swr);
                        }
                        if !fmt_ctx.is_null() {
                            let pb_ptr = fmt_ctx
                                .cast::<u8>()
                                .add(offsets::AVFORMATCTX_PB)
                                .cast::<*mut crate::ffmpeg_ffi::AVIOContext>();
                            if !(*pb_ptr).is_null() {
                                let _ = (lib.avio_closep)(pb_ptr);
                            }
                            (lib.avformat_free_context)(fmt_ctx);
                        }
                        let mut ctx = codec_ctx;
                        (lib.avcodec_free_context)(&mut ctx);
                        (lib.av_channel_layout_uninit)(&mut out_ch_layout);
                    }
                    return Err(err);
                }
            };

            let stats = AudioEncodeStats {
                input_frames: 0,
                output_frames_48k: 0,
                packets_written: 0,
                bytes_written: 0,
                output_sample_rate: OPUS_SAMPLE_RATE,
                output_channels: config.output_channels,
            };

            Ok(Self {
                lib,
                config,
                codec_ctx,
                fmt_ctx,
                stream,
                swr,
                frame,
                packet,
                out_ch_layout,
                frame_size,
                next_pts_48k: 0,
                fifo: Vec::with_capacity(frame_size * usize::from(stats.output_channels) * 4),
                fifo_read_idx: 0,
                resample_scratch: Vec::new(),
                stats,
                finished: false,
            })
        }

        fn fifo_available_frames(&self) -> usize {
            let ch = usize::from(self.config.output_channels);
            self.fifo.len().saturating_sub(self.fifo_read_idx) / ch
        }

        fn compact_fifo_if_needed(&mut self) {
            if self.fifo_read_idx == 0 {
                return;
            }
            if self.fifo_read_idx >= self.fifo.len() {
                self.fifo.clear();
                self.fifo_read_idx = 0;
            } else if self.fifo_read_idx >= 16_384 {
                self.fifo.drain(..self.fifo_read_idx);
                self.fifo_read_idx = 0;
            }
        }

        fn drain_full_frames(&mut self) -> Result<(), EncodeError> {
            while self.fifo_available_frames() >= self.frame_size {
                self.encode_fifo_chunk(self.frame_size)?;
            }
            self.compact_fifo_if_needed();
            Ok(())
        }

        fn encode_fifo_chunk(&mut self, nb_samples: usize) -> Result<(), EncodeError> {
            let ch = usize::from(self.config.output_channels);
            let sample_count = nb_samples * ch;
            let start = self.fifo_read_idx;
            let end = start + sample_count;
            debug_assert!(end <= self.fifo.len());

            unsafe {
                (self.lib.av_frame_unref)(self.frame);
                let fptr = self.frame.cast::<c_void>();
                write_field::<c_int>(fptr, offsets::AVFRAME_NB_SAMPLES, nb_samples as c_int);
                write_field::<c_int>(fptr, offsets::AVFRAME_FORMAT, AV_SAMPLE_FMT_FLT);
                write_field::<c_int>(
                    fptr,
                    offsets::AVFRAME_SAMPLE_RATE,
                    OPUS_SAMPLE_RATE as c_int,
                );
                let frame_ch_ptr = fptr
                    .cast::<u8>()
                    .add(offsets::AVFRAME_CH_LAYOUT)
                    .cast::<AVChannelLayout>();
                self.lib.check(
                    "av_channel_layout_copy(frame)",
                    (self.lib.av_channel_layout_copy)(frame_ch_ptr, &self.out_ch_layout),
                )?;
                self.lib.check(
                    "av_frame_get_buffer(audio)",
                    (self.lib.av_frame_get_buffer)(self.frame, 0),
                )?;
                self.lib.check(
                    "av_frame_make_writable(audio)",
                    (self.lib.av_frame_make_writable)(self.frame),
                )?;

                let data0 = read_field::<*mut u8>(fptr, offsets::AVFRAME_DATA);
                let dst = std::slice::from_raw_parts_mut(data0.cast::<f32>(), sample_count);
                dst.copy_from_slice(&self.fifo[start..end]);
                write_field::<i64>(fptr, offsets::AVFRAME_PTS, self.next_pts_48k);
                self.next_pts_48k += nb_samples as i64;

                self.lib.check(
                    "avcodec_send_frame(libopus)",
                    (self.lib.avcodec_send_frame)(self.codec_ctx, self.frame),
                )?;
            }

            self.fifo_read_idx = end;
            self.drain_packets()
        }

        fn drain_packets(&mut self) -> Result<(), EncodeError> {
            unsafe {
                let codec_tb = read_field::<AVRational>(
                    self.codec_ctx.cast::<c_void>(),
                    offsets::AVCODECCTX_TIME_BASE,
                );
                let stream_tb = read_field::<AVRational>(
                    self.stream.cast::<c_void>(),
                    offsets::AVSTREAM_TIME_BASE,
                );
                let stream_idx =
                    read_field::<c_int>(self.stream.cast::<c_void>(), offsets::AVSTREAM_INDEX);

                loop {
                    let ret = (self.lib.avcodec_receive_packet)(self.codec_ctx, self.packet);
                    if ret == AVERROR_EAGAIN || ret == AVERROR_EOF {
                        break;
                    }
                    self.lib.check("avcodec_receive_packet(libopus)", ret)?;

                    (self.lib.av_packet_rescale_ts)(self.packet, codec_tb, stream_tb);
                    write_field::<c_int>(
                        self.packet.cast::<c_void>(),
                        offsets::AVPACKET_STREAM_INDEX,
                        stream_idx,
                    );
                    let pkt_size =
                        read_field::<c_int>(self.packet.cast::<c_void>(), offsets::AVPACKET_SIZE);
                    self.lib.check(
                        "av_interleaved_write_frame(opus)",
                        (self.lib.av_interleaved_write_frame)(self.fmt_ctx, self.packet),
                    )?;
                    (self.lib.av_packet_unref)(self.packet);

                    self.stats.packets_written += 1;
                    if pkt_size > 0 {
                        self.stats.bytes_written += pkt_size as u64;
                    }
                }
            }
            Ok(())
        }
    }

    impl AudioEncoder for FfmpegOpusEncoder {
        fn encode_interleaved_f32(&mut self, samples: &[f32]) -> Result<u64, EncodeError> {
            if self.finished {
                return Err(EncodeError::Finished);
            }
            let in_ch = usize::from(self.config.input_channels);
            if samples.is_empty() || in_ch == 0 {
                return Ok(0);
            }
            let in_frames = samples.len() / in_ch;
            if in_frames == 0 {
                return Ok(0);
            }

            let out_ch = usize::from(self.config.output_channels);
            let out_cap = unsafe { (self.lib.swr_get_out_samples)(self.swr, in_frames as c_int) };
            let out_cap_usize = (out_cap.max(in_frames as c_int) as usize) + 64;
            self.resample_scratch.resize(out_cap_usize * out_ch, 0.0);

            let in_ptr = samples.as_ptr().cast::<u8>();
            let out_ptr = self.resample_scratch.as_mut_ptr().cast::<u8>();
            let converted = unsafe {
                (self.lib.swr_convert)(
                    self.swr,
                    &out_ptr as *const *mut u8,
                    out_cap_usize as c_int,
                    &in_ptr as *const *const u8,
                    in_frames as c_int,
                )
            };
            self.lib.check("swr_convert", converted)?;

            let converted_frames = converted as usize;
            self.fifo
                .extend_from_slice(&self.resample_scratch[..converted_frames * out_ch]);
            self.stats.input_frames += in_frames as u64;
            self.stats.output_frames_48k += converted_frames as u64;

            self.drain_full_frames()?;
            Ok(converted_frames as u64)
        }

        fn encode_silence_48k(&mut self, frames_48k: usize) -> Result<u64, EncodeError> {
            if self.finished {
                return Err(EncodeError::Finished);
            }
            if frames_48k == 0 {
                return Ok(0);
            }

            let out_ch = usize::from(self.config.output_channels);

            let mut remaining = frames_48k;
            while remaining > 0 {
                let chunk = remaining.min(48_000);
                self.fifo.resize(self.fifo.len() + chunk * out_ch, 0.0);
                self.stats.output_frames_48k += chunk as u64;
                self.drain_full_frames()?;
                remaining -= chunk;
            }
            Ok(frames_48k as u64)
        }

        fn set_drift_compensation(
            &mut self,
            sample_delta: i32,
            distance_samples: i32,
        ) -> Result<(), EncodeError> {
            if self.finished {
                return Err(EncodeError::Finished);
            }
            let ret = unsafe {
                (self.lib.swr_set_compensation)(
                    self.swr,
                    sample_delta as c_int,
                    distance_samples as c_int,
                )
            };
            self.lib.check("swr_set_compensation", ret)
        }

        fn finish(&mut self) -> Result<AudioEncodeStats, EncodeError> {
            if self.finished {
                return Ok(self.stats);
            }

            let out_ch = usize::from(self.config.output_channels);

            let flush_cap = unsafe { (self.lib.swr_get_out_samples)(self.swr, 0) }.max(64) as usize;
            self.resample_scratch.resize(flush_cap * out_ch, 0.0);
            let out_ptr = self.resample_scratch.as_mut_ptr().cast::<u8>();
            let flushed = unsafe {
                (self.lib.swr_convert)(
                    self.swr,
                    &out_ptr as *const *mut u8,
                    flush_cap as c_int,
                    ptr::null(),
                    0,
                )
            };
            if flushed > 0 {
                let flushed_frames = flushed as usize;
                self.fifo
                    .extend_from_slice(&self.resample_scratch[..flushed_frames * out_ch]);
                self.stats.output_frames_48k += flushed_frames as u64;
            }

            if self.stats.output_frames_48k == 0 && self.fifo_available_frames() == 0 {
                self.fifo
                    .resize(self.fifo.len() + self.frame_size * out_ch, 0.0);
                self.stats.output_frames_48k += self.frame_size as u64;
            }

            self.drain_full_frames()?;

            let tail = self.fifo_available_frames();
            if tail > 0 {
                self.encode_fifo_chunk(tail)?;
            }
            self.fifo.clear();
            self.fifo_read_idx = 0;

            unsafe {
                self.lib.check(
                    "avcodec_send_frame(NULL)",
                    (self.lib.avcodec_send_frame)(self.codec_ctx, ptr::null()),
                )?;
            }
            self.drain_packets()?;

            unsafe {
                self.lib.check(
                    "av_write_trailer(opus)",
                    (self.lib.av_write_trailer)(self.fmt_ctx),
                )?;
                let pb_ptr = self
                    .fmt_ctx
                    .cast::<u8>()
                    .add(offsets::AVFORMATCTX_PB)
                    .cast::<*mut crate::ffmpeg_ffi::AVIOContext>();
                if !(*pb_ptr).is_null() {
                    (self.lib.avio_flush)(*pb_ptr);
                    let _ = (self.lib.avio_closep)(pb_ptr);
                }
            }

            if let Ok(meta) = std::fs::metadata(&self.config.output_path) {
                self.stats.bytes_written = meta.len();
            }
            self.finished = true;
            Ok(self.stats)
        }

        fn stats(&self) -> AudioEncodeStats {
            self.stats
        }
    }

    impl Drop for FfmpegOpusEncoder {
        fn drop(&mut self) {
            if !self.finished {
                let _ = self.finish();
            }
            unsafe {
                if !self.packet.is_null() {
                    (self.lib.av_packet_free)(&mut self.packet);
                }
                if !self.frame.is_null() {
                    (self.lib.av_frame_free)(&mut self.frame);
                }
                if !self.swr.is_null() {
                    (self.lib.swr_free)(&mut self.swr);
                }
                if !self.fmt_ctx.is_null() {
                    let pb_ptr = self
                        .fmt_ctx
                        .cast::<u8>()
                        .add(offsets::AVFORMATCTX_PB)
                        .cast::<*mut crate::ffmpeg_ffi::AVIOContext>();
                    if !(*pb_ptr).is_null() {
                        let _ = (self.lib.avio_closep)(pb_ptr);
                    }
                    (self.lib.avformat_free_context)(self.fmt_ctx);
                    self.fmt_ctx = ptr::null_mut();
                }
                if !self.codec_ctx.is_null() {
                    (self.lib.avcodec_free_context)(&mut self.codec_ctx);
                }
                (self.lib.av_channel_layout_uninit)(&mut self.out_ch_layout);
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use windows_opus::FfmpegOpusEncoder;
