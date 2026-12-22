#![windows_subsystem = "windows"]
//! Agent Office: a tiny always-on-top pixel office. Plain Win32, no GPU, no browser.
mod edit;
mod font;
mod hook;
mod panel;
mod run;
mod scene;
mod setup;
mod team;
mod ui;
mod world;

use hook::Kind;
use scene::{Canvas, Deco, Look, Part, Time};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::collections::HashMap;
use team::{Team, Who};
use ui::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetTickCount64};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use world::{St, World};

// Defined here to avoid pulling in the whole Controls module.
const WM_MOUSELEAVE: u32 = 0x02a3;
const ANIM: usize = 1;
const SWEEP: usize = 2;
const ASKS: usize = 3;
/// Buttons ignore clicks for this long after they appear, so a click meant for something else
/// cannot allow anything.
const GUARD: u64 = 700;
const MARGIN: f32 = 12.;
const TOP: f32 = 6.;
const PILL: f32 = 40.;
/// Frames of a ride between floors, and the thickness of the ceiling between them.
const RIDE: i32 = 11;
const SLAB: i32 = 6;

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Face(usize),
    Toggle,
    Floor(usize),
    Allow(usize),
    Deny(usize),
    Inert,
    /// The task list: the field, one task, and what can be done with it.
    Board,
    Write,
    Task(u32),
    Stop(u32),
    Again(u32),
    Drop(u32),
    Login(Who),
    /// Changing the room.
    Part(Part),
    Light,
    Reset,
    Done,
}

/// What must happen outside the app borrow, because Windows calls back into us.
enum After {
    Nothing,
    Write,
    Login(Who),
}

/// Class name of the window. Tests use their own, beside the real office.
pub fn name() -> String {
    std::env::var("AGENT_OFFICE_NAME").unwrap_or_else(|_| "AgentOffice".into())
}

const NO: &str = "Deny";
const YES: &str = "Allow";

/// Paper of a speech bubble.
const FACE: u32 = 0xfff4e2;

type Hit = (i32, i32, i32, i32, Act);

struct App {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
    dpi: f32,
    text: Text,
    world: World,
    open: bool,
    forced: Option<Time>,
    /// Room pixel size and position on the window; the buffers are dropped when folded.
    zoom: i32,
    room_at: (i32, i32),
    room: Option<(Canvas, Canvas)>,
    base: Surf,
    pop: Surf,
    pop_at: (i32, i32),
    /// The bubble has its tail on the right side, or on the left one.
    tail: Option<bool>,
    hits: Vec<Hit>,
    pop_hits: Vec<Hit>,
    hover: Option<Act>,
    rate: u32,
    /// Id and index of the floor drawn last.
    on: (u32, usize),
    /// The picture we ride away from, whether up, and the frame.
    ride: Option<(Vec<u32>, bool, i32)>,
    asking: bool,
    /// The request the buttons belong to and when it got on the screen.
    shown: (String, u64),
    team: Team,
    runs: HashMap<u32, run::Group>,
    file: std::path::PathBuf,
    /// Project that keeps its floor although it has no tasks yet.
    extra: Option<(String, String)>,
    draft: String,
    editing: bool,
    /// We stand in front of the task board.
    board: bool,
    /// We are changing the room, and what every project has chosen.
    deco: bool,
    looks: HashMap<String, Look>,
    /// Text on the walls, laid over the pixel room.
    over: Surf,
    /// The field on the window, the opened task and how far the list is scrolled.
    field: (i32, i32, i32, i32),
    unfold: Option<u32>,
    scroll: i32,
    /// When the limits were asked, and until when a sign-in is expected.
    asked: u64,
    login: u64,
}

fn now() -> u64 {
    unsafe { GetTickCount64() / 1000 }
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs `f` unless the app is already busy (a nested message during a system call).
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// One frame of a ride: both floors with the ceiling between them.
fn ride(from: &[u32], to: &[u32], up: bool, k: i32) -> Vec<u32> {
    let (w, h) = (scene::W, scene::H);
    let t = k as f32 / RIDE as f32;
    let t = t * t * (3. - 2. * t);
    let gone = ((h + SLAB) as f32 * t).round() as i32;
    let (top, low, cut) = if up { (to, from, gone - SLAB) } else { (from, to, h - gone) };
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        if y < cut {
            out.extend_from_slice(&top[((y + h - cut) * w) as usize..][..w as usize]);
        } else if y < cut + SLAB {
            out.extend(std::iter::repeat_n(if y == cut { 0x6b5560 } else { 0x3a2e38 }, w as usize));
        } else {
            out.extend_from_slice(&low[((y - cut - SLAB) * w) as usize..][..w as usize]);
        }
    }
    out
}

impl App {
    fn time(&self) -> Time {
        self.forced.unwrap_or_else(|| {
            let h = unsafe {
                let mut t = std::mem::zeroed();
                GetLocalTime(&mut t);
                t.wHour
            };
            match h {
                7..=15 => Time::Day,
                16..=20 => Time::Eve,
                _ => Time::Night,
            }
        })
    }

    /// Rebuilds everything that is not the moving picture.
    fn layout(&mut self) {
        if self.open {
            self.layout_room();
        } else {
            self.layout_pill();
        }
        self.paint(true);
    }

