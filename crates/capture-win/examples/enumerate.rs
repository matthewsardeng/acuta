use capture_win::{enumerate_displays, enumerate_windows_with_thumbnails};

fn main() {
    match enumerate_displays() {
        Ok(displays) => {
            println!("Displays ({}):", displays.len());
            for d in &displays {
                let supported: Vec<String> = d
                    .supported_hz
                    .iter()
                    .map(|r| format!("{r} ({}/{})", r.num, r.den))
                    .collect();
                println!(
                    "  [{}] \"{}\" primary={} bounds={}x{}@({},{}) dpi={} ({:.2}x) current={} ({}/{}) luid=({:#x},{:#x})",
                    d.id,
                    d.friendly_name,
                    d.is_primary,
                    d.bounds_px.width,
                    d.bounds_px.height,
                    d.bounds_px.x,
                    d.bounds_px.y,
                    d.dpi,
                    d.dpi_scale,
                    d.refresh_hz,
                    d.refresh_hz.num,
                    d.refresh_hz.den,
                    d.adapter_luid.0,
                    d.adapter_luid.1,
                );
                println!("    supported_hz: [{}]", supported.join(", "));
            }
        }
        Err(err) => eprintln!("enumerate_displays error: {err}"),
    }

    match enumerate_windows_with_thumbnails(320, 180) {
        Ok(windows) => {
            println!("\nCapturable Windows ({}):", windows.len());
            for w in &windows {
                let thumb = w
                    .thumbnail
                    .as_ref()
                    .map(|t| format!("{}x{} ({} B)", t.width, t.height, t.rgba.len()))
                    .unwrap_or_else(|| "none".to_string());
                println!(
                    "  hwnd={:#x} pid={} proc=\"{}\" mon={} bounds={}x{}@({},{}) thumb={} title=\"{}\"",
                    w.hwnd,
                    w.pid,
                    w.process_name,
                    w.monitor_id.as_deref().unwrap_or("?"),
                    w.bounds_px.width,
                    w.bounds_px.height,
                    w.bounds_px.x,
                    w.bounds_px.y,
                    thumb,
                    w.title,
                );
            }
        }
        Err(err) => eprintln!("enumerate_windows error: {err}"),
    }
}
