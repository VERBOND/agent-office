//! The office itself: a 320x180 software-drawn picture. Everything is made of rectangles.
use crate::font;
use crate::team::Limits;
use crate::world::{Agent, St, World, DESK};

pub const W: i32 = 320;
pub const H: i32 = 180;
const INK: u32 = 0x2b1f2b;
/// Things on the wall that carry text, as x, y, w, h of the inner face.
pub const BOARD: (i32, i32, i32, i32) = (77, 9, 114, 41);
pub const SIGN: (i32, i32, i32, i32) = (196, 3, 41, 17);
/// The boards with the limits, one for each agent of the team, under a clock and a calendar.
pub const PLANKS: [(i32, i32, i32, i32); 2] = [(240, 11, 76, 9), (240, 21, 76, 9)];
pub const DOOR: (i32, i32, i32, i32) = (202, 24, 24, 48);
pub const SWITCH: (i32, i32, i32, i32) = (2, 22, 8, 12);
/// The board when we stand in front of it.
pub const NEAR: (i32, i32, i32, i32) = (11, 9, 298, 158);
pub const SLATE: u32 = 0x294539;
const WINDOW: i32 = 14;

#[derive(Clone, Copy, PartialEq)]
pub enum Time {
    Day,
    Eve,
    Night,
}

/// How a floor is furnished: a number for each of `PARTS`, where 0 is what it comes with.
pub type Look = [u8; PARTS.len()];
/// Where to click on each part, and how many kinds there are. Small things come first.
pub const PARTS: [(Part, u8, &[(i32, i32, i32, i32)]); 6] = [
    (Part::Plant, 4, &[(183, 50, 18, 31), (213, 148, 18, 30)]),
    (Part::Cat, 5, &[(280, 148, 24, 14)]),
    (Part::Sofa, 6, &[(233, 102, 74, 26)]),
    (Part::Rug, 6, &[(228, 120, 88, 50)]),
    (Part::Walls, 8, &[(0, 0, W, 72)]),
    (Part::Floor, 5, &[(0, 73, W, 107)]),
];
/// The window, where the light comes from.
pub const VIEW: (i32, i32, i32, i32) = (WINDOW - 2, 8, 54, 49);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Plant,
    Cat,
    Sofa,
    Rug,
    Walls,
    Floor,
}

/// What is on the walls besides the people's own things.
pub struct Deco<'a> {
    pub look: Look,
    pub limits: &'a [Limits; 2],
    /// The floor whose name is on the sign, when the mouse is on the door.
    pub hot: Option<usize>,
    /// The agent whose sign-in is under the mouse.
    pub login: Option<usize>,
}

impl Deco<'_> {
    /// The kind of a part, from 0. `own` is what the floor comes with.
    fn kind(&self, p: Part, own: usize) -> usize {
        match self.look[p as usize] {
            0 => own,
            n => n as usize - 1,
        }
    }
}

/// The kind after the one that is there now.
pub fn next_kind(look: &mut Look, p: Part, own: usize) {
    let n = PARTS[p as usize].1;
    let now = if look[p as usize] == 0 { own as u8 + 1 } else { look[p as usize] };
    look[p as usize] = now % n + 1;
}

/// What a floor comes with, for each part. There is one cat, and it lives on the ground floor.
pub fn own(p: Part, theme: usize, at: usize) -> usize {
    match p {
        Part::Walls | Part::Rug => theme,
        Part::Cat if at > 0 => 4,
        _ => 0,
    }
}

/// Opaque 0xRRGGBB canvas with a clip on x.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    clip: (i32, i32),
}

fn shade(c: u32, k: f32) -> u32 {
    let f = |s: u32| ((c >> s & 255) as f32 * k).min(255.) as u32;
    f(16) << 16 | f(8) << 8 | f(0)
}