    /// The folded office: a pill with faces at the top of the screen.
    fn layout_pill(&mut self) {
        let s = self.dpi;
        let d = |v: f32| (v * s).round();
        // Subagents are only seen in the room, unless one of them waits.
        let mut order: Vec<usize> = (0..self.world.agents.len()).filter(|&i| !self.world.agents[i].kid() || self.world.agents[i].st == St::Wait).collect();
        let n = order.len();
        let ask = self.world.waiting();
        // Folded: a short request fits with its buttons, a longer one must be opened first.
        let (bw_no, bw_yes) = (self.button_w(NO), self.button_w(YES));
        let ask = ask.map(|i| {
            let a = &self.world.agents[i];
            let (why, what) = a.lines();
            // Only a command explains itself without the line above it.
            let fits = a.buttons().1 && why == hook::RUN && what.chars().count() <= 48 && !what.contains('\n');
            if fits { (i, what, Font::Mono, true) } else { (i, why.to_string(), Font::Body, false) }
        });
        let quick = ask.as_ref().map_or(0., |q| self.text.measure(&q.1, q.2, 4000).0 as f32 + d(16.) + if q.3 { bw_no + bw_yes + d(14.) } else { 0. });
        let floors = self.world.floors.len();
        let split = floors.saturating_sub(1) as f32 * d(9.);
        let pill = d(4.) + n as f32 * d(36.) + split + d(2.) + quick + d(32.) + d(4.);
        let w = pill as i32 + 2 * d(MARGIN) as i32;
        let h = (d(TOP) + d(PILL) + d(MARGIN)) as i32;
        self.resize(w, h, unsafe { GetSystemMetrics(SM_CXSCREEN) });

        let mut b = std::mem::take(&mut self.base);
        if (b.w, b.h) != (w, h) {
            b = Surf::new(w, h);
        } else {
            b.px.fill(0);
        }
        self.hits.clear();
        let (px, py, ph) = ((w as f32 - pill) / 2., d(TOP), d(PILL));
        let px = px.floor();
        b.shadow(px, py + d(2.), pill, ph, ph / 2., d(9.), 0.35);
        b.rrect(px, py, pill, ph, ph / 2., PANEL, 1.);
        let mut x = px + d(4.);
        let cy = py + d(4.);
        order.sort_by_key(|&i| self.world.agents[i].floor);
        let mut last = None;
        for i in order {
            let a = &self.world.agents[i];
            if last.is_some_and(|f| f != a.floor) {
                b.rrect(x + d(2.), cy + d(8.), s.max(1.), d(16.), 0., DIM, 0.35);
                x += d(9.);
            }
            last = Some(a.floor);
            let sz = d(32.);
            let ring = if a.st == St::Wait {
                Some((ACCENT, 1.))
            } else if self.hover == Some(Act::Face(i)) {
                Some((0xffffff, 0.2))
            } else {
                None
            };
            if let Some((c, k)) = ring {
                b.rrect(x, cy, sz, sz, sz / 2., c, k);
                b.rrect(x + d(2.), cy + d(2.), sz - 2. * d(2.), sz - 2. * d(2.), sz / 2., PANEL, 1.);
            }
            b.face(a, x + d(2.), cy + d(2.), sz - 2. * d(2.), if a.st == St::Rest { 0.5 } else { 1. });
            if a.st == St::Wait {
                let q = d(15.);
                let (bx, by) = (x + sz - d(12.), cy - d(3.));
                b.rrect(bx - d(1.5), by - d(1.5), q + 2. * d(1.5), q + 2. * d(1.5), q, PANEL, 1.);
                b.rrect(bx, by, q, q, q / 2., ACCENT, 1.);
                let m = bx + q / 2.;
                b.rrect(m - s, by + d(3.5), 2. * s, d(5.), s, ON_ACCENT, 1.);
                b.rrect(m - s, by + d(9.5), 2. * s, 2. * s, s, ON_ACCENT, 1.);
            }
            self.hits.push((x as i32, py as i32, d(36.) as i32, ph as i32, Act::Face(i)));
            x += d(36.);
        }
        x += d(2.);
        if let Some((i, t, font, buttons)) = &ask {
            let (tw, th) = self.text.measure(t, *font, 4000);
            self.text.draw(&mut b, t, *font, INK, (x + d(8.)) as i32, (py + (ph - th as f32) / 2.) as i32, tw + 1, th);
            if *buttons {
                let at = x + d(20.) + tw as f32;
                let mut hits = std::mem::take(&mut self.hits);
                self.button(&mut b, &mut hits, ui::PILL, NO, Act::Deny(*i), at, cy, bw_no);
                self.button(&mut b, &mut hits, ui::PILL, YES, Act::Allow(*i), at + bw_no + d(4.), cy, bw_yes);
                self.hits = hits;
            }
            x += quick;
        }
        if self.hover == Some(Act::Toggle) {
            b.rrect(x, cy, d(32.), d(32.), d(16.), RAISED, 1.);
        }
        self.arrow(&mut b, x + d(16.), cy + d(16.), false, DIM);
        self.hits.push((x as i32, py as i32, d(36.) as i32, ph as i32, Act::Toggle));

        self.pop = Surf::default();
        self.pop_hits.clear();
        self.over = Surf::default();
        self.base = b;
    }

    /// Fold arrow: two short strokes made of dots.
    pub fn arrow(&self, b: &mut Surf, cx: f32, cy: f32, up: bool, c: u32) {
        let s = self.dpi;
        let steps = (8. * s) as i32;
        for k in -steps..=steps {
            let o = k as f32 / steps as f32 * 4. * s;
            let v = if up { o.abs() - 2. * s } else { 2. * s - o.abs() };
            b.rrect(cx + o - 0.75 * s, cy + v - 0.75 * s, 1.5 * s, 1.5 * s, 0.75 * s, c, 0.8);
        }
    }

    fn button_w(&self, s: &str) -> f32 {
        self.text.measure(s, Font::Bold, 4000).0 as f32 + (28. * self.dpi).round()
    }

