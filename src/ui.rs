use windows::core::{w, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_HIT_TEST_METRICS,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

use crate::data::{CalInfo, duration, hm, weekday, Store};
use crate::events::{CalEvent, EventStore};
use crate::week_drag;

#[path = "week.rs"]
pub mod week;

pub type Rf = D2D_RECT_F;

pub const WIDTH: f32 = 360.0;
pub const MAX_H: f32 = 640.0;
pub const HEAD_H: f32 = 42.0;
const RIGHT: f32 = 344.0;

pub type Color = [f32; 4];

pub const fn white(a: f32) -> Color {
    [1.0, 1.0, 1.0, a]
}

pub fn rgb(hex: u32, a: f32) -> Color {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
        a,
    ]
}

pub const TEXT: Color = white(1.0);
pub const TEXT2: Color = white(0.79);
pub const TEXT3: Color = white(0.54);
pub const TEXT4: Color = white(0.36);
pub const STROKE: Color = white(0.08);
pub const HOVER: Color = white(0.07);
pub const PRESS: Color = white(0.10);
const TINT: Color = [53.0 / 255.0, 53.0 / 255.0, 54.0 / 255.0, 1.0];
pub const NOW: u32 = 0xff8a80;
pub const ACCENT: u32 = 0x60cdff;

