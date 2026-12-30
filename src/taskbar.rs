//! Putting the Windows taskbar away, and always being able to bring it back.
//!
//! What it was like is written down before anything is touched. A second process waits for this one to end,
//! however that happens, and puts the taskbar back for as long as that note exists.

use crate::config::dir;
use crate::fall;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn note() -> PathBuf { dir().join("taskbar.note") }

/// Tests name a stand-in window here, so they never touch the real taskbar.
fn stand_in() -> Option<String> { std::env::var("GLASSBAR_TEST_CLASS").ok() }

pub fn testing() -> bool { stand_in().is_some() }
/// The class programs send their tray icons to.
pub fn host_class() -> &'static str { if testing() { "GlassbarTestTray" } else { "Shell_TrayWnd" } }
/// The taskbar that belongs to Explorer.
pub fn explorer() -> Option<HWND> { if testing() { None } else { bars().first().copied() } }
fn ours(h: HWND) -> bool { let mut p = 0; unsafe { GetWindowThreadProcessId(h, Some(&mut p)); } p == std::process::id() }

fn bars() -> Vec<HWND> {
    let names = match stand_in() { Some(n) => vec![n], None => vec!["Shell_TrayWnd".into(), "Shell_SecondaryTrayWnd".into()] };
    let mut out = vec![];
    for n in names {
        let mut h = HWND::default();
        while let Ok(x) = unsafe { FindWindowExW(None, Some(h), &HSTRING::from(n.as_str()), None) } { if !ours(x) { out.push(x) } h = x }
    }
    out
}
pub fn is_bar(h: HWND) -> bool {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    matches!(String::from_utf16_lossy(&b[..n]).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// These too go to the first taskbar there is, and have to reach Explorer.
fn appbar(m: u32, d: &mut APPBARDATA) -> usize { crate::tray::behind(|| unsafe { SHAppBarMessage(m, d) }) }
fn data() -> APPBARDATA { APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() } }
fn state() -> u32 { if stand_in().is_some() { 0 } else { appbar(ABM_GETSTATE, &mut data()) as u32 } }
fn set_state(s: u32) {
    if stand_in().is_some() { return }
    let mut d = data();
    d.hWnd = bars().first().copied().unwrap_or_default();
    d.lParam = LPARAM(s as isize);
    appbar(ABM_SETSTATE, &mut d);
}

/// Waits until there is a Windows taskbar.
pub fn awaited(most: Duration) -> bool {
    let t = Instant::now();
    while bars().is_empty() { if t.elapsed() > most { return false } std::thread::sleep(Duration::from_millis(20)) }
    true
}
/// Has Explorer finished building it? The mark for programs that show progress comes last. Until then nothing should stand beside it under the same name.
pub fn complete() -> bool {
    if testing() && std::env::var_os("GLASSBAR_TEST_LATE").is_none() { return true }
    bars().first().is_some_and(|h| !unsafe { GetPropW(*h, w!("TaskbandHWND")) }.is_invalid())
}

/// Returns false, and hides nothing, if the note could not be written.
pub fn hide() -> bool {
    // A bar that fell over may have hidden it already. How it was before that is what counts, but from now on it is ours.
    let (was, me) = (noted(0).unwrap_or_else(state), std::process::id());
    if noted(1) != Some(me) && std::fs::write(note(), format!("{was} {me}")).is_err() { return false }
    HIDDEN.store(true, Relaxed);
    set_state(ABS_AUTOHIDE);
    hide_again();
    true
}
/// Has Explorer brought its taskbar back? It does so on its own, now and then, and not always with an event.
pub fn is_showing() -> bool { bars().into_iter().any(|h| unsafe { IsWindowVisible(h) }.as_bool()) }
/// Explorer shows its taskbar now and then by itself.
pub fn hide_again() { for h in bars() { unsafe { let _ = ShowWindowAsync(h, SW_HIDE); } } }

/// Returns false if there is no taskbar to give back, because Explorer is not running.
pub fn restore() -> bool {
    HIDDEN.store(false, Relaxed);
    let b = bars();
    if b.is_empty() { return false }
    if let Some(s) = noted(0) { set_state(s) }
    for h in b { unsafe { let _ = ShowWindowAsync(h, SW_SHOWNA); } }
    let _ = std::fs::remove_file(note());
    true
}
/// Will the bar stand in for the taskbar again after the next sign-in?
fn stays() -> bool { crate::boot::on() && crate::config::load().is_some_and(|c| c.replace) }
/// Is Windows ending everything?
fn ending() -> bool { unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 || testing() && std::env::var_os("GLASSBAR_TEST_ENDING").is_some() } }
/// Windows is about to end everything. If the bar will be back after the next sign-in, the taskbar is not given back but stays on
/// "hide automatically". So it begins out of sight, and nobody sees it come and go; and should the bar not come after all, it is still
/// there at the edge of the screen.
pub fn part() { if left_hidden() && !stays() { restore(); } }

