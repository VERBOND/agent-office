//! Agents, their states and movement. Fed by events of real Claude Code sessions.
use crate::hook::{reply, Event, Reply, Kind};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum St {
    Work,
    Wait,
    Rest,
}

/// One session that is waiting for the user. `sub` tells which of its agents asks.
struct Ask {
    sub: String,
    why: String,
    what: String,
    /// The process waiting for our answer, or 0 when only Claude Code can take it.
    hook: u32,
    cut: bool,
}

impl Drop for Ask {
    /// Whatever ends a request, its hook must not stay behind.
    fn drop(&mut self) {
        if self.hook != 0 {
            reply(self.hook, Reply::Drop);
        }
    }
}

/// One project.
pub struct Floor {
    pub id: u32,
    key: String,
    pub root: String,
    /// Has tasks in the list, so it stays without people.
    pinned: bool,
    pub name: String,
    pub theme: usize,
}

pub struct Agent {
    session: String,
    /// Empty for a main agent. A subagent stands at the desk of its agent, at this place.
    sub: String,
    slot: usize,
    kind: Kind,
    /// Index in `World::floors`.
    pub floor: usize,
    pub pid: u32,
    /// Seconds of the last event, on the clock the window passes in.
    seen: u64,
    busy: bool,
    /// Has ended its turn, but its subagents still work: it stays at the desk until they are done.
    held: bool,
    asks: Vec<Ask>,
    /// On the way out; removed at the door.
    pub gone: bool,
    dir: String,
    named: bool,
    pub title: String,
    now: String,
    done: String,
    pub shirt: u32,
    pub hair: u32,
    pub skin: u32,
    pub style: u8,
    pub st: St,
    pub seat: usize,
    pub x: f32,
    pub y: f32,
    pub path: Vec<(f32, f32)>,
    /// Ticks left for the "finished" bubble.
    pub flash: u32,
}

const LOOKS: [(u32, u32, u32, u8); 6] = [
    (0xd9704a, 0x5b2f2a, 0xf2c29b, 1),
    (0x3f8f86, 0x2c2833, 0xd99a6c, 0),
    (0xe0a83e, 0xc9683a, 0xf7d3b5, 2),
    (0x6c6fb5, 0x8b3f4b, 0xb97850, 3),
    (0x58874a, 0x3b2a26, 0x8a5638, 4),
    (0xb9507a, 0xe6c77a, 0xf2c29b, 1),
];
pub const DESK: [(i32, i32); 6] = [(14, 92), (84, 92), (154, 92), (14, 140), (84, 140), (154, 140)];
const SPOT: [(f32, f32); 6] = [(248., 130.), (72., 80.), (252., 84.), (292., 130.), (270., 130.), (236., 164.)];
/// Colour schemes that the scene can draw.
pub const THEMES: usize = 4;
/// Places of subagents around the one at the desk.
const AROUND: [(f32, f32); 5] = [(-18., 0.), (18., 0.), (35., 3.), (-11., 27.), (11., 27.)];
const DOOR: (f32, f32) = (213., 78.);
/// A subagent without news for so long has died quietly. If not, its next step brings it back.
const LOST: u64 = 15 * 60;
/// A finished session leaves the office after this many seconds without news.
const STAY: u64 = 3 * 3600;

impl Agent {
    /// Whether this is a subagent.
    pub fn kid(&self) -> bool {
        !self.sub.is_empty()
    }

    pub fn arrived(&self) -> bool {
        self.path.is_empty()
    }

    /// Two short lines about what is going on: (first, second).
    pub fn lines(&self) -> (&str, String) {
        match (self.st, self.asks.first()) {
            (St::Wait, Some(a)) => (&a.why, a.what.clone()),
            (St::Work, _) if self.now.is_empty() => (&self.title, "Thinking…".into()),
            (St::Work, _) if self.kid() => (&self.title, format!("Subagent · {}", self.now)),
            (St::Work, _) if self.kind != Kind::Claude => (&self.title, format!("{} · {}", self.kind.name(), self.now)),
            (St::Work, _) => (&self.title, self.now.clone()),
            _ => (&self.title, if self.done.is_empty() { self.dir.clone() } else { self.done.clone() }),
        }
    }

