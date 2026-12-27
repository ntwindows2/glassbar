//! What is using this computer: the counting, and the panel behind the meters. It only counts while somebody looks.

use crate::apps::Pixels;
use crate::bar::*;
use crate::gfx::*;
use crate::{gpu, sys, wins};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{w, Result, PCWSTR};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{HWND, LPARAM, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{GetActiveProcessorCount, ALL_PROCESSOR_GROUPS};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Meter { Cpu, Ram, Gpu, Net }

/// One program, with all its processes taken together.
#[derive(Clone, Debug)]
pub struct Hog { /// The name of its file, in small letters.
    pub key: String, pub name: String, /// Percent of the whole processor.
    pub cpu: f32, /// Bytes of memory that it shares with nobody.
    pub mem: u64, /// Percent of the graphics card.
    pub gpu: f32, pub px: Option<Arc<Pixels>> }
impl Hog { fn of(&self, m: Meter) -> f64 { match m { Meter::Ram => self.mem as f64, Meter::Gpu => self.gpu as f64, _ => self.cpu as f64 } } }

// ---------- counting ----------

/// One process, as Windows lists it. Times are in the ten-millionths of a second that Windows counts in.
#[derive(Clone, Debug, PartialEq)]
pub struct One { pub pid: u32, pub key: String, pub born: i64, pub time: i64, pub mem: u64 }

#[repr(C)]
struct Raw { next: u32, threads: u32, private: i64, faults: u32, most: u32, cycles: u64, born: i64, user: i64, kernel: i64, name: UNICODE_STRING, priority: i32, pid: usize }

/// All processes in one go, also those that cannot be opened. It is what Task Manager reads as well.
fn list(buf: &mut Vec<u64>) -> Vec<One> {
    let mut out = vec![];
    for _ in 0..6 {
        let mut need = 0;
        let r = unsafe { NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr() as _, buf.len() as u32 * 8, &mut need) };
        // Between two questions more processes may have come.
        if r == STATUS_INFO_LENGTH_MISMATCH { buf.resize(need as usize / 8 + 8192, 0); continue }
        if r.is_err() || need == 0 { break }
        let (base, end) = (buf.as_ptr() as usize, need as usize);
        let mut at = 0;
        while at + size_of::<Raw>() <= end {
            let p = unsafe { &*((base + at) as *const Raw) };
            let name = if p.name.Buffer.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.name.Buffer.0, p.name.Length as usize / 2) }) };
            // Number 0 is what is left of the processor.
            if p.pid != 0 { out.push(One { pid: p.pid as u32, key: key(&name), born: p.born, time: p.user + p.kernel, mem: p.private.max(0) as u64 }) }
            if p.next == 0 { break }
            at += p.next as usize;
        }
        break
    }
    out
}
/// What counts as one program.
fn key(name: &str) -> String { let k = name.to_lowercase(); if matches!(k.as_str(), "vmmemwsl" | "vmwp.exe") { "vmmem".into() } else { k } }

/// Adds up the processes of each program. `before` is when each process was born and what it had used at the last look,
/// `since` when that was, and `whole` all that the processor could have done since then.
pub fn sum(before: &HashMap<u32, (i64, i64)>, since: i64, now: &[One], whole: f64) -> HashMap<String, (f32, u64, Vec<u32>)> {
    let mut out: HashMap<String, (f32, u64, Vec<u32>)> = HashMap::new();
    for o in now {
        // A number is given out again, so the birth has to fit too. Of one that was not seen before, only what is new counts.
        let used = match before.get(&o.pid) { Some((born, t)) if *born == o.born => o.time - t, _ if o.born > since => o.time, _ => 0 };
        let e = out.entry(o.key.clone()).or_default();
        e.0 += (used.max(0) as f64 / whole.max(1.) * 100.) as f32;
        e.1 += o.mem;
        e.2.push(o.pid);
    }
    out
}
/// How much of the card each program takes: of its busiest engine, as Task Manager says it.
pub fn cards(all: &[(u32, String, f64)], who: &HashMap<u32, &str>) -> HashMap<String, f32> {
    let mut engines: HashMap<(&str, &str), f64> = HashMap::new();
    for (pid, engine, v) in all { if let Some(k) = who.get(pid) { *engines.entry((k, engine)).or_default() += v } }
    let mut out: HashMap<String, f32> = HashMap::new();
    for ((k, _), v) in engines { let e = out.entry(k.into()).or_default(); *e = e.max(v.min(100.) as f32) }
    out
}

