//! Starts Claude Code and Codex, waits for them on threads and reports to the window.
use crate::hook::Json;
use crate::team::{End, Job, Level, Limits, Outcome, Who};
use crate::ui::wide;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, OpenThread, ResumeThread, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Tells the window to look into the mailbox.
pub const MAIL: u32 = WM_APP + 1;

pub enum Mail {
    Done(Outcome),
    /// The session of a run, as soon as it is known.
    Session(u32, String),
    Limits(Who, Limits),
}

static BOX: Mutex<Vec<Mail>> = Mutex::new(vec![]);

pub fn mail() -> Vec<Mail> {
    BOX.lock().map(|mut b| std::mem::take(&mut *b)).unwrap_or_default()
}

/// All processes of one run. They end with the office, whatever way it is closed.
#[derive(Clone, Copy)]
pub struct Group(isize);

/// The main process of every group that runs.
static ROOTS: Mutex<Vec<(isize, u32)>> = Mutex::new(vec![]);

/// When a process started; `None` if it is gone or closed to us.
unsafe fn born(h: *mut core::ffi::c_void) -> Option<u64> {
    let mut t: [FILETIME; 4] = std::mem::zeroed();
    let [a, b, c, d] = &mut t;
    (GetProcessTimes(h, a, b, c, d) != 0).then(|| (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64)
}

/// Ends the children of a process. Programs from the Microsoft Store leave the group on their own.
unsafe fn end_tree(root: u32) {
    let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    let mut e: PROCESSENTRY32W = std::mem::zeroed();
    e.dwSize = std::mem::size_of_val(&e) as u32;
    let mut list = vec![];
    let mut on = Process32FirstW(all, &mut e) != 0;
    while on {
        list.push((e.th32ProcessID, e.th32ParentProcessID));
        on = Process32NextW(all, &mut e) != 0;
    }
    CloseHandle(all);
    let open = |pid| OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    let h = open(root);
    let Some(t) = born(h) else {
        CloseHandle(h);
        return;
    };
    // Handles stay open until the end, so that no number can be given to another process.
    let mut tree = vec![(root, t, h)];
    let mut i = 0;
    while i < tree.len() {
        let (pid, t, _) = tree[i];
        for &(child, _) in list.iter().filter(|p| p.1 == pid && p.0 != pid) {
            let h = open(child);
            // An older process only has a parent whose number was used again.
            match born(h) {
                Some(b) if b >= t && tree.iter().all(|x| x.0 != child) => tree.push((child, b, h)),
                _ => drop(CloseHandle(h)),
            }
        }
        i += 1;
    }
    for (_, _, h) in tree {
        TerminateProcess(h, 1);
        CloseHandle(h);
    }
}

impl Group {
    fn new() -> Group {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut i: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(h, JobObjectExtendedLimitInformation, &i as *const _ as _, std::mem::size_of_val(&i) as u32);
            Group(h as isize)
        }
    }

    /// Takes a suspended process and lets it run, so that nothing it starts can slip away.
    fn take(self, c: &std::process::Child) {
        if let Ok(mut r) = ROOTS.lock() {
            r.push((self.0, c.id()));
        }
        unsafe {
            AssignProcessToJobObject(self.0 as _, c.as_raw_handle() as _);
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            let mut t: THREADENTRY32 = std::mem::zeroed();
            t.dwSize = std::mem::size_of_val(&t) as u32;
            let mut on = Thread32First(all, &mut t) != 0;
            while on {
                if t.th32OwnerProcessID == c.id() {
                    let h = OpenThread(THREAD_SUSPEND_RESUME, 0, t.th32ThreadID);
                    ResumeThread(h);
                    CloseHandle(h);
                }
                on = Thread32Next(all, &mut t) != 0;
            }
            CloseHandle(all);
        }
    }

    pub fn kill(self) {
        let root = ROOTS.lock().ok().and_then(|r| r.iter().find(|r| r.0 == self.0).map(|r| r.1));
        unsafe {
            if let Some(p) = root {
                end_tree(p);
            }
            TerminateJobObject(self.0 as _, 1);
        }
    }

    /// Lets go. What the agent started on purpose, such as an app, stays open.
    pub fn close(self) {
        if let Ok(mut r) = ROOTS.lock() {
            r.retain(|r| r.0 != self.0);
        }
        unsafe {
            let i: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            SetInformationJobObject(self.0 as _, JobObjectExtendedLimitInformation, &i as *const _ as _, std::mem::size_of_val(&i) as u32);
            CloseHandle(self.0 as _);
        }
    }
}

