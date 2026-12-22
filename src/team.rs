//! The team: tasks from the list, their parts, and who does what next. No windows and no
//! processes here, so all of it can be tested.
use crate::hook::Json;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Who {
    Claude,
    Codex,
}

impl Who {
    pub fn name(self) -> &'static str {
        if self == Who::Claude { "Claude" } else { "Codex" }
    }

    fn other(self) -> Who {
        if self == Who::Claude { Who::Codex } else { Who::Claude }
    }

    fn parse(s: &str) -> Option<Who> {
        match s.to_lowercase().as_str() {
            "claude" => Some(Who::Claude),
            "codex" => Some(Who::Codex),
            _ => None,
        }
    }
}

/// How strong a model a run gets.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Light,
    Normal,
    Hard,
}

impl Level {
    fn parse(s: &str) -> Level {
        match s {
            "light" => Level::Light,
            "hard" => Level::Hard,
            _ => Level::Normal,
        }
    }

    fn name(self) -> &'static str {
        ["light", "normal", "hard"][self as usize]
    }
}

/// `Part::cont` for the session that made the plan.
const LEAD: i32 = -1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Queue,
    Plan,
    Run,
    Check,
    Done,
    Fail,
    Stopped,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Wait,
    Run,
    Done,
    Fail,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub title: String,
    prompt: String,
    /// Who the manager wants, and who took it in the end.
    want: Who,
    pub by: Option<Who>,
    after: Vec<usize>,
    /// Goes on in the session of this part, or of the lead.
    cont: Option<i32>,
    level: Level,
    /// Gets the connected tools and skills, which cost tokens in every session.
    tools: bool,
    pub step: Step,
    session: String,
    pub note: String,
    tries: u8,
}

pub struct Task {
    pub id: u32,
    pub root: String,
    pub name: String,
    pub text: String,
    pub stage: Stage,
    pub parts: Vec<Part>,
    pub note: String,
    rounds: u8,
    /// The session that read the task first.
    boss: Option<(Who, String)>,
    bad_plan: bool,
    /// The parts are checked together at the end.
    check: bool,
    /// Tokens used so far, without what came from the cache.
    pub spent: u64,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Limits {
    /// Percent used of the five-hour and the weekly limit.
    pub hour: Option<u32>,
    pub week: Option<u32>,
    /// Signed out: nothing can run.
    pub out: bool,
    /// Refused for now, on the clock the window passes in.
    pub until: u64,
}

pub struct Job {
    pub serial: u32,
    pub task: u32,
    pub who: Who,
    pub root: String,
    pub title: String,
    pub prompt: String,
    pub resume: Option<String>,
    pub level: Level,
    pub tools: bool,
    /// First run of a task: the state of the files is saved first.
    pub first: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    Fine,
    Failed,
    Limit,
    SignedOut,
}

pub struct Outcome {
    pub serial: u32,
    pub end: End,
    pub text: String,
    pub session: String,
    pub spent: u64,
}

struct Live {
    serial: u32,
    task: u32,
    part: Option<usize>,
    who: Who,
}

#[derive(Default)]
pub struct Team {
    pub tasks: Vec<Task>,
    pub limits: [Limits; 2],
    live: Vec<Live>,
    next_id: u32,
    serial: u32,
}

/// Agents of the list at work at the same time, over all projects.
const MAX_LIVE: usize = 3;
const MAX_PARTS: usize = 4;
/// How many times the manager may send work back.
const MAX_ROUNDS: u8 = 1;
/// After a refusal without a known end.
const PAUSE: u64 = 20 * 60;

impl Team {
    pub fn add(&mut self, root: &str, name: &str, text: &str) {
        self.next_id += 1;
        self.tasks.push(Task { id: self.next_id, root: root.into(), name: name.into(), text: text.into(), stage: Stage::Queue, parts: vec![], note: String::new(), rounds: 0, boss: None, bad_plan: false, check: true, spent: 0 });
    }

    /// Something is left to do.
    pub fn open(&self) -> bool {
        self.tasks.iter().any(|t| matches!(t.stage, Stage::Queue | Stage::Plan | Stage::Run | Stage::Check))
    }

    pub fn busy(&self) -> bool {
        !self.live.is_empty()
    }

    pub fn usable(&self, w: Who, now: u64) -> bool {
        let l = &self.limits[w as usize];
        !l.out && now >= l.until && l.hour.unwrap_or(0) < 95 && l.week.unwrap_or(0) < 98
    }

