//! The launcher: every program, settings, sums and the web, behind the first island.

use crate::apps::{self, App, Ask, News};
use crate::bar::*;
use crate::find;
use crate::gfx::*;
use crate::{config, keys};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_ANY};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector3;

pub const START_OPEN: (f32, f32) = (520., 470.);
const COLS: usize = 5;
const ROWS: usize = 3;
const LINES: usize = 7;
const TOP: f32 = 98.;
/// What Ctrl+V sends.
pub const PASTE: char = '\u{16}';

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Found { App(usize), Page(usize), Sum(f64), Run, Web, Ask }

#[derive(Default)]
pub struct Launcher { pub apps: Vec<App>, pics: HashMap<String, Option<ID2D1Bitmap>>, query: String, found: Vec<Found>, pub sel: usize, top: usize, used: HashMap<String, u32>, /// The command that goes by the words typed.
    run: Option<String>, pub prev: isize, read: Option<Instant> }

/// What fits the words, best first. Without words it is every program, the often used ones first.
pub fn search(q: &str, apps: &[App], used: &HashMap<String, u32>) -> Vec<Found> {
    let n = |a: &App| used.get(&a.id).copied().unwrap_or(0);
    if q.trim().is_empty() {
        let mut v: Vec<usize> = (0..apps.len()).filter(|i| !apps[*i].loose()).collect();
        v.sort_by_key(|i| std::cmp::Reverse(n(&apps[*i])));
        return v.into_iter().map(Found::App).collect();
    }
    let mut v: Vec<(u32, Found)> = apps.iter().enumerate().map(|(i, a)| (find::app_score(q, &a.name), n(a), i)).filter(|s| s.0 > 0).map(|(s, n, i)| (s * 2 + n.min(15) + 1, Found::App(i))).collect();
    v.extend(find::PAGES.iter().enumerate().map(|(i, p)| (find::page_score(q, p.0, p.1) * 2, Found::Page(i))).filter(|s| s.0 > 0));
    v.sort_by_key(|s| std::cmp::Reverse(s.0));
    let sum = find::sum(q).map(Found::Sum);
    // The web stays in sight, and what else there is comes below it.
    let room = LINES - 2 - sum.is_some() as usize;
    let mut v: Vec<Found> = v.into_iter().map(|s| s.1).take(60).collect();
    let at = room.min(v.len());
    v.insert(at, Found::Web);
    // A question is for somebody who can answer it.
    v.insert(if q.trim_end().ends_with('?') { 0 } else { at + 1 }, Found::Ask);
    sum.into_iter().chain(v).collect()
}

/// Is there a program for links that begin like this?
fn known(scheme: &str) -> bool { unsafe { RegGetValueW(HKEY_CLASSES_ROOT, &HSTRING::from(scheme), w!("URL Protocol"), RRF_RT_ANY, None, None, None) }.is_ok() }
/// The question goes to the app of Claude, or without that to its page. It is only filled in there; sending it is up to who asks.
pub fn ask_link(url: &str, q: &str, app: bool) -> String {
    let url = if app { url.into() } else { url.replacen("claude://", "https://", 1) };
    url.replace("{}", &find::escape(q))
}
pub fn clip(s: &str) {
    if crate::STAGE { return }
    unsafe {
        if OpenClipboard(None).is_err() { return }
        let _ = EmptyClipboard();
        let t: Vec<u16> = s.encode_utf16().chain([0]).collect();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, t.len() * 2) {
            let p = GlobalLock(m) as *mut u16;
            if !p.is_null() { std::ptr::copy_nonoverlapping(t.as_ptr(), p, t.len()); let _ = GlobalUnlock(m); let _ = SetClipboardData(13, Some(HANDLE(m.0))); }
        }
        let _ = CloseClipboard();
    }
}
/// What was copied, as one line: only the letters of it.
pub fn pasted() -> String {
    if crate::STAGE { return String::new() }
    unsafe {
        if OpenClipboard(None).is_err() { return String::new() }
        let t = GetClipboardData(13).ok().map(|h| { let m = HGLOBAL(h.0); let p = GlobalLock(m) as *const u16; if p.is_null() { return String::new() } let n = (0..GlobalSize(m) / 2).take_while(|i| *p.add(*i) != 0).count(); let t = String::from_utf16_lossy(std::slice::from_raw_parts(p, n)); let _ = GlobalUnlock(m); t }).unwrap_or_default();
        let _ = CloseClipboard();
        one_line(&t)
    }
}
/// A copied text often ends with a new line, and sometimes begins with one.
pub fn one_line(t: &str) -> String { t.trim_matches(['\r', '\n']).chars().map(|c| if c.is_control() { ' ' } else { c }).collect() }
/// `verb`: "open", or "runas" for an administrator.
pub fn shell(verb: PCWSTR, what: &str) { if unsafe { verb.as_wide() } == unsafe { w!("runas").as_wide() } { crate::open::as_admin(what) } else { crate::open::open(what) } }

