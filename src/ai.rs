//! How much of the AI plans is used, from what the programs keep on this computer. Nothing is asked over the network, and
//! no login is touched. Codex writes down its limits. Claude Code does not, so for it the tokens are counted.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, PartialEq, Debug)]
pub struct Limit { pub name: String, pub used: f32, /// Seconds since 1970.
    pub resets: i64 }
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Usage { pub limits: Vec<Limit>, /// Tokens of Claude Code: in the last five hours, and in the last day.
    pub tokens: Option<(u64, u64)> }
impl Usage {
    pub fn any(&self) -> bool { !self.limits.is_empty() || self.tokens.is_some() }
    /// The limit that is reached first.
    pub fn most(&self) -> Option<f32> { self.limits.iter().map(|l| l.used).reduce(f32::max) }
}

/// The last limits in a session of Codex. One whose time is over says nothing any more.
pub fn codex(text: &str, now: i64) -> Vec<Limit> {
    let Some(at) = text.rfind("\"rate_limits\":{") else { return vec![] };
    let Some(Ok(v)) = serde_json::Deserializer::from_str(&text[at + 14..]).into_iter::<Value>().next() else { return vec![] };
    ["primary", "secondary"].iter().filter_map(|k| {
        let l = v.get(k)?;
        let (used, resets) = (l.get("used_percent")?.as_f64()? as f32, l.get("resets_at")?.as_i64()?);
        let span = match l.get("window_minutes").and_then(Value::as_i64).unwrap_or(0) { 0 => String::new(), 10080 => "week".into(), m if m % 1440 == 0 => format!("{} days", m / 1440), m => format!("{} hours", (m + 30) / 60) };
        (resets > now).then(|| Limit { name: format!("Codex, {span}").trim_end_matches(", ").into(), used: used.clamp(0., 100.), resets })
    }).collect()
}

/// "2026-12-26T16:20:00.123Z" in seconds since 1970.
pub fn stamp(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    if !(1..=12).contains(&m) { return None }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * ((m + 9) % 12) + 2) / 5 + d - 1 - 719468;
    Some(days * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}
/// When a line of a Claude Code session was written, which answer it belongs to, and how many new tokens that took.
/// What is only read again from the cache is left out: it is most of the traffic and next to nothing of the use.
pub fn claude(line: &str) -> Option<(i64, String, u64)> {
    if !line.contains("\"usage\"") { return None }
    let v: Value = serde_json::from_str(line).ok()?;
    let m = v.get("message")?;
    let u = m.get("usage")?;
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    Some((stamp(v.get("timestamp")?.as_str()?)?, m.get("id")?.as_str()?.into(), n("input_tokens") + n("cache_creation_input_tokens") + n("output_tokens")))
}
pub fn short(n: u64) -> String { match n { 0..=999 => n.to_string(), 1000..=99_999 => format!("{:.1}K", n as f64 / 1e3), 100_000..=999_499 => format!("{:.0}K", n as f64 / 1e3), _ => format!("{:.1}M", n as f64 / 1e6) } }
pub fn until(t: i64) -> String { let s = (t - now()).max(0); match s { 0..=3599 => format!("resets in {} min", s / 60), 3600..=86399 => format!("resets in {} h {} min", s / 3600, s / 60 % 60), _ => format!("resets in {} days", (s + 43200) / 86400) } }
fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

fn files(d: &Path, deep: u32, since: SystemTime, out: &mut Vec<(SystemTime, PathBuf)>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        let p = e.path();
        if m.is_dir() { if deep > 0 { files(&p, deep - 1, since, out) } }
        else if p.extension().is_some_and(|x| x == "jsonl") { if let Ok(t) = m.modified() { if t >= since { out.push((t, p)) } } }
    }
}

