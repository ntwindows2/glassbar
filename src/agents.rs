//! What the AI agents on this computer are doing. Claude Code keeps a small file about every session that runs, and Codex
//! writes down when a turn starts and ends. Both are only read; nothing is changed, and nothing goes over the network.

use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// In the order in which they matter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum State { Waiting, Busy, Idle }
#[derive(Clone, PartialEq, Debug)]
pub struct Agent { pub id: String, pub name: String, pub state: State, /// Seconds since 1970.
    pub since: i64, /// What it waits for, in the words of Claude Code.
    pub what: String, pub codex: bool, pub pid: u32, /// The session of the desktop app, if it runs there.
    pub host: String, start: u64 }

pub fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }
fn folder(cwd: &str) -> String { cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default().into() }

/// The file of one running session of Claude Code.
pub fn claude(text: &str) -> Option<Agent> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    // A state this program does not know is not guessed at.
    let state = match s("status").as_str() { "busy" => State::Busy, "waiting" => State::Waiting, "idle" => State::Idle, _ => return None };
    let name = Some(s("name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| folder(&s("cwd")));
    let since = v.get("statusUpdatedAt").or(v.get("updatedAt")).and_then(Value::as_i64).unwrap_or(0) / 1000;
    Some(Agent { id: s("sessionId"), name: if name.is_empty() { "Claude".into() } else { name }, state, since, what: s("waitingFor"), codex: false,
        pid: v.get("pid")?.as_u64()? as u32, host: s("hostSessionId"), start: s("procStart").parse().unwrap_or(0) })
}
/// Is a turn of Codex under way? `None` when the end of its log says neither.
pub fn codex(tail: &str) -> Option<bool> {
    // Quotes inside of messages are escaped, so these words only match real events.
    let last = |k: &str| tail.rfind(&format!("\"type\":\"{k}\""));
    match (last("task_started"), last("task_complete").max(last("turn_aborted"))) { (None, None) => None, (a, b) => Some(a > b) }
}

/// Does this process still run? A number is given out again, so the time of its start has to fit too.
fn alive(pid: u32, start: u64) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let (mut a, mut b, mut c, mut d) = Default::default();
        let ok = GetProcessTimes(p, &mut a, &mut b, &mut c, &mut d).is_ok();
        let _ = CloseHandle(p);
        let n = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        ok && n(b) == 0 && (start == 0 || n(a).abs_diff(start) < 20_000_000)
    }
}
/// The process and those that started it, nearest first.
pub fn line_of(pid: u32) -> Vec<u32> {
    let all: std::collections::HashMap<u32, u32> = crate::wins::processes().into_iter().map(|p| (p.0, p.1)).collect();
    let mut out = vec![pid];
    while let Some(p) = all.get(out.last().unwrap()) { if *p == 0 || out.contains(p) || out.len() > 12 { break } out.push(*p) }
    out
}

fn part(p: &Path, from_end: Option<u64>, most: u64) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    if let Some(n) = from_end { let z = f.metadata().ok()?.len(); f.seek(SeekFrom::Start(z.saturating_sub(n))).ok()?; }
    let mut b = vec![];
    f.take(most).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}
fn codexes(home: &Path, d: &Path, deep: u32, out: &mut Vec<Agent>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let (p, Ok(m)) = (e.path(), e.metadata()) else { continue };
        if m.is_dir() { if deep > 0 { codexes(home, &p, deep - 1, out) } continue }
        // Codex leaves no word about which sessions are still open, so only recent ones count.
        let Some(t) = m.modified().ok().filter(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(900)) else { continue };
        if p.extension().is_none_or(|x| x != "jsonl") { continue }
        let (Some(head), Some(tail)) = (part(&p, None, 65536), part(&p, Some(262_144), 262_144)) else { continue };
        // One agent that another one started belongs to that one.
        if head.contains("\"parent_thread_id\":\"") { continue }
        let word = |k: &str| head.split_once(&format!("\"{k}\":\"")).and_then(|x| x.1.split('"').next()).unwrap_or_default().replace("\\\\", "\\");
        let id = word("id");
        let index = part(&home.join(r".codex\session_index.jsonl"), Some(262_144), 262_144).unwrap_or_default();
        let name = index.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["id"] == id.as_str()).and_then(|v| Some(v["thread_name"].as_str()?.to_string()));
        let name = name.unwrap_or_else(|| folder(&word("cwd")));
        out.push(Agent { id, name: if name.is_empty() { "Codex".into() } else { name }, state: if codex(&tail).unwrap_or(true) { State::Busy } else { State::Idle },
            since: t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64), what: String::new(), codex: true, pid: 0, host: String::new(), start: 0 });
    }
}
pub fn all(home: &Path) -> Vec<Agent> {
    let mut out: Vec<Agent> = std::fs::read_dir(home.join(r".claude\sessions")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|p| claude(&std::fs::read_to_string(p).ok()?)).filter(|a| alive(a.pid, a.start)).collect();
    codexes(home, &home.join(r".codex\sessions"), 4, &mut out);
    out.sort_by(|a, b| (a.state, -a.since, &a.id).cmp(&(b.state, -b.since, &b.id)));
    out
}