    /// Whether the current request can be (answered, allowed) from the office.
    pub fn buttons(&self) -> (bool, bool) {
        self.asks.first().filter(|_| self.st == St::Wait).map_or((false, false), |a| (a.hook != 0, a.hook != 0 && !a.cut))
    }

    /// Names the current request, to notice when another one takes its place.
    pub fn ask_key(&self) -> String {
        self.asks.first().map_or(String::new(), |a| format!("{}/{}/{}", self.session, self.sub, a.hook))
    }

    fn state(&self) -> St {
        if !self.asks.is_empty() {
            St::Wait
        } else if self.busy {
            St::Work
        } else {
            St::Rest
        }
    }

    fn goal(&self) -> (f32, f32) {
        if self.gone {
            DOOR
        } else if self.st == St::Rest && !self.kid() {
            SPOT[self.seat]
        } else {
            let d = DESK[self.seat];
            let o = if self.kid() { AROUND[self.slot] } else { (0., 0.) };
            (d.0 as f32 + 22. + o.0, d.1 as f32 - 1. + o.1)
        }
    }

    fn snap(&mut self) {
        (self.x, self.y) = self.goal();
        self.path.clear();
        self.flash = 0;
    }

    fn walk(&mut self) {
        let g = self.goal();
        self.path = vec![(212., self.y), (212., g.1), g];
    }
}

pub struct World {
    pub agents: Vec<Agent>,
    /// Bottom to top. A floor exists while someone is on it.
    pub floors: Vec<Floor>,
    /// The floor on the screen.
    pub at: usize,
    /// The user has the mouse on the office: do not change the floor now.
    pub hold: bool,
    next_id: u32,
    pub sel: Option<usize>,
    pub t: u32,
    /// False while the office is folded: agents then jump instead of walking.
    pub animate: bool,
}

impl World {
    pub fn new() -> Self {
        World { floors: vec![], at: 0, hold: false, next_id: 0, agents: vec![], sel: None, t: 0, animate: true }
    }

    /// Applies one hook event. `now` is any clock in seconds.
    pub fn event(&mut self, e: Event, now: u64) {
        let name = e.name.as_str();
        let main = e.sub.is_empty();
        let known = self.agents.iter().position(|a| !a.gone && !a.kid() && a.session == e.session);
        if name == "SessionEnd" {
            if let Some(i) = known {
                self.leave(i);
            }
            return;
        }
        let i = match known {
            Some(i) => i,
            None if matches!(name, "UserPromptSubmit" | "PreToolUse" | "PostToolBatch" | "PermissionRequest") => match self.enter(&e) {
                Some(i) => i,
                None => return,
            },
            None => return,
        };
        self.agents[i].seen = now;
        if e.pid != 0 {
            self.agents[i].pid = e.pid;
        }
        // A subagent has its own person; when there is no room, its agent speaks for it.
        let kid = if main { None } else { self.kid(i, &e) };
        if let (Some(k), "SubagentStop") = (kid, name) {
            return self.leave(k);
        }
        if name == "Interrupt" && main {
            for k in (0..self.agents.len()).rev().filter(|&k| self.agents[k].kid() && self.agents[k].session == e.session).collect::<Vec<_>>() {
                self.leave(k);
            }
        }
        let i = kid.unwrap_or(i);
        let kids = self.agents.iter().any(|a| a.kid() && !a.gone && a.session == e.session);
        let a = &mut self.agents[i];
        a.seen = now;
        if !e.title.is_empty() && (main || kid.is_some()) {
            (a.title, a.named) = (e.title, true);
        }
        match name {
            "UserPromptSubmit" => {
                if !e.text.is_empty() && !a.named {
                    a.title = e.text;
                }
                a.now.clear();
                a.asks.retain(|q| !q.sub.is_empty());
                (a.busy, a.held) = (true, false);
            }
            "PreToolUse" => {
                a.busy |= main;
                a.held &= !main;
                if e.kind != Kind::Claude {
                    // It moved on, so a request left to its own dialog has been answered.
                    a.asks.retain(|q| q.sub != e.sub || q.hook != 0);
                }
                // These two wait for the user without a permission request of their own.
                if matches!(e.tool.as_str(), "AskUserQuestion" | "ExitPlanMode" | "request_user_input") {
                    a.asks.push(Ask { sub: e.sub, why: e.why, what: e.what, hook: 0, cut: false });
                } else {
                    a.now = e.what;
                }
            }
            "PermissionRequest" => {
                if e.hook != 0 || !a.asks.iter().any(|q| q.hook == 0 && q.sub == e.sub) {
                    a.asks.push(Ask { sub: e.sub, why: e.why, what: e.what, hook: e.hook, cut: e.cut });
                }
            }
            "Late" => a.asks.iter_mut().filter(|q| q.hook == e.hook).for_each(|q| q.hook = 0),
            "PostToolBatch" => {
                a.busy |= main;
                a.asks.retain(|q| q.sub != e.sub);
            }
            // From agents that have no event for a whole batch.
            "PostToolUse" => a.asks.retain(|q| q.sub != e.sub || q.hook != 0),
            "SubagentStop" => a.asks.retain(|q| q.sub != e.sub),
            "Stop" | "StopFailure" | "Interrupt" if main => {
                a.held = kids && name == "Stop";
                a.busy = a.held;
                a.now = if a.held { "Waits for its subagents".into() } else { String::new() };
                a.asks.retain(|q| !q.sub.is_empty());
                a.done = match name {
                    "Interrupt" => "Stopped.".into(),
                    "StopFailure" => format!("Error: {}", e.text),
                    _ => e.text,
                };
            }
            _ => {}
        }
        let st = a.state();
        self.set(i, st);
        if name != "Stop" {
            self.agents[i].flash = 0;
        }
    }

