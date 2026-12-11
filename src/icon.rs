use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

pub fn coverage(size: i32) -> Vec<u8> {
    let s = size as f32;
    let k = s / 16.0;
    let stroke = k.round().max(1.0);
    let outer = (6.0 * k).round();
    let inner = outer - stroke;
    let c = s / 2.0;
    let (dx, dy, dr) = (9.75 * k, 6.5 * k, 1.5 * k);
    const N: usize = 8;
    let mut out = vec![0u8; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    let d = ((x - c).powi(2) + (y - c).powi(2)).sqrt();
                    let dot = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt();
                    if (inner..=outer).contains(&d) || dot <= dr {
                        hits += 1;
                    }
                }
            }
            out[(py * size + px) as usize] = (hits * 255 / (N * N)) as u8;
        }
    }
    out
}

pub fn tray_icon(size: i32) -> HICON {
    let alpha = coverage(size);
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, alpha.len());
        for (p, a) in px.iter_mut().zip(&alpha) {
            *p = (u32::from(*a) << 24) | 0x00ff_ffff;
        }
        let mask_bits = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr().cast()));
        let info = ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}
