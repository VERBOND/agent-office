//! Connects the office to the agents: adds our hooks to their settings and takes them out again.
//! Nothing else in those files changes, and the first version of each is kept beside it. Where an
//! agent reads a whole folder of hooks, we have a file of our own there.
use crate::hook::{Json, Kind};
use crate::team::q;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

const COPY: &str = "before-agent-office";

/// The settings file of an agent, if the agent is on this computer.
pub fn file(who: Kind) -> Option<PathBuf> {
    let (var, dir, name) = match who {
        Kind::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
        Kind::Codex => ("CODEX_HOME", ".codex", "hooks.json"),
        Kind::Gemini => ("", ".gemini", "settings.json"),
        Kind::Copilot => ("COPILOT_HOME", ".copilot", "hooks/agent-office.json"),
        Kind::Cursor => ("", ".cursor", "hooks.json"),
        Kind::Qwen => ("", ".qwen", "settings.json"),
        Kind::Grok => ("", ".grok", "hooks/agent-office.json"),
        Kind::OpenCode => ("", ".config/opencode", "plugins/agent-office.js"),
    };
    // Tests have a home of their own.
    let home = || Some(PathBuf::from(std::env::var_os("AGENT_OFFICE_HOME").or_else(|| std::env::var_os("USERPROFILE"))?).join(dir));
    let dir = Some(var).filter(|v| !v.is_empty()).and_then(std::env::var_os).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(home)?;
    dir.is_dir().then(|| dir.join(name).components().collect())
}

/// Whether the file is only ours: then it is written and deleted as a whole.
fn own(who: Kind) -> bool {
    matches!(who, Kind::Copilot | Kind::Grok | Kind::OpenCode)
}

/// For an agent that does not say which shell it uses: a path that means the same in all of them.
fn plain(exe: &str) -> String {
    let p = Path::new(exe);
    let easy = |s: &str| s.chars().all(|c| c.is_alphanumeric() || "\\/:._-~".contains(c));
    let (dir, name) = (p.parent().map_or(String::new(), |d| d.display().to_string()), crate::hook::file(exe));
    let mut dir = dir;
    if !easy(&dir) {
        let mut b = [0u16; 1024];
        let n = unsafe { GetShortPathNameW(crate::ui::wide(&dir).as_ptr(), b.as_mut_ptr(), 1024) } as usize;
        if n > 0 && n < b.len() {
            dir = String::from_utf16_lossy(&b[..n]);
        }
    }
    let all = format!("{}/{name}", dir.trim_end_matches(['/', '\\'])).replace('\\', "/");
    if easy(&all) { all } else { format!("\"{all}\"") }
}

fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Obj(v.into_iter().map(|(k, j)| (k.to_string(), j)).collect())
}