fn path(who: Who) -> Option<PathBuf> {
    static FOUND: [OnceLock<PathBuf>; 2] = [OnceLock::new(), OnceLock::new()];
    let slot = &FOUND[who as usize];
    if let Some(p) = slot.get().filter(|p| p.exists()) {
        return Some(p.clone());
    }
    let var = if who == Who::Claude { "AGENT_OFFICE_CLAUDE" } else { "AGENT_OFFICE_CODEX" };
    let found = std::env::var_os(var).map(PathBuf::from).or_else(|| match who {
        Who::Claude => {
            let npm = PathBuf::from(std::env::var_os("APPDATA")?).join(r"npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe");
            let own = PathBuf::from(std::env::var_os("USERPROFILE")?).join(r".local\bin\claude.exe");
            [own, npm].into_iter().find(|p| p.exists())
        }
        Who::Codex => {
            // The engine inside the desktop app; its folder changes with every update.
            let o = Command::new("powershell").args(["-NoProfile", "-Command", "(Get-AppxPackage OpenAI.Codex).InstallLocation"]).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output().ok()?;
            let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()).join(r"app\resources\codex.exe");
            Some(p).filter(|p| p.exists())
        }
    })?;
    let _ = slot.set(found.clone());
    Some(found)
}

fn command(who: Who) -> Option<Command> {
    let mut c = Command::new(path(who)?);
    // The office may have been started from inside another session.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().to_uppercase();
        if k.starts_with("CLAUDE") && k != "CLAUDE_CONFIG_DIR" || k.starts_with("CODEX_") && k != "CODEX_HOME" {
            c.env_remove(k);
        }
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    Some(c)
}

fn post(hwnd: isize, m: Mail) {
    if let Ok(mut b) = BOX.lock() {
        b.push(m);
    }
    unsafe { PostMessageW(hwnd as HWND, MAIL, 0, 0) };
}

pub fn start(hwnd: HWND, job: Job) -> Group {
    let (hwnd, group) = (hwnd as isize, Group::new());
    std::thread::spawn(move || {
        if job.first {
            snapshot(&job);
        }
        let mut o = Outcome { serial: job.serial, end: End::Failed, text: String::new(), session: String::new(), spent: 0 };
        run(&job, group, &mut o, hwnd);
        post(hwnd, Mail::Done(o));
    });
    group
}

/// Keeps the uncommitted state of tracked files in a hidden git reference, without touching them.
fn snapshot(job: &Job) {
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(&job.root).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    if let Some(id) = git(&["stash", "create", "agent-office"]).filter(|s| !s.is_empty()).or_else(|| git(&["rev-parse", "HEAD"])) {
        git(&["update-ref", &format!("refs/agent-office/task-{}", job.task), &id]);
    }
}