fn priority_color(p: u8, a: f32) -> Color {
    match p {
        1 => rgb(0xff7066, a),
        2 => rgb(0xffa159, a),
        3 => rgb(0x5297ff, a),
        _ => white(0.5 * a),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Prev,
    Next,
    Today,
    ModeDay,
    ModeWeek,
    WeekDay(i32),
    Event(usize),
    Join(usize),
    Task(usize),
    Check(usize),
    Add,
    AddEvent,
    Mail(usize),
    Reply(usize),
    Archive(usize),
    Open(usize),
    MailBack,
    MailGmail,
    MailLink(usize),
    WeekPrompt(u8),
}

#[derive(Clone, Copy)]
pub enum Font {
    Day,
    Sec,
    Small,
    SmallBold,
    Body,
    BodyBold,
    Sub,
    Tiny,
    Micro,
    WeekdayBold,
    EventTitle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ViewMode {
    #[default]
    Day,
    Week,
}

#[derive(Clone, Copy)]
pub enum Ic {
    Prev,
    Next,
    Plus,
    Check,
    Reply,
    Archive,
    Open,
    Down,
    Tick,
}

const ICONS: [(&str, f32); 9] = [
    ("M8.5 3L4.5 7l4 4", 1.4),
    ("M5.5 3l4 4-4 4", 1.4),
    ("M7 2v10M2 7h10", 1.5),
    ("M2 5.2l2 2 4-4.4", 1.8),
    ("M6 4L2.5 7.5 6 11M2.5 7.5h7a4 4 0 014 4V13", 1.4),
    ("M3 2.75h10a1 1 0 011 1v1a1 1 0 01-1 1H3a1 1 0 01-1-1v-1a1 1 0 011-1zM3 5.75v6.5a1 1 0 001 1h8a1 1 0 001-1v-6.5M6.5 8.5h3", 1.4),
    ("M9 2.5h4.5V7M13.5 2.5L7.5 8.5M11.5 9.5v3a1 1 0 01-1 1h-7a1 1 0 01-1-1v-7a1 1 0 011-1h3", 1.4),
    ("M3 5.5l4 4 4-4", 1.3),
    ("M2.5 7.2l3 3 6-6.4", 1.3),
];

pub enum Prim {
    Fill(D2D_RECT_F, f32, Color),
    Stroke(D2D_RECT_F, f32, Color),
    Para(D2D_RECT_F, String, Font, Color),
    Text {
        r: D2D_RECT_F,
        s: String,
        f: Font,
        c: Color,
        right: bool,
        strike: bool,
    },
    Icon(Ic, f32, f32, Color),
    Circle(f32, f32, f32, Option<Color>, Option<Color>),
    Line(f32, f32, f32, Color),
    Clip(bool),
    PushClip(D2D_RECT_F),
    PopClip,
}

pub fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn d2d_color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}

pub struct Gfx {
    factory: ID2D1Factory,
    dw: IDWriteFactory,
    fonts: Vec<IDWriteTextFormat>,
    icons: Vec<ID2D1PathGeometry>,
    stroke: ID2D1StrokeStyle,
    rt: Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)>,
    gpu: bool,
    pub tint: Color,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let specs: [(f32, DWRITE_FONT_WEIGHT); 11] = [
                (14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                (12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                (12.0, DWRITE_FONT_WEIGHT_NORMAL),
                (12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                (14.0, DWRITE_FONT_WEIGHT_NORMAL),
                (14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                (13.0, DWRITE_FONT_WEIGHT_NORMAL),
                (11.0, DWRITE_FONT_WEIGHT_NORMAL),
                (10.0, DWRITE_FONT_WEIGHT_NORMAL),
                (13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
                (12.0, DWRITE_FONT_WEIGHT_MEDIUM),
            ];
            let mut fonts = Vec::new();
            for (size, weight) in specs {
                let f = dw.CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let sign = dw.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    },
                    &sign,
                )?;
                fonts.push(f);
            }
            let mut icons = Vec::new();
            for (d, _) in ICONS {
                icons.push(path_geometry(&factory, d)?);
            }
            let stroke = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            Ok(Self {
                factory,
                dw,
                fonts,
                icons,
                stroke,
                rt: None,
                gpu: std::env::var_os("GLANCE_GPU").is_some(),
                tint: TINT,
            })
        }
    }

    fn wrapped(
        &self,
        f: Font,
        s: &str,
        width: f32,
    ) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout> {
        unsafe {
            let l = self
                .dw
                .CreateTextLayout(&wide(s), &self.fonts[f as usize], width, 10000.0)
                .ok()?;
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            Some(l)
        }
    }

    pub fn para_height(&self, f: Font, s: &str, width: f32) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Some(l) = self.wrapped(f, if s.is_empty() { " " } else { s }, width) {
            unsafe {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.height
    }

    pub fn para_end(&self, f: Font, s: &str, width: f32) -> (f32, f32, f32) {
        let mut out = (0.0, 0.0, 0.0);
        if let Some(l) = self.wrapped(f, s, width) {
            let (mut x, mut y) = (0.0f32, 0.0f32);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            let n = wide(s).len() as u32;
            unsafe {
                if l.HitTestTextPosition(n, false, &mut x, &mut y, &mut m)
                    .is_ok()
                {
                    out = (x, y, m.height);
                }
            }
        }
        out
    }

    pub fn measure(&self, f: Font, s: &str) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if let Ok(l) =
                self.dw
                    .CreateTextLayout(&wide(s), &self.fonts[f as usize], 10000.0, 100.0)
            {
                let _ = l.GetMetrics(&mut m);
            }
        }
        m.widthIncludingTrailingWhitespace
    }

    fn target(&mut self, hwnd: HWND, size: D2D_SIZE_U, dpi: f32) -> Result<()> {
        unsafe {
            if let Some((rt, _)) = &self.rt {
                rt.SetDpi(dpi, dpi);
                if rt.GetPixelSize() != size {
                    rt.Resize(&size)?;
                }
                return Ok(());
            }
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: if self.gpu {
                    D2D1_RENDER_TARGET_TYPE_DEFAULT
                } else {
                    D2D1_RENDER_TARGET_TYPE_SOFTWARE
                },
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: size,
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            let rt = self.factory.CreateHwndRenderTarget(&props, &hprops)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&d2d_color(TEXT), None)?;
            self.rt = Some((rt, brush));
            Ok(())
        }
    }

    pub fn draw(
        &mut self,
        hwnd: HWND,
        prims: &[Prim],
        clip: D2D_RECT_F,
        size: D2D_SIZE_U,
        dpi: f32,
    ) -> Result<()> {
        self.target(hwnd, size, dpi)?;
        let Some((rt, brush)) = &self.rt else {
            return Ok(());
        };
        let r = unsafe { self.paint(rt, brush, prims, clip) };
        if r.is_err() {
            self.rt = None;
        }
        r
    }

    #[cfg(debug_assertions)]
    #[allow(dead_code)]
    pub fn render_to_bmp(
        &mut self,
        prims: &[Prim],
        clip: D2D_RECT_F,
        size: D2D_SIZE_U,
        dpi: f32,
        path: &str,
    ) -> Result<()> {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
        };
        unsafe {
            let (w, h) = (size.width as i32, size.height as i32);
            let memdc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    biSizeImage: (w * h * 4) as u32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbmp: HBITMAP = CreateDIBSection(
                Some(memdc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )?;
            SelectObject(memdc, HGDIOBJ(hbmp.0));
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = self.factory.CreateDCRenderTarget(&props)?;
            let rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            rt.BindDC(HDC(memdc.0), &rc)?;
            rt.SetDpi(dpi, dpi);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&d2d_color(TEXT), None)?;
            let r = self.paint(&rt, &brush, prims, clip);
            drop(brush);
            drop(rt);
            r?;
            let pixels = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let mut out = Vec::with_capacity(54 + pixels.len());
            out.extend_from_slice(b"BM");
            out.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&54u32.to_le_bytes());
            out.extend_from_slice(&40u32.to_le_bytes());
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&(-h).to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&32u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
            out.extend_from_slice(&2835i32.to_le_bytes());
            out.extend_from_slice(&2835i32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(pixels);
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            let _ = DeleteDC(memdc);
            std::fs::write(path, out).map_err(windows::core::Error::from)?;
            Ok(())
        }
    }

    unsafe fn paint(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        prims: &[Prim],
        clip: D2D_RECT_F,
    ) -> Result<()> {
        rt.BeginDraw();
        rt.SetTransform(&Matrix3x2::identity());
        rt.Clear(Some(&d2d_color(self.tint)));
        for p in prims {
            match p {
                Prim::Stroke(r, rad, c) => {
                    brush.SetColor(&d2d_color(*c));
                    let r = rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5);
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: r,
                            radiusX: *rad,
                            radiusY: *rad,
                        },
                        brush,
                        1.0,
                        None,
                    );
                }
                Prim::Para(r, s, f, c) => {
                    if let Some(l) = self.wrapped(*f, s, r.right - r.left) {
                        brush.SetColor(&d2d_color(*c));
                        rt.DrawTextLayout(
                            Vector2 {
                                X: r.left,
                                Y: r.top,
                            },
                            &l,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
                Prim::Fill(r, rad, c) => {
                    brush.SetColor(&d2d_color(*c));
                    if *rad > 0.0 {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: *r,
                                radiusX: *rad,
                                radiusY: *rad,
                            },
                            brush,
                        );
                    } else {
                        rt.FillRectangle(r, brush);
                    }
                }
                Prim::Text {
                    r,
                    s,
                    f,
                    c,
                    right,
                    strike,
                } => {
                    brush.SetColor(&d2d_color(*c));
                    let fmt = &self.fonts[*f as usize];
                    fmt.SetTextAlignment(if *right {
                        DWRITE_TEXT_ALIGNMENT_TRAILING
                    } else {
                        DWRITE_TEXT_ALIGNMENT_LEADING
                    })?;
                    let text = wide(s);
                    if *strike {
                        let l = self.dw.CreateTextLayout(
                            &text,
                            fmt,
                            r.right - r.left,
                            r.bottom - r.top,
                        )?;
                        l.SetStrikethrough(
                            true,
                            DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: text.len() as u32,
                            },
                        )?;
                        rt.DrawTextLayout(
                            Vector2 {
                                X: r.left,
                                Y: r.top,
                            },
                            &l,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    } else {
                        rt.DrawText(
                            &text,
                            fmt,
                            r,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                Prim::Icon(ic, x, y, c) => {
                    brush.SetColor(&d2d_color(*c));
                    rt.SetTransform(&Matrix3x2::translation(*x, *y));
                    rt.DrawGeometry(
                        &self.icons[*ic as usize],
                        brush,
                        ICONS[*ic as usize].1,
                        &self.stroke,
                    );
                    rt.SetTransform(&Matrix3x2::identity());
                }
                Prim::Circle(cx, cy, rad, fill, stroke) => {
                    let e = D2D1_ELLIPSE {
                        point: Vector2 { X: *cx, Y: *cy },
                        radiusX: *rad,
                        radiusY: *rad,
                    };
                    if let Some(c) = fill {
                        brush.SetColor(&d2d_color(*c));
                        rt.FillEllipse(&e, brush);
                    }
                    if let Some(c) = stroke {
                        brush.SetColor(&d2d_color(*c));
                        rt.DrawEllipse(&e, brush, 1.5, None);
                    }
                }
                Prim::Line(x0, x1, y, c) => {
                    brush.SetColor(&d2d_color(*c));
                    rt.FillRectangle(&rect(*x0, *y, *x1, *y + 1.0), brush);
                }
                Prim::Clip(on) => {
                    if *on {
                        rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    } else {
                        rt.PopAxisAlignedClip();
                    }
                }
                Prim::PushClip(r) => {
                    rt.PushAxisAlignedClip(r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                }
                Prim::PopClip => {
                    rt.PopAxisAlignedClip();
                }
            }
        }
        rt.EndDraw(None, None)
    }
}

unsafe fn path_geometry(factory: &ID2D1Factory, d: &str) -> Result<ID2D1PathGeometry> {
    let geo = factory.CreatePathGeometry()?;
    let sink = geo.Open()?;
    let s = d.as_bytes();
    let mut i = 0;
    let skip = |i: &mut usize| {
        while *i < s.len() && (s[*i] == b' ' || s[*i] == b',') {
            *i += 1;
        }
    };
    let num = |i: &mut usize| -> f32 {
        skip(i);
        let start = *i;
        if *i < s.len() && (s[*i] == b'-' || s[*i] == b'+') {
            *i += 1;
        }
        let mut dot = false;
        while *i < s.len() && (s[*i].is_ascii_digit() || (s[*i] == b'.' && !dot)) {
            dot |= s[*i] == b'.';
            *i += 1;
        }
        d[start..*i].parse().unwrap_or(0.0)
    };
    let flag = |i: &mut usize| -> bool {
        skip(i);
        *i += 1;
        s[*i - 1] == b'1'
    };
    let (mut cx, mut cy, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut open = false;
    let mut cmd = b'M';
    loop {
        skip(&mut i);
        if i >= s.len() {
            break;
        }
        if s[i].is_ascii_alphabetic() {
            cmd = s[i];
            i += 1;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                cx = ox + num(&mut i);
                cy = oy + num(&mut i);
                (sx, sy) = (cx, cy);
                sink.BeginFigure(Vector2 { X: cx, Y: cy }, D2D1_FIGURE_BEGIN_HOLLOW);
                open = true;
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                cx = ox + num(&mut i);
                cy = oy + num(&mut i);
                sink.AddLine(Vector2 { X: cx, Y: cy });
            }
            b'H' => {
                cx = ox + num(&mut i);
                sink.AddLine(Vector2 { X: cx, Y: cy });
            }
            b'V' => {
                cy = oy + num(&mut i);
                sink.AddLine(Vector2 { X: cx, Y: cy });
            }
            b'A' => {
                let (rx, ry, rot) = (num(&mut i), num(&mut i), num(&mut i));
                let (large, sweep) = (flag(&mut i), flag(&mut i));
                cx = ox + num(&mut i);
                cy = oy + num(&mut i);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: Vector2 { X: cx, Y: cy },
                    size: D2D_SIZE_F {
                        width: rx,
                        height: ry,
                    },
                    rotationAngle: rot,
                    sweepDirection: if sweep {
                        D2D1_SWEEP_DIRECTION_CLOCKWISE
                    } else {
                        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                    },
                    arcSize: if large {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
            }
            b'Z' => {
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                open = false;
                (cx, cy) = (sx, sy);
            }
            _ => break,
        }
    }
    if open {
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
    }
    sink.Close()?;
    Ok(geo)
}

#[derive(Clone, PartialEq, Debug)]
pub enum Sel {
    Add,
    Event(i32, usize, Option<String>),
}

#[derive(Default)]
pub struct Panel {
    pub sel: Option<Sel>,
    pub mode: ViewMode,
    pub mock: bool,
    pub events: EventStore,
    pub live_meta: std::collections::HashMap<String, crate::data::EventMeta>,
    pub live_busy: bool,
    pub week_scroll: f32,
    pub week_geom: week::WeekGeom,
    pub week_boxes: Vec<week::WeekBox>,
    pub week_overlay: Option<week_drag::Overlay>,
    pub week_cursor: week::Cursor,
    pub week_ui: crate::week_actions::State,
    pub store: Store,
    pub today: i32,
    pub now: u32,
    pub day: i32,
    pub mouse: Option<(f32, f32)>,
    pub input: String,
    pub focus: bool,
    pub scroll: f32,
    pub fading: Vec<(i32, usize)>,
    pub height: f32,
    pub limit: Option<f32>,
    pub event_rows: Vec<D2D_RECT_F>,
    pub add_row: Option<D2D_RECT_F>,
    pub mail_rows: Vec<D2D_RECT_F>,
    pub mail_sel: Option<usize>,
    pub mail_error: Option<String>,
    pub mail_view: Option<MailOpen>,
    content_h: f32,
    prims: Vec<Prim>,
    hits: Vec<(D2D_RECT_F, Hit, bool)>,
    in_content: bool,
}

/// The opened message inside the panel: subject, sender, date, body and links.
#[derive(Clone, Default)]
pub struct MailOpen {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub body: String,
    pub link: String,
    pub loading: bool,
    pub error: Option<String>,
}

pub fn urls_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let t = word.trim_matches(|c: char| "()[]<>{}\"'`".contains(c));
        let Some(p) = t.find("https://").or_else(|| t.find("http://")) else {
            continue;
        };
        let u = t[p..].trim_end_matches(|c: char| ".,;:!?\"'>])".contains(c));
        if u.len() < 12 || !u.contains('.') {
            continue;
        }
        if !out.iter().any(|x| x == u) {
            out.push(u.to_string());
        }
        if out.len() == 5 {
            break;
        }
    }
    out
}

fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

impl Panel {
    pub fn scene(&self) -> (&[Prim], D2D_RECT_F) {
        (&self.prims, rect(0.0, HEAD_H, self.width(), self.height))
    }

    pub fn push_prim(&mut self, p: Prim) {
        self.prims.push(p);
    }

    pub fn width(&self) -> f32 {
        match self.mode {
            ViewMode::Day => WIDTH,
            ViewMode::Week => week::WEEK_W,
        }
    }

    pub fn calendars(&self) -> Vec<CalInfo> {
        if self.mock {
            crate::mock::calendars()
        } else {
            self.store.calendars()
        }
    }

    pub fn scroll_week(&mut self, dy: f32) {
        let max = self.max_scroll();
        self.week_scroll = (self.week_scroll + dy).clamp(0.0, max);
    }

    fn selected(&self, i: usize, id: Option<&str>) -> bool {
        match &self.sel {
            Some(Sel::Event(d, idx, sid)) => {
                *d == self.day
                    && match (sid.as_deref(), id) {
                        (Some(a), Some(b)) => a == b,
                        _ => *idx == i,
                    }
            }
            _ => false,
        }
    }

    pub fn hits_at(&self, pos: Option<(f32, f32)>) -> Vec<Hit> {
        let Some((x, y)) = pos else {
            return Vec::new();
        };
        self.hits
            .iter()
            .filter(|(r, _, content)| inside(r, x, y) && (!content || y >= HEAD_H))
            .map(|(_, h, _)| *h)
            .collect()
    }