    #[allow(clippy::too_many_arguments)]
    fn button(&self, b: &mut Surf, hits: &mut Vec<Hit>, skin: Skin, label: &str, act: Act, x: f32, y: f32, w: f32) {
        let h = (32. * self.dpi).round();
        let (yes, hot) = (matches!(act, Act::Allow(_) | Act::Face(_)), self.hover == Some(act));
        let bg = match (yes, hot) {
            (true, false) => ACCENT,
            (true, true) => 0xffb185,
            (false, false) => skin.button,
            (false, true) => skin.hot,
        };
        if skin.round {
            b.rrect(x, y, w, h, h / 2., bg, 1.);
        } else {
            b.block(x, y, w, h, self.zoom as f32, bg, 1.);
        }
        let (tw, th) = self.text.measure(label, Font::Bold, 4000);
        self.text.draw(b, label, Font::Bold, if yes { ON_ACCENT } else { skin.ink }, (x + (w - tw as f32) / 2.) as i32, (y + (h - th as f32) / 2.) as i32, tw + 1, th);
        hits.push((x as i32, y as i32, w as i32, h as i32, act));
    }

    fn field_on_screen(&self) -> (i32, i32, i32, i32) {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(self.hwnd, &mut r) };
        (r.left + self.field.0, r.top + self.field.1, self.field.2, self.field.3)
    }

    /// What the selected person says, in a speech bubble.
    fn build_pop(&mut self) {
        self.pop = Surf::default();
        self.pop_hits.clear();
        let Some(i) = self.world.sel.filter(|_| !self.board) else { return };
        let s = self.dpi;
        let d = |v: f32| (v * s).round();
        let a = &self.world.agents[i];
        let (pad, m, max) = (d(10.), d(8.), if a.st == St::Wait && a.lines().1.len() > 120 { d(330.) } else { d(216.) } as i32);
        let (first, mut second) = a.lines();
        let (can, mut allow) = a.buttons();
        // The room is the limit: what does not fit is cut, and then it cannot be allowed here.
        let tall = (scene::H * self.zoom) as f32 - d(130.);
        while self.text.measure(&second, Font::Mono, max).1 as f32 > tall {
            allow = false;
            let n = second.chars().count() * 4 / 5;
            second = second.chars().take(n).collect::<String>() + "…";
        }
        let lines: Vec<(&str, Font, u32)> = match a.st {
            St::Wait => vec![(first, Font::Body, PAPER.dim), (&second, Font::Mono, PAPER.ink), (if can && !allow { "See the full request in the agent's window." } else { "" }, Font::Body, PAPER.dim)],
            _ => vec![(first, Font::Bold, PAPER.ink), (&second, Font::Body, PAPER.dim)],
        };
        let lines: Vec<_> = lines.into_iter().filter(|l| !l.0.is_empty()).collect();
        let sizes: Vec<_> = lines.iter().map(|l| self.text.measure(l.0, l.1, max)).collect();
        let mut iw = sizes.iter().map(|q| q.0).max().unwrap_or(0) as f32;
        let mut ih = sizes.iter().map(|q| q.1 as f32 + d(5.)).sum::<f32>() - d(5.);
        let (no, yes) = (self.button_w(NO), if allow { self.button_w(YES) + d(6.) } else { 0. });
        if can {
            iw = iw.max(no + yes);
            ih += d(8.) + d(32.);
        }
        let (w, h) = (iw + 2. * pad, ih + 2. * pad);
        let mut b = Surf::new((w + 2. * m) as i32, (h + 2. * m) as i32);
        let z = self.zoom as f32;
        b.block(m - z, m - z, w + 2. * z, h + 2. * z, z, PAPER.ink, 1.);
        b.block(m, m, w, h, z, FACE, 1.);
        let (x, mut y) = (m + pad, m + pad);
        for (l, q) in lines.iter().zip(&sizes) {
            self.text.draw(&mut b, l.0, l.1, l.2, x as i32, y as i32, q.0 + 1, q.1);
            y += q.1 as f32 + d(5.);
        }
        let mut hits = vec![];
        if can {
            y += d(3.);
            self.button(&mut b, &mut hits, PAPER, NO, Act::Deny(i), x, y, no);
            if allow {
                self.button(&mut b, &mut hits, PAPER, YES, Act::Allow(i), x + no + d(6.), y, yes - d(6.));
            }
        }
        hits.push((m as i32, m as i32, w as i32, h as i32, Act::Inert));
        self.pop_hits = hits;
        self.pop = b;
    }

    fn place_pop(&mut self) {
        let Some(i) = self.world.sel else { return };
        self.tail = None;
        if self.pop.w == 0 {
            return;
        }
        let (a, z) = (&self.world.agents[i], self.zoom as f32);
        let (rw, rh, m) = (scene::W * self.zoom, scene::H * self.zoom, (8. * self.dpi).round() as i32);
        let edge = (6. * self.dpi) as i32 - m;
        let mut x = ((a.x + 15.) * z) as i32 - m;
        self.tail = Some(false);
        if x + self.pop.w > rw - edge {
            x = ((a.x - 15.) * z) as i32 + m - self.pop.w;
            self.tail = Some(true);
        }
        let y = ((a.y - 16.) * z) as i32 - self.pop.h / 2;
        self.pop_at = (self.room_at.0 + x.clamp(edge, (rw - self.pop.w - edge).max(edge)), self.room_at.1 + y.clamp(edge, (rh - self.pop.h - edge).max(edge)));
    }

    fn resize(&mut self, w: i32, h: i32, screen: i32) {
        if (w, h) == (self.w, self.h) {
            return;
        }
        unsafe {
            let (bmp, bits) = dib(self.dc, w, h);
            if bmp.is_null() {
                return;
            }
            let prev = SelectObject(self.dc, bmp as _);
            if self.bmp.is_null() {
                self.old = prev;
            } else {
                DeleteObject(self.bmp as _);
            }
            (self.bmp, self.bits, self.w, self.h) = (bmp, bits, w, h);
            SetWindowPos(self.hwnd, HWND_TOPMOST, (screen - w) / 2, 0, w, h, SWP_NOACTIVATE | SWP_NOREDRAW);
        }
    }

    /// Draws one frame. Skips all work when the picture did not change.
    fn paint(&mut self, force: bool) {
        let len = (self.w * self.h) as usize;
        if self.base.px.len() != len || self.bits.is_null() {
            return;
        }
        let time = self.time();
        if self.open {
            let (new, old) = self.room.get_or_insert_with(|| (Canvas::new(scene::W, scene::H), Canvas::new(scene::W, scene::H)));
            std::mem::swap(new, old);
            let look = self.world.floors.get(self.world.at).and_then(|f| self.looks.get(&f.root.to_lowercase())).copied().unwrap_or_default();
            let hot = if let Some(Act::Floor(f)) = self.hover { Some(f) } else { None };
            let login = if let Some(Act::Login(w)) = self.hover { Some(w as usize) } else { None };
            scene::draw(new, &self.world, time, self.board, &Deco { look, limits: &self.team.limits, hot, login });
            if !force && self.ride.is_none() && new.px == old.px {
                return;
            }
        }
        let out = unsafe { std::slice::from_raw_parts_mut(self.bits, len) };
        if force {
            out.copy_from_slice(&self.base.px);
        }
        if self.open {
            self.place_pop();
            let (z, (ox, oy)) = (self.zoom, self.room_at);
            let (rw, rh) = (scene::W * z, scene::H * z);
            let c = &self.room.as_ref().unwrap().0;
            let mix = self.ride.as_ref().map(|(from, up, k)| ride(from, &c.px, *up, *k));
            let shot = mix.as_ref().unwrap_or(&c.px);
            let r = (12. * self.dpi).round() as i32;
            for y in 0..rh {
                let src = &shot[(y / z * scene::W) as usize..][..scene::W as usize];
                let at = ((oy + y) * self.w + ox) as usize;
                for (cell, &p) in out[at..at + rw as usize].chunks_exact_mut(z as usize).zip(src) {
                    cell.fill(0xff000000 | p);
                }
                if y < r || y >= rh - r {
                    for x in (0..r).chain(rw - r..rw) {
                        let k = (0.5 - dist(x, y, 0., 0., rw as f32, rh as f32, r as f32)).clamp(0., 1.);
                        if k < 1. {
                            let i = at + x as usize;
                            out[i] = over(self.base.px[i], tint(src[(x / z) as usize], k));
                        }
                    }
                }
            }
            let still = self.ride.is_none();
            if still && self.over.w == rw {
                for y in 0..rh {
                    let row = &self.over.px[(y * rw) as usize..][..rw as usize];
                    let at = ((oy + y) * self.w + ox) as usize;
                    for (o, &s) in out[at..at + rw as usize].iter_mut().zip(row) {
                        if s != 0 {
                            *o = over(*o, s);
                        }
                    }
                }
            }
            for y in 0..if still { self.pop.h } else { 0 } {
                for x in 0..self.pop.w {
                    let s = self.pop.px[(y * self.pop.w + x) as usize];
                    if s != 0 {
                        let i = ((self.pop_at.1 + y) * self.w + self.pop_at.0 + x) as usize;
                        if let Some(o) = out.get_mut(i) {
                            *o = over(*o, s);
                        }
                    }
                }
            }
            if let (true, Some(right), Some(i)) = (still, self.tail, self.world.sel) {
                // A few steps from the bubble to the mouth.
                let m = (8. * self.dpi).round() as i32;
                let a = &self.world.agents[i];
                let edge = if right { self.pop_at.0 + self.pop.w - m } else { self.pop_at.0 + m };
                let top = self.pop_at.1 + m + 5 * z;
                let cy = (oy + ((a.y - 15.) * z as f32) as i32).clamp(top, (self.pop_at.1 + self.pop.h - m - 5 * z).max(top));
                let mut put = |k: i32, half: i32, c: u32| {
                    let x = if right { edge + k * z } else { edge - (k + 1) * z };
                    for y in cy - half * z..cy + (half + 1) * z {
                        for x in x..x + z {
                            if let Some(o) = out.get_mut((y * self.w + x) as usize) {
                                *o = 0xff000000 | c;
                            }
                        }
                    }
                };
                for k in 0..4 {
                    put(k, 3 - k, PAPER.ink);
                    if k < 3 {
                        put(k, 2 - k, FACE);
                    }
                }
            }
        }
        unsafe {
            let size = SIZE { cx: self.w, cy: self.h };
            let zero = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(self.hwnd, null_mut(), null(), &size, self.dc, &zero, 0, &blend, ULW_ALPHA);
        }
    }

    /// 30 frames a second while someone walks, 15 otherwise, no timer when folded.
    fn pace(&mut self) {
        let want = match (self.open, self.world.moving() || self.ride.is_some()) {
            (false, _) => 0,
            (true, true) => 33,
            (true, false) => 66,
        };
        if want != self.rate {
            self.rate = want;
            unsafe {
                if want == 0 {
                    KillTimer(self.hwnd, ANIM);
                } else {
                    SetTimer(self.hwnd, ANIM, want, None);
                }
            }
        }
    }

    fn refresh(&mut self) {
        if self.editing && !(self.open && self.board) {
            // The typing window goes in the same moment as the board under it; the draft is kept.
            if let Some(t) = edit::text() {
                self.draft = t.trim().to_string();
                self.editing = false;
                edit::hide();
                unsafe { PostMessageW(self.hwnd, edit::CLOSE, 0, 0) };
            }
        }
        let at = self.world.at;
        let id = self.world.floors.get(at).map_or(0, |f| f.id);
        if id != self.on.0 {
            if let Some((now, _)) = self.room.as_ref().filter(|_| self.open && id != 0 && self.on.0 != 0) {
                self.ride = Some((now.px.clone(), at >= self.on.1, 0));
            }
        }
        self.on = (id, at);
        self.layout();
        self.pace();
        // Look every second whether a request was answered in Claude Code.
        let asking = self.world.asking();
        if asking != self.asking {
            self.asking = asking;
            unsafe {
                if asking {
                    SetTimer(self.hwnd, ASKS, 1000, None);
                } else {
                    KillTimer(self.hwnd, ASKS);
                }
            }
        }
        // The buttons on the screen changed owner: start the guard time again.
        let of = |h: &Vec<Hit>| h.iter().find_map(|h| if let Act::Deny(i) = h.4 { Some(i) } else { None });
        let key = of(&self.pop_hits).or(of(&self.hits)).map_or(String::new(), |i| self.world.agents[i].ask_key() + if self.open { "o" } else { "f" });
        if key != self.shown.0 {
            self.shown = (key, unsafe { GetTickCount64() });
        }
    }

    /// After any change of the list: floors, new runs, the file.
    fn pump(&mut self) {
        let all: Vec<(String, String)> = self.team.tasks.iter().map(|t| (t.root.clone(), t.name.clone())).chain(self.extra.clone()).collect();
        self.world.pin(all.iter().map(|p| (p.0.as_str(), p.1.as_str())));
        for job in self.team.next(now()) {
            self.runs.insert(job.serial, run::start(self.hwnd, job));
        }
        self.board &= !self.world.floors.is_empty();
        // Never a half-written list, even if the power goes.
        let part = self.file.with_extension("new");
        if self.file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, self.team.save()).is_ok() {
            let _ = std::fs::rename(&part, &self.file);
        }
        self.refresh();
    }

    fn kill(&mut self, serials: Vec<u32>) {
        for s in serials {
            if let Some(g) = self.runs.get(&s) {
                g.kill(); // closed when its thread reports the end
            }
        }
    }

    fn read_mail(&mut self) {
        let mut done = false;
        for m in run::mail() {
            match m {
                run::Mail::Done(o) => {
                    if let Some(g) = self.runs.remove(&o.serial) {
                        g.close();
                    }
                    self.team.finish(o, now());
                    done = true;
                }
                run::Mail::Session(serial, id) => {
                    self.team.session(serial, id);
                    done = true;
                }
                run::Mail::Limits(w, l) => {
                    if w == Who::Claude && !l.out {
                        self.login = 0;
                    }
                    self.team.set_limits(w, l, now());
                    done |= self.team.open();
                }
            }
        }
        if done {
            self.pump();
        } else {
            self.refresh();
        }
    }

    /// Asks for the limits now and then, and not at all while the office is folded and idle.
    fn ask_limits(&mut self) {
        let t = now();
        let every = if t < self.login { 20 } else if self.team.open() { 300 } else if self.open { 900 } else { return };
        if self.asked == 0 || t >= self.asked + every {
            self.asked = t.max(1);
            run::limits(self.hwnd);
        }
    }

    fn submit(&mut self, text: String) {
        let Some(f) = self.world.floors.get(self.world.at).filter(|_| !text.trim().is_empty()) else { return };
        let (root, name) = (f.root.clone(), f.name.clone());
        self.team.add(&root, &name, text.trim());
        self.draft.clear();
        self.scroll = 0;
        self.pump();
    }

    fn toggle(&mut self) {
        self.open = !self.open;
        self.board = false;
        self.deco = false;
        self.world.animate = self.open;
        if !self.open {
            self.room = None;
            self.ride = None;
            self.world.settle();
        }
        self.refresh();
    }

    fn hit(&self, x: i32, y: i32) -> Option<Act> {
        let find = |v: &[Hit], ox: i32, oy: i32| v.iter().find(|h| (h.0..h.0 + h.2).contains(&(x - ox)) && (h.1..h.1 + h.3).contains(&(y - oy))).map(|h| h.4);
        find(if self.ride.is_some() { &[] } else { &self.pop_hits }, self.pop_at.0, self.pop_at.1).or_else(|| find(&self.hits, 0, 0)).or_else(|| self.man_at(x, y).map(Act::Face))
    }

    fn man_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.open {
            return None;
        }
        let (rx, ry) = ((x - self.room_at.0) as f32 / self.zoom as f32, (y - self.room_at.1) as f32 / self.zoom as f32);
        let far = |i: &usize| (self.world.agents[*i].x - rx).hypot(self.world.agents[*i].y - 13. - ry);
        (0..self.world.agents.len()).filter(|&i| self.world.agents[i].floor == self.world.at && far(&i) < 16.).min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    fn click(&mut self, x: i32, y: i32) -> After {
        let act = self.hit(x, y);
        match act {
            Some(Act::Toggle) => {
                self.toggle();
                return After::Nothing;
            }
            Some(Act::Face(i)) => {
                if self.board {
                    self.board = false;
                    self.world.go(self.world.agents[i].floor);
                    self.world.sel = Some(i);
                    self.refresh();
                    return After::Nothing;
                }
                if self.world.agents[i].floor != self.world.at {
                    self.world.go(self.world.agents[i].floor);
                    self.world.sel = Some(i);
                    if self.open { self.refresh() } else { self.toggle() }
                    return After::Nothing;
                }
                if !self.open {
                    self.world.sel = Some(i);
                    self.toggle();
                    return After::Nothing;
                }
                self.world.sel = if self.world.sel == Some(i) { None } else { Some(i) };
            }
            Some(Act::Floor(f)) => self.world.go(f),
            Some(Act::Allow(i) | Act::Deny(i)) => {
                if unsafe { GetTickCount64() } - self.shown.1 < GUARD {
                    return After::Nothing;
                }
                self.world.answer(i, matches!(act, Some(Act::Allow(_))));
            }
            Some(Act::Inert) => return After::Nothing,
            Some(Act::Board) => {
                self.board = !self.board;
                self.world.sel = None;
            }
            Some(Act::Write) => return After::Write,
            Some(Act::Login(w)) => {
                self.login = now() + 600;
                return After::Login(w);
            }
            Some(Act::Task(id)) if !self.board => {
                (self.board, self.unfold, self.scroll) = (true, Some(id), 0);
                self.world.sel = None;
            }
            Some(Act::Task(id)) => self.unfold = if self.unfold == Some(id) { None } else { Some(id) },
            Some(Act::Stop(id)) => {
                let dead = self.team.stop(id);
                self.kill(dead);
                self.pump();
            }
            Some(Act::Again(id)) => {
                self.team.again(id);
                self.pump();
            }
            Some(Act::Drop(id)) => {
                let dead = self.team.drop_task(id);
                self.kill(dead);
                self.pump();
            }
            Some(Act::Part(p)) => {
                let (at, look) = (self.world.at, self.look());
                let own = scene::own(p, self.world.floors.get(at).map_or(0, |f| f.theme), at);
                scene::next_kind(self.looks.entry(look).or_default(), p, own);
                self.save_look();
            }
            Some(Act::Light) => {
                let i = LIGHTS.iter().position(|l| *l == self.forced).unwrap_or(0);
                self.forced = LIGHTS[(i + 1) % LIGHTS.len()];
                self.save_look();
            }
            Some(Act::Reset) => {
                self.looks.remove(&self.look());
                self.forced = None;
                self.save_look();
            }
            Some(Act::Done) => self.deco = false,
            None => self.world.sel = None,
        }
        self.refresh();
        After::Nothing
    }

    /// The key of this floor in `looks`.
    fn look(&self) -> String {
        self.world.floors.get(self.world.at).map_or(String::new(), |f| f.root.to_lowercase())
    }

    /// One line for the light, then one for each project: its numbers and its folder.
    fn save_look(&self) {
        let mut s = format!("{}\n", LIGHTS.iter().position(|l| *l == self.forced).unwrap_or(0));
        for (root, look) in &self.looks {
            s += &format!("{} {root}\n", look.map(|n| n.to_string()).concat());
        }
        let (file, part) = (self.file.with_file_name("look"), self.file.with_file_name("look.new"));
        if file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, s).is_ok() {
            let _ = std::fs::rename(&part, &file);
        }
    }

    fn load_look(&mut self) {
        let s = std::fs::read_to_string(self.file.with_file_name("look")).unwrap_or_default();
        let mut lines = s.lines();
        self.forced = lines.next().and_then(|l| l.parse().ok()).and_then(|i: usize| LIGHTS.get(i).copied()).flatten();
        self.looks = lines.filter_map(look_line).collect();
    }

    fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi as f32 / 96.;
        self.text = Text::new(self.dpi);
        self.refresh();
    }
}