fn run(job: &Job, group: Group, o: &mut Outcome, hwnd: isize) {
    let Some(mut c) = command(job.who) else {
        o.end = End::SignedOut;
        o.text = format!("{} was not found on this computer.", job.who.name());
        return;
    };
    c.current_dir(&job.root).env("AGENT_OFFICE_TITLE", &job.title);
    match job.who {
        Who::Claude => {
            c.args(["-p", "--output-format", "stream-json", "--verbose", "--permission-mode", "bypassPermissions"]);
            match job.level {
                Level::Light => c.args(["--model", "haiku"]),
                Level::Normal => c.args(["--model", "sonnet", "--effort", "medium"]),
                Level::Hard => c.args(["--model", "opus", "--effort", "high"]),
            };
            if !job.tools {
                // About ten thousand tokens less in every session.
                c.args(["--strict-mcp-config", "--disable-slash-commands"]);
            }
            if let Some(s) = &job.resume {
                c.args(["--resume", s]);
            }
        }
        Who::Codex => {
            c.arg("exec");
            if job.resume.is_some() {
                c.arg("resume");
            }
            c.args(["--json", "--skip-git-repo-check"]);
            c.arg("--dangerously-bypass-approvals-and-sandbox");
            c.args(["-c", ["model_reasoning_effort=low", "model_reasoning_effort=medium", "model_reasoning_effort=high"][job.level as usize]]);
            if let Some(s) = &job.resume {
                c.arg(s);
            }
            c.arg("-");
        }
    }
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => {
            // The other agent can still take it.
            o.end = End::SignedOut;
            o.text = format!("{} did not start: {e}", job.who.name());
            return;
        }
    };
    group.take(&child);
    let (mut input, output, mut err) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let prompt = job.prompt.clone();
    std::thread::spawn(move || input.write_all(prompt.as_bytes()));
    let (tell, said) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = vec![];
        let _ = err.read_to_end(&mut v);
        let _ = tell.send(String::from_utf8_lossy(&v[v.len().saturating_sub(600)..]).trim().to_string());
    });
    // What the agent left open may hold the pipe, so its last words get a moment and no more.
    let (send, get) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = BufReader::new(output);
        let mut line = vec![];
        while out.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if let Some(j) = Json::parse(&String::from_utf8_lossy(&line)) {
                if send.send(j).is_err() {
                    return;
                }
            }
            line.clear();
        }
    });
    let mut refused = false;
    let mut ended = None;
    let ok = loop {
        match get.recv_timeout(Duration::from_millis(300)) {
            Ok(j) => {
                let known = !o.session.is_empty();
                read_event(&j, o, &mut refused);
                if !known && !o.session.is_empty() {
                    post(hwnd, Mail::Session(job.serial, o.session.clone()));
                }
                // Claude tells its limits along the way, which saves asking.
                if let Some(l) = windows(&j) {
                    post(hwnd, Mail::Limits(Who::Claude, l));
                }
            }
            Err(e) => {
                if let Some(ok) = ended {
                    break ok;
                }
                if e == std::sync::mpsc::RecvTimeoutError::Disconnected {
                    break child.wait().is_ok_and(|s| s.success());
                }
                ended = child.try_wait().ok().flatten().map(|s| s.success());
            }
        }
    };
    let errors = said.recv_timeout(Duration::from_millis(300)).unwrap_or_default();
    if !ok || o.end != End::Fine {
        if o.text.is_empty() {
            o.text = if errors.is_empty() { "The agent ended without an answer.".into() } else { errors };
        }
        o.end = why(&o.text, refused);
    }
}

fn read_event(j: &Json, o: &mut Outcome, refused: &mut bool) {
    let text = |j: &Json| j.str().to_string();
    match j.get("type").str() {
        // Claude Code
        "system" if o.session.is_empty() => o.session = text(j.get("session_id")),
        "rate_limit_event" => *refused |= j.get("rate_limit_info").get("status").str() == "rejected",
        "result" => {
            o.session = text(j.get("session_id"));
            o.text = text(j.get("result"));
            // Totals of the whole process, with its subagents.
            if let Json::Obj(m) = j.get("modelUsage") {
                let n = |j: &Json| ["inputTokens", "outputTokens", "cacheCreationInputTokens"].iter().filter_map(|k| j.get(k).num()).sum::<f64>();
                o.spent = m.iter().map(|m| n(&m.1)).sum::<f64>() as u64;
            }
            o.end = if j.get("is_error").is_true() { End::Failed } else { End::Fine };
        }
        // Codex
        "thread.started" => o.session = text(j.get("thread_id")),
        "item.completed" if j.get("item").get("type").str() == "agent_message" => o.text = text(j.get("item").get("text")),
        "turn.completed" => {
            o.end = End::Fine;
            let n = |k: &str| j.get("usage").get(k).num().unwrap_or(0.);
            o.spent = (n("input_tokens") - n("cached_input_tokens") + n("output_tokens")).max(0.) as u64;
        }
        "turn.failed" => {
            o.text = text(j.get("error").get("message"));
            o.end = End::Failed;
        }
        _ => {}
    }
}