    pub fn max_scroll(&self) -> f32 {
        if self.mode == ViewMode::Week {
            return (week::CONTENT_H - self.week_geom.vp_h).max(0.0);
        }
        (self.content_h - (self.max_h() - HEAD_H)).max(0.0)
    }

    pub fn max_h(&self) -> f32 {
        self.limit.unwrap_or(MAX_H).clamp(HEAD_H * 3.0, MAX_H)
    }

    fn hov(&self, r: &D2D_RECT_F) -> bool {
        self.mouse
            .is_some_and(|(x, y)| inside(r, x, y) && (!self.in_content || y >= HEAD_H))
    }

    fn hit(&mut self, r: D2D_RECT_F, h: Hit) {
        self.hits.push((r, h, self.in_content));
    }

    fn text(&mut self, r: D2D_RECT_F, s: impl Into<String>, f: Font, c: Color) {
        self.prims.push(Prim::Text {
            r,
            s: s.into(),
            f,
            c,
            right: false,
            strike: false,
        });
    }

    fn text_right(&mut self, r: D2D_RECT_F, s: impl Into<String>, f: Font, c: Color) {
        self.prims.push(Prim::Text {
            r,
            s: s.into(),
            f,
            c,
            right: true,
            strike: false,
        });
    }

    fn para(&mut self, r: D2D_RECT_F, s: impl Into<String>, f: Font, c: Color) {
        self.prims.push(Prim::Para(r, s.into(), f, c));
    }