/// Our hook for every event we need.
fn wanted(who: Kind, exe: &str) -> Vec<(&'static str, Json)> {
    let (text, raw) = (|s: &str| Json::Str(s.into()), |s: &str| Json::Other(s.into()));
    let power = format!("& '{}' hook {} | Out-String -Stream", exe.replace('\'', "''"), who.arg());
    let direct = |time: &str| vec![("type", text("command")), ("command", text(exe)), ("args", Json::Arr(vec![text("hook"), text(who.arg())])), ("timeout", raw(time))];
    let events: &[&'static str] = match who {
        Kind::Claude => &["UserPromptSubmit", "PreToolUse", "PostToolBatch", "PermissionRequest", "SubagentStop", "Stop", "StopFailure", "Interrupt", "SessionEnd"],
        Kind::Codex => &["UserPromptSubmit", "PreToolUse", "PostToolUse", "SubagentStop", "Stop", "PermissionRequest", "Interrupt", "SessionEnd"],
        Kind::Gemini => &["BeforeAgent", "BeforeTool", "AfterTool", "AfterAgent", "Notification", "SessionEnd"],
        Kind::Copilot => &["UserPromptSubmit", "PostToolUse", "Stop", "SubagentStop", "SessionEnd", "notification"],
        Kind::Cursor => &["beforeSubmitPrompt", "postToolUse", "stop", "sessionEnd"],
        Kind::Qwen => &["UserPromptSubmit", "PreToolUse", "PostToolBatch", "PermissionRequest", "SubagentStop", "Stop", "StopFailure", "SessionEnd"],
        Kind::Grok => &["UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop", "StopFailure", "SessionEnd"],
        Kind::OpenCode => &[],
    };
    let hook = |e: &str| match who {
        // As it was from the first version, without a name.
        Kind::Claude => vec![("type", text("command")), ("command", text(exe)), ("args", Json::Arr(vec![text("hook")])), ("timeout", raw(if e == "PermissionRequest" { "3660" } else { "3" }))],
        // A permission request waits for a click in the office. Qwen reads 1000 and more as milliseconds.
        Kind::Qwen => direct(if e == "PermissionRequest" { "660" } else { "3" }),
        Kind::Codex => {
            let mut v = vec![("type", text("command")), ("command", text(&power))];
            match e {
                "PermissionRequest" => v.push(("timeout", raw("660"))),
                "Interrupt" | "SessionEnd" => v.push(("timeout", raw("3"))),
                _ => v.extend([("timeout", raw("15")), ("async", raw("true"))]),
            }
            v
        }
        // Milliseconds here.
        Kind::Gemini => vec![("type", text("command")), ("name", text("agent-office")), ("command", text(&power)), ("timeout", raw("5000"))],
        Kind::Copilot => vec![("type", text("command")), ("exec", text(exe)), ("args", Json::Arr(vec![text("hook"), text(who.arg())])), ("timeoutSec", raw("5"))],
        Kind::Cursor => vec![("command", text(&power)), ("timeout", raw("5"))],
        Kind::Grok | Kind::OpenCode => vec![("type", text("command")), ("command", text(&format!("{} hook {}", plain(exe), who.arg()))), ("timeout", raw("5"))],
    };
    events.iter().map(|e| (*e, obj(hook(e)))).collect()
}

/// These two list the hooks of an event directly, the others in groups with a matcher.
fn flat(who: Kind) -> bool {
    matches!(who, Kind::Copilot | Kind::Cursor)
}

/// Whether a hook is ours, also from another folder or an older version.
fn ours(h: &Json) -> bool {
    let c = h.get("command").str().to_lowercase();
    let name = crate::hook::file(&c);
    name.starts_with("agent-office") && (name.ends_with(".exe") && h.get("args").at(0).str() == "hook" || name.contains(".exe' hook "))
}

fn child<'a>(j: &'a mut Json, k: &str) -> Option<&'a mut Json> {
    match j {
        Json::Obj(v) => v.iter_mut().find(|e| e.0 == k).map(|e| &mut e.1),
        _ => None,
    }
}

fn items(j: &mut Json) -> Option<&mut Vec<Json>> {
    match j {
        Json::Arr(v) => Some(v),
        _ => None,
    }
}

/// Adds or renews our hooks. None if the file is not built as expected.
fn add(j: &mut Json, who: Kind, exe: &str) -> Option<()> {
    let Json::Obj(top) = j else { return None };
    if flat(who) && !top.iter().any(|e| e.0 == "version") {
        top.insert(0, ("version".into(), Json::Other("1".into())));
    }
    if !top.iter().any(|e| e.0 == "hooks") {
        top.push(("hooks".into(), Json::Obj(vec![])));
    }
    let hooks = child(j, "hooks")?;
    for (event, hook) in wanted(who, exe) {
        let Json::Obj(all) = &mut *hooks else { return None };
        if !all.iter().any(|e| e.0 == event) {
            all.push((event.into(), Json::Arr(vec![])));
        }
        let groups = items(child(hooks, event)?)?;
        if flat(who) {
            match groups.iter_mut().find(|h| ours(h)) {
                Some(h) => *h = hook,
                None => groups.push(hook),
            }
            continue;
        }
        // In its old place if it is there: Codex may remember by place which hooks are trusted.
        let old = groups.iter_mut().filter_map(|g| items(child(g, "hooks")?)).flatten().find(|h| ours(h));
        match old {
            Some(h) => *h = hook,
            None => groups.push(obj(vec![("hooks", Json::Arr(vec![hook]))])),
        }
    }
    Some(())
}