/// Sessions grow to many megabytes, so each is only read on from where the last look ended.
#[derive(Default)]
struct Reader { at: HashMap<PathBuf, u64>, seen: HashSet<String>, uses: Vec<(i64, u64)> }
impl Reader {
    fn claude(&mut self, home: &Path) -> Option<(u64, u64)> {
        let root = home.join(r".claude\projects");
        if !root.is_dir() { return None }
        let day = now() - 86400;
        let mut all = vec![];
        files(&root, 3, SystemTime::now() - std::time::Duration::from_secs(86400), &mut all);
        for (_, p) in all {
            let from = self.at.get(&p).copied().unwrap_or(0);
            let Ok(mut f) = std::fs::File::open(&p) else { continue };
            let mut b = vec![];
            if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut b).is_err() { continue }
            // The last line may still be being written.
            let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
            for l in b[..end].split(|c| *c == b'\n') {
                if let Some((t, id, n)) = std::str::from_utf8(l).ok().and_then(claude) { if t > day && self.seen.insert(id) { self.uses.push((t, n)) } }
            }
            self.at.insert(p, from + end as u64);
        }
        self.uses.retain(|u| u.0 > day);
        let sum = |since: i64| self.uses.iter().filter(|u| u.0 > since).map(|u| u.1).sum();
        Some((sum(now() - 5 * 3600), sum(day)))
    }
    fn codex(&self, home: &Path) -> Vec<Limit> {
        let mut all = vec![];
        // No limit lasts longer than a week, so older sessions say nothing.
        files(&home.join(r".codex\sessions"), 4, SystemTime::now() - std::time::Duration::from_secs(8 * 86400), &mut all);
        all.sort();
        let Some((_, p)) = all.pop() else { return vec![] };
        let tail = || -> std::io::Result<String> { let mut f = std::fs::File::open(p)?; let n = f.metadata()?.len(); f.seek(SeekFrom::Start(n.saturating_sub(512 * 1024)))?; let mut b = vec![]; f.read_to_end(&mut b)?; Ok(String::from_utf8_lossy(&b).into_owned()) };
        codex(&tail().unwrap_or_default(), now())
    }
}

/// Reads when it is told to, and answers with a boxed `Usage` when something has changed.
pub fn start(hwnd: HWND, msg: u32) -> SyncSender<()> {
    let (tx, rx) = sync_channel(1);
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        let Some(home) = std::env::var_os("GLASSBAR_TEST_AGENTS").or(std::env::var_os("USERPROFILE")).map(PathBuf::from) else { return };
        let (mut r, mut last) = (Reader::default(), Usage::default());
        while rx.recv().is_ok() {
            let u = Usage { limits: r.codex(&home), tokens: r.claude(&home) };
            if u == last { continue }
            last = u.clone();
            let b = Box::into_raw(Box::new(u));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_of_codex() {
        let t = r#"{"a":1,"rate_limits":{"primary":{"used_percent":9.0,"window_minutes":300,"resets_at":50}}}
{"rate_limits":{"limit_id":"codex","primary":{"used_percent":41.5,"window_minutes":300,"resets_at":2000},"secondary":{"used_percent":7,"window_minutes":10080,"resets_at":900},"credits":null}}"#;
        assert_eq!(codex(t, 1000), [Limit { name: "Codex, 5 hours".into(), used: 41.5, resets: 2000 }]);
        assert!(codex("", 0).is_empty() && codex("\"rate_limits\":{\"primary\":{\"used", 0).is_empty() && codex(r#""rate_limits":{"primary":null}"#, 0).is_empty());
    }
    #[test]
    fn time_and_tokens() {
        assert_eq!((stamp("1970-01-01T00:00:00Z"), stamp("2026-12-26T18:20:00.000Z"), stamp("2024-02-29T00:00:01Z"), stamp("x"), stamp("2026-99-01T00:00:00Z")), (Some(0), Some(1798309200), Some(1709164801), None, None));
        let l = r#"{"timestamp":"1970-01-01T00:01:00Z","message":{"id":"m1","usage":{"input_tokens":5,"cache_creation_input_tokens":100,"cache_read_input_tokens":99999,"output_tokens":20}}}"#;
        assert_eq!(claude(l), Some((60, "m1".into(), 125)));
        assert_eq!((claude("{}"), claude(r#"{"usage" broken"#)), (None, None));
    }
    #[test]
    fn short_numbers() { assert_eq!([short(12), short(1500), short(123_456), short(999_600), short(2_340_000)], ["12", "1.5K", "123K", "1.0M", "2.3M"]) }
    #[test]
    fn reads_what_is_here() {
        let (home, mut r) = (PathBuf::from(std::env::var_os("USERPROFILE").unwrap()), Reader::default());
        let t = std::time::Instant::now(); let a = r.claude(&home); let first = t.elapsed();
        let t = std::time::Instant::now(); let b = r.claude(&home);
        println!("claude {a:?} in {first:?}, again {b:?} in {:?}; codex {:?}", t.elapsed(), r.codex(&home));
        assert!(t.elapsed().as_millis() < 500);
    }
}