fn mix(d: u32, s: u32, a: u32) -> u32 {
    let f = |k: u32| (((d >> k & 255) * (255 - a) + (s >> k & 255) * a + 127) / 255) << k;
    f(16) | f(8) | f(0)
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas { w, h, px: vec![0; (w * h) as usize], clip: (0, w) }
    }

    fn each(&mut self, x: i32, y: i32, w: i32, h: i32, f: impl Fn(u32) -> u32) {
        let (x0, x1) = (x.max(self.clip.0), (x + w).min(self.clip.1));
        if x0 >= x1 {
            return;
        }
        for yy in y.max(0)..(y + h).min(self.h) {
            let o = yy * self.w;
            for p in &mut self.px[(o + x0) as usize..(o + x1) as usize] {
                *p = f(*p);
            }
        }
    }

    pub fn r(&mut self, c: u32, x: i32, y: i32, w: i32, h: i32) {
        self.each(x, y, w, h, |_| c);
    }

    /// Rectangle with alpha 0..255.
    fn a(&mut self, c: u32, a: u32, x: i32, y: i32, w: i32, h: i32) {
        self.each(x, y, w, h, |d| mix(d, c, a));
    }

    fn add(&mut self, c: u32, k: f32, x: i32, y: i32, w: i32, h: i32) {
        let k = (k * 256.) as u32;
        let (r, g, b) = ((c >> 16) * k >> 8, (c >> 8 & 255) * k >> 8, (c & 255) * k >> 8);
        self.each(x, y, w, h, |d| ((d >> 16) + r).min(255) << 16 | ((d >> 8 & 255) + g).min(255) << 8 | ((d & 255) + b).min(255));
    }

    fn glow(&mut self, x: f32, y: f32, r: f32, c: u32, a: f32, q: f32) {
        for i in 1..=4 {
            let k = r * i as f32 / 4.;
            let (kq, xi, yi) = (k * q, x.round() as i32, y.round() as i32);
            for j in -(kq as i32)..=kq as i32 {
                let w = ((1. - (j as f32 / kq).powi(2)).max(0.).sqrt() * k).round() as i32;
                self.add(c, a / 3., xi - w, yi + j, w * 2, 1);
            }
        }
    }
}

#[derive(Default)]
pub struct Pose {
    pub f: bool,
    pub walk: bool,
    pub sit: bool,
    pub wave: bool,
    pub mug: bool,
    /// Works on a tablet, standing.
    pub tab: bool,
    pub blink: bool,
    pub bob: i32,
}

pub fn person(c: &mut Canvas, p: &Agent, x: i32, mut y: i32, o: &Pose) {
    let (h, skin, shirt) = (p.hair, p.skin, p.shirt);
    let f = o.f as i32;
    if !o.sit {
        let (a, d) = if o.walk { (f, 1 - f) } else { (0, 0) };
        let k = if p.kid() { 3 } else { 0 };
        c.r(0x3a3550, x - 4, y - 6 + k, 3, 5 - k - a);
        c.r(0x3a3550, x + 1, y - 6 + k, 3, 5 - k - d);
        c.r(INK, x - 4, y - 1 - a, 3, 1);
        c.r(INK, x + 1, y - 1 - d, 3, 1);
    }
    y -= o.bob;
    if p.kid() {
        y += 3; // shorter than its agent
    }
    if p.style == 1 {
        c.r(h, x - 6, y - 18, 12, 9);
    }
    c.r(shirt, x - 4, y - 13, 8, 8);
    c.a(0, 51, x + 2, y - 13, 2, 8);
    c.a(0xffffff, 51, x - 4, y - 13, 6, 1);
    let (al, ar) = if o.sit { (f, 1 - f) } else { (0, 0) };
    c.r(shirt, x - 6, y - 12 - al, 2, 5);
    c.r(skin, x - 6, y - 7 - al, 2, 2);
    if o.wave {
        c.r(shirt, x + 4, y - 16, 2, 5);
        c.r(skin, x + 4 + f, y - 20, 2, 4);
    } else if o.mug {
        c.r(shirt, x + 4, y - 12, 2, 4);
        c.r(skin, x + 3, y - 9, 2, 2);
        c.r(0xfff4e2, x + 4, y - 11, 4, 4);
        c.r(0x8a5638, x + 4, y - 11, 4, 1);
    } else {
        c.r(shirt, x + 4, y - 12 - ar, 2, 5);
        c.r(skin, x + 4, y - 7 - ar, 2, 2);
    }
    if o.tab {
        c.r(0x3b323d, x - 4, y - 11, 8, 6);
        c.r(0x9fd0e6, x - 3, y - 10, 6, 4);
        c.r(0xffffff, x - 2, y - 9 + f, 3, 1);
    }
    c.r(skin, x - 5, y - 22, 10, 9);
    c.a(0, 51, x + 4, y - 20, 1, 7);
    c.a(0xd9604a, 85, x - 4, y - 15, 2, 1);
    c.a(0xd9604a, 85, x + 2, y - 15, 2, 1);
    if o.blink {
        c.r(INK, x - 3, y - 16, 2, 1);
        c.r(INK, x + 1, y - 16, 2, 1);
    } else {
        c.r(INK, x - 3, y - 18, 1, 2);
        c.r(INK, x + 2, y - 18, 1, 2);
    }
    c.r(0x8d4a3c, x - 1, y - 14, 2, 1);
    c.r(h, x - 5, y - 24, 10, 4);
    c.r(h, x - 6, y - 23, 1, 5);
    c.r(h, x + 5, y - 23, 1, 5);
    c.a(0xffffff, 34, x - 3, y - 24, 4, 1);
    match p.style {
        0 => c.r(h, x - 5, y - 20, 4, 1),
        1 => {
            c.r(h, x - 6, y - 20, 2, 9);
            c.r(h, x + 4, y - 20, 2, 9);
        }
        2 => {
            c.r(h, x - 3, y - 28, 6, 4);
            c.r(h, x - 5, y - 20, 2, 1);
            c.r(h, x + 3, y - 20, 2, 1);
        }
        3 => {
            c.r(0xe8d9bd, x - 6, y - 22, 12, 2);
            c.r(0xffffff, x - 1, y - 26, 2, 2);
        }
        _ => {
            c.r(h, x - 6, y - 26, 3, 3);
            c.r(h, x - 2, y - 26, 4, 2);
            c.r(h, x + 3, y - 26, 3, 3);
            c.r(INK, x - 4, y - 19, 3, 1);
            c.r(INK, x + 1, y - 19, 3, 1);
            c.r(h, x - 3, y - 14, 6, 1);
        }
    }
}