    fn icon_button(&mut self, r: D2D_RECT_F, ic: Ic, size: f32, h: Hit, idle: Color, bg: Color) {
        let on = self.hov(&r);
        if on {
            self.prims.push(Prim::Fill(r, 4.0, bg));
        }
        let x = (r.left + r.right - size) / 2.0;
        let y = (r.top + r.bottom - size) / 2.0;
        self.prims
            .push(Prim::Icon(ic, x, y, if on { TEXT } else { idle }));
        self.hit(r, h);
    }

    fn section(&mut self, y: &mut f32, title: &str, first: bool) {
        if !first {
            *y += 8.0;
            self.prims.push(Prim::Line(0.0, WIDTH, *y, STROKE));
        }
        *y += 8.0;
        self.text(
            rect(16.0, *y + 2.0, RIGHT, *y + 18.0),
            title,
            Font::Sec,
            TEXT3,
        );
        *y += 22.0;
    }

    fn empty(&mut self, y: &mut f32, s: &str) {
        self.text(rect(16.0, *y + 6.0, RIGHT, *y + 24.0), s, Font::Sub, TEXT3);
        *y += 30.0;
    }

    fn now_line(&mut self, gfx: &Gfx, y: &mut f32) {
        let cy = *y + 8.5;
        self.prims
            .push(Prim::Circle(19.5, cy, 3.5, Some(rgb(NOW, 1.0)), None));
        let s = hm(self.now);
        let w = gfx.measure(Font::Tiny, &s);
        self.text(
            rect(27.0, *y + 1.0, 27.0 + w + 1.0, *y + 16.0),
            s,
            Font::Tiny,
            rgb(NOW, 1.0),
        );
        self.prims
            .push(Prim::Line(27.0 + w + 8.0, RIGHT, cy - 0.5, rgb(NOW, 0.8)));
        *y += 17.0;
    }

    fn build_mail_view(&mut self, gfx: &Gfx) {
        let Some(v) = self.mail_view.take() else {
            return;
        };
        self.in_content = false;
        let back = rect(4.0, 6.0, 104.0, 36.0);
        let on = self.hov(&back);
        if on {
            self.prims.push(Prim::Fill(back, 4.0, HOVER));
        }
        self.prims.push(Prim::Icon(
            Ic::Prev,
            20.0,
            14.0,
            if on { TEXT } else { TEXT2 },
        ));
        self.text(
            rect(38.0, 6.0, 104.0, 36.0),
            "Back",
            Font::Small,
            if on { TEXT } else { TEXT2 },
        );
        self.hit(back, Hit::MailBack);

        let label = "Open in Gmail";
        let w = gfx.measure(Font::Small, label);
        let gmail = rect(RIGHT - w - 12.0, 6.0, RIGHT, 36.0);
        let on = self.hov(&gmail);
        if on {
            self.prims.push(Prim::Fill(gmail, 4.0, HOVER));
        }
        self.text(
            rect(gmail.left, 6.0, RIGHT, 36.0),
            label,
            Font::Small,
            if on { TEXT } else { TEXT2 },
        );
        self.hit(gmail, Hit::MailGmail);

        self.in_content = true;
        self.prims.push(Prim::Clip(true));
        let width = RIGHT - 16.0;
        let mut y = HEAD_H - self.scroll;
        let sh = gfx.para_height(Font::BodyBold, &v.subject, width);
        self.para(
            rect(16.0, y, RIGHT, y + sh),
            v.subject.clone(),
            Font::BodyBold,
            TEXT,
        );
        y += sh + 8.0;
        if !v.from.is_empty() {
            self.text(
                rect(16.0, y, RIGHT, y + 20.0),
                v.from.clone(),
                Font::Small,
                TEXT2,
            );
            y += 18.0;
        }
        if !v.date.is_empty() {
            self.text(
                rect(16.0, y, RIGHT, y + 18.0),
                v.date.clone(),
                Font::Tiny,
                TEXT3,
            );
            y += 18.0;
        }
        y += 6.0;
        self.prims.push(Prim::Line(16.0, RIGHT, y, STROKE));
        y += 12.0;
        if v.loading {
            self.empty(&mut y, "Loading message…");
        } else if let Some(err) = &v.error {
            self.empty(&mut y, err);
        } else {
            let body = if v.body.trim().is_empty() {
                "(no text body)".to_string()
            } else {
                v.body.clone()
            };
            let bh = gfx.para_height(Font::Body, &body, width);
            self.para(
                rect(16.0, y, RIGHT, y + bh),
                body.clone(),
                Font::Body,
                TEXT2,
            );
            y += bh + 14.0;
            let links = urls_in(&body);
            if !links.is_empty() {
                self.section(&mut y, "Links", false);
                for (k, link) in links.iter().enumerate() {
                    let row = rect(4.0, y, 356.0, y + 28.0);
                    if self.hov(&row) {
                        self.prims.push(Prim::Fill(row, 4.0, HOVER));
                    }
                    self.prims.push(Prim::Icon(Ic::Open, 16.0, y + 7.0, TEXT3));
                    let mut shown = link.clone();
                    while gfx.measure(Font::Sub, &shown) > RIGHT - 46.0 && shown.chars().count() > 4
                    {
                        shown.pop();
                    }
                    if shown != *link {
                        shown.push('…');
                    }
                    self.text(
                        rect(40.0, y + 4.0, RIGHT, y + 26.0),
                        shown,
                        Font::Sub,
                        rgb(ACCENT, 1.0),
                    );
                    self.hit(row, Hit::MailLink(k));
                    y += 28.0;
                }
            }
        }
        y += 8.0;
        self.prims.push(Prim::Clip(false));
        self.content_h = y + self.scroll - HEAD_H;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        self.height = (HEAD_H + self.content_h)
            .clamp(HEAD_H * 3.0, self.max_h())
            .ceil();
        self.mail_view = Some(v);
    }

