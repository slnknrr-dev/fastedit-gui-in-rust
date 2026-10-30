// SPDX-License-Identifier: AGPL-3.0-or-later
// The fast icon, drawn in code: a sea-wave square with a white "f".
// Shared by the build scripts (the .ico resource) and the app (window icons).

/// Straight (not premultiplied) BGRA pixels, top row first.
pub fn icon_bgra(size: u32) -> Vec<u8> {
    const SS: u32 = 4; // supersampling per axis
    let s = size as f32;
    let inside = |x: f32, y: f32, r: (f32, f32, f32, f32)| {
        x >= r.0 * s && x < r.2 * s && y >= r.1 * s && y < r.3 * s
    };
    // "f": stem, top bar, middle bar (fractions of the size)
    let glyph = [
        (0.30, 0.17, 0.44, 0.83),
        (0.30, 0.17, 0.72, 0.31),
        (0.30, 0.45, 0.62, 0.58),
    ];
    let border = (s / 32.0).max(1.0);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (mut white, mut edge) = (0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    if glyph.iter().any(|&r| inside(x, y, r)) {
                        white += 1;
                    } else if x < border || y < border || x >= s - border || y >= s - border {
                        edge += 1;
                    }
                }
            }
            let n = (SS * SS) as f32;
            let (w, e) = (white as f32 / n, edge as f32 / n);
            let base = (0x00u8, 0x8bu8, 0x8bu8); // #008b8b
            let dark = (0x00u8, 0x6bu8, 0x6bu8);
            let mix = |a: u8, b: u8, c: u8| {
                let bg = a as f32 * (1.0 - e) + b as f32 * e;
                (bg * (1.0 - w) + c as f32 * w).round() as u8
            };
            let r = mix(base.0, dark.0, 0xff);
            let g = mix(base.1, dark.1, 0xff);
            let b = mix(base.2, dark.2, 0xff);
            out.extend_from_slice(&[b, g, r, 0xff]);
        }
    }
    out
}

/// A complete .ico file with 32-bit BMP images of the given sizes.
pub fn ico_file(sizes: &[u32]) -> Vec<u8> {
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &s in sizes {
        let px = icon_bgra(s);
        let mut img = Vec::new();
        // BITMAPINFOHEADER: height covers the XOR image and the AND mask.
        img.extend_from_slice(&40u32.to_le_bytes());
        img.extend_from_slice(&(s as i32).to_le_bytes());
        img.extend_from_slice(&((s * 2) as i32).to_le_bytes());
        img.extend_from_slice(&1u16.to_le_bytes());
        img.extend_from_slice(&32u16.to_le_bytes());
        img.extend_from_slice(&[0u8; 24]);
        for row in (0..s).rev() {
            let start = (row * s * 4) as usize;
            img.extend_from_slice(&px[start..start + (s * 4) as usize]);
        }
        let mask_row = s.div_ceil(32) * 4;
        img.extend(std::iter::repeat_n(0u8, (mask_row * s) as usize));
        images.push(img);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (i, &s) in sizes.iter().enumerate() {
        let d = if s >= 256 { 0 } else { s as u8 };
        out.extend_from_slice(&[d, d, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += images[i].len() as u32;
    }
    for img in images {
        out.extend_from_slice(&img);
    }
    out
}