/// Walls: plain, top, brick, panel, panel edge, panel gap. The first four are what floors come with.
const WALLS: [[u32; 6]; 8] = [
    [0xc98d74, 0xb87a66, 0xbd806a, 0x8e5751, 0xa56a5d, 0x7c4a48],
    [0x9fb08c, 0x8a9c79, 0x93a481, 0x5f7560, 0x788e72, 0x506350],
    [0x8fa9bd, 0x7c96ab, 0x839db2, 0x53687f, 0x6d849a, 0x46586d],
    [0xd9b36c, 0xc49e5b, 0xcda662, 0x8f6a4a, 0xa98259, 0x7a583e],
    [0xb3a1c4, 0x9f8db1, 0xa897ba, 0x6f5f86, 0x8877a0, 0x5d4f72],
    [0xe3b0a6, 0xcf9c93, 0xd8a69c, 0xa36a68, 0xbd817d, 0x8d5958],
    [0x6a6570, 0x5b5661, 0x625d68, 0x413c48, 0x554f5c, 0x343039],
    [0xe6dcc8, 0xd4c9b4, 0xddd2bd, 0x8a9a94, 0xa3b2ab, 0x76857f],
];
/// Rug: edge, pattern.
const RUGS: [[u32; 2]; 6] = [[0x8c3f4d, 0xb0596a], [0xb5673f, 0xcf8a5c], [0x47508a, 0x6a74ad], [0x5d7a4f, 0x7f9d6a], [0x3b323d, 0x6b5c6e], [0xc2912f, 0xe6c77a]];
/// Two colours and the joints: oak, walnut, birch, tiles, carpet.
const FLOORS: [[u32; 3]; 5] = [[0xb98658, 0xb17e52, 0x96683f], [0x7d5640, 0x74503b, 0x5b3d2e], [0xd9b98c, 0xd2b083, 0xb8956a], [0xd3cfc6, 0x8f9aa0, 0x7c868c], [0x6f7f86, 0x6a7980, 0x6a7980]];
const SOFAS: [u32; 6] = [0x3b7f87, 0xa8473f, 0xc08a35, 0x5c7d4a, 0x6c5a96, 0x77727c];
/// Fur, stripes, eyes. After the last one there is no cat.
const CATS: [[u32; 3]; 4] = [[0xe59b4e, 0xc97c38, INK], [0x3f3946, 0x544c5c, 0xe6d45a], [0xf6eee2, 0xdac9b4, INK], [0x9a97a3, 0x77747f, INK]];