    fn pick(&self, want: Who, now: u64) -> Option<Who> {
        [want, want.other()].into_iter().find(|&w| self.usable(w, now))
    }

    /// Fresh numbers. A signed-in answer also ends an old refusal.
    pub fn set_limits(&mut self, w: Who, mut l: Limits, now: u64) {
        let old = &self.limits[w as usize];
        l.until = if old.out && !l.out { 0 } else { old.until };
        if l.until <= now {
            l.until = 0;
        }
        self.limits[w as usize] = l;
    }

    /// Stops a task. Returns the runs to kill.
    pub fn stop(&mut self, id: u32) -> Vec<u32> {
        let dead: Vec<u32> = self.live.iter().filter(|l| l.task == id).map(|l| l.serial).collect();
        self.live.retain(|l| l.task != id);
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.parts.iter_mut().filter(|p| p.step == Step::Run).for_each(|p| p.step = Step::Wait);
            if !matches!(t.stage, Stage::Done | Stage::Fail) {
                t.stage = Stage::Stopped;
                t.note.clear();
            }
        }
        dead
    }

    pub fn again(&mut self, id: u32) {
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && matches!(t.stage, Stage::Fail | Stage::Stopped)) {
            (t.stage, t.rounds, t.bad_plan) = (Stage::Queue, 0, false);
            t.note.clear();
            for p in t.parts.iter_mut().filter(|p| p.step == Step::Fail) {
                (p.step, p.tries) = (Step::Wait, 0);
            }
        }
    }

    pub fn drop_task(&mut self, id: u32) -> Vec<u32> {
        let dead = self.stop(id);
        self.tasks.retain(|t| t.id != id);
        dead
    }

    /// Everything that can start now.
    pub fn next(&mut self, now: u64) -> Vec<Job> {
        let mut out = vec![];
        for k in 0..self.tasks.len() {
            let t = &self.tasks[k];
            if t.stage == Stage::Queue {
                // Agents share the project folder, so one task at a time there.
                let taken = self.tasks.iter().any(|o| o.root.eq_ignore_ascii_case(&t.root) && matches!(o.stage, Stage::Plan | Stage::Run | Stage::Check));
                if taken {
                    continue;
                }
                self.tasks[k].stage = if t.parts.is_empty() { Stage::Plan } else { Stage::Run };
            }
            if self.tasks[k].stage == Stage::Run {
                self.next_parts(k, now, &mut out);
            }
            let t = &self.tasks[k];
            let mine = self.live.iter().any(|l| l.task == t.id);
            if t.stage == Stage::Run && !mine && !t.parts.iter().any(|p| p.step == Step::Wait && self.ready(t, p)) {
                // Nothing runs and nothing can start.
                let t = &mut self.tasks[k];
                let done = t.parts.iter().all(|p| p.step == Step::Done);
                if done && (!t.check || t.parts.len() == 1) {
                    let notes: Vec<&str> = t.parts.iter().map(|p| p.note.as_str()).collect();
                    (t.stage, t.note) = (Stage::Done, notes.join("\n"));
                } else {
                    t.stage = Stage::Check;
                }
            }
            let t = &self.tasks[k];
            if matches!(t.stage, Stage::Plan | Stage::Check) && !mine && self.live.len() < MAX_LIVE {
                let plan = t.stage == Stage::Plan;
                let want = t.boss.as_ref().filter(|_| plan).map_or(Who::Claude, |b| b.0);
                let Some(who) = self.pick(want, now) else { continue };
                // A check starts afresh: going on in the long session of the lead would cost more.
                let resume = t.boss.as_ref().filter(|b| plan && b.0 == who && !b.1.is_empty()).map(|b| b.1.clone());
                let prompt = match (plan, resume.is_some()) {
                    (true, true) => resume_prompt(""),
                    (true, false) => self.lead_prompt(t),
                    _ => check_prompt(t),
                };
                let tools = plan || t.parts.iter().any(|p| p.tools);
                let title = if plan { t.text.clone() } else { format!("Check: {}", t.text) };
                let first = plan && resume.is_none();
                out.push(self.start(k, None, who, title, prompt, resume, Level::Normal, tools, first));
            }
        }
        out
    }

    fn ready(&self, t: &Task, p: &Part) -> bool {
        p.after.iter().all(|&a| t.parts[a].step == Step::Done)
    }

    fn next_parts(&mut self, k: usize, now: u64, out: &mut Vec<Job>) {
        for i in 0..self.tasks[k].parts.len() {
            if self.live.len() >= MAX_LIVE {
                return;
            }
            let t = &self.tasks[k];
            let p = &t.parts[i];
            if p.step != Step::Wait || !self.ready(t, p) {
                continue;
            }
            // A session can only go on where it was: its own one first, then the one it continues.
            let own = p.by.filter(|_| !p.session.is_empty()).map(|w| (w, p.session.clone(), p.level));
            let from = p.cont.and_then(|c| if c == LEAD {
                t.boss.clone().map(|b| (b.0, b.1, Level::Normal))
            } else {
                t.parts.get(c as usize).and_then(|c| c.by.map(|w| (w, c.session.clone(), c.level)))
            }).filter(|f| !f.1.is_empty());
            let mine = own.is_some();
            let from = own.or(from);
            let Some(who) = self.pick(from.as_ref().map_or(p.want, |f| f.0), now) else { return };
            let from = from.filter(|f| f.0 == who);
            let prompt = if mine && from.is_some() { resume_prompt(&p.note) } else { part_prompt(t, p) };
            // Another model would have to read the whole session again.
            let level = from.as_ref().map_or(p.level, |f| f.2);
            let resume = from.map(|f| f.1);
            let title = p.title.clone();
            // A session keeps its tools, or its cache would be lost.
            let tools = p.tools || p.cont == Some(LEAD) && resume.is_some();
            let p = &mut self.tasks[k].parts[i];
            if resume.is_none() {
                p.session.clear();
            }
            (p.step, p.by, p.level) = (Step::Run, Some(who), level);
            out.push(self.start(k, Some(i), who, title, prompt, resume, level, tools, false));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start(&mut self, k: usize, part: Option<usize>, who: Who, title: String, prompt: String, resume: Option<String>, level: Level, tools: bool, first: bool) -> Job {
        self.serial += 1;
        let t = &self.tasks[k];
        self.live.push(Live { serial: self.serial, task: t.id, part, who });
        Job { serial: self.serial, task: t.id, who, root: t.root.clone(), title: title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect(), prompt, resume, level, tools, first }
    }

    /// A run has told its session, so that it can go on there even after it is cut off.
    pub fn session(&mut self, serial: u32, id: String) {
        let Some(l) = self.live.iter().find(|l| l.serial == serial) else { return };
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == l.task) else { return };
        match l.part {
            Some(i) => t.parts[i].session = id,
            None if t.stage == Stage::Plan => t.boss = Some((l.who, id)),
            None => {}
        }
    }

    pub fn finish(&mut self, o: Outcome, now: u64) {
        let Some(n) = self.live.iter().position(|l| l.serial == o.serial) else { return };
        let l = self.live.remove(n);
        match o.end {
            End::Limit => {
                let m = &mut self.limits[l.who as usize];
                m.until = m.until.max(now + PAUSE);
            }
            End::SignedOut => self.limits[l.who as usize].out = true,
            _ => {}
        }
        let refused = matches!(o.end, End::Limit | End::SignedOut);
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == l.task) else { return };
        t.spent += o.spent;
        if let Some(i) = l.part {
            let p = &mut t.parts[i];
            if !o.session.is_empty() {
                p.session = o.session;
            }
            p.step = match o.end {
                End::Fine => Step::Done,
                _ if refused => Step::Wait,
                _ => {
                    p.tries += 1;
                    if p.tries < 2 { Step::Wait } else { Step::Fail }
                }
            };
            p.note = if refused { String::new() } else { o.text };
            return;
        }
        if refused {
            return; // the stage stays, the other agent or a later try takes it
        }
        if o.end == End::Failed {
            if t.bad_plan {
                (t.stage, t.note) = (Stage::Fail, o.text);
            }
            t.bad_plan = true; // once more
            return;
        }
        let j = answer(&o.text);
        let base = t.parts.len();
        let parts = j.as_ref().map_or(vec![], |j| read_parts(j, base));
        if t.stage == Stage::Plan {
            t.boss = Some((l.who, o.session));
            t.check = j.as_ref().is_none_or(|j| !matches!(j.get("check"), Json::Other(s) if s == "false"));
            if !parts.is_empty() {
                (t.parts, t.stage, t.bad_plan) = (parts, Stage::Run, false);
            } else if !o.text.contains("\"parts\"") {
                // No plan: the lead has done the task itself.
                (t.stage, t.note) = (Stage::Done, o.text);
            } else if t.bad_plan {
                (t.stage, t.note) = (Stage::Fail, "The plan could not be read.".into());
            } else {
                // A broken plan. The same session goes on and writes it again.
                t.bad_plan = true;
            }
            return;
        }
        let summary = j.as_ref().map(|j| j.get("summary").str().to_string()).filter(|s| !s.is_empty());
        if j.as_ref().is_some_and(|j| j.get("done").is_true()) {
            (t.stage, t.note) = (Stage::Done, summary.unwrap_or_default());
        } else if !parts.is_empty() && t.rounds < MAX_ROUNDS {
            t.rounds += 1;
            t.parts.extend(parts);
            t.stage = Stage::Run;
        } else {
            (t.stage, t.note) = (Stage::Fail, summary.unwrap_or(o.text));
        }
    }

    /// One line about a task.
    pub fn status(&self, t: &Task, now: u64) -> String {
        let mine = self.live.iter().any(|l| l.task == t.id);
        let stuck = !mine && matches!(t.stage, Stage::Plan | Stage::Run | Stage::Check);
        if stuck && self.pick(Who::Claude, now).is_none() {
            let out = self.limits.iter().any(|l| l.out);
            return if out { "Waits for a sign-in or limit".into() } else { "Waits for the limit".into() };
        }
        let done = t.parts.iter().filter(|p| p.step == Step::Done).count();
        match t.stage {
            _ if stuck => "Waits for a free agent".into(),
            Stage::Queue => "Queued".into(),
            Stage::Plan => "Started".into(),
            Stage::Run => format!("{done} of {} done", t.parts.len()),
            Stage::Check => "Checking it all".into(),
            Stage::Done => "Done".into(),
            Stage::Fail => "Failed".into(),
            Stage::Stopped => "Stopped".into(),
        }
    }

    fn lead_prompt(&self, t: &Task) -> String {
        let used = |w: Who| {
            let l = &self.limits[w as usize];
            match (l.out, l.hour, l.week) {
                (true, ..) => "not available".to_string(),
                (_, Some(h), Some(w)) => format!("{h}% of the 5-hour and {w}% of the weekly limit used"),
                _ => "limits unknown".into(),
            }
        };
        format!(
            "The user wrote this task for the project in the current folder:\n\n<task>\n{}\n</task>\n\n\
You lead a small team of coding agents, and tokens are scarce: every new agent costs a lot before it has done anything.\n\n\
First decide, after as little reading as you can.\n\
A) Do it yourself. This is the normal case: whenever one agent can do it in one go. Do it now, check it, and {REPORT}\n\
B) Hand it out, only if the task has big parts that hardly touch each other, or is too hard for you. Then change nothing and answer with this JSON and nothing else:\n{SHAPE}\n\
- At most {MAX_PARTS} parts. Each agent sees only its prompt: give the goal, the exact files, what you have already found out, and how to check.\n\
- Parts without \"after\" run at the same time in the same folder and must not touch the same files.\n\
- \"continue\": 0 goes on in your own session, a number in the session of that earlier part. Use it when a part needs what was read there, it is much cheaper than reading again. Otherwise null.\n\
- \"level\": \"light\" for simple mechanical work, \"normal\", or \"hard\" only where a weaker model would fail.\n\
- \"tools\": true only if the part needs connected tools (MCP servers) or skills.\n\
- \"agent\": \"claude\" or \"codex\". Claude: {}. Codex: {}. Prefer the one with more left.\n\
- \"check\": false if the parts check themselves and do not depend on each other.\n\
- Titles are in the language of the task, at most 6 words.\n\n{FRUGAL}",
            t.text, used(Who::Claude), used(Who::Codex)
        )
    }
}