impl Bar {
    pub fn start_opened(&mut self) {
        if let Some(c) = &self.caret { let _ = self.g.blink(c, true); }
        let l = &mut self.start;
        // Programs come and go, so the list is read again now and then.
        if l.read.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) { l.read = Some(Instant::now()); let _ = self.ask.send(Ask::Apps); }
        if l.used.is_empty() { l.used = apps::counts() }
        l.query.clear();
        self.look_up();
        let front = unsafe { GetForegroundWindow() };
        self.start.prev = if front == self.input { 0 } else { front.0 as isize };
        self.grab(front);
    }
    /// Take the keyboard, so that one can type at once.
    pub fn grab(&self, front: HWND) {
        if crate::testing() { return }
        unsafe {
            if !SetForegroundWindow(self.input).as_bool() || GetForegroundWindow() != self.input {
                // The key was pressed for the window in front, so Windows only lets that one hand it on.
                let (me, it) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, None));
                if it != 0 && !IsHungAppWindow(front).as_bool() {
                    let _ = AttachThreadInput(me, it, true);
                    let _ = SetForegroundWindow(self.input);
                    let _ = AttachThreadInput(me, it, false);
                }
            }
            let _ = SetFocus(Some(self.input));
        }
    }
    /// Give the keyboard back to the window that had it, unless something else has taken it.
    pub fn start_closed(&mut self) {
        if let Some(c) = &self.caret { let _ = self.g.blink(c, false); }
        let p = std::mem::take(&mut self.start.prev);
        unsafe { if p != 0 && GetForegroundWindow() == self.input { let _ = SetForegroundWindow(HWND(p as _)); } }
    }
    fn look_up(&mut self) {
        let l = &mut self.start;
        l.found = search(&l.query, &l.apps, &l.used);
        l.run = apps::command(&l.query);
        // First when nothing is called just like that, otherwise right behind the best.
        // Where the program itself is found, its command would only be the same again.
        if l.run.is_some() { let best = match l.found.first() { Some(Found::App(i)) => find::app_score(&l.query, &l.apps[*i].name), Some(Found::Sum(_)) => 100, _ => 0 }; if best < 110 { l.found.insert((best >= 100) as usize, Found::Run) } }
        l.sel = 0; l.top = 0; }
    fn grid(&self) -> bool { self.start.query.trim().is_empty() }
    fn shape(&self) -> (usize, usize) { if self.grid() { (COLS, ROWS) } else { (1, LINES) } }

    pub fn news(&mut self, n: News) -> Result<()> {
        match n {
            News::Apps(a) => if a != self.start.apps { let (s, t) = (self.start.sel, self.start.top); self.start.apps = a; self.look_up(); if s < self.start.found.len() { self.start.sel = s; self.start.top = t } }
            News::Icon(k, p) => { let b = p.and_then(|(px, w, h)| self.g.bitmap(&px, w, h).ok()); self.start.pics.insert(k, b); }
        }
        // Icons arrive one by one; painting once for a handful of them is enough.
        if self.open == Some(START) { unsafe { SetTimer(Some(self.input), T_PANEL, 20, None); } }
        Ok(())
    }

    pub fn launcher(&mut self) -> Result<()> {
        let (w, h) = START_OPEN;
        let (cols, rows) = self.shape();
        let grid = self.grid();
        let from = self.start.top * cols;
        let seen: Vec<(usize, Found)> = self.start.found.iter().copied().enumerate().skip(from).take(cols * rows).collect();
        for (_, f) in &seen {
            if let Found::App(i) = f { let k = self.start.apps[*i].open(); if !self.start.pics.contains_key(&k) { let _ = self.ask.send(Ask::Icon(k.clone())); self.start.pics.insert(k, None); } }
        }
        // Of a long line the end is what matters while typing.
        let mut line = self.start.query.clone();
        while self.g.measure(&line, 15., false) > w - 110. { line.remove(0); }
        let tw = if line.is_empty() { 0. } else { self.g.measure(&line, 15., false) };
        if let Some(c) = &self.caret { c.SetOffset(Vector3 { X: 54. + tw, Y: 29., Z: 0. })? }

        let (l, hot, s, ask) = (self.look, self.hot, &self.start, self.cfg.ask_name.clone());
        let mut hits = vec![];
        let me = &mut self.stage.as_mut().unwrap().0[START];
        me.panel.paint(&self.g, w, h, |p| {
            p.fill(rect(16., 16., w - 32., 46.), 14., l.soft);
            p.fill(rect(28., 59., w - 56., 2.), 1., l.accent);
            p.icon('\u{E721}', rect(24., 16., 28., 46.), 16., l.dim);
            if line.is_empty() { p.text("Search apps and settings, or type a sum", rect(58., 16., w - 90., 46.), 15., false, l.dim, Align::Left) }
            else { p.text(&line, rect(54., 16., w - 90., 46.), 15., false, l.fg, Align::Left) }
            let title = if grid { if s.used.is_empty() { "All apps" } else { "Most used first" } } else { "Results" };
            p.text(title, rect(20., 70., 200., 24.), 12., true, l.dim, Align::Left);
            if s.apps.is_empty() && grid { p.text("Reading your apps…", rect(16., TOP, w - 32., 200.), 14., false, l.dim, Align::Center) }
            let pic = |f: Found, r: Rect| match f {
                Found::App(i) => match s.pics.get(&s.apps[i].open()) {
                    Some(Some(b)) => p.image(b, r),
                    _ => p.fill(r, r.w * 0.25, l.soft),
                },
                Found::Page(_) => p.icon('\u{E713}', r, r.w * 0.8, l.fg),
                Found::Sum(_) => p.icon('\u{E8EF}', r, r.w * 0.8, l.fg),
                Found::Web => p.icon('\u{E774}', r, r.w * 0.8, l.fg),
                Found::Ask => p.icon('\u{E99A}', r, r.w * 0.8, l.fg),
                Found::Run => p.icon('\u{E756}', r, r.w * 0.8, l.fg),
            };
            for (i, f) in seen {
                let (c, k) = ((i - from) % cols, (i - from) / cols);
                if grid {
                    let cw = (w - 32.) / COLS as f32;
                    let r = rect(16. + c as f32 * cw + 3., TOP + k as f32 * 100. + 2., cw - 6., 96.);
                    if i == s.sel { p.fill(r, 14., l.soft2) }
                    pic(f, rect(r.x + r.w / 2. - 20., r.y + 11., 40., 40.));
                    if let Found::App(a) = f { p.para(&s.apps[a].name, rect(r.x + 3., r.y + 57., r.w - 6., 34.), 12., l.fg) }
                    hits.push((r, Act::Item(i)));
                } else {
                    let r = rect(16., TOP + k as f32 * 44., w - 32., 42.);
                    if i == s.sel { p.fill(r, 12., l.soft2) }
                    pic(f, rect(r.x + 10., r.y + 8., 26., 26.));
                    let (name, kind) = match f {
                        Found::App(a) => (s.apps[a].name.clone(), if s.apps[a].is_page() { "Control Panel" } else { "App" }),
                        Found::Page(a) => (find::PAGES[a].0.to_string(), "Settings"),
                        Found::Sum(v) => (format!("= {}", find::number(v)), "Enter copies"),
                        Found::Run => (s.run.as_deref().unwrap_or_default().rsplit('\\').next().unwrap_or_default().to_string(), "Command"),
                        Found::Ask => (format!("Ask {} “{}”", ask, s.query.trim()), "AI"),
                        Found::Web => (format!("Search the web for “{}”", s.query.trim()), "Web"),
                    };
                    p.text(&name, rect(r.x + 48., r.y, r.w - 160., r.h), 14., i == s.sel, l.fg, Align::Left);
                    p.text(kind, rect(r.right() - 110., r.y, 98., r.h), 12., false, l.dim, Align::Right);
                    hits.push((r, Act::Item(i)));
                }
            }
            let all = s.found.len().div_ceil(cols);
            if all > rows {
                let (th, y) = (296., TOP + 2.);
                let k = (th * rows as f32 / all as f32).max(24.);
                p.fill(rect(w - 10., y + (th - k) * s.top as f32 / (all - rows) as f32, 4., k), 2., l.soft2);
            }
            let y = h - 54.;
            p.text("Enter opens  ·  Esc closes  ·  right-click for more", rect(20., y, 320., 40.), 12., false, l.dim, Align::Left);
            for (k, (c, a)) in [('\u{E71D}', Act::WinStart), ('\u{E72E}', Act::Lock), ('\u{E7E8}', Act::Power)].into_iter().enumerate() {
                let r = rect(w - 16. - 136. + k as f32 * 48., y, 40., 40.);
                p.fill(r, 12., if hot == Some(a) { l.soft2 } else { l.soft });
                p.icon(c, r, 16., l.fg);
                hits.push((r, a));
            }
        })?;
        me.hits = hits;
        Ok(())
    }

    pub fn typed(&mut self, c: char) -> Result<()> {
        if self.open == Some(TRAY) { return self.quick_typed(c) }
        if self.open == Some(PILL) { return self.sky_typed(c) }
        if self.open != Some(START) { return Ok(()) }
        match c {
            '\r' => return self.run(self.start.sel, false),
            '\u{8}' => { self.start.query.pop(); }
            '\u{7f}' => { let q = self.start.query.trim_end(); let n = q.rfind(' ').map_or(0, |i| i + 1); self.start.query.truncate(n) }
            PASTE => { let room = 200usize.saturating_sub(self.start.query.chars().count()); self.start.query.extend(pasted().chars().take(room)) }
            c if c.is_control() => return Ok(()),
            c => if self.start.query.chars().count() < 200 { self.start.query.push(c) }
        }
        self.look_up();
        self.launcher()
    }
    pub fn key(&mut self, k: VIRTUAL_KEY) -> Result<()> {
        if self.open != Some(START) || self.start.found.is_empty() { return Ok(()) }
        let (cols, rows) = self.shape();
        let (n, s) = (self.start.found.len(), self.start.sel);
        let to = match k {
            VK_DOWN => if s + cols < n { s + cols } else if s / cols < (n - 1) / cols { n - 1 } else { s },
            VK_UP => s.checked_sub(cols).unwrap_or(s),
            VK_RIGHT if cols > 1 => (s + 1).min(n - 1),
            VK_LEFT if cols > 1 => s.saturating_sub(1),
            VK_NEXT => (s + cols * rows).min(n - 1),
            VK_PRIOR => s.saturating_sub(cols * rows),
            VK_HOME => 0,
            VK_END => n - 1,
            _ => return Ok(()),
        };
        self.start.sel = to;
        let row = to / cols;
        self.start.top = self.start.top.clamp((row + 1).saturating_sub(rows), row);
        self.launcher()
    }
    pub fn scroll(&mut self, d: i32) -> Result<()> {
        let (cols, rows) = self.shape();
        let most = self.start.found.len().div_ceil(cols).saturating_sub(rows);
        let to = (self.start.top as i32 - d).clamp(0, most as i32) as usize;
        if to == self.start.top { return Ok(()) }
        self.start.top = to;
        self.launcher()
    }

    pub fn run(&mut self, i: usize, admin: bool) -> Result<()> {
        let Some(f) = self.start.found.get(i).copied() else { return Ok(()) };
        // The keyboard goes to what is opened now, not back to where it was. If nothing takes it, it goes back after all.
        self.back = std::mem::take(&mut self.start.prev);
        match f {
            Found::App(a) => {
                let a = self.start.apps[a].clone();
                *self.start.used.entry(a.id.clone()).or_insert(0) += 1;
                apps::save_counts(&self.start.used);
                shell(if admin { w!("runas") } else { w!("open") }, &a.open());
            }
            Found::Page(p) => shell(w!("open"), find::PAGES[p].2),
            Found::Run => shell(if admin { w!("runas") } else { w!("open") }, self.start.run.as_deref().unwrap_or_default()),
            Found::Sum(v) => { let t = find::number(v); clip(&t); self.start.prev = std::mem::take(&mut self.back); self.say('\u{E8C8}', format!("{t} copied"), 4)? }
            Found::Web => shell(w!("open"), &self.cfg.search_url.replace("{}", &find::escape(self.start.query.trim()))),
            Found::Ask => shell(w!("open"), &ask_link(&self.cfg.ask_url, self.start.query.trim(), known("claude"))),
        }
        if self.back != 0 { unsafe { SetTimer(Some(self.input), T_BACK, 2500, None); } }
        self.close_panel()
    }
    pub fn give_back(&mut self) {
        let p = std::mem::take(&mut self.back);
        unsafe { if p != 0 && self.open.is_none() && GetForegroundWindow() == self.input { let _ = SetForegroundWindow(HWND(p as _)); } }
    }

    pub fn popup(&self, all: &[(i32, &str)]) -> Result<i32> {
        unsafe {
            let m = CreatePopupMenu()?;
            for (id, t) in all { let _ = AppendMenuW(m, if *id == 0 { MF_SEPARATOR } else { MF_STRING }, *id as usize, &HSTRING::from(*t)); }
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = SetForegroundWindow(self.input);
            let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON, p.x, p.y, None, self.input, None).0;
            let _ = DestroyMenu(m);
            Ok(id)
        }
    }
    pub fn item_menu(&mut self, i: usize) -> Result<()> {
        if self.start.found.get(i) == Some(&Found::Run) { return match self.popup(&[(1, "Open"), (2, "Run as administrator")])? { 1 => self.run(i, false), 2 => self.run(i, true), _ => Ok(()) } }
        let Some(Found::App(a)) = self.start.found.get(i).copied() else { return Ok(()) };
        let app = self.start.apps[a].clone();
        match self.popup(&[(1, "Open"), (2, "Run as administrator"), (0, ""), (3, "Pin to the bar")])? {
            1 => self.run(i, false),
            2 => self.run(i, true),
            3 => {
                let p = apps::pin(&app);
                if !self.cfg.pins.iter().any(|q| (!p.app_id.is_empty() && q.app_id == p.app_id) || q.open == p.open || (!p.exe.is_empty() && q.exe.eq_ignore_ascii_case(&p.exe))) { self.cfg.pins.push(p); config::save(&self.cfg) }
                self.windows(false)
            }
            _ => Ok(()),
        }
    }
    pub fn power(&mut self) -> Result<()> {
        let id = self.popup(&[(1, "Sleep"), (2, "Sign out"), (0, ""), (3, "Restart"), (4, "Shut down")])?;
        if id == 0 { return Ok(()) }
        self.close_panel()?;
        match id {
            _ if crate::STAGE => {}
            1 => unsafe { SetSuspendState(false, false, false); },
            n => { let _ = std::process::Command::new("shutdown.exe").args(match n { 2 => &["/l"][..], 3 => &["/r", "/t", "0"], _ => &["/s", "/t", "0"] }).creation_flags(0x0800_0000).spawn(); }
        }
        Ok(())
    }
    pub fn lock(&mut self) -> Result<()> { self.close_panel()?; if crate::STAGE { return Ok(()) } unsafe { LockWorkStation() } }
    pub fn windows_start(&mut self) -> Result<()> { self.close_panel()?; keys::press(&[(VK_LWIN, false), (VK_LWIN, true)]); Ok(()) }
}