fn room(c: &mut Canvas, d: &Deco, theme: usize) {
    let t = WALLS[d.kind(Part::Walls, theme)];
    let rug = RUGS[d.kind(Part::Rug, theme)];
    let kind = d.kind(Part::Floor, 0);
    let f = FLOORS[kind];
    c.r(t[0], 0, 0, W, 72);
    c.r(t[1], 0, 0, W, 5);
    for k in 0..6 {
        let mut x = 196 + (k + 1) % 2 * 7;
        while x < W {
            c.r(t[2], x, 8 + k * 6, 11, 1);
            x += 14;
        }
    }
    c.r(t[3], 0, 56, W, 16);
    c.r(t[4], 0, 55, W, 1);
    for x in (0..W).step_by(16) {
        c.r(t[5], x, 57, 1, 13);
    }
    c.r(0x5f3a3e, 0, 70, W, 3);
    for y in (73..H).step_by(9) {
        c.r(f[(y / 9 % 2 == 0) as usize], 0, y, W, 9);
        if kind == 3 {
            for x in (y / 9 % 2 * 16..W).step_by(32) {
                c.r(f[(y / 9 % 2) as usize], x + 16 - y / 9 % 2 * 32, y, 16, 9);
            }
        }
        c.r(f[2], 0, y + 8, W, 1);
        if kind < 3 {
            for x in (y * 37 % 53..W).step_by(53) {
                c.r(f[2], x, y, 1, 8);
            }
        }
    }
    c.r(0xfff0d8, WINDOW - 2, 8, 54, 46);
    c.r(0xd9bfa3, WINDOW - 4, 54, 58, 3);
    c.a(0x5f3a3e, 51, WINDOW - 2, 57, 54, 2);
    board(c, BOARD, true);
    // The light switch folds the office.
    let (x, y, w, h) = SWITCH;
    c.a(0, 40, x + 1, y + 1, w, h);
    c.r(0xf8ecdb, x, y, w, h);
    // Door, kitchen, rug.
    for &(k, x, y, w, h) in &[
        (0x5f3a3e, 202, 24, 24, 48), (0x3f7f78, 204, 26, 20, 46), (0x326a66, 207, 30, 14, 16), (0x326a66, 207, 50, 14, 18), (0xf3c96b, 219, 48, 2, 3),
        (0xf8ecdb, 232, 50, 84, 4), (0x3f7f78, 234, 54, 80, 19), (0x326a66, 260, 55, 1, 18), (0x326a66, 287, 55, 1, 18),
        (0xf3c96b, 254, 59, 3, 1), (0xf3c96b, 264, 59, 3, 1), (0xf3c96b, 291, 59, 3, 1),
        (0x3b323d, 244, 32, 16, 18), (0x5b4d5e, 244, 32, 16, 4), (0xff8f4a, 256, 34, 2, 1), (0x1f1a21, 247, 40, 10, 8), (0xfff4e2, 250, 44, 4, 4),
        (0xd8dde0, 276, 40, 12, 10), (0xaab3b8, 285, 40, 3, 10), (0xe0a83e, 300, 45, 10, 5), (0xd9604a, 302, 42, 4, 4), (0x8fb35a, 306, 43, 3, 3),
        (rug[0], 228, 120, 88, 50), (0xe8c9a0, 230, 122, 84, 46), (rug[0], 233, 125, 78, 40),
    ] {
        c.r(k, x, y, w, h);
    }
    for x in (238..306).step_by(12) {
        c.r(rug[1], x, 128, 6, 2);
        c.r(rug[1], x, 160, 6, 2);
    }
}

/// A chalkboard in a wooden frame; `f` is its face.
fn board(c: &mut Canvas, f: (i32, i32, i32, i32), ledge: bool) {
    let (x, y, w, h) = f;
    c.a(0, 50, x - 2, y - 1, w + 6, h + 6);
    c.r(0x6d4530, x - 3, y - 3, w + 6, h + 6);
    c.r(0xa8734a, x - 3, y - 3, w + 6, 1);
    c.r(0x8a5a3a, x - 2, y - 2, w + 4, h + 4);
    c.r(0x4c2f24, x - 1, y - 1, w + 2, h + 2);
    c.r(SLATE, x, y, w, h);
    if ledge {
        c.r(0xa8734a, x - 1, y + h + 2, w + 2, 2);
        c.r(0xfff4e2, x + 6, y + h + 1, 6, 1);
        c.r(0xff9a5c, x + 15, y + h + 1, 4, 1);
        c.r(0xd8d3d6, x + w - 16, y + h, 9, 2);
    }
}

const CREAM: u32 = 0xfff0d2;

/// A piece of wood on the wall. `lit` turns a colour into what it is in this light.
fn plank(c: &mut Canvas, f: (i32, i32, i32, i32), lit: &impl Fn(u32) -> u32) {
    let (x, y, w, h) = f;
    c.a(0, 60, x + 1, y + 1, w, h);
    c.r(lit(0x6b4430), x, y, w, h);
    c.r(lit(0x9a6a48), x, y, w, 1);
    c.r(lit(0x4a2d20), x, y + h - 1, w, 1);
    for k in 0..h / 4 {
        let at = (x * 7 + k * 23) % (w - 20);
        c.r(lit(0x613c2a), x + at.max(2), y + 2 + k * 4, 16, 1);
    }
    c.r(lit(0xc9a15e), x + 1, y + h / 2, 1, 1);
    c.r(lit(0xc9a15e), x + w - 2, y + h / 2, 1, 1);
}