/// This is what Windows starts when somebody signs in. The bar is sent on its way first. While it gets ready, this looks after
/// Explorer, which builds its taskbar at the same time and shows it more than once: it was out of sight the last time, and is to stay so.
pub fn first_seconds() {
    let begun = Instant::now();
    spawn(&["--free", crate::boot::SIGN_IN]);
    if !left_hidden() || !stays() { return }
    let (mut there, mut ours, mut asked, mut seen, mut last) = (None, None, None::<Instant>, Duration::ZERO, begun);
    while begun.elapsed() < Duration::from_secs(12) && left_hidden() {
        let now = Instant::now();
        for h in bars() {
            there.get_or_insert((begun.elapsed(), h.0 as isize));
            unsafe {
                if !IsWindowVisible(h).as_bool() { continue }
                let mut r = RECT::default();
                if GetWindowRect(h, &mut r).is_ok() && r.bottom - r.top > 4 && r.top < GetSystemMetrics(SM_CYSCREEN) - 4 { seen += now - last }
                // Explorer has much to do now and answers late; asking again and again would only make it later.
                if asked.is_none_or(|t| now - t > Duration::from_millis(40)) { let _ = ShowWindowAsync(h, SW_HIDE); asked = Some(now) }
            }
        }
        if ours.is_none() && unsafe { FindWindowW(w!("GlassbarDraw"), None) }.is_ok_and(|h| unsafe { IsWindowVisible(h) }.as_bool()) { ours = Some(begun.elapsed()) }
        last = now;
        std::thread::sleep(Duration::from_millis(8));
    }
    // The bar has not come. Then nothing may be missing.
    if left_hidden() && !crate::running() { restore(); }
    // Nobody can look at these seconds in any other way.
    let since = there.and_then(|t| late(HWND(t.1 as _))).unwrap_or_default();
    let at = |d: Option<Duration>| d.map_or("not".into(), |d| format!("{:.2} s", (since + d).as_secs_f32()));
    let _ = std::fs::write(dir().join("signin.txt"), format!("After the start of Explorer:\r\n{} this program\r\n{} the Windows taskbar was there\r\n{} the glass bar was there\r\nThe Windows taskbar could be seen for {:.2} s.\r\n", at(Some(Duration::ZERO)), at(there.map(|t| t.0)), at(ours), seen.as_secs_f32()));
}
/// How long after the program of this window this one was started.
fn late(h: HWND) -> Option<Duration> {
    unsafe {
        let born = |p: HANDLE| { let mut t = [FILETIME::default(); 4]; let [a, b, c, d] = &mut t; GetProcessTimes(p, a, b, c, d).ok()?; Some((t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64) };
        let mut id = 0;
        GetWindowThreadProcessId(h, Some(&mut id));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let t = born(p);
        let _ = CloseHandle(p);
        Some(Duration::from_nanos(born(GetCurrentProcess())?.saturating_sub(t?) * 100))
    }
}
/// How the taskbar was, and which bar has hidden it.
fn noted(i: usize) -> Option<u32> { std::fs::read_to_string(note()).ok()?.split_whitespace().nth(i)?.parse().ok() }
pub fn left_hidden() -> bool { note().exists() }
/// The same without asking the disk, for the many events that come in.
pub fn left_hidden_here() -> bool { HIDDEN.load(Relaxed) }
static HIDDEN: AtomicBool = AtomicBool::new(false);

fn spawn(args: &[&str]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    std::process::Command::new(exe).args(args).creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0).spawn().is_ok()
}
/// A program that was started from a terminal ends together with it. So the bar starts itself once more by way of a helper
/// that is gone right after, and then it is nobody's child.
pub fn launch(args: &[String]) -> bool { spawn(&["--launch"].into_iter().chain(args.iter().map(String::as_str)).collect::<Vec<_>>()) }
pub fn launched(args: &[String]) { spawn(&["--free"].into_iter().chain(args.iter().map(String::as_str)).collect::<Vec<_>>()); }