    /// Answers the request that is on the screen.
    pub fn answer(&mut self, i: usize, yes: bool) {
        let a = &mut self.agents[i];
        let (can, allow) = a.buttons();
        if !can || yes && !allow {
            return;
        }
        let mut q = a.asks.remove(0);
        reply(std::mem::take(&mut q.hook), if yes { Reply::Allow } else { Reply::Deny });
        let st = a.state();
        self.set(i, st);
    }

    pub fn asking(&self) -> bool {
        self.agents.iter().any(|a| a.asks.iter().any(|q| q.hook != 0))
    }

    /// Forgets requests whose hook is gone: they were answered in Claude Code.
    pub fn check_asks(&mut self, alive: impl Fn(u32) -> bool) -> bool {
        let mut any = false;
        for i in 0..self.agents.len() {
            let a = &mut self.agents[i];
            let n = a.asks.len();
            a.asks.retain(|q| q.hook == 0 || alive(q.hook));
            if a.asks.len() != n {
                any = true;
                let st = a.state();
                self.set(i, st);
            }
        }
        any
    }

    /// Removes sessions whose process is dead or that finished long ago. True if anyone left.
    pub fn sweep(&mut self, now: u64, alive: impl Fn(u32) -> bool) -> bool {
        let out: Vec<usize> = (0..self.agents.len())
            .rev()
            .filter(|&i| {
                let a = &self.agents[i];
                !a.gone && (a.pid != 0 && !alive(a.pid) || a.pid == 0 && now.saturating_sub(a.seen) > LOST || a.st == St::Rest && now.saturating_sub(a.seen) > STAY || a.kid() && a.st == St::Work && now.saturating_sub(a.seen) > LOST)
            })
            .collect();
        for &i in &out {
            self.leave(i);
        }
        !out.is_empty()
    }

    fn add_floor(&mut self, root: &str, name: &str) -> usize {
        let key = root.to_lowercase();
        let start = key.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
        // The same project keeps its colours unless a neighbour has them already.
        let theme = (0..THEMES).map(|k| (start + k) % THEMES).min_by_key(|t| self.floors.iter().filter(|f| f.theme == *t).count()).unwrap_or(0);
        self.next_id += 1;
        self.floors.push(Floor { id: self.next_id, key, root: root.into(), pinned: false, name: name.into(), theme });
        self.floors.len() - 1
    }