/// The name of the project over the door, the number of the floor on it.
fn entrance(c: &mut Canvas, w: &World, d: &Deco, t: u32, lit: &impl Fn(u32) -> u32) {
    let at = d.hot.unwrap_or(w.at);
    let Some(f) = w.floors.get(at) else { return };
    let (x, y, sw, sh) = SIGN;
    for k in [x + 5, x + sw - 6] {
        c.r(lit(0x3b323d), k, 0, 1, y);
    }
    plank(c, SIGN, lit);
    let lines = font::lines(&f.name, sw - 4).unwrap_or_default();
    let top = y + (sh - lines.len() as i32 * 7 + 2) / 2;
    for (k, l) in lines.iter().enumerate() {
        let lw = font::width(l).unwrap_or(0);
        font::draw(c, l, CREAM, x + (sw - lw + 1) / 2, top + k as i32 * 7);
    }
    if w.floors.len() < 2 {
        return;
    }
    let n = (at + 1).to_string();
    let nw = font::width(&n).unwrap_or(0);
    c.r(lit(0xe3bd62), 214 - nw / 2 - 3, 33, nw + 5, 9);
    c.r(lit(0xb58f3f), 214 - nw / 2 - 3, 41, nw + 5, 1);
    font::draw(c, &n, 0x33241b, 214 - nw / 2, 35);
    // The lamp calls to another floor where someone waits.
    let calls = w.agents.iter().any(|a| a.st == St::Wait && a.floor != w.at);
    c.r(lit(0x3b323d), 210, 21, 8, 1);
    c.r(if calls && t / 14 % 2 == 0 { 0xff9a5c } else { lit(0x6b5c62) }, 211, 22, 6, 2);
    if calls {
        c.glow(214., 24., 16., 0xff8f4a, 0.35, 0.8);
    }
}

/// How much of the limits is used: under the clock the five hours, under the calendar the week.
fn limits(c: &mut Canvas, d: &Deco, lit: &impl Fn(u32) -> u32) {
    let ends = [PLANKS[0].0 + 47, PLANKS[0].0 + 72];
    let wall = c.px[(6 * W + 262) as usize];
    let ink = if (wall >> 8 & 255) > 105 { INK } else { CREAM };
    let x = ends[0] - 17;
    for (a, w) in [(2, 5), (1, 7), (0, 9), (0, 9), (0, 9), (0, 9), (0, 9), (1, 7), (2, 5)].iter().enumerate().map(|(k, v)| ((v.0, k as i32), v.1)) {
        c.r(lit(0x3b323d), x + a.0, 1 + a.1, w, 1);
        c.r(lit(0xfff4e2), x + a.0 + 1, 1 + a.1.clamp(1, 7), w - 2, 1);
    }
    c.r(INK, x + 4, 3, 1, 3);
    c.r(0xc4452f, x + 4, 5, 3, 1);
    font::draw(c, "5h", ink, ends[0] - 6, 3);
    let x = ends[1] - 17;
    c.r(lit(0x3b323d), x, 1, 9, 9);
    c.r(lit(0xfff4e2), x + 1, 2, 7, 7);
    c.r(lit(0xc4452f), x + 1, 2, 7, 2);
    for k in 0..6 {
        c.r(lit(if k == 4 { 0xc4452f } else { 0x8d8188 }), x + 2 + k % 3 * 2, 5 + k / 3 * 2, 1, 1);
    }
    font::draw(c, "7d", ink, ends[1] - 6, 3);
    for (k, name) in ["Claude", "Codex"].iter().enumerate() {
        let (f, l) = (PLANKS[k], &d.limits[k]);
        for x in [f.0 + 6, f.0 + f.2 - 7] {
            c.r(lit(0x3b323d), x, f.1 - 1, 1, 1);
        }
        plank(c, f, lit);
        font::draw(c, name, CREAM, f.0 + 4, f.1 + 2);
        let mut put = |s: &str, col: u32, end: i32| font::draw(c, s, col, end - font::width(s).unwrap_or(0), f.1 + 2);
        if l.out {
            put("Sign in", if d.login == Some(k) { 0xffd0a8 } else { 0xffa366 }, ends[1]);
            continue;
        }
        for (v, end) in [l.hour, l.week].into_iter().zip(ends) {
            match v {
                Some(v) => put(&format!("{v}%"), if v >= 80 { 0xffa366 } else { 0xb4ec9c }, end),
                None => put("-", 0xc9b49c, end),
            }
        }
    }
}