/// Takes our hooks out, with the groups and events that were there only for them.
fn remove(j: &mut Json) {
    let Some(Json::Obj(all)) = child(j, "hooks") else { return };
    all.retain_mut(|(_, groups)| {
        let Some(groups) = items(groups) else { return true };
        let before = groups.len();
        groups.retain(|g| !ours(g));
        groups.retain_mut(|g| {
            let Some(v) = child(g, "hooks").and_then(items) else { return true };
            let n = v.len();
            v.retain(|h| !ours(h));
            n == v.len() || !v.is_empty()
        });
        before == groups.len() || !groups.is_empty()
    });
    let empty = all.is_empty();
    if let Json::Obj(top) = j {
        top.retain(|e| !(empty && e.0 == "hooks"));
    }
}

fn write(j: &Json, tab: &str, depth: usize, out: &mut String) {
    let (open, close, n) = match j {
        Json::Str(s) => return out.push_str(&q(s)),
        Json::Other(s) => return out.push_str(s),
        Json::Arr(v) => ('[', ']', v.len()),
        Json::Obj(v) => ('{', '}', v.len()),
    };
    out.push(open);
    for i in 0..n {
        out.push_str(if i > 0 { ",\n" } else { "\n" });
        out.push_str(&tab.repeat(depth + 1));
        match j {
            Json::Arr(v) => write(&v[i], tab, depth + 1, out),
            Json::Obj(v) => {
                out.push_str(&q(&v[i].0));
                out.push_str(": ");
                write(&v[i].1, tab, depth + 1, out);
            }
            _ => {}
        }
    }
    if n > 0 {
        out.push('\n');
        out.push_str(&tab.repeat(depth));
    }
    out.push(close);
}

/// The file with our hooks in or out, in its own style. None if it cannot be changed safely.
fn change(src: &str, who: Kind, exe: Option<&str>) -> Option<String> {
    let body = src.trim_start_matches('\u{feff}');
    let body = if body.trim().is_empty() { "{}" } else { body };
    let old = Json::whole(body)?;
    let mut new = old.clone();
    match exe {
        Some(exe) => add(&mut new, who, exe)?,
        None => remove(&mut new),
    }
    if new == old {
        return Some(src.into());
    }
    let tab: String = body.lines().nth(1).map(|l| l.chars().take_while(|c| matches!(c, ' ' | '\t')).collect()).filter(|t: &String| !t.is_empty()).unwrap_or("  ".into());
    let mut out = String::new();
    write(&new, &tab, 0, &mut out);
    if Json::whole(&out)? != new || out.matches('\u{fffd}').count() > src.matches('\u{fffd}').count() {
        return None;
    }
    if body.ends_with('\n') {
        out.push('\n');
    }
    if body.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    Some(out)
}

