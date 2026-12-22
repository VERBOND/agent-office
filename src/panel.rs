//! Everything on the walls that carries text: the task board, the floor sign and the limits.
use crate::font;
use crate::scene::{self, BOARD, DOOR, NEAR, PLANKS, SIGN, SWITCH};
use crate::team::{Stage, Step, Task, Who};
use crate::ui::*;
use crate::{edit, now, Act, App, Hit, MARGIN, TOP};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN};

const GOOD: u32 = 0x9fe08c;
const BAD: u32 = 0xff938a;

enum Row<'a> {
    Task(&'a Task),
    Part(&'a str, Step, &'static str),
    Note(String, i32),
    /// The buttons, and the tokens used.
    Buttons(Vec<(&'static str, Act)>, u64),
}

fn colour(t: &Task) -> u32 {
    match t.stage {
        Stage::Queue | Stage::Stopped => CHALK.dim,
        Stage::Done => GOOD,
        Stage::Fail => BAD,
        _ => ACCENT,
    }
}

impl App {
    pub fn layout_room(&mut self) {
        let dpi = self.dpi;
        let d = |v: f32| (v * dpi).round();
        let screen = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        self.zoom = ((2. * self.dpi).round() as i32).clamp(1, (screen / scene::W).max(1));
        let (rw, rh, m) = (scene::W * self.zoom, scene::H * self.zoom, d(MARGIN) as i32);
        let (w, h) = (rw + 2 * m, rh + d(TOP) as i32 + m);
        self.room_at = (m, d(TOP) as i32);
        self.resize(w, h, screen);
        let mut b = Surf::new(w, h);
        b.shadow(m as f32, d(TOP) + d(3.), rw as f32, rh as f32, d(12.), d(9.), 0.35);
        self.base = b;

        let mut o = Surf::new(rw, rh);
        let mut hits = vec![];
        if self.board {
            self.near(&mut o, &mut hits);
        } else if self.deco {
            self.decorate(&mut o, &mut hits);
        } else {
            self.far(&mut o, &mut hits);
            self.sign(&mut o, &mut hits);
            self.planks(&mut hits);
            let (x, y, w, h) = self.area(SWITCH);
            self.arrow(&mut o, x + w / 2., y + h / 2., true, if self.hover == Some(Act::Toggle) { 0xd9604a } else { PAPER.dim });
            hits.push((0, (y - d(8.)) as i32, (x + w + d(4.)) as i32, (h + d(16.)) as i32, Act::Toggle));
        }
        let (ox, oy) = self.room_at;
        self.hits = hits.into_iter().map(|h: Hit| (h.0 + ox, h.1 + oy, h.2, h.3, h.4)).collect();
        if let Some(f) = self.hits.iter().find(|h| h.4 == Act::Write && self.board) {
            let (px, py) = (d(10.) as i32, d(8.) as i32);
            self.field = (f.0 + px, f.1 + py, f.2 - 2 * px, f.3 - 2 * py);
        }
        self.over = o;
        if self.editing {
            edit::place(self.field_on_screen());
        }
        self.build_pop();
    }

    /// A place in the room in screen pixels.
    fn area(&self, r: (i32, i32, i32, i32)) -> (f32, f32, f32, f32) {
        let z = self.zoom as f32;
        (r.0 as f32 * z, r.1 as f32 * z, r.2 as f32 * z, r.3 as f32 * z)
    }

    /// One line, centred on `cy`. Returns its width.
    fn line(&self, b: &mut Surf, s: &str, f: Font, c: u32, x: f32, cy: f32) -> f32 {
        let (tw, th) = self.text.measure(s, f, 4000);
        self.text.draw(b, s, f, c, x as i32, (cy - th as f32 / 2.).round() as i32, tw + 1, th);
        tw as f32
    }

    /// Tasks of this floor. Work first, in its order; then what has ended, the newest on top.
    fn mine(&self) -> Vec<&Task> {
        let key = self.world.floors.get(self.world.at).map_or(String::new(), |f| f.root.to_lowercase());
        let mut v: Vec<&Task> = self.team.tasks.iter().filter(|t| t.root.to_lowercase() == key).collect();
        let ended = |t: &Task| matches!(t.stage, Stage::Done | Stage::Fail | Stage::Stopped);
        v.sort_by_key(|t| if ended(t) { (1, u32::MAX - t.id) } else { (0, t.id) });
        v
    }

    /// The board on the wall: the first few tasks.
    fn far(&self, b: &mut Surf, hits: &mut Vec<Hit>) {
        let d = |v: f32| (v * self.dpi).round();
        let (x, y, w, h) = self.area(BOARD);
        let mine = self.mine();
        if self.hover == Some(Act::Board) || self.hover == Some(Act::Write) {
            b.rrect(x, y, w, h, 0., 0xffffff, 0.06);
        }
        if mine.is_empty() {
            let s = if self.world.floors.is_empty() { "Choose a project" } else { "New task" };
            let tw = self.text.measure(s, Font::Bold, 4000).0 as f32;
            let left = x + (w - tw - d(18.)) / 2.;
            let (cx, cy, z) = (left + d(5.), y + h / 2., self.zoom as f32);
            b.rrect(cx - 2.5 * z, cy - z / 2., 5. * z, z, 0., CHALK.ink, 1.);
            b.rrect(cx - z / 2., cy - 2.5 * z, z, 5. * z, 0., CHALK.ink, 1.);
            self.line(b, s, Font::Bold, CHALK.ink, left + d(18.), cy);
            hits.push((x as i32, y as i32, w as i32, h as i32, Act::Write));
            return;
        }
        let step = d(20.);
        let fits = (h / step) as usize;
        let show = if mine.len() > fits { fits - 1 } else { mine.len() };
        for (k, t) in mine.iter().take(show).enumerate() {
            let cy = y + (k as f32 + 0.5) * step + d(1.);
            if self.hover == Some(Act::Task(t.id)) {
                b.rrect(x, cy - step / 2., w, step, 0., 0xffffff, 0.1);
            }
            self.dot(b, x + d(9.), cy, colour(t), t.stage != Stage::Queue);
            let ended = matches!(t.stage, Stage::Done | Stage::Stopped);
            let s = self.text.fit(&t.text, Font::Body, (w - d(24.)) as i32);
            self.line(b, &s, Font::Body, if ended { CHALK.dim } else { CHALK.ink }, x + d(19.), cy);
            hits.push((x as i32, (cy - step / 2.) as i32, w as i32, step as i32, Act::Task(t.id)));
        }
        if mine.len() > show {
            self.line(b, &format!("{} more", mine.len() - show), Font::Body, CHALK.dim, x + d(19.), y + (show as f32 + 0.5) * step + d(1.));
        }
        hits.push((x as i32, y as i32, w as i32, h as i32, Act::Board));
    }

    /// The door leads one floor up. Its sign is part of the room; only a name in letters the room
    /// does not have is written over it.
    fn sign(&self, b: &mut Surf, hits: &mut Vec<Hit>) {
        let floors = &self.world.floors;
        let at = self.world.at;
        let hot = if let Some(Act::Floor(f)) = self.hover { Some(f) } else { None };
        let Some(f) = floors.get(hot.unwrap_or(at)) else { return };
        if font::width(&f.name).is_none() {
            let (x, y, w, h) = self.area(SIGN);
            let name = self.text.fit(&f.name, Font::Body, (w - 6. * self.dpi) as i32);
            let tw = self.text.measure(&name, Font::Body, 4000).0 as f32;
            self.line(b, &name, Font::Body, 0xfff0d2, x + (w - tw) / 2., y + h / 2.);
        }
        if floors.len() > 1 {
            for r in [SIGN, DOOR] {
                let (x, y, w, h) = self.area(r);
                hits.push((x as i32, y as i32, w as i32, h as i32, Act::Floor((at + 1) % floors.len())));
            }
        }
    }

    /// The boards with the limits: a click signs in, or opens the numbers on the task board.
    fn planks(&self, hits: &mut Vec<Hit>) {
        for (k, who) in [Who::Claude, Who::Codex].into_iter().enumerate() {
            let (x, y, w, h) = self.area(PLANKS[k]);
            let act = if self.team.limits[who as usize].out { Act::Login(who) } else { Act::Board };
            hits.push((x as i32, y as i32, w as i32, h as i32, act));
        }
    }

    /// Changing the room: every thing in it is a button.
    fn decorate(&self, b: &mut Surf, hits: &mut Vec<Hit>) {
        let d = |v: f32| (v * self.dpi).round();
        let (x, y, w, h) = self.area(BOARD);
        for (s, k) in [("Click a thing", 0.2), ("to change it", 0.42)] {
            let tw = self.text.measure(s, Font::Bold, 4000).0 as f32;
            self.line(b, s, Font::Bold, CHALK.ink, x + (w - tw) / 2., y + h * k);
        }
        let (bw, by) = ((w - d(18.)) / 2., y + h - d(36.));
        self.button(b, hits, CHALK, "Reset", Act::Reset, x + d(6.), by, bw);
        self.button(b, hits, CHALK, "Done", Act::Done, x + d(12.) + bw, by, bw);
        hits.push((x as i32, y as i32, w as i32, h as i32, Act::Inert));
        let light = std::iter::once((Act::Light, &[scene::VIEW][..]));
        for (act, spots) in light.chain(scene::PARTS.iter().map(|p| (Act::Part(p.0), p.2))) {
            for r in spots {
                let (x, y, w, h) = self.area(*r);
                if self.hover == Some(act) {
                    let z = self.zoom as f32;
                    for (x, y, w, h) in [(x, y, w, z), (x, y + h - z, w, z), (x, y, z, h), (x + w - z, y, z, h)] {
                        b.rrect(x, y, w, h, 0., 0xfff0d2, 0.9);
                    }
                }
                hits.push((x as i32, y as i32, w as i32, h as i32, act));
            }
        }
    }

    /// The board from near: the field, every task and the numbers.
    fn near(&mut self, b: &mut Surf, hits: &mut Vec<Hit>) {
        let s = self.dpi;
        let d = |v: f32| (v * s).round();
        let z = self.zoom as f32;
        let (bx, by, bw, bh) = self.area(NEAR);
        let (x, inner) = (bx + d(10.), bw - 2. * d(10.));
        let hot = |a: Act| self.hover == Some(a);
        let mut y = by + d(8.);

        // The field, someone who waits, and the way back.
        let field = d(if self.editing { 62. } else { 34. });
        let ask = self.world.waiting();
        let label = "Needs you";
        let aside = d(38.) + ask.map_or(0., |_| self.button_w(label) + d(6.));
        let fw = inner - aside;
        b.block(x, y, fw, field, z, if self.editing { ACCENT } else if hot(Act::Write) { CHALK.hot } else { CHALK.button }, 1.);
        b.rrect(x + z, y + z, fw - 2. * z, field - 2. * z, 0., edit::FIELD, 1.);
        if !self.editing {
            let name = self.world.floors.get(self.world.at).map_or("", |f| &f.name);
            let empty = self.draft.is_empty();
            let hint = if empty { format!("New task for {name}") } else { self.draft.clone() };
            let hint = self.text.fit(&hint, Font::Body, (fw - d(20.)) as i32);
            self.line(b, &hint, Font::Body, if empty { CHALK.dim } else { CHALK.ink }, x + d(10.), y + field / 2.);
        }
        hits.push((x as i32, y as i32, fw as i32, field as i32, Act::Write));
        if let Some(i) = ask {
            self.button(b, hits, CHALK, label, Act::Face(i), x + fw + d(6.), y + d(1.), aside - d(44.));
        }
        let (cx, cy) = (x + inner - d(15.), y + d(17.));
        let steps = (10. * s) as i32;
        for k in -steps..=steps {
            let o = k as f32 / steps as f32 * 5. * s;
            for v in [o, -o] {
                b.rrect(cx + o - s, cy + v - s, 2. * s, 2. * s, s, if hot(Act::Board) { CHALK.ink } else { CHALK.dim }, 1.);
            }
        }
        hits.push(((cx - d(17.)) as i32, (cy - d(17.)) as i32, d(34.) as i32, d(34.) as i32, Act::Board));
        y += field + d(6.);

        let foot = d(26.);
        let view = (by + bh - foot - d(2.) - y) as i32;
        self.list(b, hits, (x as i32, y as i32, inner as i32, view));

        // The limits: how much of each is used.
        let cy = by + bh - foot / 2. - d(1.);
        for (k, who) in [Who::Claude, Who::Codex].into_iter().enumerate() {
            let l = &self.team.limits[who as usize];
            let mut x = x + d(4.) + k as f32 * inner / 2.;
            x += self.line(b, who.name(), Font::Bold, CHALK.ink, x, cy) + d(9.);
            if l.out {
                let act = Act::Login(who);
                let tw = self.line(b, "Sign in", Font::Bold, if self.hover == Some(act) { 0xffb185 } else { ACCENT }, x, cy);
                hits.push(((x - d(6.)) as i32, (cy - d(13.)) as i32, (tw + d(12.)) as i32, d(26.) as i32, act));
                continue;
            }
            for (name, v) in [("5 h", l.hour), ("7 days", l.week)] {
                let Some(v) = v else { continue };
                let c = if v >= 80 { ACCENT } else { CHALK.ink };
                x += self.line(b, name, Font::Body, CHALK.dim, x, cy) + d(5.);
                let bar = d(30.);
                b.rrect(x, cy - z, bar, 2. * z, 0., edit::FIELD, 1.);
                b.rrect(x, cy - z, bar * v as f32 / 100., 2. * z, 0., c, 1.);
                x += bar + d(5.);
                x += self.line(b, &format!("{v}%"), Font::Body, c, x, cy) + d(9.);
            }
        }
        hits.push((bx as i32, by as i32, bw as i32, bh as i32, Act::Inert));
        // Beside the board: step back.
        hits.push((0, 0, b.w, b.h, Act::Board));
    }

    /// The tasks, scrolled inside `at` (x, y, w, h).
    fn list(&mut self, b: &mut Surf, hits: &mut Vec<Hit>, at: (i32, i32, i32, i32)) {
        let d = |v: f32| (v * self.dpi).round();
        let t = &self.text;
        let inner = at.2 as f32 - d(8.);
        let mut rows: Vec<Row> = vec![];
        for task in self.mine() {
            rows.push(Row::Task(task));
            if self.unfold != Some(task.id) {
                continue;
            }
            for p in &task.parts {
                rows.push(Row::Part(&p.title, p.step, p.by.map_or("", Who::name)));
            }
            let mut note = task.note.replace(['`', '*'], "").lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n");
            // The whole text of a task that does not fit into its row.
            if note.is_empty() && t.measure(&task.text, Font::Bold, 8000).0 > (inner - d(200.)) as i32 {
                note = task.text.clone();
            }
            if !note.is_empty() {
                let h = t.measure(&note, Font::Body, (inner - d(26.)) as i32).1;
                rows.push(Row::Note(note, h));
            }
            let gone = ("Remove", Act::Drop(task.id));
            rows.push(Row::Buttons(match task.stage {
                Stage::Done => vec![gone],
                Stage::Fail | Stage::Stopped => vec![("Continue", Act::Again(task.id)), gone],
                _ => vec![("Stop", Act::Stop(task.id))],
            }, task.spent));
        }
        let high = |r: &Row| match r {
            Row::Task(_) => d(30.),
            Row::Part(..) => d(22.),
            Row::Note(_, h) => *h as f32 + d(8.),
            Row::Buttons(..) => d(40.),
        };
        let total = rows.iter().map(high).sum::<f32>() as i32;
        let scroll = self.scroll.clamp(0, (total - at.3).max(0));
        let mut l = Surf::new(at.2, at.3);
        let mut own: Vec<Hit> = vec![];
        let mut y = -scroll as f32;
        for r in &rows {
            let rh = high(r);
            let cy = y + rh / 2.;
            // Rows on the edge are drawn whole and cut by the surface.
            if y + rh > 0. && y < at.3 as f32 {
                match r {
                    Row::Task(task) => {
                        let act = Act::Task(task.id);
                        if self.hover == Some(act) {
                            l.rrect(0., y, inner, rh, 0., 0xffffff, 0.08);
                        }
                        self.dot(&mut l, d(12.), cy, colour(task), task.stage != Stage::Queue);
                        let state = self.team.status(task, now());
                        let sw = t.measure(&state, Font::Body, 4000).0 as f32;
                        self.line(&mut l, &state, Font::Body, if task.stage == Stage::Fail { BAD } else { CHALK.dim }, inner - d(8.) - sw, cy);
                        let text = t.fit(&task.text, Font::Bold, (inner - d(48.) - sw) as i32);
                        self.line(&mut l, &text, Font::Bold, CHALK.ink, d(24.), cy);
                        own.push((0, y as i32, inner as i32, rh as i32, act));
                    }
                    Row::Part(title, step, by) => {
                        self.dot(&mut l, d(31.), cy, [CHALK.dim, ACCENT, GOOD, BAD][*step as usize], *step != Step::Wait);
                        let sw = t.measure(by, Font::Body, 4000).0 as f32;
                        self.line(&mut l, by, Font::Body, CHALK.dim, inner - d(8.) - sw, cy);
                        let text = t.fit(title, Font::Body, (inner - d(64.) - sw) as i32);
                        self.line(&mut l, &text, Font::Body, if *step == Step::Wait { CHALK.dim } else { CHALK.ink }, d(42.), cy);
                    }
                    Row::Note(note, nh) => t.draw(&mut l, note, Font::Body, CHALK.dim, d(24.) as i32, (y + d(4.)) as i32, (inner - d(26.)) as i32, *nh),
                    Row::Buttons(v, spent) => {
                        if *spent > 0 {
                            let s = format!("{}k tokens", spent.div_ceil(1000));
                            let tw = t.measure(&s, Font::Body, 4000).0 as f32;
                            self.line(&mut l, &s, Font::Body, CHALK.dim, inner - d(8.) - tw, cy);
                        }
                        let mut x = d(24.);
                        for (label, act) in v {
                            let w = self.button_w(label);
                            self.button(&mut l, &mut own, CHALK, label, *act, x, y + d(4.), w);
                            x += w + d(6.);
                        }
                    }
                }
            }
            y += rh;
        }
        if total > at.3 {
            let k = at.3 as f32 / total as f32;
            l.rrect(at.2 as f32 - d(4.), scroll as f32 * k, d(3.), at.3 as f32 * k, 0., CHALK.dim, 0.6);
        }
        lay(b, &l, at.0, at.1);
        // Only what is seen can be clicked.
        for h in own {
            let (top, end) = (h.1.max(0), (h.1 + h.3).min(at.3));
            if end > top {
                hits.push((h.0 + at.0, top + at.1, h.2, end - top, h.4));
            }
        }
        self.scroll = scroll;
    }

    /// A chalk mark: filled, or an empty square.
    fn dot(&self, b: &mut Surf, x: f32, y: f32, c: u32, full: bool) {
        let z = self.zoom as f32;
        let (x, y) = ((x - 2. * z).round(), (y - 2. * z).round());
        b.block(x, y, 4. * z, 4. * z, z, c, 1.);
        if !full {
            b.rrect(x + z, y + z, 2. * z, 2. * z, 0., scene::SLATE, 1.);
        }
    }
}
