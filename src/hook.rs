//! Claude Code runs `agent-office.exe hook` on session events. This side reads the event from
//! stdin, sends a short summary to the office window and exits without a word. Only for a
//! permission request it stays until someone answers, and prints a decision if a button in the
//! office was pressed. Claude Code shows its own dialog meanwhile; the first answer wins.
//!
//! Codex runs `agent-office.exe hook codex` through PowerShell with nearly the same events. It
//! shows its dialog only after the hook ends, so there the hook steps aside as soon as the user
//! looks at the Codex window.
use crate::ui::wide;
use std::io::{Read, Seek, SeekFrom};
use std::ptr::null;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, OpenEventW, OpenProcess, SetEvent, WaitForMultipleObjects, EVENT_MODIFY_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Marks our WM_COPYDATA messages.
pub const MAGIC: usize = 0x4147_4f31;
/// How long the office buttons stay usable. The hook timeout in settings.json must be longer.
const PATIENCE: u32 = 3600 * 1000;
const PATIENCE_CODEX: u32 = 600 * 1000;
/// Longer requests are cut, and then cannot be allowed from the office.
const ASK_MAX: usize = 600;
pub const RUN: &str = "Wants to run a command";
const SEP: char = '\x1f';

#[derive(Default, Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub session: String,
    /// Empty for the main agent, set for a subagent.
    pub sub: String,
    /// The Claude Code process, used to notice that a session died without saying so.
    pub pid: u32,
    /// The project folder: its path tells projects apart, its name is for people.
    pub root: String,
    pub dir: String,
    pub title: String,
    pub tool: String,
    /// What the agent wants or does, for people.
    pub why: String,
    pub what: String,
    /// The prompt, or the last answer.
    pub text: String,
    /// The process that waits for a decision, or 0.
    pub hook: u32,
    /// `what` is not the whole request.
    pub cut: bool,
    pub codex: bool,
}

/// The office's answer to a waiting hook.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reply {
    Allow,
    Deny,
    /// Answered elsewhere, or not needed any more.
    Drop,
}

const REPLIES: [Reply; 3] = [Reply::Allow, Reply::Deny, Reply::Drop];

fn event_name(hook: u32, r: Reply) -> Vec<u16> {
    wide(&format!("Local\\AgentOffice-{hook}-{}", r as u8))
}