    fn tab(&mut self, r: D2D_RECT_F, label: &str, active: bool, h: Hit) {
        let on = self.hov(&r);
        if on {
            self.prims
                .push(Prim::Fill(r, if active { 0.0 } else { 4.0 }, HOVER));
        }
        self.text(
            rect(r.left + 8.0, r.top, r.right - 4.0, r.bottom),
            label,
            if active { Font::SmallBold } else { Font::Small },
            if active { TEXT } else { white(0.733) },
        );
        if active {
            self.prims.push(Prim::Fill(
                rect(r.left, r.bottom - 1.0, r.right, r.bottom),
                0.0,
                rgb(ACCENT, 1.0),
            ));
        }
        self.hit(r, h);
    }

    fn header(&mut self, gfx: &Gfx) {
        let w = self.width();
        let right = w - 8.0;
        let next_r = rect(right - 28.0, 10.0, right, 38.0);
        let tw = gfx.measure(Font::Small, "Today") + 16.0;
        let today_r = rect(next_r.left - tw, 10.0, next_r.left, 38.0);
        let prev_r = rect(today_r.left - 28.0, 10.0, today_r.left, 38.0);
        let nav_end = prev_r.left - 6.0;
        let label_w = |s: &str| {
            gfx.measure(Font::Small, s)
                .max(gfx.measure(Font::SmallBold, s))
                + 16.0
        };
        let ww = label_w("Week").max(28.0);
        let dw = label_w("Day").max(28.0);
        let week_r = rect(nav_end - ww, 10.0, nav_end, 38.0);
        let day_r = rect(week_r.left - dw, 10.0, week_r.left, 38.0);
        let title = match self.mode {
            ViewMode::Day => week::short_day_title(self.day),
            ViewMode::Week => week::week_title(self.day),
        };
        self.text(
            rect(16.0, 10.0, (day_r.left - 8.0).max(20.0), 38.0),
            title,
            Font::Day,
            TEXT,
        );
        if self.mode == ViewMode::Week {
            crate::week_actions::draw_status(self, gfx, day_r.left - 8.0);
        }
        self.tab(day_r, "Day", self.mode == ViewMode::Day, Hit::ModeDay);
        self.tab(week_r, "Week", self.mode == ViewMode::Week, Hit::ModeWeek);
        self.icon_button(prev_r, Ic::Prev, 14.0, Hit::Prev, TEXT3, HOVER);
        let is_today = self.day == self.today;
        if is_today {
            self.text(
                rect(today_r.left + 8.0, today_r.top, today_r.right, today_r.bottom),
                "Today",
                Font::Small,
                TEXT4,
            );
        } else {
            let on = self.hov(&today_r);
            if on {
                self.prims.push(Prim::Fill(today_r, 4.0, HOVER));
            }
            self.text(
                rect(today_r.left + 8.0, today_r.top, today_r.right, today_r.bottom),
                "Today",
                Font::Small,
                if on { TEXT } else { TEXT2 },
            );
            self.hit(today_r, Hit::Today);
        }
        self.icon_button(next_r, Ic::Next, 14.0, Hit::Next, TEXT3, HOVER);
    }