/// Every bar has one guard, which outlives it: it brings the taskbar back, and the bar if that fell over. It is started by a
/// process that ends at once, so that ending the process tree of the bar does not reach it.
pub fn guarded() -> bool { static ON: OnceLock<bool> = OnceLock::new(); *ON.get_or_init(|| spawn(&["--guard-start", &std::process::id().to_string()])) }
pub fn guard_start(pid: &str) { spawn(&["--guard", pid]); }
pub fn guard(pid: u32) {
    let mut code = 0;
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) { WaitForSingleObject(p, INFINITE); let _ = GetExitCodeProcess(p, &mut code); }
    }
    let ours = noted(1).is_none_or(|p| p == pid);
    if ours { crate::gear::night_left() }
    // When Windows shuts down, programs end in all sorts of ways, and nothing should start any more.
    if fall::fell(code) && !ending() {
        crate::log(&format!("the bar ended with {code:#x}"));
        let wanted = crate::config::load().is_none_or(|c| c.restart) && unsafe { FindWindowW(class(), None) }.is_err();
        if wanted && !fall::note(crate::agents::now()) { crate::log("it fell too often, so it stays off") }
        else if wanted {
            let mut args = vec!["--free", "--fell"];
            if ours && left_hidden() { args.push("--replace"); restore(); }
            if spawn(&args) { return }
        }
    }
    // The bar will be back when somebody signs in again, and until then the taskbar stays as it is.
    if ending() && stays() { return }
    // Explorer may be down as well, so there is some patience here.
    for _ in 0..600 {
        // Another bar may have taken over by now, and then the taskbar is looked after by its guard.
        if !left_hidden() || noted(1).is_some_and(|p| p != pid) || restore() { return }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Reserves a strip at the bottom of the screen, so that maximised windows end above the bar.
pub struct Strip(HWND);
impl Strip {
    pub fn new(h: HWND, screen: RECT, height: i32) -> Strip {
        if stand_in().is_some() { return Strip(h) }
        let mut d = data();
        d.hWnd = h;
            appbar(ABM_NEW, &mut d);
            d.uEdge = ABE_BOTTOM;
            d.rc = RECT { top: screen.bottom - height, ..screen };
            appbar(ABM_SETPOS, &mut d);
        Strip(h)
    }
}
impl Drop for Strip {
    fn drop(&mut self) { if stand_in().is_some() { return } let mut d = data(); d.hWnd = self.0; appbar(ABM_REMOVE, &mut d); }
}

/// A copy that is being tested goes by another name, so it can run next to the one in use and is never mistaken for it.
fn trial() -> bool { ["GLASSBAR_TEST", "GLASSBAR_TEST_CLASS", "GLASSBAR_TEST_TRAY"].iter().any(|v| std::env::var_os(v).is_some()) }
pub fn class() -> windows::core::PCWSTR { if trial() { w!("GlassbarInputTest") } else { w!("GlassbarInput") } }
pub fn only_one() -> windows::core::PCWSTR { if trial() { w!("Local\\GlassbarTest") } else { w!("Local\\Glassbar") } }