    /// Keeps a floor for every project of the list, and closes empty ones that left it.
    pub fn pin<'a>(&mut self, projects: impl Iterator<Item = (&'a str, &'a str)>) {
        self.floors.iter_mut().for_each(|f| f.pinned = false);
        for (root, name) in projects {
            let key = root.to_lowercase();
            let f = self.floors.iter().position(|f| f.key == key).unwrap_or_else(|| self.add_floor(root, name));
            self.floors[f].pinned = true;
        }
        for f in (0..self.floors.len()).rev() {
            self.close(f);
        }
    }

    pub fn floor_of(&self, root: &str) -> Option<usize> {
        self.floors.iter().position(|f| f.key == root.to_lowercase())
    }

    /// Takes a floor away if nobody needs it.
    fn close(&mut self, f: usize) {
        if !self.floors[f].pinned && self.agents.iter().all(|a| a.floor != f) {
            self.floors.remove(f);
            self.agents.iter_mut().filter(|a| a.floor > f).for_each(|a| a.floor -= 1);
            if self.at > f || self.at == self.floors.len() {
                self.at = self.at.saturating_sub(1);
            }
        }
    }

    fn enter(&mut self, e: &Event) -> Option<usize> {
        let key = e.root.to_lowercase();
        let floor = self.floors.iter().position(|f| f.key == key);
        let on = |a: &Agent| Some(a.floor) == floor && !a.kid();
        if self.agents.iter().filter(|a| on(a)).count() == DESK.len() {
            // Full: someone already leaving, else whoever rests the longest, gives up the desk.
            let i = (0..self.agents.len()).filter(|&i| on(&self.agents[i]) && (self.agents[i].gone || self.agents[i].st == St::Rest)).min_by_key(|&i| (!self.agents[i].gone, self.agents[i].seen))?;
            self.remove(i);
        }
        let seat = (0..DESK.len()).find(|&s| self.agents.iter().all(|a| !on(a) || a.seat != s))?;
        // The same session gets the same look when it is free.
        let start = e.session.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
        let looks = || (0..LOOKS.len()).map(|k| LOOKS[(start % LOOKS.len() + k) % LOOKS.len()]);
        let look = looks().find(|l| self.agents.iter().all(|a| a.kid() || a.shirt != l.0)).or_else(|| looks().find(|l| self.agents.iter().all(|a| !on(a) || a.shirt != l.0)))?;
        let floor = floor.unwrap_or_else(|| self.add_floor(&e.root, &e.dir));
        let mut a = Agent {
            session: e.session.clone(), sub: String::new(), slot: 0, kind: e.kind, floor, pid: e.pid, seen: 0, busy: true, held: false, asks: vec![], gone: false, dir: e.dir.clone(), named: false, title: e.dir.clone(),
            now: String::new(), done: String::new(), shirt: look.0, hair: look.1, skin: look.2, style: look.3, st: St::Work, seat, x: DOOR.0, y: DOOR.1, path: vec![], flash: 0,
        };
        if self.animate { a.walk() } else { a.snap() }
        self.agents.push(a);
        Some(self.agents.len() - 1)
    }

    /// The person of the subagent in `e`, who comes in with the first step it makes.
    fn kid(&mut self, boss: usize, e: &Event) -> Option<usize> {
        let of = |a: &Agent| !a.gone && a.kid() && a.session == e.session;
        if let Some(i) = self.agents.iter().position(|a| of(a) && a.sub == e.sub) {
            return Some(i);
        }
        if !matches!(e.name.as_str(), "PreToolUse" | "PermissionRequest" | "SubagentStart") {
            return None;
        }
        let slot = (0..AROUND.len()).find(|&s| self.agents.iter().all(|a| !of(a) || a.slot != s))?;
        let n = e.sub.bytes().fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
        let b = &self.agents[boss];
        // The shirt of its agent shows whose it is.
        let look = (0..LOOKS.len()).map(|k| LOOKS[(n + k) % LOOKS.len()]).find(|l| l.1 != b.hair)?;
        let mut a = Agent {
            session: e.session.clone(), sub: e.sub.clone(), slot, kind: e.kind, floor: b.floor, pid: b.pid, seen: 0, busy: true, held: false, asks: vec![], gone: false, dir: b.dir.clone(), named: false, title: "Subagent".into(),
            now: String::new(), done: String::new(), shirt: b.shirt, hair: look.1, skin: look.2, style: look.3, st: St::Work, seat: b.seat, x: b.x, y: b.y, path: vec![], flash: 0,
        };
        // Many live only for seconds, so they step out from their agent instead of coming from the door.
        let g = a.goal();
        if !self.animate {
            a.snap();
        } else if b.st == St::Rest || !b.arrived() {
            a.walk();
        } else if g.1 > b.y + 9. {
            // Around the desk.
            let side = b.x + if g.0 < b.x { -27. } else { 27. };
            a.path = vec![(side, b.y), (side, g.1), g];
        } else {
            a.path = vec![g];
        }
        self.agents.push(a);
        Some(self.agents.len() - 1)
    }

    fn leave(&mut self, i: usize) {
        let s = self.agents[i].session.clone();
        let kid = self.agents[i].kid();
        self.send_out(i);
        let of = |a: &Agent| !a.gone && a.session == s;
        if kid && !self.agents.iter().any(|a| of(a) && a.kid()) {
            if let Some(b) = self.agents.iter().position(|a| of(a) && a.held) {
                let a = &mut self.agents[b];
                (a.busy, a.held) = (false, false);
                a.now.clear();
                let st = a.state();
                self.set(b, st);
            }
        }
    }

    fn send_out(&mut self, i: usize) {
        if !self.animate {
            return self.remove(i);
        }
        if !self.agents[i].kid() {
            let s = self.agents[i].session.clone();
            for k in (0..self.agents.len()).filter(|&k| self.agents[k].kid() && !self.agents[k].gone && self.agents[k].session == s).collect::<Vec<_>>() {
                self.leave(k);
            }
        }
        let a = &mut self.agents[i];
        a.asks.clear();
        (a.gone, a.st, a.flash) = (true, St::Rest, 0);
        a.walk();
        if self.sel == Some(i) {
            self.sel = None;
        }
    }

    /// Shows a floor.
    pub fn go(&mut self, f: usize) {
        if f < self.floors.len() {
            self.at = f;
            self.sel = self.sel.filter(|&i| self.agents[i].floor == f);
        }
    }

    fn remove(&mut self, i: usize) {
        // Subagents always come after their agent, so the places before `i` do not move.
        if !self.agents[i].kid() {
            let s = self.agents[i].session.clone();
            while let Some(k) = self.agents.iter().rposition(|a| a.kid() && !a.gone && a.session == s) {
                self.remove(k);
            }
        }
        let f = self.agents.remove(i).floor;
        self.sel = match self.sel {
            Some(s) if s == i => None,
            Some(s) if s > i => Some(s - 1),
            s => s,
        };
        self.close(f);
    }

    fn set(&mut self, i: usize, st: St) {
        let animate = self.animate;
        let a = &mut self.agents[i];
        let old = a.st;
        if old == st {
            return;
        }
        a.st = st;
        a.flash = if animate && old == St::Work && st == St::Rest { 230 } else { 0 };
        if !animate {
            a.snap();
        } else if old == St::Rest || st == St::Rest {
            a.walk();
        }
        if st == St::Wait {
            // Show who waits, but never take away a request the user may be reading.
            let floor = self.agents[i].floor;
            let busy = self.sel.is_some_and(|s| self.agents[s].st == St::Wait);
            if !busy && (floor == self.at || !self.hold) {
                self.at = floor;
                self.sel = Some(i);
            }
        } else if old == St::Wait && self.sel == Some(i) {
            self.sel = None;
        }
    }

    /// Stops all movement, for folding the office.
    pub fn settle(&mut self) {
        for i in (0..self.agents.len()).rev() {
            if self.agents[i].gone {
                self.remove(i);
            } else {
                self.agents[i].snap();
            }
        }
    }

    pub fn waiting(&self) -> Option<usize> {
        self.agents.iter().position(|a| a.st == St::Wait)
    }

    /// Whether someone walks on the floor that is on the screen.
    pub fn moving(&self) -> bool {
        self.agents.iter().any(|a| a.floor == self.at && !a.arrived())
    }

    /// Moves everybody. True if someone went out of the door.
    pub fn step(&mut self, ticks: u32) -> bool {
        self.t = self.t.wrapping_add(ticks);
        for a in &mut self.agents {
            a.flash = a.flash.saturating_sub(ticks);
            for _ in 0..ticks {
                let Some(&(gx, gy)) = a.path.first() else { break };
                let (dx, dy) = (gx - a.x, gy - a.y);
                let d = dx.hypot(dy);
                if d < 1.2 {
                    (a.x, a.y) = (gx, gy);
                    a.path.remove(0);
                } else {
                    a.x += dx / d * 1.1;
                    a.y += dy / d * 1.1;
                }
            }
        }
        let out: Vec<usize> = (0..self.agents.len()).rev().filter(|&i| self.agents[i].gone && self.agents[i].arrived()).collect();
        for &i in &out {
            self.remove(i);
        }
        !out.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(w: &mut World, name: &str, s: &str, sub: &str, tool: &str, what: &str) {
        w.event(Event { name: name.into(), session: s.into(), sub: sub.into(), pid: 7, dir: "proj".into(), tool: tool.into(), why: "why".into(), what: what.into(), text: "text".into(), ..Default::default() }, 1);
    }

    #[test]
    fn turn() {
        let mut w = World::new();
        ev(&mut w, "Stop", "a", "", "", "");
        assert!(w.agents.is_empty());
        ev(&mut w, "UserPromptSubmit", "a", "", "", "");
        ev(&mut w, "PreToolUse", "a", "", "Bash", "ls");
        assert_eq!((w.agents[0].st, w.agents[0].lines().1.as_str()), (St::Work, "ls"));
        ev(&mut w, "PermissionRequest", "a", "", "Bash", "ls");
        assert_eq!((w.agents[0].st, w.sel), (St::Wait, Some(0)));
        // A parallel subagent does not answer the main agent's question.
        ev(&mut w, "PostToolBatch", "a", "x", "", "");
        assert_eq!(w.agents[0].st, St::Wait);
        ev(&mut w, "PostToolBatch", "a", "", "", "");
        assert_eq!((w.agents[0].st, w.sel), (St::Work, None));
        // The question tool may also send a permission request: still one question.
        ev(&mut w, "PreToolUse", "a", "", "AskUserQuestion", "q");
        ev(&mut w, "PermissionRequest", "a", "", "AskUserQuestion", "q");
        assert_eq!(w.agents[0].asks.len(), 1);
        ev(&mut w, "Interrupt", "a", "", "", "");
        assert_eq!((w.agents[0].st, w.agents[0].flash), (St::Rest, 0));
    }

    #[test]
    fn answers() {
        let mut w = World::new();
        ev(&mut w, "UserPromptSubmit", "a", "", "", "");
        let ask = |w: &mut World, hook: u32, cut: bool| {
            w.event(Event { name: "PermissionRequest".into(), session: "a".into(), what: "ls".into(), hook, cut, pid: 7, ..Default::default() }, 1)
        };
        // Pids that cannot exist, so that no real event is touched.
        ask(&mut w, 1, false);
        ask(&mut w, 3, true);
        assert_eq!((w.agents[0].asks.len(), w.agents[0].buttons()), (2, (true, true)));
        w.answer(0, true);
        assert_eq!((w.agents[0].st, w.agents[0].buttons()), (St::Wait, (true, false)));
        w.answer(0, true); // cut: cannot be allowed
        assert_eq!(w.agents[0].asks.len(), 1);
        w.answer(0, false);
        assert_eq!(w.agents[0].st, St::Work);
        ask(&mut w, 5, false);
        assert!(!w.check_asks(|_| true) && w.asking());
        assert!(w.check_asks(|_| false));
        assert_eq!(w.agents[0].st, St::Work);
        ask(&mut w, 5, false);
        w.event(Event { name: "Late".into(), session: "a".into(), hook: 5, pid: 7, ..Default::default() }, 1);
        assert_eq!((w.agents[0].st, w.agents[0].buttons()), (St::Wait, (false, false)));
    }

    #[test]
    fn subagent_after_stop() {
        let mut w = World::new();
        ev(&mut w, "UserPromptSubmit", "a", "", "", "");
        ev(&mut w, "Stop", "a", "", "", "");
        assert!(w.agents[0].flash > 0);
        ev(&mut w, "PreToolUse", "a", "x", "Bash", "ls");
        assert_eq!((w.agents[0].st, w.agents[1].st), (St::Rest, St::Work));
        ev(&mut w, "PermissionRequest", "a", "x", "Bash", "ls");
        assert_eq!((w.agents[0].st, w.agents[1].st, w.sel), (St::Rest, St::Wait, Some(1)));
        ev(&mut w, "SubagentStop", "a", "x", "", "");
        assert!(w.agents[0].st == St::Rest && w.agents[1].gone);
    }

    #[test]
    fn waits_for_subagents() {
        for animate in [false, true] {
            let mut w = World::new();
            w.animate = animate;
            ev(&mut w, "UserPromptSubmit", "a", "", "", "");
            for k in ["x", "y"] {
                ev(&mut w, "PreToolUse", "a", k, "Read", "f");
            }
            ev(&mut w, "Stop", "a", "", "", "");
            ev(&mut w, "SubagentStop", "a", "x", "", "");
            assert_eq!(w.agents[0].st, St::Work);
            ev(&mut w, "SubagentStop", "a", "y", "", "");
            assert_eq!(w.agents[0].st, St::Rest);
            // It went on by itself, so the end of a subagent does not send it to rest.
            ev(&mut w, "UserPromptSubmit", "a", "", "", "");
            ev(&mut w, "PreToolUse", "a", "z", "Read", "f");
            ev(&mut w, "Stop", "a", "", "", "");
            ev(&mut w, "PreToolUse", "a", "", "Bash", "ls");
            ev(&mut w, "SubagentStop", "a", "z", "", "");
            assert_eq!(w.agents[0].st, St::Work);
        }
    }

    #[test]
    fn subagents_have_people() {
        let mut w = World::new();
        w.animate = false;
        for s in ["b", "a"] {
            ev(&mut w, "UserPromptSubmit", s, "", "", "");
        }
        for k in 0..7 {
            ev(&mut w, "PreToolUse", "a", &format!("k{k}"), "Read", "x");
        }
        // Five have room; the others are seen as work of their agent.
        assert_eq!((w.agents.len(), w.agents[2].shirt, w.agents[2].seat), (7, w.agents[1].shirt, w.agents[1].seat));
        ev(&mut w, "PermissionRequest", "a", "k6", "Bash", "ls");
        assert_eq!(w.agents[1].st, St::Wait);
        ev(&mut w, "SubagentStop", "a", "k6", "", "");
        assert_eq!(w.agents[1].st, St::Work);
        ev(&mut w, "SubagentStop", "a", "k1", "", "");
        // News after the end does not bring it back.
        ev(&mut w, "PostToolBatch", "a", "k1", "", "");
        assert_eq!(w.agents.len(), 6);
        w.sweep(LOST + 2, |_| true);
        assert_eq!(w.agents.len(), 2);
        ev(&mut w, "PreToolUse", "a", "k1", "Read", "x");
        ev(&mut w, "SessionEnd", "a", "", "", "");
        assert_eq!((w.agents.len(), w.agents[0].session.as_str()), (1, "b"));
        // Subagents take no desks.
        for k in 0..5 {
            ev(&mut w, "PreToolUse", "b", &format!("k{k}"), "Read", "x");
            ev(&mut w, "UserPromptSubmit", &format!("s{k}"), "", "", "");
        }
        assert_eq!(w.agents.iter().filter(|a| !a.kid()).count(), 6);
    }

    #[test]
    fn seats_and_leaving() {
        let mut w = World::new();
        for s in ["a", "b", "c", "d", "e", "f", "g"] {
            ev(&mut w, "UserPromptSubmit", s, "", "", "");
        }
        assert_eq!(w.agents.len(), 6); // all busy: the seventh has no desk
        ev(&mut w, "Stop", "c", "", "", "");
        w.sel = Some(5);
        ev(&mut w, "PreToolUse", "g", "", "Bash", "ls");
        assert!(w.agents.iter().any(|a| a.session == "g") && !w.agents.iter().any(|a| a.session == "c"));
        assert_eq!(w.agents[w.sel.unwrap()].session, "f");
        let mut seats: Vec<_> = w.agents.iter().map(|a| a.seat).collect();
        seats.sort();
        assert_eq!(seats, [0, 1, 2, 3, 4, 5]);
        ev(&mut w, "SessionEnd", "a", "", "", "");
        assert_eq!(w.agents.len(), 6);
        for _ in 0..2000 {
            w.step(1);
        }
        assert_eq!(w.agents.len(), 5);
        w.animate = false;
        assert!(w.sweep(2, |_| false));
        assert!(w.agents.is_empty() && w.sel.is_none());
    }

    #[test]
    fn floors() {
        let mut w = World::new();
        let e = |w: &mut World, name: &str, s: &str, root: &str| {
            w.event(Event { name: name.into(), session: s.into(), root: root.into(), dir: root.into(), what: "ls".into(), pid: 7, ..Default::default() }, 1)
        };
        w.animate = false;
        for i in 0..6 {
            e(&mut w, "UserPromptSubmit", &format!("a{i}"), "E:\\A");
        }
        e(&mut w, "UserPromptSubmit", "b", "E:\\B");
        e(&mut w, "UserPromptSubmit", "c", "e:\\b"); // same folder
        e(&mut w, "UserPromptSubmit", "d", "E:\\D");
        assert_eq!((w.floors.len(), w.at, w.agents.len()), (3, 0, 9));
        assert_ne!(w.floors[0].theme, w.floors[1].theme);
        // Moving to another folder does not move the person.
        e(&mut w, "PreToolUse", "b", "E:\\A");
        assert_eq!(w.agents[6].floor, 1);
        // A request brings its floor, unless the mouse is on the office or another one is open.
        w.hold = true;
        e(&mut w, "PermissionRequest", "b", "E:\\B");
        assert_eq!((w.at, w.sel), (0, None));
        w.hold = false;
        e(&mut w, "PermissionRequest", "d", "E:\\D");
        assert_eq!((w.at, w.sel), (2, Some(8)));
        e(&mut w, "PermissionRequest", "a0", "E:\\A");
        assert_eq!((w.at, w.sel), (2, Some(8)));
        // Floors below close: the view stays on the same project.
        e(&mut w, "SessionEnd", "b", "");
        e(&mut w, "SessionEnd", "c", "");
        assert_eq!((w.floors.len(), w.at, w.sel), (2, 1, Some(6)));
        assert_eq!(w.agents[6].floor, 1);
        w.go(0);
        assert_eq!(w.sel, None);
        w.go(1);
        e(&mut w, "SessionEnd", "d", "");
        assert_eq!((w.floors.len(), w.at), (1, 0));
        assert!(w.sweep(2, |_| false));
        assert_eq!((w.floors.len(), w.at), (0, 0));
        e(&mut w, "UserPromptSubmit", "z", "E:\\Z");
        assert_eq!((w.floors.len(), w.agents[0].floor), (1, 0));
    }

    #[test]
    fn pinned_floors() {
        let mut w = World::new();
        w.animate = false;
        w.pin([("E:\\A", "A"), ("E:\\B", "B"), ("e:\\a", "A")].into_iter());
        assert_eq!((w.floors.len(), w.floor_of("E:\\b")), (2, Some(1)));
        w.go(1);
        w.event(Event { name: "UserPromptSubmit".into(), session: "s".into(), root: "E:\\a".into(), dir: "A".into(), pid: 7, ..Default::default() }, 1);
        assert_eq!((w.floors.len(), w.agents[0].floor), (2, 0));
        w.pin([("E:\\B", "B")].into_iter());
        assert_eq!(w.floors.len(), 2); // someone is still there
        w.event(Event { name: "SessionEnd".into(), session: "s".into(), pid: 7, ..Default::default() }, 1);
        assert_eq!((w.floors.len(), w.at), (1, 0));
        w.pin(std::iter::empty());
        assert!(w.floors.is_empty());
    }

    #[test]
    fn rest_expires() {
        let mut w = World::new();
        w.animate = false;
        ev(&mut w, "UserPromptSubmit", "a", "", "", "");
        assert!(!w.sweep(STAY * 2, |_| true)); // long work stays
        ev(&mut w, "Stop", "a", "", "", "");
        assert!(!w.sweep(STAY, |_| true));
        assert!(w.sweep(STAY + 2, |_| true));
    }
}