/// Parts of Windows that have no name of their own, or do not show it.
fn part(key: &str) -> Option<&'static str> {
    Some(match key {
        "system" => "Windows", "svchost.exe" => "Windows services", "memory compression" => "Compressed memory", "registry" => "Windows registry", "secure system" => "Windows security",
        "msmpeng.exe" => "Windows Defender", "vmmem" => "Virtual machines", "dwm.exe" => "Windows desktop", "audiodg.exe" => "Windows sound", _ => return None,
    })
}
fn path(key: &str, pids: &[u32]) -> String {
    pids.iter().take(6).map(|p| wins::path_of(*p)).find(|p| !p.is_empty()).or_else(|| {
        let d = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        [format!(r"{d}\System32\{key}"), format!(r"{d}\{key}")].into_iter().find(|p| std::path::Path::new(p).is_file())
    }).unwrap_or_default()
}

/// The memory of virtual machines. Windows does not count it as that of any process, though it is often the most of all.
struct Machines(PDH_HQUERY, PDH_HCOUNTER);
impl Machines {
    fn new() -> Option<Machines> {
        let (mut q, mut c) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        // A computer without them does not know this counter.
        unsafe { (PdhOpenQueryW(PCWSTR::null(), 0, &mut q) == 0 && PdhAddEnglishCounterW(q, w!(r"\Hyper-V VM Vid Partition(_Total)\Physical Pages Allocated"), 0, &mut c) == 0).then_some(Machines(q, c)) }
    }
    fn memory(&self) -> u64 {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe { if PdhCollectQueryData(self.0) != 0 || PdhGetFormattedCounterValue(self.1, PDH_FMT_LARGE, None, &mut v) != 0 { return 0 } v.Anonymous.largeValue.max(0) as u64 * 4096 }
    }
}

type Known = HashMap<String, (String, Option<Arc<Pixels>>)>;
#[derive(Default)]
struct Count { before: HashMap<u32, (i64, i64)>, at: Option<(Instant, i64)>, buf: Vec<u64>, known: Known, machines: Option<Machines> }
impl Count {
    fn look(&mut self) -> Vec<Hog> {
        let all = list(&mut self.buf);
        let f = unsafe { GetSystemTimeAsFileTime() };
        let now = (Instant::now(), ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64);
        let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1) as f64;
        let (whole, since) = self.at.map_or((f64::MAX, i64::MAX), |a| (now.0.duration_since(a.0).as_secs_f64() * 1e7 * cores, a.1));
        let mut sums = sum(&self.before, since, &all, whole);
        if self.at.is_none() { self.machines = Machines::new() }
        let own = self.machines.as_ref().map_or(0, Machines::memory);
        if own > 0 { let m = &mut sums.entry("vmmem".into()).or_default().1; *m = own.max(*m) }
        let who: HashMap<u32, &str> = all.iter().map(|o| (o.pid, o.key.as_str())).collect();
        let cards = cards(&gpu::WHO.lock().map(|w| w.clone()).unwrap_or_default(), &who);
        let mut hogs: Vec<(Hog, &Vec<u32>)> = sums.iter().map(|(k, (cpu, mem, pids))| (Hog { key: k.clone(), name: String::new(), cpu: *cpu, mem: *mem, gpu: cards.get(k).copied().unwrap_or(0.), px: None }, pids)).collect();
        // Names and icons take a while, so they are only looked up for those that will be seen.
        let mut seen: Vec<String> = vec![];
        for m in [Meter::Cpu, Meter::Ram, Meter::Gpu] { hogs.sort_by(|a, b| b.0.of(m).total_cmp(&a.0.of(m))); seen.extend(hogs.iter().take(LINES).filter(|h| h.0.of(m) > 0.).map(|h| h.0.key.clone())) }
        hogs.retain(|h| seen.contains(&h.0.key));
        let out = hogs.into_iter().map(|(mut h, pids)| {
            (h.name, h.px) = self.known.entry(h.key.clone()).or_insert_with(|| {
                let p = path(&h.key, pids);
                let name = part(&h.key).map(String::from).unwrap_or_else(|| if p.is_empty() { h.key.trim_end_matches(".exe").into() } else { wins::called(&p) });
                (name, if p.is_empty() { None } else { wins::pixels(&p, 64).map(Arc::new) })
            }).clone();
            h
        }).collect();
        self.before = all.iter().map(|o| (o.pid, (o.born, o.time))).collect();
        self.at = Some(now);
        out
    }
}