fn exe() -> Option<String> {
    Some(std::env::current_exe().ok()?.to_string_lossy().trim_start_matches(r"\\?\").to_string())
}

/// The file as it is, empty when there is none yet.
fn read(p: &std::path::Path) -> Result<String, String> {
    match std::fs::read(p) {
        Ok(b) => String::from_utf8(b).map_err(|_| format!("{} is not UTF-8 text.", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// The file as it has to be. None if it cannot be changed safely, an empty text if it has to go.
fn goal(src: &str, who: Kind, exe: &str, on: bool) -> Option<String> {
    match (own(who), on) {
        (true, false) => Some(String::new()),
        (true, true) if who == Kind::OpenCode => Some(include_str!("opencode.js").replace("\r\n", "\n").replace("\"@EXE@\"", &q(exe))),
        (true, true) => change("", who, Some(exe)),
        _ => change(src, who, on.then_some(exe)),
    }
}

/// Whether the agent calls this program. None if it is not on this computer.
pub fn connected(who: Kind) -> Option<bool> {
    let (exe, p) = (exe()?, file(who)?);
    Some(read(&p).is_ok_and(|s| goal(&s, who, &exe, true).is_some_and(|n| n == s)))
}

/// Agents on this computer whose hooks do not call this program.
pub fn missing() -> Vec<Kind> {
    Kind::ALL.into_iter().filter(|&w| connected(w) == Some(false)).collect()
}

/// Adds the hooks of an agent or takes them out.
pub fn set(who: Kind, on: bool) -> Result<(), String> {
    let Some(p) = file(who) else { return Ok(()) };
    let exe = exe().ok_or("The path of this program is unknown.")?;
    let src = read(&p)?;
    let new = goal(&src, who, &exe, on).ok_or_else(|| format!("{} is not plain JSON of the usual form, so it was left as it is.", p.display()))?;
    if new == src {
        return Ok(());
    }
    let say = |e: std::io::Error| format!("{}: {e}", p.display());
    if own(who) {
        if !on {
            return std::fs::remove_file(&p).map_err(say);
        }
        std::fs::create_dir_all(p.parent().unwrap_or(&p)).map_err(say)?;
    }
    // The file itself, not a link to it.
    let real = std::fs::canonicalize(&p).unwrap_or(p.clone());
    let beside = |end: &str| PathBuf::from(format!("{}.{end}", real.display()));
    if !own(who) && real.exists() && !beside(COPY).exists() {
        std::fs::copy(&real, beside(COPY)).map_err(say)?;
    }
    // Written aside first, so that a crash cannot leave half a file.
    std::fs::write(beside("new"), new).map_err(say)?;
    std::fs::rename(beside("new"), &real).map_err(|e| {
        let _ = std::fs::remove_file(beside("new"));
        say(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\My 'Apps'\agent-office.exe";

    #[test]
    fn in_and_out_again() {
        for who in Kind::ALL.into_iter().filter(|&w| !own(w)) {
            for src in [
                "{\n    \"model\": \"x\",\n    \"n\": 1.50,\n    \"hooks\": {\n        \"Stop\": [\n            {\n                \"matcher\": \"a\",\n                \"hooks\": [\n                    {\n                        \"command\": \"python C:\\\\agent-office\\\\x.py\"\n                    }\n                ]\n            }\n        ],\n        \"Other\": []\n    },\n    \"last\": \"\u{416}\\n\"\n}\n",
                "{\r\n\t\"a\": [],\r\n\t\"b\": {}\r\n}",
            ] {
                let on = change(src, who, Some(EXE)).unwrap();
                assert_eq!(change(&on, who, Some(EXE)).unwrap(), on);
                let j = Json::whole(&on).unwrap();
                assert!(wanted(who, EXE).iter().all(|(e, h)| j.get("hooks").get(e).list().iter().any(|g| g == h || g.get("hooks").at(0) == h)));
                // Another folder takes the same place instead of a second one.
                let moved = change(&on, who, Some(r"D:\agent-office (1).exe")).unwrap();
                assert_eq!((moved.matches("agent-office").count(), moved.contains("Apps")), (on.matches("agent-office").count(), false));
                let off = change(&moved, who, None).unwrap();
                let version = [("{\n    \"version\": 1,", "{"), ("{\r\n\t\"version\": 1,", "{")];
                assert_eq!(version.iter().fold(off, |s, v| s.replacen(v.0, v.1, 1)), src);
            }
            let on = change("", who, Some(EXE)).unwrap();
            let off = change(&on, who, None).unwrap();
            assert_eq!(off, if flat(who) { "{\n  \"version\": 1\n}" } else { "{}" });
        }
    }

    #[test]
    fn own_files() {
        let f = |k| goal("old", k, EXE, true).unwrap();
        let j = Json::whole(&f(Kind::Copilot)).unwrap();
        assert_eq!((j.get("version") == &Json::Other("1".into()), j.get("hooks").get("PostToolUse").at(0).get("exec").str()), (true, EXE));
        assert_eq!(Json::whole(&f(Kind::Grok)).unwrap().get("hooks").get("Stop").at(0).get("hooks").at(0).get("command").str(), "\"C:/My 'Apps'/agent-office.exe\" hook grok");
        assert!(f(Kind::OpenCode).contains(r#"const EXE = "C:\\My 'Apps'\\agent-office.exe""#));
        assert_eq!(plain(r"D:\Tools\agent-office.exe"), "D:/Tools/agent-office.exe");
    }

    #[test]
    fn leaves_strange_files_alone() {
        for bad in ["{} // note", "{\"a\":1", "[]", "{\"hooks\":[]}", "{\"hooks\":{\"Stop\":{}}}", "{\"a\":1,}", "{} {}"] {
            assert!(change(bad, Kind::Claude, Some(EXE)).is_none(), "{bad}");
        }
    }
}