const LIGHTS: [Option<Time>; 4] = [None, Some(Time::Day), Some(Time::Eve), Some(Time::Night)];

/// A project and its choices. Numbers from a newer version that we do not know count as untouched.
fn look_line(l: &str) -> Option<(String, Look)> {
    let (n, root) = l.split_once(' ')?;
    let mut look = Look::default();
    for (k, c) in n.chars().enumerate().take(look.len()) {
        look[k] = c.to_digit(10).map(|v| v as u8).filter(|v| *v <= scene::PARTS[k].1)?;
    }
    Some((root.into(), look))
}

/// Opens the field for typing, or the folder dialog when there is no project yet.
unsafe fn write(hwnd: HWND) {
    if with(|a| a.world.floors.is_empty()) == Some(true) && !add_project(hwnd) {
        return;
    }
    let Some((at, font, text)) = with(|a| {
        (a.editing, a.board) = (true, true);
        a.world.sel = None;
        // The floor stays while the user writes for it.
        a.extra = a.world.floors.get(a.world.at).map(|f| (f.root.clone(), f.name.clone()));
        a.pump();
        (a.field_on_screen(), a.text.font(Font::Body), a.draft.clone())
    }) else {
        return;
    };
    edit::open(hwnd, at, font, &text);
}

unsafe fn add_project(hwnd: HWND) -> bool {
    let Some(dir) = run::pick_folder(hwnd) else { return false };
    let root = hook::project(&dir);
    with(|a| {
        a.extra = Some((root.clone(), hook::file(&root).to_string()));
        a.pump();
        if let Some(f) = a.world.floor_of(&root) {
            a.world.go(f);
        }
        if a.open { a.refresh() } else { a.toggle() }
    });
    true
}

