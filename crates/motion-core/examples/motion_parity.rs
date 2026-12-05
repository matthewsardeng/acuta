use motion_core::{bake_cursor_motion, cursor_tracks_bit_hash, generate_fuzz_case};

fn main() {
    let mut entries = Vec::with_capacity(32);
    for seed in 1..=32u32 {
        let c = generate_fuzz_case(seed);
        let tracks = bake_cursor_motion(
            &c.move_t_us,
            &c.move_x,
            &c.move_y,
            &c.gap_start_us,
            &c.gap_end_us,
            &c.click_t_us,
            &c.click_x,
            &c.click_y,
            c.duration_ms,
            c.cfg,
        );
        let hash = cursor_tracks_bit_hash(&tracks);
        entries.push(format!(
            "{{\"seed\":{seed},\"duration_ms\":{},\"bit_hash_hex\":\"0x{hash:016x}\"}}",
            c.duration_ms
        ));
    }
    println!("[{}]", entries.join(","));
}