const SHAPE: &str = r#"{"check":true,"parts":[{"title":"...","prompt":"...","agent":"claude","level":"normal","tools":false,"after":[],"continue":0},{"title":"...","prompt":"...","agent":"codex","level":"light","tools":false,"after":[1],"continue":null}]}"#;
const REPORT: &str = "end with a report of at most 80 words in the language of the task: what changed, what you checked, what is left.";
const FRUGAL: &str = "Save tokens: search before you read, read only the lines you need, never print long files or logs, do not repeat work. Use a subagent only when a wide search would otherwise fill your own context. But what the user asks for in the task comes first: if it asks for subagents or several agents, use them. \
Other agents may be changing other files here: never undo changes you did not make. Do not commit, push or publish unless the task says so. Nobody can answer questions, so choose the sensible option and say so.";

fn part_prompt(t: &Task, p: &Part) -> String {
    let mut before = String::new();
    for &a in p.after.iter().filter(|&&a| p.cont != Some(a as i32)) {
        before += &format!("\n<report part=\"{}\">\n{}\n</report>", t.parts[a].title, cut(&t.parts[a].note, 1000));
    }
    if !before.is_empty() {
        before = format!("\n\nReports of the parts done before yours:{before}");
    }
    let again = if p.tries > 0 { format!("\n\nThe first try failed: {}", cut(&p.note, 500)) } else { String::new() };
    format!("{}{before}{again}\n\n---\nYou are one agent of a team. The whole task is: \"{}\". Do only your part.\n{FRUGAL}\nWhen done, {REPORT}", p.prompt, cut(&t.text, 400))
}

