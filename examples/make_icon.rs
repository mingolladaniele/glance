//! Writes resources/glance.ico: the tray glyph, white, on a dark disc so it reads on light and dark Start.
//! Run with `cargo run --example make_icon` after changing the glyph in src/icon.rs.

#[allow(dead_code)]
#[path = "../src/icon.rs"]
mod icon;

const SIZES: [i32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
const DISC: u32 = 0x1c1c1c;
const SAMPLES: usize = 8;

fn disc(size: i32) -> Vec<u8> {
    let c = size as f32 / 2.0;
    let r = c - size as f32 / 32.0;
    let mut out = vec![0u8; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let x = px as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if (x - c).powi(2) + (y - c).powi(2) <= r * r {
                        hits += 1;
                    }
                }
            }
            out[(py * size + px) as usize] = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
        }
    }
    out
}

fn bgra(size: i32) -> Vec<u8> {
    let glyph = icon::coverage(size);
    let back = disc(size);
    let mut out = Vec::with_capacity(glyph.len() * 4);
    for (g, b) in glyph.iter().zip(&back) {
        let (g, b) = (f32::from(*g) / 255.0, f32::from(*b) / 255.0);
        let a = g + b * (1.0 - g);
        let channel = |dark: u32| -> u8 {
            if a <= 0.0 {
                return 0;
            }
            ((255.0 * g + dark as f32 * b * (1.0 - g)) / a).round() as u8
        };
        out.extend_from_slice(&[
            channel(DISC & 0xff),
            channel((DISC >> 8) & 0xff),
            channel((DISC >> 16) & 0xff),
            (a * 255.0).round() as u8,
        ]);
    }
    out
}

fn dib(size: i32) -> Vec<u8> {
    let px = bgra(size);
    let row = (size * 4) as usize;
    let mask_row = ((size + 31) / 32 * 4) as usize;
    let mut out = Vec::new();
    for v in [40u32, size as u32, (size * 2) as u32] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]);
    for y in (0..size as usize).rev() {
        out.extend_from_slice(&px[y * row..(y + 1) * row]);
    }
    out.extend(std::iter::repeat_n(0u8, mask_row * size as usize));
    out
}

fn main() {
    let images: Vec<Vec<u8>> = SIZES.iter().map(|s| dib(*s)).collect();
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len() as u32;
    for (s, img) in SIZES.iter().zip(&images) {
        let dim = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[dim, dim, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in &images {
        ico.extend_from_slice(img);
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/glance.ico");
    std::fs::create_dir_all(path.parent().expect("resources dir")).expect("create resources");
    std::fs::write(&path, ico).expect("write icon");
    println!("wrote {}", path.display());
}