/// Limits in an event of a running session.
fn windows(j: &Json) -> Option<Limits> {
    let w = j.get("rate_limit_info").get("unifiedWindows");
    let of = |k: &str| w.get(k).get("utilization").num().map(|n| (n * 100.).round().clamp(0., 100.) as u32);
    Some(Limits { hour: Some(of("five_hour")?), week: Some(of("seven_day")?), ..Default::default() })
}

fn why(text: &str, refused: bool) -> End {
    let t = text.to_lowercase();
    let has = |v: &[&str]| v.iter().any(|w| t.contains(w));
    if has(&["failed to authenticate", "not logged in", "auth login", "please run /login", "oauth session expired", "401 unauthorized", "codex login", "sign in again"]) {
        End::SignedOut
    } else if refused || has(&["usage limit", "hit your limit", "limit reached", "rate limit", "out of extra usage"]) {
        End::Limit
    } else {
        End::Failed
    }
}

/// Reads the limits of both agents in the background, one reading at a time.
pub fn limits(hwnd: HWND) {
    static BUSY: Mutex<()> = Mutex::new(());
    let hwnd = hwnd as isize;
    std::thread::spawn(move || {
        let Ok(_one) = BUSY.try_lock() else { return };
        let both = [Who::Claude, Who::Codex].map(|w| std::thread::spawn(move || {
            if let Some(l) = ask(w) {
                post(hwnd, Mail::Limits(w, l));
            }
        }));
        both.into_iter().for_each(|t| drop(t.join()));
    });
}

/// Asks the agent itself. `None` when there is no clear answer, so that old numbers stay.
fn ask(who: Who) -> Option<Limits> {
    let Some(mut c) = command(who) else { return Some(Limits { out: true, ..Default::default() }) };
    let ask: &[u8] = match who {
        Who::Claude => {
            c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence", "--strict-mcp-config", "--settings", "{\"disableAllHooks\":true}"]);
            b"{\"type\":\"control_request\",\"request_id\":\"2\",\"request\":{\"subtype\":\"get_usage\"}}\n"
        }
        Who::Codex => {
            c.arg("app-server");
            b"{\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"agent-office\",\"version\":\"1\"}}}\n{\"method\":\"initialized\"}\n{\"id\":2,\"method\":\"account/rateLimits/read\"}\n"
        }
    };
    let mut child = c.current_dir(std::env::temp_dir()).stderr(Stdio::null()).spawn().ok()?;
    let group = Group::new();
    group.take(&child);
    let mut input = child.stdin.take()?;
    input.write_all(ask).ok()?;
    let (send, get) = std::sync::mpsc::channel();
    let out = BufReader::new(child.stdout.take()?);
    std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) {
            if let Some(l) = Json::parse(&l).and_then(|j| read_limits(who, &j)) {
                let _ = send.send(l);
                return;
            }
        }
    });
    let l = get.recv_timeout(Duration::from_secs(45)).ok();
    group.kill();
    let _ = child.wait();
    group.close();
    l
}

fn read_limits(who: Who, j: &Json) -> Option<Limits> {
    let pct = |j: &Json| j.num().map(|n| n.round().clamp(0., 100.) as u32);
    match who {
        Who::Claude => {
            let r = Some(j.get("response")).filter(|r| r.get("request_id").str() == "2")?.get("response");
            let l = r.get("rate_limits");
            let of = |k: &str| pct(l.get(k).get("utilization"));
            // No plan in the answer means that nobody is signed in.
            let out = r.get("subscription_type").str().is_empty() && of("five_hour").is_none();
            Some(Limits { hour: of("five_hour"), week: of("seven_day"), out, ..Default::default() })
        }
        Who::Codex => {
            (j.get("id").num() == Some(2.)).then_some(())?;
            let l = j.get("result").get("rateLimits");
            let mut r = Limits::default();
            if let Json::Other(_) = j.get("result") {
                // Only a missing sign-in counts; a network error keeps the old numbers.
                r.out = j.get("error").get("message").str().contains("authentication");
                return r.out.then_some(r);
            }
            for w in [l.get("primary"), l.get("secondary")] {
                let p = pct(w.get("usedPercent"));
                match w.get("windowDurationMins").num() {
                    Some(m) if m <= 1440. => r.hour = p,
                    Some(_) => r.week = p,
                    None => {}
                }
            }
            Some(r)
        }
    }
}

