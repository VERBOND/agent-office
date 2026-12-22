//! Smooth shapes and system text on premultiplied ARGB surfaces.
use crate::scene::{person, Canvas, Pose};
use crate::world::Agent;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

pub const PANEL: u32 = 0x1b191d;
pub const RAISED: u32 = 0x37333b;
pub const INK: u32 = 0xf5f2f0;
pub const DIM: u32 = 0xbeb7bf;
pub const ACCENT: u32 = 0xff9a5c;
pub const ON_ACCENT: u32 = 0x271004;

#[derive(Default)]
pub struct Surf {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

/// Premultiplied source over destination.
pub fn over(d: u32, s: u32) -> u32 {
    let ia = 255 - (s >> 24);
    let f = |k: u32| ((s >> k & 255) + ((d >> k & 255) * ia + 127) / 255).min(255) << k;
    f(24) | f(16) | f(8) | f(0)
}

pub fn tint(c: u32, a: f32) -> u32 {
    let a = (a.clamp(0., 1.) * 255. + 0.5) as u32;
    let f = |k: u32| ((c >> k & 255) * a + 127) / 255 << k;
    a << 24 | f(16) | f(8) | f(0)
}

/// Signed distance to a rounded rectangle, measured from pixel centres.
pub fn dist(px: i32, py: i32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let qx = (px as f32 + 0.5 - x - w / 2.).abs() - w / 2. + r;
    let qy = (py as f32 + 0.5 - y - h / 2.).abs() - h / 2. + r;
    qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - r
}

impl Surf {
    pub fn new(w: i32, h: i32) -> Self {
        Surf { w, h, px: vec![0; (w * h) as usize] }
    }

    fn shape(&mut self, b: (f32, f32, f32, f32), grow: f32, f: impl Fn(i32, i32) -> u32) {
        let (x0, y0) = ((b.0 - grow).floor().max(0.) as i32, (b.1 - grow).floor().max(0.) as i32);
        let (x1, y1) = (((b.0 + b.2 + grow).ceil() as i32).min(self.w), ((b.1 + b.3 + grow).ceil() as i32).min(self.h));
        for y in y0..y1 {
            for x in x0..x1 {
                let s = f(x, y);
                if s != 0 {
                    let p = &mut self.px[(y * self.w + x) as usize];
                    *p = over(*p, s);
                }
            }
        }
    }

    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32, a: f32) {
        self.shape((x, y, w, h), 1., |px, py| tint(c, a * (0.5 - dist(px, py, x, y, w, h, r)).clamp(0., 1.)));
    }

    /// Rectangle with the corners cut off by `z`, like everything in the pixel room.
    pub fn block(&mut self, x: f32, y: f32, w: f32, h: f32, z: f32, c: u32, a: f32) {
        self.rrect(x + z, y, w - 2. * z, z, 0., c, a);
        self.rrect(x, y + z, w, h - 2. * z, 0., c, a);
        self.rrect(x + z, y + h - z, w - 2. * z, z, 0., c, a);
    }

    pub fn shadow(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, blur: f32, a: f32) {
        self.shape((x, y, w, h), blur, |px, py| {
            let k = 1. - (dist(px, py, x, y, w, h, r) / blur).clamp(0., 1.);
            tint(0, a * k * k)
        });
    }

    /// Head of an agent in a circle.
    pub fn face(&mut self, p: &Agent, x: f32, y: f32, size: f32, a: f32) {
        let mut c = Canvas::new(14, 14);
        c.r(0x57505c, 0, 0, 14, 14);
        person(&mut c, p, 7, if p.kid() { 23 } else { 26 }, &Pose::default());
        self.shape((x, y, size, size), 1., |px, py| {
            let at = |v: i32, o: f32| (((v as f32 + 0.5 - o) / size * 14.) as i32).clamp(0, 13);
            let col = c.px[(at(py, y) * 14 + at(px, x)) as usize];
            tint(col, a * (0.5 - dist(px, py, x, y, size, size, size / 2.)).clamp(0., 1.))
        });
    }
}

/// Colours of a surface that carries text and buttons.
#[derive(Clone, Copy)]
pub struct Skin {
    pub ink: u32,
    pub dim: u32,
    pub button: u32,
    pub hot: u32,
    /// Corner of a button: round in the folded pill, a pixel step in the room.
    pub round: bool,
}