fn plant(c: &mut Canvas, x: i32, y: i32, kind: usize) {
    if kind == 3 {
        return;
    }
    c.a(0, 34, x - 5, y, 14, 2);
    c.r(0xf8ecdb, x - 3, y - 9, 9, 9);
    c.r(0xd9bfa3, x + 3, y - 9, 3, 9);
    if kind == 1 {
        for (a, b, w, h) in [(-1, -25, 5, 16), (-5, -20, 2, 6), (-5, -16, 4, 2), (6, -23, 2, 7), (4, -18, 4, 2)] {
            c.r(0x4f8a55, x + a, y + b, w, h);
            c.r(0x86b56c, x + a, y + b, 1, h);
        }
        c.r(0xf2a3b8, x, y - 27, 3, 2);
        return;
    }
    for (a, b, w, h) in [(-1, -22, 4, 14), (-7, -19, 6, 4), (4, -21, 7, 4), (-5, -26, 5, 5), (2, -28, 5, 6), (-9, -14, 7, 3), (4, -14, 7, 3)] {
        c.r(0x4a7d47, x + a, y + b, w, h);
        c.r(0x74a35a, x + a, y + b, w, 1);
        if kind == 2 {
            c.r(0xf2a3b8, x + a + 1, y + b - 1, 3, 3);
            c.r(0xffe08a, x + a + 2, y + b, 1, 1);
        }
    }
}

fn desk(c: &mut Canvas, i: usize, p: Option<&Agent>) {
    let (x, y) = DESK[i];
    let on = p.filter(|p| p.arrived() && p.st != St::Rest);
    c.a(0, 34, x + 1, y + 20, 44, 3);
    c.r(0x8a5a3a, x + 1, y + 9, 3, 13);
    c.r(0x8a5a3a, x + 40, y + 9, 3, 13);
    c.r(0x74492f, x + 4, y + 9, 36, 8);
    c.r(0xe0b07c, x, y, 44, 8);
    c.r(0xf0c797, x, y, 44, 1);
    c.r(0xb98355, x, y + 8, 44, 2);
    if p.is_some() {
        c.r(0xd8d3d6, x + 15, y - 6, 14, 10);
        c.r(0xa9a2ab, x + 15, y + 3, 14, 1);
        c.r(0xefebed, x + 15, y - 6, 14, 1);
        c.r(on.map_or(0xa9a2ab, |p| p.shirt), x + 20, y - 3, 4, 4);
        c.r(0xc4bdc4, x + 13, y + 4, 18, 2);
    }
    c.r(0x3b323d, x + 37, y + 3, 5, 2);
    c.r(0x3b323d, x + 39, y - 8, 1, 11);
    c.r(0xd9604a, x + 34, y - 10, 8, 4);
    if on.is_some() {
        c.r(0xfff0b0, x + 35, y - 6, 6, 1);
    }
    match i % 3 {
        0 => {
            c.r(0xfff4e2, x + 4, y + 1, 5, 4);
            c.r(0x3f8f86, x + 4, y + 2, 5, 1);
        }
        1 => {
            c.r(0xfffaf0, x + 3, y + 2, 8, 4);
            c.r(0xc4bdc4, x + 4, y + 3, 5, 1);
        }
        _ => {
            c.r(0xd9704a, x + 4, y, 5, 4);
            c.r(0x74a35a, x + 3, y - 4, 3, 4);
            c.r(0x4a7d47, x + 6, y - 5, 3, 5);
        }
    }
}

fn sofa(c: &mut Canvas, base: u32) {
    let [back, light, seat, dark, arm] = [0.83, 1.18, 1., 0.7, 0.93].map(|k| shade(base, k));
    c.a(0, 51, 234, 127, 74, 3);
    for &(k, x, y, w, h) in &[
        (back, 238, 102, 64, 16), (light, 238, 102, 64, 2), (seat, 240, 114, 60, 8), (light, 240, 114, 60, 1), (dark, 240, 122, 60, 5),
        (dark, 269, 104, 1, 18), (arm, 233, 108, 7, 19), (light, 233, 108, 7, 2), (arm, 300, 108, 7, 19), (light, 300, 108, 7, 2), (0xe0a83e, 241, 107, 8, 8),
    ] {
        c.r(k, x, y, w, h);
    }
}

fn table(c: &mut Canvas) {
    c.a(0, 51, 251, 154, 36, 2);
    for &(k, x, y, w, h) in &[
        (0x8a5a3a, 253, 149, 2, 6), (0x8a5a3a, 282, 149, 2, 6), (0xe0b07c, 250, 142, 38, 6), (0xb98355, 250, 148, 38, 2), (0xfff4e2, 258, 140, 4, 4), (0xd9704a, 268, 143, 9, 3),
    ] {
        c.r(k, x, y, w, h);
    }
}

