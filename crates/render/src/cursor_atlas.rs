use resvg::{tiny_skia, usvg};

pub const VECTOR_CURSOR_VIEWBOX_PX: f32 = 32.0;

pub const ATLAS_GUTTER_PX: u32 = 2;

pub const ATLAS_COLS: u32 = 4;
pub const ATLAS_ROWS: u32 = 3;

pub const CURSOR_BUCKET_SIZES: [u32; 9] = [16, 23, 32, 45, 64, 91, 128, 181, 256];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum VectorCursorKind {
    Arrow = 0,
    Ibeam = 1,
    Hand = 2,
    Wait = 3,
    ResizeNs = 4,
    ResizeEw = 5,
    ResizeNesw = 6,
    ResizeNwse = 7,
    Crosshair = 8,
    NotAllowed = 9,
    Move = 10,
}

impl VectorCursorKind {
    pub const ALL: [Self; 11] = [
        Self::Arrow,
        Self::Ibeam,
        Self::Hand,
        Self::Wait,
        Self::ResizeNs,
        Self::ResizeEw,
        Self::ResizeNesw,
        Self::ResizeNwse,
        Self::Crosshair,
        Self::NotAllowed,
        Self::Move,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Arrow => "arrow",
            Self::Ibeam => "ibeam",
            Self::Hand => "hand",
            Self::Wait => "wait",
            Self::ResizeNs => "resize_ns",
            Self::ResizeEw => "resize_ew",
            Self::ResizeNesw => "resize_nesw",
            Self::ResizeNwse => "resize_nwse",
            Self::Crosshair => "crosshair",
            Self::NotAllowed => "not_allowed",
            Self::Move => "move",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "arrow" => Some(Self::Arrow),
            "ibeam" => Some(Self::Ibeam),
            "hand" => Some(Self::Hand),
            "wait" => Some(Self::Wait),
            "resize_ns" => Some(Self::ResizeNs),
            "resize_ew" => Some(Self::ResizeEw),
            "resize_nesw" => Some(Self::ResizeNesw),
            "resize_nwse" => Some(Self::ResizeNwse),
            "crosshair" => Some(Self::Crosshair),
            "not_allowed" => Some(Self::NotAllowed),
            "move" => Some(Self::Move),
            _ => None,
        }
    }

    pub const fn svg_source(self) -> &'static str {
        match self {
            Self::Arrow => include_str!("../../../assets/cursors/arrow.svg"),
            Self::Ibeam => include_str!("../../../assets/cursors/ibeam.svg"),
            Self::Hand => include_str!("../../../assets/cursors/hand.svg"),
            Self::Wait => include_str!("../../../assets/cursors/wait.svg"),
            Self::ResizeNs => include_str!("../../../assets/cursors/resize_ns.svg"),
            Self::ResizeEw => include_str!("../../../assets/cursors/resize_ew.svg"),
            Self::ResizeNesw => include_str!("../../../assets/cursors/resize_nesw.svg"),
            Self::ResizeNwse => include_str!("../../../assets/cursors/resize_nwse.svg"),
            Self::Crosshair => include_str!("../../../assets/cursors/crosshair.svg"),
            Self::NotAllowed => include_str!("../../../assets/cursors/not_allowed.svg"),
            Self::Move => include_str!("../../../assets/cursors/move.svg"),
        }
    }

    pub const fn hotspot_viewbox(self) -> (f32, f32) {
        match self {
            Self::Arrow => (6.0, 4.0),
            Self::Hand => (13.0, 4.0),
            Self::Ibeam
            | Self::Wait
            | Self::ResizeNs
            | Self::ResizeEw
            | Self::ResizeNesw
            | Self::ResizeNwse
            | Self::Crosshair
            | Self::NotAllowed
            | Self::Move => (16.0, 16.0),
        }
    }

    pub const fn hotspot_norm(self) -> (f32, f32) {
        let (hx, hy) = self.hotspot_viewbox();
        (hx / VECTOR_CURSOR_VIEWBOX_PX, hy / VECTOR_CURSOR_VIEWBOX_PX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorAtlasSlot {
    pub kind: VectorCursorKind,
    pub px_x: u32,
    pub px_y: u32,
    pub size_px: u32,
    pub uv_x: f32,
    pub uv_y: f32,
    pub uv_w: f32,
    pub uv_h: f32,
    pub hotspot_norm_x: f32,
    pub hotspot_norm_y: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorCursorAtlas {
    pub bucket_px: u32,
    pub width: u32,
    pub height: u32,

    pub rgba_premul: Vec<u8>,
    pub slots: [CursorAtlasSlot; 11],
    pub bit_hash: u64,
}

impl VectorCursorAtlas {
    pub fn slot(&self, kind: VectorCursorKind) -> CursorAtlasSlot {
        self.slots[kind.index()]
    }
}

pub fn select_cursor_bucket_px(effective_px: f32) -> u32 {
    if !effective_px.is_finite() || effective_px <= CURSOR_BUCKET_SIZES[0] as f32 {
        return CURSOR_BUCKET_SIZES[0];
    }
    let needed = effective_px.ceil() as u32;
    for &b in &CURSOR_BUCKET_SIZES {
        if b >= needed {
            return b;
        }
    }
    CURSOR_BUCKET_SIZES[CURSOR_BUCKET_SIZES.len() - 1]
}

pub const fn atlas_dimensions_for_bucket(bucket_px: u32) -> (u32, u32) {
    let cell_stride = bucket_px + 2 * ATLAS_GUTTER_PX;
    (ATLAS_COLS * cell_stride, ATLAS_ROWS * cell_stride)
}

pub fn compute_atlas_slots(bucket_px: u32) -> [CursorAtlasSlot; 11] {
    let (atlas_w, atlas_h) = atlas_dimensions_for_bucket(bucket_px);
    let cell_stride = bucket_px + 2 * ATLAS_GUTTER_PX;
    let inv_w = 1.0 / atlas_w as f32;
    let inv_h = 1.0 / atlas_h as f32;

    let mut slots = [CursorAtlasSlot {
        kind: VectorCursorKind::Arrow,
        px_x: 0,
        px_y: 0,
        size_px: bucket_px,
        uv_x: 0.0,
        uv_y: 0.0,
        uv_w: 0.0,
        uv_h: 0.0,
        hotspot_norm_x: 0.0,
        hotspot_norm_y: 0.0,
    }; 11];

    for kind in VectorCursorKind::ALL {
        let idx = kind.index();
        let col = (idx as u32) % ATLAS_COLS;
        let row = (idx as u32) / ATLAS_COLS;
        let px_x = col * cell_stride + ATLAS_GUTTER_PX;
        let px_y = row * cell_stride + ATLAS_GUTTER_PX;
        let (hx, hy) = kind.hotspot_norm();
        slots[idx] = CursorAtlasSlot {
            kind,
            px_x,
            px_y,
            size_px: bucket_px,
            uv_x: px_x as f32 * inv_w,
            uv_y: px_y as f32 * inv_h,
            uv_w: bucket_px as f32 * inv_w,
            uv_h: bucket_px as f32 * inv_h,
            hotspot_norm_x: hx,
            hotspot_norm_y: hy,
        };
    }

    slots
}

pub fn fnv1a_hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn rasterize_single_cursor(kind: VectorCursorKind, size_px: u32) -> Result<Vec<u8>, String> {
    let dim = size_px.clamp(1, 512);
    let opts = usvg::Options::default();
    let tree = usvg::Tree::from_str(kind.svg_source(), &opts)
        .map_err(|e| format!("usvg parse failed for {}: {e}", kind.name()))?;
    let mut pixmap = tiny_skia::Pixmap::new(dim, dim)
        .ok_or_else(|| format!("failed to allocate {dim}x{dim} cursor pixmap"))?;
    let tree_size = tree.size();
    let sx = dim as f32 / tree_size.width().max(1.0);
    let sy = dim as f32 / tree_size.height().max(1.0);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap.take())
}

pub fn rasterize_cursor_atlas(requested_px: u32) -> Result<VectorCursorAtlas, String> {
    let bucket_px = select_cursor_bucket_px(requested_px as f32);
    let (width, height) = atlas_dimensions_for_bucket(bucket_px);
    let slots = compute_atlas_slots(bucket_px);
    let mut rgba_premul = vec![0u8; (width as usize) * (height as usize) * 4];

    for slot in &slots {
        let glyph = rasterize_single_cursor(slot.kind, bucket_px)?;
        let row_bytes = (bucket_px as usize) * 4;
        for y in 0..bucket_px {
            let src_off = (y as usize) * row_bytes;
            let dst_off = (((slot.px_y + y) * width + slot.px_x) as usize) * 4;
            rgba_premul[dst_off..dst_off + row_bytes]
                .copy_from_slice(&glyph[src_off..src_off + row_bytes]);
        }
    }

    let bit_hash = fnv1a_hash_bytes(&rgba_premul);
    Ok(VectorCursorAtlas {
        bucket_px,
        width,
        height,
        rgba_premul,
        slots,
        bit_hash,
    })
}

#[cfg(target_arch = "wasm32")]
mod wasm_ffi {
    use super::*;

    #[no_mangle]
    pub extern "C" fn wasm_alloc_u8(len: usize) -> *mut u8 {
        let mut buf = Vec::<u8>::with_capacity(len.max(1));
        let ptr = buf.as_mut_ptr();
        std::mem::forget(buf);
        ptr
    }

    #[no_mangle]
    pub unsafe extern "C" fn wasm_free_u8(ptr: *mut u8, len: usize) {
        if ptr.is_null() {
            return;
        }
        let _ = Vec::from_raw_parts(ptr, 0, len.max(1));
    }

    #[no_mangle]
    pub extern "C" fn wasm_cursor_bucket_px(effective_px: f32) -> u32 {
        select_cursor_bucket_px(effective_px)
    }

    #[no_mangle]
    pub extern "C" fn wasm_cursor_atlas_width(requested_px: u32) -> u32 {
        let b = select_cursor_bucket_px(requested_px as f32);
        atlas_dimensions_for_bucket(b).0
    }

    #[no_mangle]
    pub extern "C" fn wasm_cursor_atlas_height(requested_px: u32) -> u32 {
        let b = select_cursor_bucket_px(requested_px as f32);
        atlas_dimensions_for_bucket(b).1
    }

    #[no_mangle]
    pub unsafe extern "C" fn wasm_rasterize_cursor_atlas(
        requested_px: u32,
        out_rgba_ptr: *mut u8,
        out_rgba_len: usize,
    ) -> u64 {
        if out_rgba_ptr.is_null() {
            return 0;
        }
        let Ok(atlas) = rasterize_cursor_atlas(requested_px) else {
            return 0;
        };
        if out_rgba_len < atlas.rgba_premul.len() {
            return 0;
        }
        let dst = std::slice::from_raw_parts_mut(out_rgba_ptr, atlas.rgba_premul.len());
        dst.copy_from_slice(&atlas.rgba_premul);
        atlas.bit_hash
    }
}