pub fn reply(hook: u32, r: Reply) {
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, event_name(hook, r).as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

impl Event {
    pub fn pack(&self) -> String {
        let (pid, hook, cut, codex) = (self.pid.to_string(), self.hook.to_string(), (self.cut as u8).to_string(), (self.codex as u8).to_string());
        [&self.name, &self.session, &self.sub, &pid, &self.root, &self.dir, &self.title, &self.tool, &self.why, &self.what, &self.text, &hook, &cut, &codex].map(|s| s.replace(SEP, " ")).join("\x1f")
    }

    pub fn unpack(s: &str) -> Option<Event> {
        let v: Vec<String> = s.split(SEP).map(String::from).collect();
        let [name, session, sub, pid, root, dir, title, tool, why, what, text, hook, cut, codex]: [String; 14] = v.try_into().ok()?;
        Some(Event { name, session, sub, pid: pid.parse().ok()?, root, dir, title, tool, why, what, text, hook: hook.parse().ok()?, cut: cut == "1", codex: codex == "1" })
    }

    fn parse(src: &str, codex: bool) -> Option<Event> {
        let j = Json::parse(src)?;
        let get = |k: &str| j.get(k).str();
        let (name, tool) = (get("hook_event_name").to_string(), get("tool_name").to_string());
        let (why, mut what) = describe(&tool, j.get("tool_input"));
        // While working, the plain description says more than the command itself.
        let note = j.get("tool_input").get("description").str();
        if name == "PreToolUse" {
            what = if tool == "apply_patch" {
                let files: Vec<&str> = what.lines().filter_map(|l| ["Update", "Add", "Delete"].iter().find_map(|k| l.strip_prefix(&format!("*** {k} File: ")))).map(file).collect();
                files.join(", ")
            } else if !note.is_empty() {
                note.into()
            } else if matches!(tool.as_str(), "Edit" | "Write" | "NotebookEdit" | "Read") {
                file(&what).into()
            } else if tool.starts_with("mcp__") {
                what.lines().next().unwrap_or("").replace('_', " ")
            } else {
                what
            };
        }
        // A request is shown as it is, so that the user knows what the button allows.
        let (what, cut) = if name == "PermissionRequest" { exact(&what) } else { (short(&what, 110), false) };
        let said = get("last_assistant_message");
        let prompt = get("prompt");
        // Turns that Claude starts by itself carry tagged text, not the user's words.
        let text = if name == "UserPromptSubmit" { if prompt.trim_start().starts_with('<') { "" } else { prompt } } else { said };
        Some(Event {
            session: Some(get("session_id")).filter(|s| !s.is_empty())?.into(),
            sub: get("agent_id").into(),
            pid: 0,
            root: get("cwd").into(),
            dir: file(get("cwd")).into(),
            // A subagent is called by its kind, until its own description is found.
            title: short(if get("agent_id").is_empty() { get("session_title") } else { get("agent_type") }, 60),
            why,
            what,
            cut,
            hook: 0,
            codex,
            text: short(text, 150),
            name,
            tool,
        })
    }
}

/// The repository a folder belongs to, or the folder itself. All worktrees of a repository are one
/// project.
pub fn project(dir: &str) -> String {
    let tidy = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_string();
    for p in std::path::Path::new(dir).ancestors() {
        let git = p.join(".git");
        if git.is_dir() {
            return tidy(&p.to_string_lossy());
        }
        if let Ok(link) = std::fs::read_to_string(&git) {
            let to = tidy(link.trim().trim_start_matches("gitdir:").trim());
            let main = to.find("\\.git\\worktrees\\").map(|i| to[..i].to_string());
            return main.unwrap_or_else(|| tidy(&p.to_string_lossy()));
        }
    }
    tidy(dir)
}

/// The last part of a path.
pub fn file(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p)
}

/// One line without markdown marks, cut to `max` characters.
fn short(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ").replace("**", "").replace('`', "");
    let line = line.trim_start_matches(['#', ' ']);
    if line.chars().count() <= max {
        return line.into();
    }
    line.chars().take(max - 1).collect::<String>().trim_end().to_string() + "…"
}

/// The text with only invisible characters replaced, and whether its end is missing.
fn exact(s: &str) -> (String, bool) {
    let hidden = |c: char| c.is_control() && c != '\n' || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let clean = s.trim_end().replace("\r\n", "\n").replace('\t', "    ");
    let mut out: String = clean.chars().take(ASK_MAX).map(|c| if hidden(c) { '\u{fffd}' } else { c }).collect();
    let cut = clean.chars().count() > ASK_MAX;
    if cut {
        out.push('…');
    }
    (out, cut)
}

/// (what it wants when it must ask, the subject of the action)
fn describe(tool: &str, i: &Json) -> (String, String) {
    let s = |k: &str| i.get(k).str().to_string();
    let (why, what) = match tool {
        "" => ("", String::new()),
        "Bash" | "PowerShell" => (RUN, s("command")),
        "Edit" | "Write" | "NotebookEdit" => ("Wants to change a file", s("file_path") + &s("notebook_path")),
        "apply_patch" => ("Wants to change files", s("command")),
        "request_user_input" => ("Waits for your answer", i.get("questions").at(0).get("question").str().into()),
        "Read" => ("Wants to read a file", s("file_path")),
        "Grep" | "Glob" => ("Wants to search the files", s("pattern")),
        "WebFetch" => ("Wants to open a page", s("url")),
        "WebSearch" => ("Wants to search the web", s("query")),
        "Agent" | "Task" => ("Wants to call a helper", s("description")),
        "AskUserQuestion" => ("Waits for your answer", i.get("questions").at(0).get("question").str().into()),
        "ExitPlanMode" => ("Waits for you to approve a plan", "The plan is ready".into()),
        _ => ("Wants to use a tool", tool.strip_prefix("mcp__").unwrap_or(tool).replace("__", ": ") + "\n" + &i.show()),
    };
    (why.into(), what)
}