fn cat(c: &mut Canvas, t: u32, [fur, stripe, eye]: [u32; 3]) {
    let b = (t / 40 % 2) as i32;
    c.a(0, 51, 284, 160, 20, 2);
    for &(k, x, y, w, h) in &[
        (fur, 286, 152 - b, 15, 8 + b), (stripe, 290, 152 - b, 2, 4), (stripe, 295, 152 - b, 2, 4), (fur, 281, 152, 8, 7), (fur, 281, 150, 2, 2),
        (fur, 286, 150, 2, 2), (eye, 282, 155, 2, 1), (eye, 286, 155, 2, 1), (0xfff4e2, 283, 157, 4, 2), (stripe, 298, 158, 6, 2),
    ] {
        c.r(k, x, y, w, h);
    }
}

fn sky(c: &mut Canvas, time: Time, t: u32) {
    let (s, cloud, frame): ([u32; 4], u32, u32) = match time {
        Time::Day => ([0x8fd0e6, 0xbfe6ea, 0x7fa7b8, 0x5f8797], 0xffffff, 0xfff0d8),
        Time::Eve => ([0x7a4f86, 0xf08a6a, 0x6a3f68, 0x472c50], 0xe79a8f, 0xedc9ae),
        Time::Night => ([0x141c40, 0x2a3565, 0x1c2650, 0x0e1433], 0x2e3a6b, 0x8b7fa0),
    };
    {
        let (k, x) = (2, WINDOW);
        c.clip = (x, x + 50);
        c.r(s[0], x, 10, 50, 22);
        c.r(s[1], x, 32, 50, 20);
        if time == Time::Eve {
            c.r(0xb8637a, x, 26, 50, 8);
        }
        for i in 0..7 {
            let h = 6 + (i * 7 + k * 11) % 15;
            let bx = x + i * 7;
            c.r(s[2], bx, 52 - h, 8, h);
            if time != Time::Day {
                for w in (0..h - 3).step_by(3) {
                    if (i * 5 + w + k * 3) % 4 < 2 {
                        c.r(0xffd98a, bx + 2 + w % 2 * 2, 54 - h + w, 1, 1);
                    }
                }
            }
        }
        for i in 0..5 {
            c.r(s[3], x + i * 10, 48 - (i * 5 + k) % 4, 10, 8);
        }
        if time == Time::Night {
            for i in 0..6 {
                if (t as i32 / 50 + i) % 7 != 0 {
                    c.r(0xffffff, x + (i * 17 + k * 9) % 48, 12 + i * 7 % 14, 1, 1);
                }
            }
        }
        let mx = (t as i32 / 14 + k * 20) % 74 - 22;
        c.r(cloud, x + mx, 17, 16, 3);
        c.r(cloud, x + mx + 4, 15, 8, 2);
        if time != Time::Day {
            c.r(0xfff0c0, x + 34, 14, 6, 6);
            c.r(0xfff0c0, x + 33, 15, 8, 4);
        }
        c.r(frame, x + 24, 10, 2, 42);
        c.r(frame, x, 30, 50, 1);
        // City base rows may reach the sill: put it back.
        c.clip = (0, W);
        let sill = match time {
            Time::Day => 0xd9bfa3,
            Time::Eve => 0xc17c64,
            Time::Night => 0x716373,
        };
        c.r(frame, x, 52, 50, 2);
        c.r(sill, x, 54, 50, 2);
    }
}

fn bubble(c: &mut Canvas, x: i32, y: i32, col: u32, kind: char, t: u32) {
    c.r(INK, x - 7, y - 13, 14, 12);
    c.r(INK, x - 6, y - 14, 12, 14);
    c.r(col, x - 6, y - 13, 12, 11);
    c.r(INK, x - 2, y, 4, 1);
    c.r(col, x - 1, y - 2, 2, 2);
    match kind {
        '!' => {
            c.r(INK, x - 1, y - 11, 2, 5);
            c.r(INK, x - 1, y - 5, 2, 2);
        }
        'v' => {
            for (a, b) in [(-4, -8), (-3, -7), (-2, -6), (-1, -7), (0, -8), (1, -9), (2, -10)] {
                c.r(INK, x + a, y + b, 2, 2);
            }
        }
        _ => {
            for i in 0..3 {
                c.r(INK, x - 4 + i * 3, y - 8 - (i == (t / 14 % 3) as i32) as i32, 2, 2);
            }
        }
    }
}