/// Counts when it is told to, and answers with a boxed list of those that use the most of something.
fn start(hwnd: HWND, msg: u32) -> SyncSender<()> {
    let (tx, rx) = sync_channel(1);
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let mut c = Count::default();
        #[cfg(feature = "stage")]
        let began = Instant::now();
        while rx.recv().is_ok() {
            // How busy something is only shows between two looks.
            if c.at.is_none_or(|a| a.0.elapsed() > Duration::from_secs(4)) { c.look(); std::thread::sleep(Duration::from_millis(400)); }
            #[cfg(feature = "stage")]
            let hogs = crate::stage::hogs(began.elapsed());
            #[cfg(not(feature = "stage"))]
            let hogs = c.look();
            let b = Box::into_raw(Box::new(hogs));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

// ---------- the panel ----------

const W: f32 = 320.;
const TOP: f32 = 104.;
const LINE: f32 = 42.;
const LINES: usize = 6;
/// The same for every meter, or the way from one to the next would move away under the pointer.
pub const HEIGHT: f32 = TOP + LINE * LINES as f32 + 62.;
/// A minute, by seconds.
const PAST: usize = 60;

pub struct Meters { pub tab: Meter, hogs: Option<Vec<Hog>>, at: Instant, faces: HashMap<String, ID2D1Bitmap>, traffic: sys::Traffic, now: Option<(u64, u64)>, past: VecDeque<(u64, u64)>, /// What the bar says of the speed, down and up.
    pub said: Option<(String, String)>, ask: SyncSender<()> }
impl Meters {
    pub fn new(input: HWND) -> Meters { Meters { tab: Meter::Cpu, hogs: None, at: Instant::now(), faces: HashMap::new(), traffic: Default::default(), now: None, past: VecDeque::new(), said: None, ask: start(input, crate::WM_HOGS) } }
    /// Those that use the most of what is looked at, most first.
    fn top(&self) -> Vec<&Hog> {
        let mut l: Vec<&Hog> = self.hogs.iter().flatten().filter(|h| h.of(self.tab) >= 0.05).collect();
        l.sort_by(|a, b| b.of(self.tab).total_cmp(&a.of(self.tab)).then(a.key.cmp(&b.key)));
        l.truncate(LINES);
        l
    }
    /// The speed of the last second goes up and down a lot; on the bar it is that of the last two.
    fn words(&self) -> Option<(String, String)> {
        let (a, b) = (self.now?, self.past.iter().rev().nth(1).copied().or(self.now)?);
        Some((speed((a.0 + b.0) / 2), speed((a.1 + b.1) / 2)))
    }
}
pub fn speed(b: u64) -> String { sys::amount(b) + "/s" }
fn percent(v: f32) -> String { if v < 9.95 { format!("{v:.1}%") } else { format!("{v:.0}%") } }

impl Bar {
    /// The meters that are on the bar, each with its place and its width.
    pub fn on_bar(&self) -> Vec<(Meter, f32, f32)> {
        let (c, mut x) = (&self.cfg, 14.);
        [(Meter::Cpu, c.show_stats, 74.), (Meter::Ram, c.show_stats, 74.), (Meter::Gpu, c.show_stats && self.gpu.is_some(), 74.), (Meter::Net, c.show_net, 92.)].into_iter().filter(|m| m.1).map(|(m, _, w)| { let at = x; x += w; (m, at, w) }).collect()
    }
    /// Is somebody looking at the panel?
    pub fn counted(&self) -> bool { self.open == Some(STATS) && self.side == Side::Load }
    /// Open the panel at one of the meters, or turn to that one.
    pub fn look_at(&mut self, m: Meter) -> Result<()> {
        self.meters.tab = m;
        if self.counted() { return self.panel(STATS) }
        // What was counted long ago says nothing about now.
        if self.meters.at.elapsed() > Duration::from_secs(5) { self.meters.hogs = None }
        self.side = Side::Load;
        let _ = self.meters.ask.try_send(());
        self.toggle(STATS)
    }
    pub fn hogs_news(&mut self, h: Vec<Hog>) -> Result<()> {
        for x in &h { if let Some(px) = x.px.as_ref().filter(|_| !self.meters.faces.contains_key(&x.key)) { if let Ok(b) = self.g.bitmap(&px.0, px.1, px.2) { self.meters.faces.insert(x.key.clone(), b); } } }
        (self.meters.hogs, self.meters.at) = (Some(h), Instant::now());
        if self.counted() { self.panel(STATS) } else { Ok(()) }
    }
    /// Once a second. Returns whether the bar has something else to say about the speed.
    pub fn speed_tick(&mut self) -> bool {
        let looks = self.counted();
        let m = &mut self.meters;
        if looks { let _ = m.ask.try_send(()); }
        if !self.cfg.show_net && !looks { m.past.clear(); return false }
        m.now = m.traffic.read();
        m.past.push_back(m.now.unwrap_or_default());
        if m.past.len() > PAST { m.past.pop_front(); }
        if self.ticks % 2 != 0 { return false }
        let s = m.words();
        let new = s != m.said;
        m.said = s;
        new
    }
    fn window_like(&self, key: &str) -> Option<HWND> { self.items.iter().flat_map(|i| &i.wins).find(|w| w.exe.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(key))).map(|w| w.h) }
    /// Show the window of a program from the list.
    pub fn hog(&mut self, i: usize) -> Result<()> {
        let h = self.meters.top().get(i).map(|h| h.key.clone()).and_then(|k| self.window_like(&k));
        self.close_panel()?;
        if let Some(h) = h { self.bring(h) }
        Ok(())
    }

    pub fn load_panel(&mut self) -> Result<()> {
        let (l, hot, m) = (self.look, self.hot, &self.meters);
        let list = m.top();
        let there: Vec<bool> = list.iter().map(|h| self.window_like(&h.key).is_some()).collect();
        let mut tabs = vec![(Meter::Cpu, "Processor", format!("{}%", self.usage.0)), (Meter::Ram, "Memory", format!("{}%", self.usage.1))];
        if let Some(v) = self.gpu { tabs.push((Meter::Gpu, "Graphics", format!("{v}%"))) }
        tabs.push((Meter::Net, "Network", m.now.map_or("off".into(), |n| speed(n.0.max(n.1)))));
        let mut hits = vec![];
        let me = &mut self.stage.as_mut().unwrap().0[STATS];
        me.panel.paint(&self.g, W, HEIGHT, |p| {
            p.text("What is using this PC", rect(22., 12., 260., 34.), 15., true, l.fg, Align::Left);
            let tw = (W - 32. - 6. * (tabs.len() - 1) as f32) / tabs.len() as f32;
            for (k, (t, name, v)) in tabs.iter().enumerate() {
                let (r, act, on) = (rect(16. + k as f32 * (tw + 6.), 50., tw, 44.), Act::Load(*t), *t == m.tab);
                p.fill(r, 12., if on { l.accent } else if hot == Some(act) { l.soft2 } else { l.soft });
                p.text(name, rect(r.x + 2., r.y + 5., r.w - 4., 16.), 11., false, if on { l.on_accent } else { l.dim }, Align::Center);
                p.text(v, rect(r.x + 2., r.y + 20., r.w - 4., 19.), 12., true, if on { l.on_accent } else { l.fg }, Align::Center);
                hits.push((r, act));
            }
            if m.tab == Meter::Net { m.graph(p, &l) }
            else if list.is_empty() { p.text(if m.hogs.is_none() { "Counting…" } else { "Nothing uses it right now" }, rect(20., TOP, W - 40., LINE * 2.), 13., false, l.dim, Align::Center) }
            // Beside the one that uses the most; but little of the whole stays little.
            let most = list.first().map_or(1., |h| h.of(m.tab)).max(if m.tab == Meter::Ram { 1. } else { 12. });
            for (i, h) in list.iter().enumerate().filter(|_| m.tab != Meter::Net) {
                let (r, act) = (rect(12., TOP + i as f32 * LINE, W - 24., LINE - 3.), Act::Hog(i));
                if there[i] { if hot == Some(act) { p.fill(r, 11., l.soft2) } hits.push((r, act)) }
                match m.faces.get(&h.key) { Some(b) => p.image(b, rect(r.x + 10., r.y + 7., 24., 24.)), None => p.icon('\u{E770}', rect(r.x + 8., r.y + 5., 28., 28.), 18., l.dim) }
                p.text(&h.name, rect(r.x + 44., r.y + 3., r.w - 134., 20.), 13., true, l.fg, Align::Left);
                p.text(&if m.tab == Meter::Ram { sys::amount(h.mem) } else { percent(h.of(m.tab) as f32) }, rect(r.right() - 90., r.y + 3., 80., 20.), 12., true, l.fg, Align::Right);
                let track = rect(r.x + 44., r.y + 27., r.w - 54., 4.);
                p.fill(track, 2., l.soft2);
                p.fill(rect(track.x, track.y, (track.w * (h.of(m.tab) / most) as f32).clamp(4., track.w), 4.), 2., l.accent);
            }
            let r = rect(16., HEIGHT - 50., W - 32., 38.);
            p.fill(r, 12., if hot == Some(Act::Tasks) { l.soft2 } else { l.soft });
            p.text("Task Manager", r, 13., true, l.fg, Align::Center);
            hits.push((r, Act::Tasks));
        })?;
        me.hits = hits;
        Ok(())
    }
}

impl Meters {
    /// The speed now, and how it went during the last minute: what came in stands up, what went out hangs down.
    fn graph(&self, p: &Paint, l: &Look) {
        let Some((down, up)) = self.now else { return p.text("Nothing is connected", rect(20., TOP, W - 40., LINE * 2.), 13., false, l.dim, Align::Center) };
        let bw = (W - 40.) / 2.;
        for (k, (sign, what, v)) in [('\u{E74B}', "Download", down), ('\u{E74A}', "Upload", up)].into_iter().enumerate() {
            let r = rect(16. + k as f32 * (bw + 8.), TOP, bw, 58.);
            p.fill(r, 14., l.soft);
            p.icon(sign, rect(r.x + 9., r.y + 8., 18., 18.), 11., if v > 1024 { l.accent } else { l.dim });
            p.text(what, rect(r.x + 30., r.y + 8., 90., 18.), 11., false, l.dim, Align::Left);
            p.text(&speed(v), rect(r.x + 12., r.y + 27., bw - 20., 24.), 16., true, l.fg, Align::Left);
        }
        let (r, half) = (rect(16., TOP + 66., W - 32., 126.), 45.);
        p.fill(r, 14., l.soft);
        let most = self.past.iter().map(|v| v.0.max(v.1)).max().unwrap_or(0);
        p.text("Last minute", rect(r.x + 12., r.y + 5., 100., 18.), 11., false, l.dim, Align::Left);
        p.text(&format!("most {}", speed(most)), rect(r.right() - 152., r.y + 5., 140., 18.), 11., false, l.dim, Align::Right);
        let (mid, step) = (r.y + 26. + half, (r.w - 24.) / PAST as f32);
        p.fill(rect(r.x + 12., mid - 0.5, r.w - 24., 1.), 0., l.soft2);
        // The newest is on the right.
        for (k, v) in self.past.iter().rev().enumerate() {
            let x = r.right() - 12. - (k + 1) as f32 * step;
            let h = |v: u64| half * (v as f32 / most.max(65536) as f32);
            if v.0 > 0 { let h = h(v.0).max(1.); p.fill(rect(x, mid - h, step - 1., h), 1., l.accent) }
            if v.1 > 0 { let h = h(v.1).max(1.); p.fill(rect(x, mid + 1., step - 1., h), 1., l.dim) }
        }
        let r = rect(16., TOP + 200., W - 32., 46.);
        p.text("Since the network came up", rect(r.x + 12., r.y + 3., r.w - 24., 18.), 11., false, l.dim, Align::Left);
        p.text(&format!("{} in,  {} out", sys::amount(self.traffic.all.0), sys::amount(self.traffic.all.1)), rect(r.x + 12., r.y + 20., r.w - 24., 20.), 13., true, l.fg, Align::Left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one(pid: u32, key: &str, born: i64, time: i64, mem: u64) -> One { One { pid, key: key.into(), born, time, mem } }
    #[test]
    fn processes_of_a_program_count_together() {
        let before = HashMap::from([(1, (10, 100)), (2, (10, 500)), (3, (10, 0))]);
        let now = [one(1, "a.exe", 10, 300, 5), one(2, "b.exe", 10, 500, 7), one(4, "a.exe", 60, 100, 1), one(5, "old.exe", 20, 9999, 2), one(3, "new.exe", 70, 50, 0)];
        let s = sum(&before, 50, &now, 1000.);
        // 200 of the first, 100 of one that was born since; number 3 was given out again; what one used before it was seen does not count.
        assert_eq!((s["a.exe"].0.round(), s["a.exe"].1, s["b.exe"].0, s["new.exe"].0.round(), s["old.exe"].0), (30., 6, 0., 5., 0.));
        assert!(sum(&HashMap::new(), i64::MAX, &now, f64::MAX).values().all(|v| v.0 == 0.));
    }
    #[test]
    fn a_card_is_as_busy_as_its_busiest_engine() {
        let l = [(1, "3d".to_string(), 20.), (2, "3d".to_string(), 15.), (1, "copy".to_string(), 30.), (9, "3d".to_string(), 50.), (3, "3d".to_string(), 250.)];
        let c = cards(&l, &HashMap::from([(1, "a"), (2, "a"), (3, "b")]));
        assert_eq!((c["a"], c["b"], c.len()), (35., 100., 2));
    }
    #[test]
    fn numbers_in_words() { assert_eq!((percent(0.24), percent(9.96), percent(42.4), speed(2 << 20)), ("0.2%".into(), "10%".into(), "42%".into(), "2.0 MB/s".into())) }
    #[test]
    fn counts_what_runs_here() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let t = Instant::now();
        let all = list(&mut vec![]);
        println!("{} processes in {:?}", all.len(), t.elapsed());
        assert!(all.iter().any(|o| o.pid == std::process::id() && o.mem > 0 && o.key.contains("glassbar")));
        let mut c = Count::default();
        c.look();
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed() < Duration::from_millis(300) { x = x.wrapping_add(1).rotate_left(3) }
        let t = Instant::now();
        let mut h = c.look();
        println!("second look in {:?} ({x})", t.elapsed());
        // This test has just kept one core busy.
        assert!(h.iter().any(|h| h.key.contains("glassbar") && h.cpu > 50. / unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as f32), "{h:?}");
        for m in [Meter::Cpu, Meter::Ram] { h.sort_by(|a, b| b.of(m).total_cmp(&a.of(m))); for x in h.iter().take(8) { println!("{m:?}  {:<34} {:>6} {:>8}  icon {}", x.name, percent(x.cpu), sys::amount(x.mem), x.px.is_some()) } }
    }
}