/// For a session that already knows its work but was cut off.
fn resume_prompt(note: &str) -> String {
    let why = if note.is_empty() { String::new() } else { format!(" The last thing seen: {}", cut(note, 500)) };
    format!("You were interrupted before the end.{why}\nGo on from where you stopped and finish as you were told at the start.")
}

fn check_prompt(t: &Task) -> String {
    let mut s = format!("Agents have worked on this task in the project in the current folder:\n\n<task>\n{}\n</task>", cut(&t.text, 3000));
    for (i, p) in t.parts.iter().enumerate() {
        let state = match p.step {
            Step::Done => "finished",
            Step::Fail => "failed",
            _ => "not started, because a part before it failed",
        };
        s += &format!("\n\n<part number=\"{}\" title=\"{}\" state=\"{state}\">\n{}\n</part>", i + 1, p.title, cut(&p.note, 1000));
    }
    s + "\n\nCheck whether the parts really fit together and the task is done. Look only at what changed, run the tests or the build if there are any, and stop as soon as you are sure. \
Change nothing. Never print long files or logs, use no subagents.\n\
If the task is done, answer with this JSON and nothing else: {\"done\":true,\"summary\":\"...\"}\n\
If not, list only the missing work as new parts, numbered after the existing ones; \"continue\" is the number of the part whose session should go on: {\"done\":false,\"summary\":\"...\",\"parts\":[{\"title\":\"...\",\"prompt\":\"...\",\"agent\":\"claude\",\"level\":\"normal\",\"tools\":false,\"after\":[],\"continue\":1}]}\n\
The summary is for the user: 1 to 3 plain sentences in the language of the task, with what was not checked."
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.into() } else { s.chars().take(max).collect::<String>() + "…" }
}