pub fn draw(c: &mut Canvas, w: &World, time: Time, near: bool, d: &Deco) {
    let t = w.t;
    let theme = w.floors.get(w.at).map_or(0, |f| f.theme);
    room(c, d, theme);
    let here = || w.agents.iter().filter(|a| a.floor == w.at);
    enum E {
        Desk(usize),
        Man(usize),
        Sofa,
        Cat,
        Table,
        Plant(i32, i32),
    }
    let mut list = vec![(126, E::Sofa), (155, E::Table), (79, E::Plant(192, 80)), (176, E::Plant(222, 177))];
    let cats = CATS.get(d.kind(Part::Cat, own(Part::Cat, theme, w.at)));
    if cats.is_some() {
        list.push((161, E::Cat));
    }
    list.extend(DESK.iter().enumerate().map(|(i, d)| (d.1 + 21, E::Desk(i))));
    list.extend(w.agents.iter().enumerate().filter(|(_, a)| a.floor == w.at).map(|(i, a)| (a.y.round() as i32, E::Man(i))));
    list.sort_by_key(|e| e.0);
    for (_, e) in &list {
        match *e {
            E::Desk(i) => desk(c, i, here().find(|a| a.seat == i && !a.kid())),
            E::Sofa => sofa(c, SOFAS[d.kind(Part::Sofa, 0)]),
            E::Cat => cat(c, t, *cats.unwrap_or(&CATS[0])),
            E::Table => table(c),
            E::Plant(x, y) => plant(c, x, y, d.kind(Part::Plant, 0)),
            E::Man(i) => {
                let p = &w.agents[i];
                let (x, y, at) = (p.x.round() as i32, p.y.round() as i32, p.arrived());
                let sit = at && p.st == St::Work && !p.kid();
                if !sit {
                    c.a(0, 51, x - 6, y - 1, 12, 2);
                }
                let pose = Pose {
                    f: t / if at && !sit { 9 } else { 5 } % 2 == 1,
                    walk: !at,
                    sit,
                    wave: at && p.st == St::Wait,
                    tab: at && p.st == St::Work && p.kid(),
                    mug: at && p.st == St::Rest,
                    blink: (t + p.seat as u32 * 37) % 110 < 4,
                    bob: if at && !sit { ((t / 28 + p.seat as u32) % 2) as i32 } else { 0 },
                };
                person(c, p, x, if sit { y + 7 } else { y }, &pose);
            }
        }
    }
    let ambient = match time {
        Time::Day => 0xffffff,
        Time::Eve => 0xe3a59c,
        Time::Night => 0x8584b4,
    };
    if time != Time::Day {
        for p in &mut c.px {
            let f = |k: u32| ((*p >> k & 255) * (ambient >> k & 255) / 255) << k;
            *p = f(16) | f(8) | f(0);
        }
    }
    if time != Time::Night {
        let (k, col) = if time == Time::Day { (0.12, 0xfff2c0) } else { (0.13, 0xff9a5a) };
        for j in 0..62 {
            c.add(col, k, WINDOW + 10 + j / 2, 76 + j, 38, 1);
        }
    }
    let k = match time {
        Time::Day => 0.05,
        Time::Eve => 0.2,
        Time::Night => 0.32,
    };
    for p in here().filter(|p| p.arrived() && p.st != St::Rest && !p.kid()) {
        let (x, y) = (DESK[p.seat].0 as f32, DESK[p.seat].1 as f32);
        c.glow(x + 36., y + 4., 30., 0xff9d45, k * 0.62, 0.6);
        c.glow(x + 22., y - 8., 12., 0x4f7f9a, k * 0.4, 1.);
    }
    if time != Time::Day {
        c.glow(271., 130., 58., 0xffa552, k * 0.75, 0.6);
        c.glow(252., 46., 24., 0xffc27a, k * 0.7, 0.9);
    }
    sky(c, time, t);
    // What has to be read is not as dark as the room.
    let lit = |c: u32| {
        let f = |k: u32| ((c >> k & 255) * ((ambient >> k & 255) + 255) / 510) << k;
        f(16) | f(8) | f(0)
    };
    entrance(c, w, d, t, &lit);
    limits(c, d, &lit);
    for p in here().filter(|p| p.arrived()) {
        let (x, y) = (p.x.round() as i32, p.y.round() as i32 - if p.style == 2 { 29 } else { 27 });
        if p.st == St::Wait {
            bubble(c, x, y - (t / 8 % 2) as i32, 0xff8f4a, '!', t);
        } else if p.flash > 0 {
            bubble(c, x, y, 0xc5e07a, 'v', t);
        } else if p.st == St::Rest && (t / 90 + p.seat as u32 * 2) % 5 == 0 {
            bubble(c, x, y, 0xfff4e2, '.', t);
        }
    }
    if near {
        board(c, NEAR, true);
    }
}