#[cfg(test)]
mod tests {
    use super::*;
    fn apps() -> Vec<App> { ["Calculator", "Notepad", "OneNote", "Paint", "Visual Studio Code"].iter().map(|n| App { name: n.to_string(), id: n.to_string() }).collect() }
    #[test]
    fn often_used_first() {
        let used = HashMap::from([("Paint".to_string(), 3)]);
        assert_eq!(search("", &apps(), &used)[..2], [Found::App(3), Found::App(0)]);
    }
    #[test]
    fn words_sums_and_the_web() {
        let no = HashMap::new();
        assert_eq!(search("note", &apps(), &no)[..2], [Found::App(1), Found::App(2)]);
        assert_eq!(search("12*4", &apps(), &no), [Found::Sum(48.), Found::Web, Found::Ask]);
        assert_eq!(search("qqq", &apps(), &no), [Found::Web, Found::Ask]);
        assert_eq!(search("who sings this? ", &apps(), &no)[0], Found::Ask);
        // Many that fit: all are there, and the web is among those seen first.
        let many: Vec<App> = (0..30).map(|i| App { name: format!("Tool {i}"), id: i.to_string() }).collect();
        let f = search("tool", &many, &no);
        assert!(f.len() == 32 && f[LINES - 2] == Found::Web && f[LINES - 1] == Found::Ask);
    }
    #[test]
    fn questions_and_what_was_copied() {
        let u = "claude://claude.ai/new?q={}";
        assert_eq!(ask_link(u, "why is 1+1 = 2?", true), "claude://claude.ai/new?q=why%20is%201%2B1%20%3D%202%3F");
        assert_eq!(ask_link(u, "hi", false), "https://claude.ai/new?q=hi");
        assert_eq!(ask_link("https://example.com/?ask={}", "hi", true), "https://example.com/?ask=hi");
        assert_eq!((one_line("secret 12\r\n"), one_line("\r\na\tb\r\nc"), one_line("")), ("secret 12".into(), "a b  c".into(), String::new()));
    }
    /// Says only how much there is, not what.
    #[test]
    #[ignore]
    fn reads_what_was_copied() { println!("{} letters, Claude has an app: {}", pasted().chars().count(), known("claude")); assert!(!known("glassbar-no-such-thing")) }
}