/// Closing the office also ends its agents.
unsafe fn quit(hwnd: HWND) {
    let busy = with(|a| a.team.busy()).unwrap_or(false);
    if !busy || MessageBoxW(hwnd, wide("Agents are still working on tasks. Stop them and quit?").as_ptr(), wide("Agent Office").as_ptr(), MB_YESNO | MB_ICONQUESTION | MB_TOPMOST) == IDYES {
        DestroyWindow(hwnd);
    }
}

/// Asks, then adds our hooks to the settings of the agents, or takes them out. True if the user agreed.
unsafe fn connect(hwnd: HWND, who: &[Kind], on: bool) {
    let say = |s: &str, flags: u32| MessageBoxW(hwnd, wide(s).as_ptr(), wide("Agent Office").as_ptr(), flags | MB_TOPMOST | MB_SETFOREGROUND);
    let files: Vec<String> = who.iter().filter_map(|&w| Some(setup::file(w)?.display().to_string())).collect();
    if files.is_empty() {
        return;
    }
    let (names, files) = (who.iter().map(|w| w.name()).collect::<Vec<_>>().join(", "), files.join("\n"));
    let ask = if on {
        format!("Connect to the office: {names}?\n\nThis adds hooks to:\n{files}\n\nNothing else in them changes, and a copy of the first version is kept beside each. If you move this program later, connect again.")
    } else {
        format!("Disconnect from the office: {names}?\n\nThis takes its hooks out of:\n{files}")
    };
    if say(&ask, MB_YESNO | MB_ICONQUESTION) != IDYES {
        return;
    }
    let bad: Vec<String> = who.iter().filter_map(|&w| setup::set(w, on).err()).collect();
    if !bad.is_empty() {
        say(&format!("Not everything worked:\n\n{}", bad.join("\n")), MB_ICONWARNING);
    } else if on {
        let codex = if who.contains(&Kind::Codex) { "\n\nCodex runs new hooks only after you have looked at them and trusted them. It will ask you, or open its hooks settings." } else { "" };
        say(&format!("Connected. New sessions will walk in by themselves; those already open may need a restart.{codex}"), MB_ICONINFORMATION);
    }
}

