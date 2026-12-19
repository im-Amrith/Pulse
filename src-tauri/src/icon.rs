//! Draws Pulse's icon (a glowing ring with a dot) at runtime, as RGBA pixels or a PNG.

pub fn icon_rgba(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let s = size as f64;
    let c = (s - 1.0) / 2.0;
    let (ring_r, ring_w, dot_r) = (s * 0.38, s * 0.09, s * 0.14);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f64 - c).powi(2) + (y as f64 - c).powi(2)).sqrt();
            let ring = (1.0 - (d - ring_r).abs() / ring_w).max(0.0);
            let dot = (dot_r - d + 0.5).clamp(0.0, 1.0);
            let a = ring.max(dot).min(1.0);
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], (a * 255.0).round() as u8]);
        }
    }
    out
}

pub fn icon_png(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    encode_png(size, size, &icon_rgba(size, rgb))
}

pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        writer.write_image_data(rgba).expect("png data");
    }
    buf
}

pub const PURPLE: [u8; 3] = [124, 92, 255];

#[cfg(test)]
mod tests {
    #[test]
    fn draws_a_png() {
        let png = super::icon_png(32, super::PURPLE);
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let px = super::icon_rgba(32, super::PURPLE);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "corner is transparent");
        assert_eq!(px[(16 * 32 + 16) * 4 + 3], 255, "centre dot is solid");
    }
}
