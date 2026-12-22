//! Connects the office to Claude Code and Codex: adds our hooks to their settings and takes them
//! out again. Nothing else in those files changes, and the first version of each is kept beside it.
use crate::hook::Json;
use crate::team::{q, Who};
use std::path::PathBuf;

const COPY: &str = "before-agent-office";

/// The settings file of an agent, if the agent is on this computer.
pub fn file(who: Who) -> Option<PathBuf> {
    let (var, dir, name) = match who {
        Who::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
        Who::Codex => ("CODEX_HOME", ".codex", "hooks.json"),
    };
    let home = || Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(dir));
    let dir = std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).or_else(home)?;
    dir.is_dir().then(|| dir.join(name))
}

fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Obj(v.into_iter().map(|(k, j)| (k.to_string(), j)).collect())
}

/// Our hook for every event we need.
fn wanted(who: Who, exe: &str) -> Vec<(&'static str, Json)> {
    let (text, raw) = (|s: &str| Json::Str(s.into()), |s: &str| Json::Other(s.into()));
    match who {
        Who::Claude => ["UserPromptSubmit", "PreToolUse", "PostToolBatch", "PermissionRequest", "SubagentStop", "Stop", "StopFailure", "Interrupt", "SessionEnd"]
            .map(|e| {
                // A permission request waits for a click in the office.
                let time = if e == "PermissionRequest" { "3660" } else { "3" };
                (e, obj(vec![("type", text("command")), ("command", text(exe)), ("args", Json::Arr(vec![text("hook")])), ("timeout", raw(time))]))
            })
            .into(),
        Who::Codex => ["UserPromptSubmit", "PreToolUse", "PostToolUse", "SubagentStop", "Stop", "PermissionRequest", "Interrupt", "SessionEnd"]
            .map(|e| {
                let command = format!("& '{}' hook codex | Out-String -Stream", exe.replace('\'', "''"));
                let mut v = vec![("type", text("command")), ("command", text(&command))];
                match e {
                    "PermissionRequest" => v.push(("timeout", raw("660"))),
                    "Interrupt" | "SessionEnd" => v.push(("timeout", raw("3"))),
                    _ => v.extend([("timeout", raw("15")), ("async", raw("true"))]),
                }
                (e, obj(v))
            })
            .into(),
    }
}

/// Whether a hook is ours, also from another folder or an older version.
fn ours(h: &Json) -> bool {
    let c = h.get("command").str().to_lowercase();
    let name = crate::hook::file(&c);
    name.starts_with("agent-office") && (name.ends_with(".exe") && h.get("args").at(0).str() == "hook" || name.contains(".exe' hook codex"))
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
fn add(j: &mut Json, who: Who, exe: &str) -> Option<()> {
    let Json::Obj(top) = j else { return None };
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
fn change(src: &str, who: Who, exe: Option<&str>) -> Option<String> {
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

/// Agents on this computer whose hooks do not call this program.
pub fn missing() -> Vec<Who> {
    let Some(exe) = exe() else { return vec![] };
    let lacks = |who: Who| file(who).is_some_and(|p| read(&p).map_or(true, |s| change(&s, who, Some(&exe)).is_none_or(|n| n != s)));
    [Who::Claude, Who::Codex].into_iter().filter(|&w| lacks(w)).collect()
}

/// Adds the hooks of an agent or takes them out.
pub fn set(who: Who, on: bool) -> Result<(), String> {
    let Some(p) = file(who) else { return Ok(()) };
    let exe = exe().ok_or("The path of this program is unknown.")?;
    let src = read(&p)?;
    let new = change(&src, who, on.then_some(exe.as_str())).ok_or_else(|| format!("{} is not plain JSON of the usual form, so it was left as it is.", p.display()))?;
    if new == src {
        return Ok(());
    }
    let say = |e: std::io::Error| format!("{}: {e}", p.display());
    // The file itself, not a link to it.
    let real = std::fs::canonicalize(&p).unwrap_or(p.clone());
    let beside = |end: &str| PathBuf::from(format!("{}.{end}", real.display()));
    if real.exists() && !beside(COPY).exists() {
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
        for who in [Who::Claude, Who::Codex] {
            for src in [
                "{\n    \"model\": \"x\",\n    \"n\": 1.50,\n    \"hooks\": {\n        \"Stop\": [\n            {\n                \"matcher\": \"a\",\n                \"hooks\": [\n                    {\n                        \"command\": \"python C:\\\\agent-office\\\\x.py\"\n                    }\n                ]\n            }\n        ],\n        \"Other\": []\n    },\n    \"last\": \"\u{416}\\n\"\n}\n",
                "{\r\n\t\"a\": [],\r\n\t\"b\": {}\r\n}",
            ] {
                let on = change(src, who, Some(EXE)).unwrap();
                assert_eq!(change(&on, who, Some(EXE)).unwrap(), on);
                let j = Json::whole(&on).unwrap();
                assert!(wanted(who, EXE).iter().all(|(e, h)| j.get("hooks").get(e).list().iter().any(|g| g.get("hooks").at(0) == h)));
                // Another folder takes the same place instead of a second one.
                let moved = change(&on, who, Some(r"D:\agent-office (1).exe")).unwrap();
                assert_eq!((moved.matches("agent-office").count(), moved.contains("Apps")), (on.matches("agent-office").count(), false));
                assert_eq!(change(&moved, who, None).unwrap(), src);
            }
            let on = change("", who, Some(EXE)).unwrap();
            assert_eq!(change(&on, who, None).unwrap(), "{}");
        }
    }

    #[test]
    fn leaves_strange_files_alone() {
        for bad in ["{} // note", "{\"a\":1", "[]", "{\"hooks\":[]}", "{\"hooks\":{\"Stop\":{}}}", "{\"a\":1,}", "{} {}"] {
            assert!(change(bad, Who::Claude, Some(EXE)).is_none(), "{bad}");
        }
    }
}