/// The JSON object in an answer, even with words or a code fence around it.
fn answer(s: &str) -> Option<Json> {
    s.match_indices('{').take(50).filter_map(|(i, _)| Json::parse(&s[i..])).find(|j| !matches!(j.get("parts"), Json::Other(_)) || !matches!(j.get("done"), Json::Other(s) if s.is_empty()))
}

fn read_parts(j: &Json, base: usize) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    for p in j.get("parts").list().iter().take(MAX_PARTS) {
        // Only earlier parts can be waited for, so there are no circles.
        let earlier = |j: &Json| j.num().map(|n| n as usize).filter(|&n| n >= 1 && n <= base + out.len()).map(|n| n - 1);
        let from = p.get("continue");
        let cont = earlier(from).map(|n| n as i32).or((from.num() == Some(0.)).then_some(LEAD));
        // Two agents cannot go on in one session at the same time.
        let cont = cont.filter(|c| out.iter().all(|o| o.cont != Some(*c)));
        let mut after: Vec<usize> = p.get("after").list().iter().filter_map(earlier).collect();
        after.extend(earlier(from));
        after.sort();
        after.dedup();
        let (title, prompt) = (p.get("title").str(), p.get("prompt").str());
        if prompt.trim().is_empty() {
            return vec![];
        }
        out.push(Part {
            title: cut(if title.is_empty() { prompt } else { title }, 60), prompt: prompt.into(), want: Who::parse(p.get("agent").str()).unwrap_or(Who::Claude), by: None, after, cont,
            level: Level::parse(p.get("level").str()), tools: p.get("tools").is_true(),
            step: Step::Wait, session: String::new(), note: String::new(), tries: 0,
        });
    }
    out
}