pub const PILL: Skin = Skin { ink: INK, dim: DIM, button: RAISED, hot: 0x4a454e, round: true };
pub const CHALK: Skin = Skin { ink: 0xf4f1e6, dim: 0xb9c8bc, button: 0x3d5f50, hot: 0x4d7463, round: false };
pub const PAPER: Skin = Skin { ink: 0x2b1f2b, dim: 0x6b5c62, button: 0xe6d6ba, hot: 0xd9c5a2, round: false };

/// Copies `s` onto `d`.
pub fn lay(d: &mut Surf, s: &Surf, x: i32, y: i32) {
    for yy in 0..s.h.min(d.h - y) {
        for xx in 0..s.w.min(d.w - x) {
            let c = s.px[(yy * s.w + xx) as usize];
            if c != 0 {
                let p = &mut d.px[((y + yy) * d.w + x + xx) as usize];
                *p = over(*p, c);
            }
        }
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone, Copy)]
pub enum Font {
    Body,
    Bold,
    Mono,
}

pub struct Text {
    dc: HDC,
    fonts: [HFONT; 3],
}

impl Text {
    pub fn new(scale: f32) -> Self {
        let make = |face: &str, px: f32| unsafe {
            CreateFontW(-(px * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide(face).as_ptr())
        };
        Text { dc: unsafe { CreateCompatibleDC(null_mut()) }, fonts: [make("Segoe UI", 13.), make("Segoe UI Semibold", 14.), make("Consolas", 13.)] }
    }

    pub fn font(&self, f: Font) -> HFONT {
        self.fonts[f as usize]
    }

    /// One line, cut with dots to the width.
    pub fn fit(&self, s: &str, f: Font, max: i32) -> String {
        let s = s.split_whitespace().take(60).collect::<Vec<_>>().join(" ");
        let wide = |t: &str| self.measure(t, f, 8000).0;
        if wide(&s) <= max {
            return s;
        }
        let all: Vec<char> = s.chars().collect();
        let (mut lo, mut hi) = (0, all.len());
        while lo + 1 < hi {
            let m = (lo + hi) / 2;
            let t: String = all[..m].iter().chain(Some(&'…')).collect();
            if wide(&t) <= max { lo = m } else { hi = m }
        }
        all[..lo].iter().chain(Some(&'…')).collect()
    }

    pub fn measure(&self, s: &str, f: Font, max: i32) -> (i32, i32) {
        let mut r = RECT { left: 0, top: 0, right: max, bottom: 0 };
        let t = wide(s);
        unsafe {
            SelectObject(self.dc, self.fonts[f as usize] as _);
            DrawTextW(self.dc, t.as_ptr(), -1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
        }
        (r.right, r.bottom)
    }

    /// Draws white text on black, then uses it as coverage, so alpha stays correct.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, to: &mut Surf, s: &str, f: Font, c: u32, x: i32, y: i32, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let t = wide(s);
        unsafe {
            let (bmp, bits) = dib(self.dc, w, h);
            if bmp.is_null() {
                return;
            }
            let old = SelectObject(self.dc, bmp as _);
            SelectObject(self.dc, self.fonts[f as usize] as _);
            SetTextColor(self.dc, 0xffffff);
            SetBkMode(self.dc, TRANSPARENT as i32);
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            DrawTextW(self.dc, t.as_ptr(), -1, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
            GdiFlush();
            let src = std::slice::from_raw_parts(bits, (w * h) as usize);
            for yy in (-y).max(0)..h.min(to.h - y) {
                for xx in (-x).max(0)..w.min(to.w - x) {
                    let k = src[(yy * w + xx) as usize] >> 8 & 255;
                    if k > 0 {
                        let p = &mut to.px[((y + yy) * to.w + x + xx) as usize];
                        *p = over(*p, tint(c, k as f32 / 255.));
                    }
                }
            }
            SelectObject(self.dc, old);
            DeleteObject(bmp as _);
        }
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            for f in self.fonts {
                DeleteObject(f as _);
            }
        }
    }
}

/// Zeroed top-down 32-bit bitmap.
pub unsafe fn dib(dc: HDC, w: i32, h: i32) -> (HBITMAP, *mut u32) {
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let b = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null::<core::ffi::c_void>() as _, 0);
    (b, bits as *mut u32)
}