/// Looks when it is told to, and answers with a boxed list when something has changed.
pub fn start(hwnd: HWND, msg: u32) -> SyncSender<()> {
    let (tx, rx) = sync_channel(1);
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        let Some(home) = std::env::var_os("GLASSBAR_TEST_AGENTS").or(std::env::var_os("USERPROFILE")).map(PathBuf::from) else { return };
        let mut last = vec![];
        while rx.recv().is_ok() {
            let mut a = all(&home);
            // The moment of the last word of Codex moves all the time while it works.
            for x in a.iter_mut().filter(|x| x.codex && x.state == State::Busy) { if let Some(o) = last.iter().find(|o: &&Agent| o.id == x.id && o.state == State::Busy) { x.since = o.since } }
            if a == last { continue }
            last = a.clone();
            let b = Box::into_raw(Box::new(a));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

/// "3 min", "2 h 5 min".
pub fn span(s: i64) -> String { match s.max(0) { 0..=59 => "less than a minute".into(), s @ 60..=3599 => format!("{} min", s / 60), s @ 3600..=86399 => format!("{} h {} min", s / 3600, s / 60 % 60), s => format!("{} days", s / 86400) } }
impl Agent {
    /// `news`: it has finished, and that was not seen yet.
    pub fn says(&self, news: bool) -> String {
        let t = span(now() - self.since);
        match self.state {
            State::Busy => format!("Working for {t}"),
            State::Waiting => match self.what.as_str() { "input needed" => "Has a question for you".into(), "permission prompt" | "sandbox request" => "Needs your OK".into(), _ => "Waits for you".into() },
            State::Idle => format!("{} {t} ago", if news { "Finished" } else { "Resting, last active" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ONE: &str = r#"{"pid":7,"sessionId":"s1","cwd":"D:\\Some\\Work\\","procStart":"5","hostSessionId":"local_a-1","status":"waiting","waitingFor":"input needed","statusUpdatedAt":1798303466032,"new":[1]}"#;
    #[test]
    fn a_session_of_claude() {
        let a = claude(ONE).unwrap();
        assert_eq!((a.name.as_str(), a.state, a.since, a.pid, a.host.as_str(), a.start), ("Work", State::Waiting, 1798303466, 7, "local_a-1", 5));
        assert_eq!(a.says(false), "Has a question for you");
        assert_eq!(claude(&ONE.replace("\"new\"", "\"name\"").replace("[1]", "\"Mine\"")).unwrap().name, "Mine");
        for bad in ["", "{}", "{\"pid\":7", &ONE.replace("waiting\"", "dreaming\""), &ONE.replace("\"pid\":7,", "")] { assert_eq!(claude(bad), None) }
    }
    #[test]
    fn a_turn_of_codex() {
        let (s, c, x) = (r#"{"payload":{"type":"task_started"}}"#, r#"{"payload":{"type":"task_complete"}}"#, r#"{"payload":{"type":"turn_aborted"}}"#);
        assert_eq!([codex(s), codex(&[s, c].concat()), codex(&[s, x, s].concat()), codex(&[s, x].concat()), codex("{}")], [Some(true), Some(false), Some(true), Some(false), None]);
        assert_eq!(codex(&format!("{s}{{\"text\":\"\\\"type\\\":\\\"task_complete\\\"\"}}")), Some(true));
    }
    #[test]
    fn how_long() { assert_eq!([span(-5), span(61), span(7500), span(200_000)], ["less than a minute", "1 min", "2 h 5 min", "2 days"]) }
    #[test]
    fn only_what_runs_counts() {
        assert!(alive(std::process::id(), 0) && !alive(std::process::id(), 5) && !alive(3, 0));
        assert_eq!(line_of(std::process::id())[0], std::process::id());
        assert!(line_of(std::process::id()).len() > 1);
    }
    #[test]
    fn reads_what_is_here() {
        let t = std::time::Instant::now();
        let a = all(&PathBuf::from(std::env::var_os("USERPROFILE").unwrap()));
        println!("{:?}: {a:#?}", t.elapsed());
    }
}
