use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const MAX_BATCH_SAMPLES: usize = 64;

pub const MAX_BATCH_BYTES: usize = 32 * 1024 * 1024;

pub const SAMPLE_BATCH_ENTRY_HEADER_BYTES: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemuxSample {
    pub index: u32,
    pub pts_us: u64,
    pub dts_us: u64,
    pub duration_us: u64,
    pub offset: u64,
    pub size: u32,
    pub is_keyframe: bool,

    pub keyframe_index: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemuxedTrack {
    pub codec: String,
    pub description: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub timescale: u32,
    pub duration_us: u64,
    pub samples: Vec<DemuxSample>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSampleMeta {
    pub index: u32,
    pub pts_us: u64,
    pub duration_us: u64,
    pub is_keyframe: bool,
    pub keyframe_index: u32,
}

impl From<&DemuxSample> for PreviewSampleMeta {
    fn from(s: &DemuxSample) -> Self {
        Self {
            index: s.index,
            pts_us: s.pts_us,
            duration_us: s.duration_us,
            is_keyframe: s.is_keyframe,
            keyframe_index: s.keyframe_index,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BoxHeader {
    fourcc: [u8; 4],
    start: u64,
    payload_start: u64,
    end: u64,
}

fn read_u16_be(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

fn read_u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_i32_be(b: &[u8], off: usize) -> Option<i32> {
    let s = b.get(off..off + 4)?;
    Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64_be(b: &[u8], off: usize) -> Option<u64> {
    let s = b.get(off..off + 8)?;
    Some(u64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn read_box_header_slice(buf: &[u8], start: usize, limit: usize) -> Option<BoxHeader> {
    if start + 8 > limit {
        return None;
    }
    let size32 = read_u32_be(buf, start)?;
    let fourcc = [
        buf[start + 4],
        buf[start + 5],
        buf[start + 6],
        buf[start + 7],
    ];
    let (hdr_len, total_size) = if size32 == 1 {
        if start + 16 > limit {
            return None;
        }
        let size64 = read_u64_be(buf, start + 8)? as usize;
        if size64 < 16 {
            return None;
        }
        (16usize, size64)
    } else if size32 == 0 {
        (8usize, limit - start)
    } else {
        let s = size32 as usize;
        if s < 8 {
            return None;
        }
        (8usize, s)
    };
    let end = start.checked_add(total_size)?;
    if end > limit {
        return None;
    }
    Some(BoxHeader {
        fourcc,
        start: start as u64,
        payload_start: (start + hdr_len) as u64,
        end: end as u64,
    })
}

fn read_box_header_file(file: &mut File, pos: u64, file_len: u64) -> Option<BoxHeader> {
    if pos + 8 > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr = [0u8; 8];
    file.read_exact(&mut hdr).ok()?;
    let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let (hdr_len, total_size) = if size32 == 1 {
        if pos + 16 > file_len {
            return None;
        }
        let mut ext = [0u8; 8];
        file.read_exact(&mut ext).ok()?;
        let size64 = u64::from_be_bytes(ext);
        if size64 < 16 {
            return None;
        }
        (16u64, size64)
    } else if size32 == 0 {
        (8u64, file_len - pos)
    } else {
        let s = u64::from(size32);
        if s < 8 {
            return None;
        }
        (8u64, s)
    };
    let end = pos.checked_add(total_size)?;
    if end > file_len {
        return None;
    }
    Some(BoxHeader {
        fourcc,
        start: pos,
        payload_start: pos + hdr_len,
        end,
    })
}

fn iter_child_boxes(buf: &[u8], start: usize, end: usize) -> Vec<BoxHeader> {
    let mut out = Vec::new();
    let mut cur = start;
    while cur + 8 <= end {
        let Some(hdr) = read_box_header_slice(buf, cur, end) else {
            break;
        };
        let next = hdr.end as usize;
        if next <= cur {
            break;
        }
        out.push(hdr);
        cur = next;
    }
    out
}

pub fn format_avc_codec_string(entry_fourcc: &[u8; 4], avcc: &[u8]) -> Option<String> {
    if avcc.len() < 4 {
        return None;
    }
    let tag = std::str::from_utf8(entry_fourcc).unwrap_or("avc1");
    Some(format!(
        "{tag}.{:02x}{:02x}{:02x}",
        avcc[1], avcc[2], avcc[3]
    ))
}

pub fn format_hevc_codec_string(entry_fourcc: &[u8; 4], hvcc: &[u8]) -> Option<String> {
    if hvcc.len() < 13 {
        return None;
    }
    let tag = std::str::from_utf8(entry_fourcc).unwrap_or("hvc1");
    let b1 = hvcc[1];
    let profile_space = (b1 >> 6) & 0x03;
    let tier_flag = (b1 >> 5) & 0x01;
    let profile_idc = b1 & 0x1f;
    let compat_flags = read_u32_be(hvcc, 2)?;
    let compat_reversed = compat_flags.reverse_bits();
    let level_idc = hvcc[12];

    let space_str = match profile_space {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let tier_ch = if tier_flag == 0 { 'L' } else { 'H' };

    let constraints = &hvcc[6..12];
    let mut last_nonzero = 0usize;
    for (idx, &byte) in constraints.iter().enumerate() {
        if byte != 0 {
            last_nonzero = idx;
        }
    }
    let mut out =
        format!("{tag}.{space_str}{profile_idc}.{compat_reversed:x}.{tier_ch}{level_idc}");
    for &byte in &constraints[..=last_nonzero] {
        use std::fmt::Write;
        let _ = write!(&mut out, ".{byte:02X}");
    }
    Some(out)
}

pub fn format_av1_codec_string(av1c: &[u8]) -> Option<String> {
    if av1c.len() < 4 {
        return None;
    }
    let profile = (av1c[1] >> 5) & 0x07;
    let level = av1c[1] & 0x1f;
    let tier = if (av1c[2] & 0x80) != 0 { 'H' } else { 'M' };
    let high_bitdepth = (av1c[2] & 0x40) != 0;
    let twelve_bit = (av1c[2] & 0x20) != 0;
    let bit_depth = if high_bitdepth && twelve_bit {
        12
    } else if high_bitdepth {
        10
    } else {
        8
    };
    Some(format!("av01.{profile}.{level:02}{tier}.{bit_depth:02}"))
}

#[derive(Default)]
struct TrexDefaults {
    duration: u32,
    size: u32,
    flags: u32,
}

struct ParsedVideoTrack {
    track_id: u32,
    timescale: u32,
    width: u32,
    height: u32,
    codec: String,
    description: Vec<u8>,
    trex: TrexDefaults,
    non_frag_samples: Vec<DemuxSample>,
}

fn ticks_to_us(ticks: i128, timescale: u32) -> u64 {
    if timescale == 0 || ticks <= 0 {
        return 0;
    }
    ((ticks * 1_000_000) / i128::from(timescale)) as u64
}

fn parse_stsd_video(payload: &[u8]) -> Option<(String, Vec<u8>, u32, u32)> {
    if payload.len() < 16 {
        return None;
    }
    let entry_hdr = read_box_header_slice(payload, 8, payload.len())?;
    let entry_payload = &payload[entry_hdr.payload_start as usize..entry_hdr.end as usize];
    if entry_payload.len() < 78 {
        return None;
    }
    let width = u32::from(read_u16_be(entry_payload, 24)?);
    let height = u32::from(read_u16_be(entry_payload, 26)?);

    let children = iter_child_boxes(entry_payload, 78, entry_payload.len());
    for child in children {
        let data = &entry_payload[child.payload_start as usize..child.end as usize];
        match &child.fourcc {
            b"avcC" => {
                let codec = format_avc_codec_string(&entry_hdr.fourcc, data)?;
                return Some((codec, data.to_vec(), width, height));
            }
            b"hvcC" => {
                let codec = format_hevc_codec_string(&entry_hdr.fourcc, data)?;
                return Some((codec, data.to_vec(), width, height));
            }
            b"av1C" => {
                let codec = format_av1_codec_string(data)?;
                return Some((codec, data.to_vec(), width, height));
            }
            _ => {}
        }
    }
    None
}

fn parse_non_fragmented_stbl(stbl: &[u8], timescale: u32, file_len: u64) -> Vec<DemuxSample> {
    let mut sample_sizes: Vec<u32> = Vec::new();
    let mut chunk_offsets: Vec<u64> = Vec::new();
    let mut stsc_entries: Vec<(u32, u32)> = Vec::new();
    let mut stts_entries: Vec<(u32, u32)> = Vec::new();
    let mut ctts_entries: Vec<(u32, i64)> = Vec::new();
    let mut sync_samples: Option<Vec<u32>> = None;

    for child in iter_child_boxes(stbl, 0, stbl.len()) {
        let p = &stbl[child.payload_start as usize..child.end as usize];
        match &child.fourcc {
            b"stsz" if p.len() >= 12 => {
                let uniform = read_u32_be(p, 4).unwrap_or(0);
                let count = read_u32_be(p, 8).unwrap_or(0) as usize;
                if uniform > 0 {
                    sample_sizes = vec![uniform; count];
                } else {
                    sample_sizes.reserve(count);
                    for i in 0..count {
                        if let Some(sz) = read_u32_be(p, 12 + i * 4) {
                            sample_sizes.push(sz);
                        }
                    }
                }
            }
            b"stco" if p.len() >= 8 => {
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                for i in 0..count {
                    if let Some(off) = read_u32_be(p, 8 + i * 4) {
                        chunk_offsets.push(u64::from(off));
                    }
                }
            }
            b"co64" if p.len() >= 8 => {
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                for i in 0..count {
                    if let Some(off) = read_u64_be(p, 8 + i * 8) {
                        chunk_offsets.push(off);
                    }
                }
            }
            b"stsc" if p.len() >= 8 => {
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                for i in 0..count {
                    if let (Some(first_chunk), Some(spc)) =
                        (read_u32_be(p, 8 + i * 12), read_u32_be(p, 12 + i * 12))
                    {
                        stsc_entries.push((first_chunk, spc));
                    }
                }
            }
            b"stts" if p.len() >= 8 => {
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                for i in 0..count {
                    if let (Some(sc), Some(sd)) =
                        (read_u32_be(p, 8 + i * 8), read_u32_be(p, 12 + i * 8))
                    {
                        stts_entries.push((sc, sd));
                    }
                }
            }
            b"ctts" if p.len() >= 8 => {
                let version = p[0];
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                for i in 0..count {
                    if let Some(sc) = read_u32_be(p, 8 + i * 8) {
                        let off = if version == 0 {
                            i64::from(read_u32_be(p, 12 + i * 8).unwrap_or(0))
                        } else {
                            i64::from(read_i32_be(p, 12 + i * 8).unwrap_or(0))
                        };
                        ctts_entries.push((sc, off));
                    }
                }
            }
            b"stss" if p.len() >= 8 => {
                let count = read_u32_be(p, 4).unwrap_or(0) as usize;
                let mut set = Vec::with_capacity(count);
                for i in 0..count {
                    if let Some(num) = read_u32_be(p, 8 + i * 4) {
                        set.push(num);
                    }
                }
                sync_samples = Some(set);
            }
            _ => {}
        }
    }

    if sample_sizes.is_empty() || chunk_offsets.is_empty() || stsc_entries.is_empty() {
        return Vec::new();
    }

    let mut durs = Vec::with_capacity(sample_sizes.len());
    for (count, dur) in stts_entries {
        for _ in 0..count {
            durs.push(u64::from(dur));
            if durs.len() >= sample_sizes.len() {
                break;
            }
        }
    }
    let mut cts = Vec::with_capacity(sample_sizes.len());
    for (count, off) in ctts_entries {
        for _ in 0..count {
            cts.push(off);
            if cts.len() >= sample_sizes.len() {
                break;
            }
        }
    }

    let mut out = Vec::with_capacity(sample_sizes.len());
    let mut sample_idx = 0usize;
    let mut dts_ticks: i128 = 0;
    let mut last_kf = 0u32;

    for (chunk_zero_idx, &chunk_off) in chunk_offsets.iter().enumerate() {
        let chunk_num = (chunk_zero_idx + 1) as u32;
        let spc = stsc_entries
            .iter()
            .rev()
            .find(|&&(first, _)| first <= chunk_num)
            .map(|&(_, s)| s)
            .unwrap_or(1);
        let mut cur_off = chunk_off;
        for _ in 0..spc {
            if sample_idx >= sample_sizes.len() {
                break;
            }
            let size = sample_sizes[sample_idx];
            if cur_off + u64::from(size) > file_len {
                return out;
            }
            let dur_ticks = durs.get(sample_idx).copied().unwrap_or(0);
            let cts_off = cts.get(sample_idx).copied().unwrap_or(0);
            let is_kf = match &sync_samples {
                Some(list) => list.binary_search(&((sample_idx + 1) as u32)).is_ok(),
                None => true,
            };
            if is_kf {
                last_kf = sample_idx as u32;
            }
            out.push(DemuxSample {
                index: sample_idx as u32,
                pts_us: ticks_to_us(dts_ticks + i128::from(cts_off), timescale),
                dts_us: ticks_to_us(dts_ticks, timescale),
                duration_us: ticks_to_us(i128::from(dur_ticks), timescale),
                offset: cur_off,
                size,
                is_keyframe: is_kf,
                keyframe_index: last_kf,
            });
            cur_off += u64::from(size);
            dts_ticks += i128::from(dur_ticks);
            sample_idx += 1;
        }
    }
    out
}

fn parse_moov(moov: &[u8], file_len: u64) -> Option<ParsedVideoTrack> {
    let mut trex_map: Vec<(u32, TrexDefaults)> = Vec::new();
    let mut video_track: Option<ParsedVideoTrack> = None;

    for child in iter_child_boxes(moov, 0, moov.len()) {
        let payload = &moov[child.payload_start as usize..child.end as usize];
        if &child.fourcc == b"mvex" {
            for mchild in iter_child_boxes(payload, 0, payload.len()) {
                if &mchild.fourcc == b"trex" {
                    let tp = &payload[mchild.payload_start as usize..mchild.end as usize];
                    if tp.len() >= 24 {
                        if let (Some(tid), Some(dur), Some(sz), Some(flags)) = (
                            read_u32_be(tp, 4),
                            read_u32_be(tp, 12),
                            read_u32_be(tp, 16),
                            read_u32_be(tp, 20),
                        ) {
                            trex_map.push((
                                tid,
                                TrexDefaults {
                                    duration: dur,
                                    size: sz,
                                    flags,
                                },
                            ));
                        }
                    }
                }
            }
        } else if &child.fourcc == b"trak" && video_track.is_none() {
            let mut track_id = 1u32;
            let mut timescale = 90_000u32;
            let mut is_video = false;
            let mut stsd_info: Option<(String, Vec<u8>, u32, u32)> = None;
            let mut stbl_slice: Option<&[u8]> = None;

            for tchild in iter_child_boxes(payload, 0, payload.len()) {
                let tp = &payload[tchild.payload_start as usize..tchild.end as usize];
                if &tchild.fourcc == b"tkhd" && !tp.is_empty() {
                    let version = tp[0];
                    let off = if version == 1 { 20 } else { 12 };
                    if let Some(id) = read_u32_be(tp, off) {
                        track_id = id;
                    }
                } else if &tchild.fourcc == b"mdia" {
                    for mchild in iter_child_boxes(tp, 0, tp.len()) {
                        let mp = &tp[mchild.payload_start as usize..mchild.end as usize];
                        match &mchild.fourcc {
                            b"mdhd" if !mp.is_empty() => {
                                let version = mp[0];
                                let off = if version == 1 { 20 } else { 12 };
                                if let Some(ts) = read_u32_be(mp, off) {
                                    timescale = ts.max(1);
                                }
                            }
                            b"hdlr" if mp.len() >= 12 => {
                                if &mp[8..12] == b"vide" {
                                    is_video = true;
                                }
                            }
                            b"minf" => {
                                for ichild in iter_child_boxes(mp, 0, mp.len()) {
                                    if &ichild.fourcc == b"stbl" {
                                        let sp =
                                            &mp[ichild.payload_start as usize..ichild.end as usize];
                                        stbl_slice = Some(sp);
                                        for schild in iter_child_boxes(sp, 0, sp.len()) {
                                            if &schild.fourcc == b"stsd" {
                                                let stsd_p = &sp[schild.payload_start as usize
                                                    ..schild.end as usize];
                                                stsd_info = parse_stsd_video(stsd_p);
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if is_video {
                if let Some((codec, description, width, height)) = stsd_info {
                    let non_frag_samples = stbl_slice
                        .map(|sp| parse_non_fragmented_stbl(sp, timescale, file_len))
                        .unwrap_or_default();
                    video_track = Some(ParsedVideoTrack {
                        track_id,
                        timescale,
                        width,
                        height,
                        codec,
                        description,
                        trex: TrexDefaults::default(),
                        non_frag_samples,
                    });
                }
            }
        }
    }

    let mut track = video_track?;
    if let Some((_, defaults)) = trex_map.into_iter().find(|(id, _)| *id == track.track_id) {
        track.trex = defaults;
    }
    Some(track)
}

fn is_sync_sample_flags(flags: u32) -> bool {
    let is_non_sync = (flags & 0x0001_0000) != 0;
    let depends_on = (flags >> 24) & 0x03;
    !is_non_sync && (depends_on == 0 || depends_on == 2)
}

struct MoofParseState {
    running_dts_ticks: i128,
    last_kf: u32,
    samples: Vec<DemuxSample>,
}

fn parse_moof_samples(
    moof: &[u8],
    moof_file_offset: u64,
    next_mdat_payload_offset: Option<u64>,
    file_len: u64,
    track: &ParsedVideoTrack,
    state: &mut MoofParseState,
) {
    for child in iter_child_boxes(moof, 0, moof.len()) {
        if &child.fourcc != b"traf" {
            continue;
        }
        let traf = &moof[child.payload_start as usize..child.end as usize];

        let mut traf_track_id = 0u32;
        let mut base_data_offset: Option<u64> = None;
        let mut default_base_is_moof = false;
        let mut def_dur = track.trex.duration;
        let mut def_size = track.trex.size;
        let mut def_flags = track.trex.flags;
        let mut tfdt_ticks: Option<i128> = None;
        let mut truns: Vec<&[u8]> = Vec::new();

        for tchild in iter_child_boxes(traf, 0, traf.len()) {
            let tp = &traf[tchild.payload_start as usize..tchild.end as usize];
            match &tchild.fourcc {
                b"tfhd" if tp.len() >= 8 => {
                    let flags = read_u32_be(tp, 0).unwrap_or(0) & 0x00ff_ffff;
                    traf_track_id = read_u32_be(tp, 4).unwrap_or(0);
                    default_base_is_moof = (flags & 0x020000) != 0;
                    let mut cur = 8usize;
                    if (flags & 0x000001) != 0 {
                        base_data_offset = read_u64_be(tp, cur);
                        cur += 8;
                    }
                    if (flags & 0x000002) != 0 {
                        cur += 4;
                    }
                    if (flags & 0x000008) != 0 {
                        if let Some(v) = read_u32_be(tp, cur) {
                            def_dur = v;
                        }
                        cur += 4;
                    }
                    if (flags & 0x000010) != 0 {
                        if let Some(v) = read_u32_be(tp, cur) {
                            def_size = v;
                        }
                        cur += 4;
                    }
                    if (flags & 0x000020) != 0 {
                        if let Some(v) = read_u32_be(tp, cur) {
                            def_flags = v;
                        }
                    }
                }
                b"tfdt" if tp.len() >= 8 => {
                    let version = tp[0];
                    tfdt_ticks = if version == 1 {
                        read_u64_be(tp, 4).map(i128::from)
                    } else {
                        read_u32_be(tp, 4).map(i128::from)
                    };
                }
                b"trun" if tp.len() >= 8 => {
                    truns.push(tp);
                }
                _ => {}
            }
        }

        if traf_track_id != track.track_id {
            continue;
        }
        if let Some(base_t) = tfdt_ticks {
            state.running_dts_ticks = base_t;
        }

        let mut implicit_offset = base_data_offset.unwrap_or_else(|| {
            if default_base_is_moof {
                moof_file_offset
            } else {
                next_mdat_payload_offset.unwrap_or(moof_file_offset)
            }
        });

        for trun in truns {
            let version = trun[0];
            let flags = read_u32_be(trun, 0).unwrap_or(0) & 0x00ff_ffff;
            let count = read_u32_be(trun, 4).unwrap_or(0) as usize;
            let mut cur = 8usize;

            let data_offset = if (flags & 0x000001) != 0 {
                let v = read_i32_be(trun, cur);
                cur += 4;
                v
            } else {
                None
            };
            let first_sample_flags = if (flags & 0x000004) != 0 {
                let v = read_u32_be(trun, cur);
                cur += 4;
                v
            } else {
                None
            };

            let mut sample_off = if let Some(d_off) = data_offset {
                let anchor = base_data_offset.unwrap_or(moof_file_offset);
                (anchor as i128 + i128::from(d_off)).max(0) as u64
            } else {
                implicit_offset
            };

            for i in 0..count {
                let dur = if (flags & 0x000100) != 0 {
                    let Some(v) = read_u32_be(trun, cur) else {
                        return;
                    };
                    cur += 4;
                    v
                } else {
                    def_dur
                };
                let size = if (flags & 0x000200) != 0 {
                    let Some(v) = read_u32_be(trun, cur) else {
                        return;
                    };
                    cur += 4;
                    v
                } else {
                    def_size
                };
                let sample_flags = if (flags & 0x000400) != 0 {
                    let Some(v) = read_u32_be(trun, cur) else {
                        return;
                    };
                    cur += 4;
                    v
                } else if i == 0 {
                    first_sample_flags.unwrap_or(def_flags)
                } else {
                    def_flags
                };
                let cts_off: i64 = if (flags & 0x000800) != 0 {
                    let v = if version == 0 {
                        let Some(u) = read_u32_be(trun, cur) else {
                            return;
                        };
                        i64::from(u)
                    } else {
                        let Some(s) = read_i32_be(trun, cur) else {
                            return;
                        };
                        i64::from(s)
                    };
                    cur += 4;
                    v
                } else {
                    0
                };

                if sample_off.saturating_add(u64::from(size)) > file_len {
                    return;
                }

                let idx = state.samples.len() as u32;
                let is_kf = if idx == 0 {
                    true
                } else {
                    is_sync_sample_flags(sample_flags)
                };
                if is_kf {
                    state.last_kf = idx;
                }
                let dts = state.running_dts_ticks;
                let pts = dts + i128::from(cts_off);

                state.samples.push(DemuxSample {
                    index: idx,
                    pts_us: ticks_to_us(pts, track.timescale),
                    dts_us: ticks_to_us(dts, track.timescale),
                    duration_us: ticks_to_us(i128::from(dur), track.timescale),
                    offset: sample_off,
                    size,
                    is_keyframe: is_kf,
                    keyframe_index: state.last_kf,
                });

                sample_off = sample_off.saturating_add(u64::from(size));
                state.running_dts_ticks += i128::from(dur);
            }
            implicit_offset = sample_off;
        }
    }
}

pub fn demux_mp4_file(path: &Path) -> Result<DemuxedTrack, String> {
    let mut file = File::open(path).map_err(|e| format!("open mp4 failed: {e}"))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("stat mp4 failed: {e}"))?
        .len();

    let mut top_boxes = Vec::new();
    let mut pos = 0u64;
    while pos + 8 <= file_len {
        let Some(hdr) = read_box_header_file(&mut file, pos, file_len) else {
            break;
        };
        if hdr.end <= pos {
            break;
        }
        top_boxes.push(hdr);
        pos = hdr.end;
    }

    let moov_hdr = top_boxes
        .iter()
        .find(|b| &b.fourcc == b"moov")
        .copied()
        .ok_or_else(|| "mp4 missing moov box".to_string())?;
    let moov_len = (moov_hdr.end - moov_hdr.payload_start) as usize;
    let mut moov_buf = vec![0u8; moov_len];
    file.seek(SeekFrom::Start(moov_hdr.payload_start))
        .map_err(|e| format!("seek moov failed: {e}"))?;
    file.read_exact(&mut moov_buf)
        .map_err(|e| format!("read moov failed: {e}"))?;

    let track = parse_moov(&moov_buf, file_len)
        .ok_or_else(|| "mp4 missing supported video track (avcC/hvcC/av1C)".to_string())?;

    let mut moof_state = MoofParseState {
        running_dts_ticks: 0,
        last_kf: 0,
        samples: Vec::new(),
    };

    for (i, hdr) in top_boxes.iter().enumerate() {
        if &hdr.fourcc != b"moof" {
            continue;
        }
        let next_mdat = top_boxes
            .get(i + 1)
            .filter(|b| &b.fourcc == b"mdat")
            .map(|b| b.payload_start);
        let moof_len = (hdr.end - hdr.payload_start) as usize;
        let mut moof_buf = vec![0u8; moof_len];
        if file.seek(SeekFrom::Start(hdr.payload_start)).is_err()
            || file.read_exact(&mut moof_buf).is_err()
        {
            break;
        }
        parse_moof_samples(
            &moof_buf,
            hdr.start,
            next_mdat,
            file_len,
            &track,
            &mut moof_state,
        );
    }

    let samples = if !moof_state.samples.is_empty() {
        moof_state.samples
    } else {
        track.non_frag_samples
    };

    let duration_us = samples
        .iter()
        .map(|s| s.pts_us.saturating_add(s.duration_us))
        .max()
        .unwrap_or(0);

    Ok(DemuxedTrack {
        codec: track.codec,
        description: track.description,
        width: track.width,
        height: track.height,
        timescale: track.timescale,
        duration_us,
        samples,
    })
}

pub fn read_sample_batch_binary(
    path: &Path,
    samples: &[DemuxSample],
    start: usize,
    count: usize,
) -> Result<Vec<u8>, String> {
    if start >= samples.len() {
        return Ok(0u32.to_le_bytes().to_vec());
    }
    let clamped_count = count.clamp(1, MAX_BATCH_SAMPLES);
    let end = (start + clamped_count).min(samples.len());
    let slice = &samples[start..end];

    let mut selected_len = 0usize;
    let mut total_payload = 0usize;
    for s in slice {
        let sz = s.size as usize;
        if selected_len > 0 && total_payload + sz > MAX_BATCH_BYTES {
            break;
        }
        total_payload += sz;
        selected_len += 1;
    }

    let batch = &slice[..selected_len];
    let mut out =
        Vec::with_capacity(4 + batch.len() * SAMPLE_BATCH_ENTRY_HEADER_BYTES + total_payload);
    out.extend_from_slice(&(batch.len() as u32).to_le_bytes());

    let mut file = File::open(path).map_err(|e| format!("open media for batch failed: {e}"))?;
    let mut scratch = Vec::new();
    for s in batch {
        scratch.resize(s.size as usize, 0);
        file.seek(SeekFrom::Start(s.offset))
            .map_err(|e| format!("seek sample {} failed: {e}", s.index))?;
        file.read_exact(&mut scratch)
            .map_err(|e| format!("read sample {} failed: {e}", s.index))?;

        out.extend_from_slice(&s.index.to_le_bytes());
        out.push(u8::from(s.is_keyframe));
        out.extend_from_slice(&[0u8; 3]);
        out.extend_from_slice(&s.pts_us.to_le_bytes());
        out.extend_from_slice(&s.duration_us.to_le_bytes());
        out.extend_from_slice(&s.size.to_le_bytes());
        out.extend_from_slice(&scratch);
    }

    Ok(out)
}

pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rfc6381_codec_strings_for_h264_hevc_main_hevc_rext444_and_av1() {
        let avcc = [0x01, 0x64, 0x00, 0x34, 0xff];
        assert_eq!(
            format_avc_codec_string(b"avc1", &avcc).as_deref(),
            Some("avc1.640034")
        );

        let hvcc_main = [
            0x01, 0x01, 0x60, 0x00, 0x00, 0x00, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x00, 153,
        ];
        assert_eq!(
            format_hevc_codec_string(b"hvc1", &hvcc_main).as_deref(),
            Some("hvc1.1.6.L153.B0")
        );

        let hvcc_444 = [
            0x01, 0x04, 0x08, 0x00, 0x00, 0x00, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x00, 153,
        ];
        assert_eq!(
            format_hevc_codec_string(b"hvc1", &hvcc_444).as_deref(),
            Some("hvc1.4.10.L153.B0")
        );

        let av1c = [0x81, 0x08, 0x0C, 0x00];
        assert_eq!(
            format_av1_codec_string(&av1c).as_deref(),
            Some("av01.0.08M.08")
        );
    }

    #[test]
    fn binary_sample_batch_framing_and_base64_round_trip() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");

        let tmp =
            std::env::temp_dir().join(format!("recorder_demux_batch_{}.bin", std::process::id()));
        std::fs::write(&tmp, b"AAAAABBBBBCC").unwrap();
        let samples = vec![
            DemuxSample {
                index: 0,
                pts_us: 0,
                dts_us: 0,
                duration_us: 16_667,
                offset: 0,
                size: 5,
                is_keyframe: true,
                keyframe_index: 0,
            },
            DemuxSample {
                index: 1,
                pts_us: 16_667,
                dts_us: 16_667,
                duration_us: 16_667,
                offset: 5,
                size: 5,
                is_keyframe: false,
                keyframe_index: 0,
            },
        ];

        let batch = read_sample_batch_binary(&tmp, &samples, 0, 2).unwrap();
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(u32::from_le_bytes(batch[0..4].try_into().unwrap()), 2);

        assert_eq!(u32::from_le_bytes(batch[4..8].try_into().unwrap()), 0);
        assert_eq!(batch[8], 1);
        assert_eq!(u32::from_le_bytes(batch[28..32].try_into().unwrap()), 5);
        assert_eq!(&batch[32..37], b"AAAAA");

        assert_eq!(u32::from_le_bytes(batch[37..41].try_into().unwrap()), 1);
        assert_eq!(batch[41], 0);
        assert_eq!(&batch[65..70], b"BBBBB");
    }
}