    pub fn build(&mut self, gfx: &Gfx) {
        self.prims.clear();
        self.hits.clear();
        self.event_rows.clear();
        self.add_row = None;
        self.mail_rows.clear();
        self.week_boxes.clear();
        self.in_content = false;
        if self.mode == ViewMode::Week {
            self.build_week(gfx);
            return;
        }
        if self.mail_view.is_some() {
            self.build_mail_view(gfx);
            return;
        }
        let is_today = self.day == self.today;

        self.header(gfx);

        self.in_content = true;
        self.prims.push(Prim::Clip(true));
        let mut y = HEAD_H - self.scroll;
        let day = self.day;
        let day_data = self.store.days.remove(&day).unwrap_or_default();
        let mock_events: Vec<crate::data::Event> = if self.mock {
            self.week_day_events(day)
                .iter()
                .map(CalEvent::to_data)
                .collect()
        } else {
            Vec::new()
        };
        let events: &[crate::data::Event] = if self.mock {
            &mock_events
        } else {
            &day_data.events
        };

        self.section(&mut y, "Calendar", true);
        if let Some(note) = self.store.cal_note(day).map(str::to_string) {
            self.empty(&mut y, &note);
        } else if events.is_empty() {
            self.empty(&mut y, "No events.");
        } else {
            let next_meet = if is_today {
                events.iter().position(|e| e.end > self.now && e.meet.is_some())
            } else {
                None
            };
            let mut line_done = !is_today;
            for (i, e) in events.iter().enumerate() {
                if !line_done && e.start > self.now {
                    self.now_line(gfx, &mut y);
                    line_done = true;
                }
                let past = day < self.today || (is_today && e.end <= self.now);
                let row = rect(4.0, y, 356.0, y + 32.0);
                if self.selected(i, e.meta.as_ref().map(|m| m.id.as_str())) {
                    self.prims.push(Prim::Fill(row, 4.0, PRESS));
                } else if self.hov(&row) {
                    self.prims.push(Prim::Fill(row, 4.0, HOVER));
                }
                self.hit(row, Hit::Event(i));
                self.event_rows.push(row);
                self.text(
                    rect(16.0, y, 66.0, y + 32.0),
                    if e.all_day {
                        "All day".to_string()
                    } else {
                        hm(e.start)
                    },
                    Font::Small,
                    if past { TEXT4 } else { TEXT2 },
                );
                self.prims.push(Prim::Fill(
                    rect(66.0, y + 7.0, 69.0, y + 25.0),
                    1.5,
                    rgb(e.color, if past { 0.35 } else { 1.0 }),
                ));
                let dur = if e.all_day {
                    String::new()
                } else {
                    duration(e.start, e.end)
                };
                let mut right = RIGHT - gfx.measure(Font::Small, &dur);
                self.text_right(
                    rect(right - 4.0, y, RIGHT, y + 32.0),
                    dur,
                    Font::Small,
                    if past { TEXT4 } else { TEXT3 },
                );
                if Some(i) == next_meet {
                    let wj = gfx.measure(Font::SmallBold, "Join");
                    let tx = right - 10.0 - wj;
                    let jr = rect(tx - 6.0, y + 6.0, tx + wj + 6.0, y + 26.0);
                    let on = self.hov(&jr);
                    if on {
                        self.prims.push(Prim::Fill(jr, 3.0, PRESS));
                    }
                    self.text(
                        rect(tx, y, tx + wj + 2.0, y + 32.0),
                        "Join",
                        Font::SmallBold,
                        if on { TEXT } else { TEXT2 },
                    );
                    self.hit(jr, Hit::Join(i));
                    right = tx - 6.0;
                }
                self.text(
                    rect(79.0, y, right - 10.0, y + 32.0),
                    e.title.clone(),
                    Font::Body,
                    if past { TEXT4 } else { TEXT },
                );
                y += 32.0;
            }
            if !line_done {
                self.now_line(gfx, &mut y);
            }
        }
        if self.store.cal_note(day).is_none() {
            let add = rect(4.0, y, 356.0, y + 32.0);
            if self.sel == Some(Sel::Add) {
                self.prims.push(Prim::Fill(add, 4.0, PRESS));
            } else if self.hov(&add) {
                self.prims.push(Prim::Fill(add, 4.0, HOVER));
            }
            self.prims.push(Prim::Icon(Ic::Plus, 18.0, y + 9.0, TEXT3));
            let ph = if is_today {
                "Add event".to_string()
            } else {
                format!("Add event for {}", weekday(day))
            };
            self.text(rect(79.0, y, RIGHT, y + 32.0), ph, Font::Body, TEXT3);
            self.hit(add, Hit::AddEvent);
            self.add_row = Some(add);
            y += 32.0;
        }

        self.section(&mut y, "Tasks", false);
        let task_note = self.store.task_note().map(str::to_string);
        let mut shown = 0;
        for (i, t) in day_data.tasks.iter().enumerate() {
            if task_note.is_some() {
                break;
            }
            if is_today && t.done && !self.fading.contains(&(day, i)) {
                continue;
            }
            shown += 1;
            let row = rect(4.0, y, 356.0, y + 32.0);
            if self.hov(&row) {
                self.prims.push(Prim::Fill(row, 4.0, HOVER));
            }
            self.hit(row, Hit::Task(i));
            let check = rect(14.0, y + 5.0, 36.0, y + 27.0);
            let a = if t.done { 0.5 } else { 1.0 };
            let fill = if t.done {
                Some(priority_color(t.priority, 0.5))
            } else if t.priority < 4 {
                Some(priority_color(t.priority, 0.1))
            } else {
                None
            };
            self.prims.push(Prim::Circle(
                25.0,
                y + 16.0,
                8.25,
                fill,
                Some(priority_color(t.priority, a)),
            ));
            if t.done {
                self.prims
                    .push(Prim::Icon(Ic::Check, 20.0, y + 11.0, rgb(0x1c1c1c, 1.0)));
            } else if self.hov(&check) {
                self.prims.push(Prim::Icon(
                    Ic::Check,
                    20.0,
                    y + 11.0,
                    priority_color(t.priority, 0.7),
                ));
            }
            self.hit(check, Hit::Check(i));
            let mut right = RIGHT;
            if let (Some(late), false) = (&t.late, t.done) {
                right -= gfx.measure(Font::Small, late);
                self.text_right(
                    rect(right - 4.0, y, RIGHT, y + 32.0),
                    late.clone(),
                    Font::Small,
                    rgb(NOW, 1.0),
                );
            }
            self.prims.push(Prim::Text {
                r: rect(44.0, y, right - 10.0, y + 32.0),
                s: t.title.clone(),
                f: Font::Body,
                c: if t.done { TEXT3 } else { TEXT },
                right: false,
                strike: t.done,
            });
            y += 32.0;
        }
        if let Some(note) = &task_note {
            self.empty(&mut y, note);
        } else if shown == 0 {
            self.empty(
                &mut y,
                if is_today {
                    "All done for today."
                } else {
                    "No tasks."
                },
            );
        }
        let show_add = task_note.is_none() || task_note.as_deref() == Some("Loading.");
        y += 2.0;
        let add = rect(4.0, y, 356.0, y + 32.0);
        if show_add {
            if self.focus {
                self.prims.push(Prim::Fill(add, 4.0, rgb(0x1e1e1e, 0.7)));
                self.prims.push(Prim::Fill(
                    rect(4.0, y + 30.0, 356.0, y + 32.0),
                    0.0,
                    rgb(ACCENT, 1.0),
                ));
            } else if self.hov(&add) {
                self.prims.push(Prim::Fill(add, 4.0, HOVER));
            }
            self.prims.push(Prim::Icon(Ic::Plus, 18.0, y + 9.0, TEXT3));
            let avail = RIGHT - 44.0;
            if self.input.is_empty() {
                let ph = if is_today {
                    "Add task".to_string()
                } else {
                    format!("Add task for {}", weekday(day))
                };
                self.text(rect(44.0, y, RIGHT, y + 32.0), ph, Font::Body, TEXT3);
            } else {
                let mut shown = self.input.as_str();
                while gfx.measure(Font::Body, shown) > avail - 2.0 && !shown.is_empty() {
                    let mut chars = shown.chars();
                    chars.next();
                    shown = chars.as_str();
                }
                self.text(
                    rect(44.0, y, RIGHT + 8.0, y + 32.0),
                    shown.to_string(),
                    Font::Body,
                    TEXT,
                );
            }
            if self.focus {
                let tail: String = {
                    let mut s = self.input.as_str();
                    while gfx.measure(Font::Body, s) > avail - 2.0 && !s.is_empty() {
                        let mut c = s.chars();
                        c.next();
                        s = c.as_str();
                    }
                    s.to_string()
                };
                let cx = 44.0 + gfx.measure(Font::Body, &tail);
                self.prims
                    .push(Prim::Fill(rect(cx, y + 7.0, cx + 1.0, y + 25.0), 0.0, TEXT));
            }
            self.hit(add, Hit::Add);
            y += 32.0;
        }
        self.store.days.insert(day, day_data);

        self.section(&mut y, "To reply", false);
        if let Some(note) = self.store.mail_note().map(str::to_string) {
            self.empty(&mut y, &note);
        } else if self.store.mails.is_empty() {
            self.empty(&mut y, "Nothing to reply to.");
        }
        if let Some(err) = self.mail_error.clone() {
            self.text(
                rect(16.0, y + 2.0, RIGHT, y + 20.0),
                err,
                Font::Sub,
                rgb(NOW, 1.0),
            );
            y += 24.0;
        }
        let mails = std::mem::take(&mut self.store.mails);
        for (i, m) in mails.iter().enumerate() {
            let row = rect(4.0, y, 356.0, y + 50.0);
            let on = self.hov(&row);
            if self.mail_sel == Some(i) {
                self.prims.push(Prim::Fill(row, 4.0, PRESS));
            } else if on {
                self.prims.push(Prim::Fill(row, 4.0, HOVER));
            }
            self.hit(row, Hit::Mail(i));
            self.mail_rows.push(row);
            self.text(
                rect(16.0, y + 6.0, RIGHT - 96.0, y + 26.0),
                m.from.clone(),
                if m.unread { Font::BodyBold } else { Font::Body },
                if m.unread { TEXT } else { TEXT2 },
            );
            self.text(
                rect(16.0, y + 26.0, RIGHT, y + 44.0),
                m.subject.clone(),
                Font::Sub,
                if m.unread { TEXT2 } else { TEXT3 },
            );
            if on {
                let acts = [
                    (260.0, Ic::Reply, Hit::Reply(i)),
                    (290.0, Ic::Archive, Hit::Archive(i)),
                    (320.0, Ic::Open, Hit::Open(i)),
                ];
                for (x, ic, h) in acts {
                    self.icon_button(
                        rect(x, y + 5.0, x + 28.0, y + 31.0),
                        ic,
                        16.0,
                        h,
                        TEXT2,
                        PRESS,
                    );
                }
            }
            y += 50.0;
        }
        self.store.mails = mails;
        y += 8.0;
        self.prims.push(Prim::Clip(false));
        self.content_h = y + self.scroll - HEAD_H;
        self.height = (HEAD_H + self.content_h).min(self.max_h()).ceil();
    }
}

#[cfg(test)]
mod tests {
    use super::urls_in;

    #[test]
    fn urls_from_a_plain_body() {
        let body = "See https://example.com/contract and (http://a.io/x).\n\
                    Mail me at ana@example.com, not example.com and \
                    https://example.com/contract again.";
        assert_eq!(
            urls_in(body),
            vec![
                "https://example.com/contract".to_string(),
                "http://a.io/x".to_string(),
            ]
        );
    }

    #[test]
    fn urls_stay_within_reason() {
        assert!(urls_in("no links here").is_empty());
        assert!(urls_in("http://").is_empty());
        let many: String = (0..9).map(|i| format!("https://e{i}.com/a ")).collect();
        assert_eq!(urls_in(&many).len(), 5);
        assert_eq!(
            urls_in("<https://example.com/a>"),
            vec!["https://example.com/a"]
        );
    }
}