/// Codex can let another model approve requests. Then nobody waits for the user. The event does not
/// say so, but the newest turn record in the session file does.
fn auto_review(path: &str) -> bool {
    const KEY: &str = "\"approvals_reviewer\":\"";
    const PART: u64 = 1 << 20;
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut end = f.metadata().map_or(0, |m| m.len());
    for _ in 0..100 {
        if end == 0 {
            break;
        }
        let from = end.saturating_sub(PART);
        let mut part = vec![];
        // Overlap, so that a key on the border is still seen whole.
        if f.seek(SeekFrom::Start(from)).is_err() || (&f).take(end - from + 64).read_to_end(&mut part).is_err() {
            break;
        }
        let part = String::from_utf8_lossy(&part);
        if let Some(i) = part.rfind(KEY) {
            return !part[i + KEY.len()..].starts_with("user\"");
        }
        end = from;
    }
    false
}

/// What a subagent of Claude Code was sent to do, from the note beside its transcript.
fn errand(transcript: &str, sub: &str) -> Option<String> {
    let p = format!("{}/subagents/agent-{sub}.meta.json", transcript.strip_suffix(".jsonl")?);
    let j = Json::parse(&std::fs::read_to_string(p).ok()?)?;
    Some(short(j.get("description").str(), 60)).filter(|s| !s.is_empty())
}

pub fn run(codex: bool) {
    unsafe {
        let hwnd = FindWindowW(wide(&crate::name()).as_ptr(), null());
        if hwnd.is_null() {
            return;
        }
        let mut src = vec![];
        let _ = std::io::stdin().lock().read_to_end(&mut src);
        let Some(mut e) = Event::parse(&String::from_utf8_lossy(&src), codex) else { return };
        let up = ancestors();
        e.pid = up.first().copied().unwrap_or(0);
        // Claude Code tells where the session was opened; its current folder can wander off.
        let home = std::env::var("CLAUDE_PROJECT_DIR").ok().filter(|d| !codex && !d.is_empty()).unwrap_or_else(|| std::mem::take(&mut e.root));
        let root = project(&home);
        if !e.sub.is_empty() {
            if let Some(t) = Json::parse(&String::from_utf8_lossy(&src)).and_then(|j| errand(j.get("transcript_path").str(), &e.sub)) {
                e.title = t;
            }
        } else if let Ok(t) = std::env::var("AGENT_OFFICE_TITLE") {
            // Sessions that the office started itself say what they work on.
            e.title = short(&t, 60);
        }
        e.dir = file(&root).into();
        e.root = root;
        let send = |e: &Event| {
            let data = e.pack();
            let c = COPYDATASTRUCT { dwData: MAGIC, cbData: data.len() as u32, lpData: data.as_ptr() as _ };
            let mut took = 0;
            SendMessageTimeoutW(hwnd, WM_COPYDATA, 0, &c as *const _ as isize, SMTO_ABORTIFHUNG, 500, &mut took) != 0 && took != 0
        };
        if codex && e.name == "PermissionRequest" && Json::parse(&String::from_utf8_lossy(&src)).is_some_and(|j| auto_review(j.get("transcript_path").str())) {
            return;
        }
        // A question or a plan needs more than yes or no: those are answered in Claude Code.
        if e.name != "PermissionRequest" || matches!(e.tool.as_str(), "AskUserQuestion" | "ExitPlanMode") {
            send(&e);
            return;
        }
        e.hook = GetCurrentProcessId();
        let mut office = 0;
        GetWindowThreadProcessId(hwnd, &mut office);
        let mut wait: Vec<HANDLE> = REPLIES.iter().map(|&r| CreateEventW(null(), 1, 0, event_name(e.hook, r).as_ptr())).collect();
        wait.extend([office, e.pid].map(|p| OpenProcess(PROCESS_SYNCHRONIZE, 0, p)));
        if wait.iter().any(|h| h.is_null()) {
            e.hook = 0;
            send(&e);
            return;
        }
        if !send(&e) {
            return;
        }
        let start = GetTickCount64();
        let result = loop {
            let (step, max) = if codex { (250, PATIENCE_CODEX) } else { (PATIENCE, PATIENCE) };
            let r = WaitForMultipleObjects(wait.len() as u32, wait.as_ptr(), 0, step);
            if r != WAIT_TIMEOUT || GetTickCount64() - start >= max as u64 {
                break r;
            }
            let mut front = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut front);
            if up.contains(&front) || is_codex_app(front) {
                break r;
            }
        };
        match result {
            r if r == WAIT_OBJECT_0 => print!("{ALLOW}"),
            r if r == WAIT_OBJECT_0 + 1 => print!("{DENY}"),
            WAIT_TIMEOUT => {
                e.name = "Late".into();
                send(&e);
            }
            _ => {}
        }
    }
}