/// Offers to connect at the first start, and again only when the program has moved.
unsafe fn welcome(hwnd: HWND, dir: &std::path::Path) {
    let (note, me) = (dir.join("welcome"), std::env::current_exe().unwrap_or_default().display().to_string());
    let seen = std::fs::read_to_string(&note).is_ok_and(|s| s == me);
    if !seen && !setup::missing().is_empty() {
        connect(hwnd, &setup::missing(), true);
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(note, me);
    }
}

/// Where the task list lives: beside `bin` in a folder of its own, else in the user's profile.
fn data_dir() -> std::path::PathBuf {
    let own = || {
        let exe = std::env::current_exe().ok()?;
        let bin = exe.parent()?;
        bin.file_name()?.eq_ignore_ascii_case("bin").then(|| Some(bin.parent()?.join("data")))?
    };
    let home = || Some(std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("AgentOffice"));
    std::env::var_os("AGENT_OFFICE_DATA").map(Into::into).or_else(own).or_else(home).unwrap_or_default()
}

/// Runs outside the app borrow, because the menu pumps messages itself.
unsafe fn menu(hwnd: HWND) {
    let Some((open, forced, deco)) = with(|a| (a.open, a.forced, a.deco)) else { return };
    let (m, sub, crew) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu());
    let put = |m: HMENU, flags: u32, id: usize, s: &str| {
        AppendMenuW(m, MF_STRING | flags, id, wide(s).as_ptr());
    };
    let check = |on: bool| if on { MF_CHECKED } else { 0 };
    put(sub, check(forced.is_none()), 10, "By the clock");
    put(sub, check(forced == Some(Time::Day)), 11, "Day");
    put(sub, check(forced == Some(Time::Eve)), 12, "Evening");
    put(sub, check(forced == Some(Time::Night)), 13, "Night");
    put(m, 0, 1, if open { "Fold\tCtrl+Alt+O" } else { "Unfold\tCtrl+Alt+O" });
    // A tick is on the ones that call this program; the ones that are not installed are grey.
    let state: Vec<Option<bool>> = Kind::ALL.iter().map(|&k| setup::connected(k)).collect();
    for (i, k) in Kind::ALL.iter().enumerate() {
        put(crew, state[i].map_or(MF_GRAYED, check), 20 + i, k.name());
    }
    put(m, MF_POPUP, sub as usize, "Office light");
    put(m, check(deco), 6, "Change the room");
    put(m, MF_POPUP, crew as usize, "Agents");
    put(m, 0, 4, "Add a project…");
    put(m, 0, 3, "Quit");
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
    DestroyMenu(m);
    match id {
        1 => drop(with(App::toggle)),
        3 => quit(hwnd),
        4 => drop(add_project(hwnd)),
        6 => drop(with(|a| {
            if !a.open {
                a.toggle();
            }
            (a.deco, a.board, a.world.sel) = (!deco, false, None);
            a.refresh();
        })),
        20..=39 => {
            let i = id as usize - 20;
            connect(hwnd, &[Kind::ALL[i]], state[i] != Some(true));
        }
        10..=13 => drop(with(|a| {
            a.forced = LIGHTS[id as usize - 10];
            a.save_look();
            a.refresh();
        })),
        _ => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pos = || ((lp & 0xffff) as i16 as i32, (lp >> 16 & 0xffff) as i16 as i32);
    match msg {
        WM_TIMER if wp == ANIM => {
            with(|a| {
                let end = a.ride.as_mut().is_some_and(|r| {
                    r.2 += 1;
                    r.2 >= RIDE
                });
                if end {
                    a.ride = None;
                }
                if a.world.step(if a.rate == 33 { 1 } else { 2 }) || end {
                    a.refresh();
                } else {
                    a.paint(false);
                    a.pace();
                }
            });
        }
        WM_TIMER if wp == SWEEP => {
            with(|a| {
                if a.world.sweep(now(), alive) {
                    a.refresh();
                }
                a.ask_limits();
                // A limit may have ended since.
                if a.team.open() {
                    a.pump();
                }
            });
        }
        WM_TIMER if wp == ASKS => {
            with(|a| {
                if a.world.check_asks(alive) {
                    a.refresh();
                }
            });
        }
        WM_COPYDATA => {
            let c = &*(lp as *const COPYDATASTRUCT);
            if c.dwData != hook::MAGIC || c.lpData.is_null() {
                return 0;
            }
            let data = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
            if let Some(e) = std::str::from_utf8(data).ok().and_then(hook::Event::unpack) {
                let done = with(|a| {
                    a.world.hold = a.open && a.hover.is_some() || a.editing;
                    let calm = a.world.waiting().is_none();
                    a.world.event(e, now());
                    // Someone needs an answer: turn away from the board, unless it is in use.
                    if a.board && calm && !a.world.hold && a.world.waiting().is_some() {
                        a.board = false;
                    }
                    a.refresh();
                });
                return done.is_some() as LRESULT;
            }
            return 0;
        }
        WM_LBUTTONDOWN => {
            let (x, y) = pos();
            match with(|a| a.click(x, y)) {
                Some(After::Write) => write(hwnd),
                Some(After::Login(w)) => run::sign_in(w),
                _ => {}
            }
        }
        run::MAIL => drop(with(App::read_mail)),
        edit::SUBMIT => {
            if let Some(t) = edit::text() {
                edit::clear();
                with(|a| a.submit(t));
            }
        }
        edit::CLOSE => {
            if let Some(t) = edit::text() {
                edit::close();
                with(|a| {
                    a.draft = t.trim().to_string();
                    a.editing = false;
                    a.refresh();
                });
            }
        }
        WM_RBUTTONUP => menu(hwnd),
        WM_MOUSEWHEEL => {
            let up = (wp >> 16) as i16 > 0;
            with(|a| {
                if a.open && a.board {
                    let step = (45. * a.dpi) as i32;
                    a.scroll = (a.scroll + if up { -step } else { step }).max(0);
                    a.layout();
                    return;
                }
                // One ride at a time, or a quick wheel would fly past every floor.
                if a.open && a.ride.is_none() {
                    let at = a.world.at;
                    a.world.go(if up { at + 1 } else { at.wrapping_sub(1) });
                    a.refresh();
                }
            });
        }
        WM_MOUSEMOVE => {
            let (x, y) = pos();
            with(|a| {
                let h = a.hit(x, y);
                if h != a.hover {
                    a.hover = h;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    TrackMouseEvent(&mut t);
                    a.layout();
                }
                SetCursor(LoadCursorW(null_mut(), match h {
                    None | Some(Act::Inert) => IDC_ARROW,
                    Some(Act::Write) => IDC_IBEAM,
                    _ => IDC_HAND,
                }));
            });
        }
        WM_MOUSELEAVE => {
            with(|a| {
                a.hover = None;
                a.layout();
            });
        }
        WM_SETCURSOR => return 1,
        // Clicking the office must not take focus from the editor.
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_HOTKEY => {
            with(App::toggle);
        }
        WM_DPICHANGED => {
            with(|a| a.set_dpi((wp & 0xffff) as u32));
        }
        WM_DISPLAYCHANGE => {
            with(|a| {
                a.w = 0;
                a.refresh();
            });
        }
        WM_DESTROY => {
            with(|a| a.runs.values().for_each(|g| g.kill()));
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

fn alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if p.is_null() {
            // Not allowed to look means it exists.
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let on = WaitForSingleObject(p, 0) == WAIT_TIMEOUT;
        CloseHandle(p);
        on
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("hook") {
        return hook::run(std::env::args().nth(2).map_or(Some(Kind::Claude), |s| Kind::from(&s)));
    }
    // The same without questions, for scripts.
    if let Some(on @ ("connect" | "disconnect")) = std::env::args().nth(1).as_deref() {
        let only = std::env::args().nth(2);
        let who = Kind::ALL.into_iter().filter(|k| only.as_ref().is_none_or(|o| o == k.arg()));
        let bad: Vec<String> = who.filter_map(|w| setup::set(w, on == "connect").err()).collect();
        bad.iter().for_each(|e| eprintln!("{e}"));
        std::process::exit(!bad.is_empty() as i32);
    }
    unsafe {
        let name = wide(&name());
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = inst;
        wc.lpszClassName = name.as_ptr();
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, name.as_ptr(), name.as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd) as f32 / 96.;
        let dir = data_dir();
        let file = dir.join("tasks.json");
        let mut app = App {
            hwnd, dc: CreateCompatibleDC(null_mut()), bmp: null_mut(), old: null_mut(), bits: null_mut(), w: 0, h: 0, dpi, text: Text::new(dpi), world: World::new(),
            open: true, forced: None, zoom: 2, room_at: (0, 0), room: None, base: Surf::default(), pop: Surf::default(), pop_at: (0, 0), tail: None, hits: vec![], pop_hits: vec![], hover: None,
            rate: 0, on: (0, 0), ride: None, asking: false, shown: Default::default(),
            team: Team::default(), runs: HashMap::new(), file, extra: None, draft: String::new(), editing: false, board: false, deco: false, looks: HashMap::new(), over: Surf::default(), field: (0, 0, 0, 0), unfold: None, scroll: 0, asked: 0, login: 0,
        };
        app.load_look();
        // A list that cannot be read is kept aside, not overwritten.
        if let Ok(s) = std::fs::read_to_string(&app.file) {
            match Team::load(&s) {
                Some(t) => app.team = t,
                None => drop(std::fs::rename(&app.file, app.file.with_extension("bad"))),
            }
        }
        let all: Vec<(String, String)> = app.team.tasks.iter().map(|t| (t.root.clone(), t.name.clone())).collect();
        app.world.pin(all.iter().map(|p| (p.0.as_str(), p.1.as_str())));
        app.refresh();
        APP.with(|a| *a.borrow_mut() = Some(app));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, SWEEP, 30000, None);
        with(App::ask_limits);
        welcome(hwnd, &dir);
        RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'O' as u32);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        with(|a| {
            SelectObject(a.dc, a.old);
            DeleteObject(a.bmp as _);
            DeleteDC(a.dc);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks() {
        assert_eq!(look_line("223472 c:\\my shop"), Some(("c:\\my shop".into(), [2, 2, 3, 4, 7, 2])));
        for bad in ["", "223472", "9 x", "a x"] {
            assert_eq!(look_line(bad), None, "{bad}");
        }
        let mut look = Look::default();
        // From the cat it comes with, over all the others and no cat at all, back to the first.
        let seen: Vec<u8> = (0..5).map(|_| { scene::next_kind(&mut look, Part::Cat, 0); look[Part::Cat as usize] }).collect();
        assert_eq!(seen, [2, 3, 4, 5, 1]);
        assert!(scene::PARTS.iter().enumerate().all(|(i, p)| p.0 as usize == i));
    }
}