/// Opens a console where the user signs in.
pub fn sign_in(who: Who) {
    if let Some(p) = path(who) {
        let mut c = Command::new(p);
        c.args(if who == Who::Claude { ["auth", "login"].as_slice() } else { ["login"].as_slice() }).creation_flags(CREATE_NEW_CONSOLE);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().to_uppercase().starts_with("CLAUDE") {
                c.env_remove(k);
            }
        }
        let _ = c.spawn();
    }
}

/// Shows the Windows folder dialog.
pub fn pick_folder(hwnd: HWND) -> Option<String> {
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::*;
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let title = wide("Project folder");
        let mut b: BROWSEINFOW = std::mem::zeroed();
        (b.hwndOwner, b.lpszTitle, b.ulFlags) = (hwnd, title.as_ptr(), BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE);
        let id = SHBrowseForFolderW(&b);
        if id.is_null() {
            return None;
        }
        let mut p = [0u16; 1024];
        let ok = SHGetPathFromIDListW(id, p.as_mut_ptr()) != 0;
        CoTaskMemFree(id as _);
        let n = p.iter().position(|&c| c == 0)?;
        ok.then(|| String::from_utf16_lossy(&p[..n]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_from_both() {
        let j = |s: &str| Json::parse(s).unwrap();
        let l = read_limits(Who::Codex, &j(r#"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":5,"windowDurationMins":300},"secondary":{"usedPercent":41,"windowDurationMins":10080}}}}"#)).unwrap();
        assert_eq!((l.hour, l.week, l.out), (Some(5), Some(41), false));
        assert!(read_limits(Who::Codex, &j(r#"{"id":2,"error":{"code":1,"message":"codex account authentication required to read rate limits"}}"#)).unwrap().out);
        assert!(read_limits(Who::Codex, &j(r#"{"id":2,"error":{"code":1,"message":"timeout"}}"#)).is_none());
        assert!(read_limits(Who::Codex, &j(r#"{"id":1,"result":{}}"#)).is_none());
        let l = read_limits(Who::Claude, &j(r#"{"type":"control_response","response":{"request_id":"2","response":{"subscription_type":"pro","rate_limits":{"five_hour":{"utilization":32.6,"resets_at":"x"},"seven_day":{"utilization":27}}}}}"#)).unwrap();
        assert_eq!((l.hour, l.week, l.out), (Some(33), Some(27), false));
        assert!(read_limits(Who::Claude, &j(r#"{"response":{"request_id":"2","response":{"subscription_type":null,"rate_limits":null}}}"#)).unwrap().out);
    }

    #[test]
    fn events() {
        let j = |s: &str| Json::parse(s).unwrap();
        let l = windows(&j(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","unifiedWindows":{"five_hour":{"utilization":0.57},"seven_day":{"utilization":0.3}}}}"#)).unwrap();
        assert_eq!((l.hour, l.week), (Some(57), Some(30)));
        let mut o = Outcome { serial: 1, end: End::Failed, text: String::new(), session: String::new(), spent: 0 };
        read_event(&j(r#"{"type":"result","is_error":false,"session_id":"s","result":"ok","modelUsage":{"a":{"inputTokens":10,"outputTokens":5,"cacheReadInputTokens":900,"cacheCreationInputTokens":100},"b":{"inputTokens":1,"outputTokens":1}}}"#), &mut o, &mut false);
        assert_eq!((o.spent, o.end), (117, End::Fine));
        read_event(&j(r#"{"type":"turn.completed","usage":{"input_tokens":14908,"cached_input_tokens":10368,"output_tokens":5}}"#), &mut o, &mut false);
        assert_eq!(o.spent, 4545);
    }

    #[test]
    fn reasons() {
        assert_eq!(why("Failed to authenticate: OAuth session expired", false), End::SignedOut);
        assert_eq!(why("You've hit your usage limit. Try again at 5pm", false), End::Limit);
        assert_eq!(why("boom", true), End::Limit);
        assert_eq!(why("compile error", false), End::Failed);
    }
}