const ALLOW: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;
const DENY: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"The user denied this request from the Agent Office window. Do not retry it or work around it; ask what to do instead."}}}"#;

/// The agent's process and the ones that started it, nearest first. Shells between us and the
/// agent are skipped, and so is the desktop.
unsafe fn ancestors() -> Vec<u32> {
    let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    let mut all = vec![];
    if snap == INVALID_HANDLE_VALUE {
        return vec![];
    }
    let mut p: PROCESSENTRY32W = std::mem::zeroed();
    p.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut more = Process32FirstW(snap, &mut p);
    while more != 0 {
        let n = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
        all.push((p.th32ProcessID, p.th32ParentProcessID, String::from_utf16_lossy(&p.szExeFile[..n]).to_lowercase()));
        more = Process32NextW(snap, &mut p);
    }
    CloseHandle(snap);
    chain(&all, GetCurrentProcessId())
}

fn chain(all: &[(u32, u32, String)], me: u32) -> Vec<u32> {
    let find = |id: u32| all.iter().find(|p| p.0 == id);
    let mut out = vec![];
    let mut at = find(me).map_or(0, |p| p.1);
    for _ in 0..16 {
        let Some(p) = find(at).filter(|p| p.0 != 0 && p.2 != "explorer.exe") else { break };
        if !out.is_empty() || !matches!(p.2.as_str(), "powershell.exe" | "pwsh.exe" | "cmd.exe" | "bash.exe" | "sh.exe") {
            out.push(p.0);
        }
        at = p.1;
    }
    out
}

/// The desktop app, also when its window does not belong to an ancestor of the hook.
unsafe fn is_codex_app(pid: u32) -> bool {
    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if p.is_null() {
        return false;
    }
    let (mut path, mut n) = ([0u16; 1024], 1024);
    let ok = QueryFullProcessImageNameW(p, 0, path.as_mut_ptr(), &mut n) != 0;
    CloseHandle(p);
    ok && String::from_utf16_lossy(&path[..n as usize]).contains("\\OpenAI.Codex_")
}

/// Just enough JSON to read hook events and to change settings.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
    /// Numbers, booleans and null, as written.
    Other(String),
}

static NONE: Json = Json::Other(String::new());

impl Json {
    pub fn parse(s: &str) -> Option<Json> {
        let mut p = Parser { s, i: 0 };
        p.value(0)
    }

    /// Only if there is nothing after the value, and the words are ones that JSON knows.
    pub fn whole(s: &str) -> Option<Json> {
        fn sound(j: &Json) -> bool {
            match j {
                Json::Str(_) => true,
                Json::Arr(v) => v.iter().all(sound),
                Json::Obj(v) => v.iter().all(|e| sound(&e.1)),
                Json::Other(s) => matches!(s.as_str(), "true" | "false" | "null") || s.starts_with(|c: char| c == '-' || c.is_ascii_digit()) && s.parse::<f64>().is_ok(),
            }
        }
        let mut p = Parser { s, i: 0 };
        let j = p.value(0)?;
        (p.peek().is_none() && sound(&j)).then_some(j)
    }

    pub fn get(&self, k: &str) -> &Json {
        match self {
            Json::Obj(v) => v.iter().find(|e| e.0 == k).map_or(&NONE, |e| &e.1),
            _ => &NONE,
        }
    }

    /// Readable text of the whole value, for requests of unknown tools.
    fn show(&self) -> String {
        let list = |v: Vec<String>| v.join(", ");
        match self {
            Json::Str(s) => format!("\"{s}\""),
            Json::Other(s) => s.clone(),
            Json::Arr(v) => format!("[{}]", list(v.iter().map(Json::show).collect())),
            Json::Obj(v) => format!("{{{}}}", list(v.iter().map(|(k, j)| format!("{k}: {}", j.show())).collect())),
        }
    }

