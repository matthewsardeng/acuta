use render::cursor_atlas::{rasterize_cursor_atlas, CURSOR_BUCKET_SIZES};

fn main() {
    print!("[");
    for (i, &bucket_px) in CURSOR_BUCKET_SIZES.iter().enumerate() {
        let atlas = rasterize_cursor_atlas(bucket_px).expect("rasterize native resvg cursor atlas");
        if i > 0 {
            print!(",");
        }
        print!(
            "{{\"bucket_px\":{},\"width\":{},\"height\":{},\"byte_len\":{},\"bit_hash_hex\":\"0x{:016x}\"}}",
            atlas.bucket_px,
            atlas.width,
            atlas.height,
            atlas.rgba_premul.len(),
            atlas.bit_hash,
        );
    }
    println!("]");
}