// Saving.

const STAGES: [Stage; 7] = [Stage::Queue, Stage::Plan, Stage::Run, Stage::Check, Stage::Done, Stage::Fail, Stage::Stopped];
const STEPS: [Step; 4] = [Step::Wait, Step::Run, Step::Done, Step::Fail];

/// A string as JSON.
pub fn q(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

impl Team {
    pub fn save(&self) -> String {
        let who = |w: Option<Who>| w.map_or("", Who::name);
        let tasks: Vec<String> = self.tasks.iter().map(|t| {
            let parts: Vec<String> = t.parts.iter().map(|p| {
                let after: Vec<String> = p.after.iter().map(|a| a.to_string()).collect();
                format!("{{\"title\":{},\"prompt\":{},\"want\":{},\"by\":{},\"after\":[{}],\"cont\":{},\"step\":{},\"session\":{},\"note\":{},\"tries\":{},\"level\":{},\"tools\":{}}}",
                    q(&p.title), q(&p.prompt), q(p.want.name()), q(who(p.by)), after.join(","), p.cont.map_or("null".into(), |c| c.to_string()), p.step as u8, q(&p.session), q(&p.note), p.tries, q(p.level.name()), p.tools)
            }).collect();
            let boss = t.boss.clone().map_or((None, String::new()), |b| (Some(b.0), b.1));
            format!("{{\"id\":{},\"root\":{},\"name\":{},\"text\":{},\"stage\":{},\"note\":{},\"rounds\":{},\"boss\":{},\"boss_session\":{},\"check\":{},\"spent\":{},\"parts\":[{}]}}",
                t.id, q(&t.root), q(&t.name), q(&t.text), t.stage as u8, q(&t.note), t.rounds, q(who(boss.0)), q(&boss.1), t.check, t.spent, parts.join(","))
        }).collect();
        format!("{{\"tasks\":[\n{}\n]}}\n", tasks.join(",\n"))
    }

    pub fn load(s: &str) -> Option<Team> {
        let j = Json::parse(s)?;
        let mut team = Team::default();
        for t in j.get("tasks").list() {
            let n = |j: &Json, k: &str| j.get(k).num().unwrap_or(0.) as usize;
            let s = |j: &Json, k: &str| j.get(k).str().to_string();
            let list = t.get("parts").list();
            let parts: Vec<Part> = list.iter().map(|p| Part {
                title: s(p, "title"), prompt: s(p, "prompt"), want: Who::parse(&s(p, "want")).unwrap_or(Who::Claude), by: Who::parse(&s(p, "by")),
                after: p.get("after").list().iter().filter_map(|a| a.num().map(|a| a as usize)).filter(|&a| a < list.len()).collect(), cont: p.get("cont").num().map(|c| c as i32).filter(|&c| c >= LEAD && c < list.len() as i32),
                level: Level::parse(&s(p, "level")), tools: p.get("tools").is_true(),
                step: match STEPS.get(n(p, "step")) { Some(Step::Run) | None => Step::Wait, Some(&x) => x }, session: s(p, "session"), note: s(p, "note"), tries: n(p, "tries") as u8,
            }).collect();
            let mut stage = STAGES.get(n(t, "stage")).copied().unwrap_or(Stage::Stopped);
            let mut note = s(t, "note");
            // The office was closed in the middle. Nothing starts again without the user.
            if matches!(stage, Stage::Queue | Stage::Plan | Stage::Run | Stage::Check) {
                (stage, note) = (Stage::Stopped, "The office was closed before the end.".into());
            }
            team.next_id = team.next_id.max(n(t, "id") as u32);
            team.tasks.push(Task { id: n(t, "id") as u32, root: s(t, "root"), name: s(t, "name"), text: s(t, "text"), stage, parts, note, rounds: n(t, "rounds") as u8, boss: Who::parse(&s(t, "boss")).map(|w| (w, s(t, "boss_session"))), bad_plan: false, check: !matches!(t.get("check"), Json::Other(s) if s == "false"), spent: n(t, "spent") as u64 });
        }
        Some(team)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(t: &mut Team, serial: u32, end: End, text: &str) {
        t.finish(Outcome { serial, end, text: text.into(), session: format!("s{serial}"), spent: 10 }, 100);
    }

    const PLAN: &str = "Here it is:\n```json\n{\"parts\":[{\"title\":\"a\",\"prompt\":\"do a {x}\",\"agent\":\"codex\",\"after\":[9]},{\"title\":\"b\",\"prompt\":\"do b\",\"agent\":\"claude\",\"after\":[]},{\"title\":\"c\",\"prompt\":\"do c\",\"agent\":\"claude\",\"after\":[1,2],\"continue\":2}]}\n```";

    #[test]
    fn whole_task() {
        let mut t = Team::default();
        t.add("E:\\p", "p", "Do it all");
        t.add("e:\\P", "p", "Second");
        let j = t.next(100);
        assert_eq!((j.len(), j[0].tools, j[0].first, j[0].who, j[0].level), (1, true, true, Who::Claude, Level::Normal));
        end(&mut t, j[0].serial, End::Fine, PLAN);
        let j = t.next(100);
        assert_eq!(j.iter().map(|j| (j.who, j.resume.clone())).collect::<Vec<_>>(), [(Who::Codex, None), (Who::Claude, None)]);
        assert!(t.next(100).is_empty());
        end(&mut t, j[0].serial, End::Fine, "report a");
        assert!(t.next(100).is_empty());
        let b = j[1].serial;
        end(&mut t, b, End::Fine, "report b");
        let j = t.next(100);
        // The third part goes on in the session of the second and gets both reports.
        assert_eq!((j.len(), j[0].resume.clone()), (1, Some(format!("s{b}"))));
        // It wrote the second report itself.
        assert!(j[0].prompt.contains("report a") && !j[0].prompt.contains("report b"));
        end(&mut t, j[0].serial, End::Fine, "report c");
        let j = t.next(100);
        assert_eq!((j.len(), j[0].tools, j[0].resume.clone()), (1, false, None));
        assert!(j[0].prompt.contains("report c"));
        end(&mut t, j[0].serial, End::Fine, r#"{"done":false,"summary":"x","parts":[{"title":"fix","prompt":"fix it","agent":"claude","after":[],"continue":3}]}"#);
        let j = t.next(100);
        assert_eq!((j.len(), t.tasks[0].parts.len(), t.tasks[0].parts[3].cont), (1, 4, Some(2)));
        end(&mut t, j[0].serial, End::Fine, "fixed");
        let j = t.next(100);
        end(&mut t, j[0].serial, End::Fine, r#"{"done":true,"summary":"It all works."}"#);
        assert_eq!((t.tasks[0].stage, t.tasks[0].note.as_str(), t.tasks[0].spent), (Stage::Done, "It all works.", 70));
        // Now the second task of the same folder may start.
        assert_eq!(t.next(100).len(), 1);
        assert_eq!(t.tasks[1].stage, Stage::Plan);
    }

    #[test]
    fn as_few_runs_as_possible() {
        // The lead does a small task alone.
        let mut t = Team::default();
        t.add("p", "p", "x");
        let j = t.next(1);
        end(&mut t, j[0].serial, End::Fine, "Done and checked.");
        assert!(t.next(1).is_empty());
        assert_eq!((t.tasks[0].stage, t.tasks[0].note.as_str()), (Stage::Done, "Done and checked."));
        // It hands out two parts, keeps its own session for one, and needs no check.
        t.add("p", "p", "y");
        let lead = t.next(1)[0].serial;
        end(&mut t, lead, End::Fine, r#"{"check":false,"parts":[{"title":"a","prompt":"a","agent":"claude","level":"hard","continue":0},{"title":"b","prompt":"b","agent":"codex","level":"light","continue":0}]}"#);
        let j = t.next(1);
        assert_eq!((j[0].resume.clone(), j[0].level, j[0].tools), (Some(format!("s{lead}")), Level::Normal, true));
        assert_eq!((j[1].resume.clone(), j[1].level, j[1].tools), (None, Level::Light, false));
        for j in j {
            end(&mut t, j.serial, End::Fine, "ok");
        }
        assert!(t.next(1).is_empty());
        assert_eq!(t.tasks[1].stage, Stage::Done);
    }

    #[test]
    fn goes_on_after_a_stop() {
        let mut t = Team::default();
        t.add("p", "p", "x");
        let j = t.next(1);
        t.session(j[0].serial, "lead".into());
        t.stop(1);
        t.again(1);
        let j = t.next(1);
        assert_eq!((j[0].resume.as_deref(), j[0].first), (Some("lead"), false));
        end(&mut t, j[0].serial, End::Fine, PLAN);
        let j = t.next(1);
        t.session(j[0].serial, "one".into());
        t.stop(1);
        let mut t = Team::load(&t.save()).unwrap();
        t.again(1);
        let j = t.next(1);
        assert_eq!((j[0].resume.as_deref(), j[1].resume.as_deref()), (Some("one"), None));
        assert!(j[0].prompt.contains("interrupted") && j[1].prompt.contains("do b"));
        // The other agent cannot use that session.
        end(&mut t, j[0].serial, End::Limit, "");
        let j = t.next(100);
        assert_eq!((j[0].who, j[0].resume.clone()), (Who::Claude, None));
        assert!(j[0].prompt.contains("do a"));
    }

    #[test]
    fn limits_and_sign_in() {
        let mut t = Team::default();
        t.add("p", "p", "x");
        let j = t.next(100);
        end(&mut t, j[0].serial, End::SignedOut, "log in");
        let j = t.next(100);
        assert_eq!(j[0].who, Who::Codex); // the spare manager
        end(&mut t, j[0].serial, End::Limit, "");
        assert!(t.next(100).is_empty());
        assert_eq!(t.status(&t.tasks[0], 100), "Waits for a sign-in or limit");
        t.set_limits(Who::Claude, Limits { hour: Some(96), ..Default::default() }, 100);
        assert!(t.next(100).is_empty());
        t.set_limits(Who::Claude, Limits { hour: Some(10), week: Some(20), ..Default::default() }, 100);
        assert_eq!(t.next(100)[0].who, Who::Claude);
        assert!(t.usable(Who::Codex, 100 + PAUSE) && !t.usable(Who::Codex, 100));
    }

    #[test]
    fn failures() {
        let mut t = Team::default();
        t.add("p", "p", "x");
        let j = t.next(1);
        end(&mut t, j[0].serial, End::Fine, "{\"parts\": oops");
        let j = t.next(1);
        assert!(j[0].resume.is_some() && !j[0].first);
        end(&mut t, j[0].serial, End::Fine, PLAN);
        for _ in 0..2 {
            for j in t.next(1) {
                end(&mut t, j.serial, End::Failed, "boom");
            }
        }
        // Both failed twice, the third cannot start: the manager hears about it.
        let j = t.next(1);
        assert!(j[0].prompt.contains("not started") && j[0].prompt.contains("boom"));
        end(&mut t, j[0].serial, End::Fine, r#"{"done":false,"summary":"Failed"}"#);
        assert_eq!(t.tasks[0].stage, Stage::Fail);
        t.again(1);
        assert_eq!(t.next(1).len(), 2);
    }

    #[test]
    fn stop_and_reload() {
        let mut t = Team::default();
        t.add("E:\\p\"q", "p", "line\n\"two\"\u{1}");
        let j = t.next(1);
        end(&mut t, j[0].serial, End::Fine, PLAN);
        let j = t.next(1);
        end(&mut t, j[0].serial, End::Fine, "a done");
        let r = Team::load(&t.save()).unwrap();
        let x = &r.tasks[0];
        assert_eq!((x.root.as_str(), x.text.as_str(), x.stage, x.parts.len()), ("E:\\p\"q", "line\n\"two\"\u{1}", Stage::Stopped, 3));
        assert_eq!((x.parts[0].step, x.parts[1].step, x.parts[2].after.clone(), x.boss.clone()), (Step::Done, Step::Wait, vec![0, 1], Some((Who::Claude, "s1".into()))));
        assert_eq!(t.stop(1), [j[1].serial]);
        end(&mut t, j[1].serial, End::Fine, "late"); // ignored
        assert_eq!((t.tasks[0].stage, t.tasks[0].parts[1].step), (Stage::Stopped, Step::Wait));
        assert!(t.next(1).is_empty());
        t.again(1);
        let j = t.next(1);
        assert_eq!((j.len(), j[0].title.as_str()), (1, "b"));
        assert!(Team::load("{").is_none());
    }
}