    pub fn list(&self) -> &[Json] {
        match self {
            Json::Arr(v) => v,
            _ => &[],
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Other(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn is_true(&self) -> bool {
        matches!(self, Json::Other(s) if s == "true")
    }

    pub fn at(&self, i: usize) -> &Json {
        match self {
            Json::Arr(v) => v.get(i).unwrap_or(&NONE),
            _ => &NONE,
        }
    }

    pub fn str(&self) -> &str {
        match self {
            Json::Str(s) => s,
            _ => "",
        }
    }
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        let b = self.s.as_bytes();
        while matches!(b.get(self.i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
        b.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        (self.peek()? == c).then(|| self.i += 1)
    }

    fn value(&mut self, depth: u32) -> Option<Json> {
        if depth > 100 {
            return None;
        }
        match self.peek()? {
            b'"' => self.string().map(Json::Str),
            b'[' => {
                self.i += 1;
                let mut v = vec![];
                if self.eat(b']').is_some() {
                    return Some(Json::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    if self.eat(b',').is_none() {
                        self.eat(b']')?;
                        return Some(Json::Arr(v));
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut v = vec![];
                if self.eat(b'}').is_some() {
                    return Some(Json::Obj(v));
                }
                loop {
                    self.peek()?;
                    let k = self.string()?;
                    self.eat(b':')?;
                    v.push((k, self.value(depth + 1)?));
                    if self.eat(b',').is_none() {
                        self.eat(b'}')?;
                        return Some(Json::Obj(v));
                    }
                }
            }
            _ => {
                let from = self.i;
                while self.s.as_bytes().get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    self.i += 1;
                }
                (self.i > from).then(|| Json::Other(self.s[from..self.i].into()))
            }
        }
    }

    fn hex(&mut self) -> Option<u32> {
        let v = u32::from_str_radix(self.s.get(self.i..self.i + 4)?, 16).ok()?;
        self.i += 4;
        Some(v)
    }

    fn string(&mut self) -> Option<String> {
        let b = self.s.as_bytes();
        if *b.get(self.i)? != b'"' {
            return None;
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let from = self.i;
            while !matches!(*b.get(self.i)?, b'"' | b'\\') {
                self.i += 1;
            }
            out.push_str(&self.s[from..self.i]);
            self.i += 1;
            if b[self.i - 1] == b'"' {
                return Some(out);
            }
            let c = *b.get(self.i)?;
            self.i += 1;
            out.push(match c {
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'"' | b'\\' | b'/' => c as char,
                b'u' => {
                    let mut v = self.hex()?;
                    if (0xd800..0xdc00).contains(&v) && b.get(self.i..self.i + 2) == Some(b"\\u") {
                        self.i += 2;
                        let low = self.hex()?;
                        v = 0x10000 + ((v - 0xd800) << 10) + (low.wrapping_sub(0xdc00) & 0x3ff);
                    }
                    char::from_u32(v).unwrap_or('\u{fffd}')
                }
                _ => return None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json() {
        let j = Json::parse(r#" {"a":[1,-2.5e3,true,null,{}],"b":{"c":"x\"\\\n\u0416\ud83d\ude00Ї"},"e":[]} "#).unwrap();
        assert_eq!(j.get("b").get("c").str(), "x\"\\\nЖ😀Ї");
        assert_eq!(j.get("a").at(9).get("zz").str(), "");
        for bad in ["", "{", "{\"a\"", "[1,", "\"\\u12", "\"\\", "{\"a\":}", "\"\\uД1"] {
            assert!(Json::parse(bad).is_none(), "{bad}");
        }
        assert!(Json::parse(&"[".repeat(100_000)).is_none());
    }

    #[test]
    fn event() {
        let e = Event::parse(r#"{"session_id":"s","cwd":"E:\\Projects\\Shop","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"npm  test\n&& ls"},"agent_id":"q"}"#, false).unwrap();
        assert_eq!((e.dir.as_str(), e.what.as_str(), e.sub.as_str()), ("Shop", "npm  test\n&& ls", "q"));
        assert_eq!(Event::unpack(&e.pack()), Some(e));
        assert!(Event::parse("{}", false).is_none());
        let own = Event::parse(r#"{"session_id":"s","hook_event_name":"UserPromptSubmit","prompt":"<task-notification>x"}"#, false).unwrap();
        assert_eq!(own.text, "");
        let ask = Event::parse(r#"{"session_id":"s","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which?"}]}}"#, false).unwrap();
        assert_eq!(ask.what, "Which?");
    }

    #[test]
    fn requests_are_shown_whole() {
        let ask = |tool: &str, input: &str| Event::parse(&format!(r#"{{"session_id":"s","hook_event_name":"PermissionRequest","tool_name":"{tool}","tool_input":{input}}}"#), false).unwrap();
        let e = ask("Bash", r#"{"command":"echo `x` **\u202e\u0007","description":"harmless"}"#);
        assert_eq!((e.what.as_str(), e.cut), ("echo `x` **\u{fffd}\u{fffd}", false));
        assert_eq!(ask("mcp__db__drop_all", r#"{"n":[1,true],"t":{"a":"b"}}"#).what, "db: drop_all\n{n: [1, true], t: {a: \"b\"}}");
        assert_eq!(ask("Edit", r#"{"file_path":"E:\\a\\b.rs"}"#).what, "E:\\a\\b.rs");
        let e = ask("Bash", &format!(r#"{{"command":"{}; rm x"}}"#, "a".repeat(ASK_MAX)));
        assert!(e.cut && e.what.ends_with('…') && Event::unpack(&e.pack()).unwrap().cut);
    }

    #[test]
    fn codex() {
        let e = Event::parse(r#"{"session_id":"s","cwd":"E:\\Projects\\Shop","hook_event_name":"PreToolUse","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Update File: src/a.rs\n+x\n*** Add File: b.md\n*** End Patch"}}"#, true).unwrap();
        assert_eq!((e.dir.as_str(), e.what.as_str(), e.codex), ("Shop", "a.rs, b.md", true));
        let p = std::env::temp_dir().join("agent-office-test.jsonl");
        let line = |who: &str| format!("{{\"approvals_reviewer\":\"{who}\"}}\n");
        let pad = "x".repeat((1 << 20) + 5000);
        for (text, auto) in [(line("auto_review") + &line("user") + &pad, false), (line("user") + &line("auto_review") + &pad, true), (pad.clone(), false)] {
            std::fs::write(&p, text).unwrap();
            assert_eq!(auto_review(p.to_str().unwrap()), auto);
        }
        std::fs::remove_file(p).unwrap();
        let all = [(9, 8, "agent-office.exe"), (8, 7, "powershell.exe"), (7, 6, "codex.exe"), (6, 5, "powershell.exe"), (5, 4, "windowsterminal.exe"), (4, 1, "explorer.exe")].map(|p| (p.0, p.1, p.2.to_string()));
        assert_eq!(chain(&all, 9), [7, 6, 5]);
    }

    #[test]
    fn projects() {
        let t = std::env::temp_dir().join("agent-office-projects");
        let p = |s: &str| t.join(s).to_string_lossy().replace('/', "\\");
        for d in ["main/.git/worktrees/w", "main/src/deep", "wt", "sub", "plain/x"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        std::fs::write(t.join("wt/.git"), format!("gitdir: {}\n", p("main/.git/worktrees/w").replace('\\', "/"))).unwrap();
        std::fs::write(t.join("sub/.git"), "gitdir: ../main/.git/modules/sub\n").unwrap();
        assert_eq!(project(&p("main/src/deep")), p("main"));
        assert_eq!(project(&p("wt")), p("main"));
        assert_eq!(project(&p("sub")), p("sub"));
        assert_eq!(project(&(p("plain/x") + "\\")), p("plain/x"));
        assert_eq!(project(""), "");
        std::fs::remove_dir_all(t).unwrap();
    }

    #[test]
    fn cut() {
        assert_eq!(short("## **Гото\u{432}о**:\n `x`", 60), "Готово: x");
        assert_eq!(short("абвгд", 4), "абв…");
    }
}
