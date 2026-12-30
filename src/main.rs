//! Glassbar: a taskbar of glass islands for Windows 11.
//!
//!   glassbar             the way it was used last; the first time beside the Windows taskbar, where it changes nothing
//!   glassbar --replace   instead of the Windows taskbar, from now on and also after a restart
//!   glassbar --restore   bring the Windows taskbar back, whatever happened
//!   glassbar --quit      end the running bar
//!   glassbar --files     the file manager, with a folder behind it if there is one to begin with
#![windows_subsystem = "windows"]
#![cfg_attr(feature = "stage", allow(unreachable_code, unused))]

mod agents; mod ai; mod apps; mod bar; mod beat; mod bell; mod bend; mod boot; mod busy; mod cal; mod config; mod dusk; mod fall; mod files; mod find; mod flow; mod gear; mod gfx; mod gpu; mod hide; mod keys; mod level; mod open; mod order; mod quick; mod radio; mod sense; mod start; mod switch; mod sys; mod taskbar; mod tell; mod tray; mod wall; mod weather; mod wins;
#[cfg(feature = "stage")]
mod stage;

use bar::{Bar, Ev};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::core::{w, Result, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRACK: u32 = WM_APP + 1;
const WM_VOLUME: u32 = WM_APP + 2;
const WM_OUTSIDE: u32 = WM_APP + 3;
const WM_FRONT: u32 = WM_APP + 4;
pub const WM_TRAY: u32 = WM_APP + 5;
pub const WM_NEWS: u32 = WM_APP + 6;
pub const WM_WIN: u32 = WM_APP + 7;
pub const WM_SWITCH: u32 = WM_APP + 8;
pub const WM_RADIO: u32 = WM_APP + 9;
pub const WM_GEAR: u32 = WM_APP + 10;
pub const WM_WALL: u32 = WM_APP + 11;
pub const WM_AI: u32 = WM_APP + 12;
pub const WM_AGENTS: u32 = WM_APP + 13;
pub const WM_BELL: u32 = WM_APP + 14;
pub const WM_BEAT: u32 = WM_APP + 15;
pub const WM_WEATHER: u32 = WM_APP + 16;
const WM_DOWN: u32 = WM_APP + 17;
const WM_UP: u32 = WM_APP + 18;
pub const WM_CAME: u32 = WM_APP + 19;
pub const WM_HOGS: u32 = WM_APP + 20;
pub const WM_SENSE: u32 = WM_APP + 21;
pub const WM_TELL: u32 = WM_APP + 22;
pub const WM_NUMBER: u32 = WM_APP + 23;
pub const WM_LEVEL: u32 = WM_APP + 24;
#[cfg(feature = "stage")]
const WM_POINTER: u32 = WM_APP + 97;
/// Only a test sends this.
const WM_FALL: u32 = WM_APP + 99;

// A window procedure only writes down what happened. The loop below deals with it, one thing after the other.
thread_local! { static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) }; }
static INPUT: AtomicIsize = AtomicIsize::new(0);
static SCALE: AtomicU32 = AtomicU32::new(0);
static LIFT: AtomicI32 = AtomicI32::new(0);
static INSIDE: AtomicBool = AtomicBool::new(false);
static TESTING: AtomicBool = AtomicBool::new(false);
static M_TASKBAR: AtomicU32 = AtomicU32::new(0);
static M_SHELL: AtomicU32 = AtomicU32::new(0);

/// On the stage nothing real is touched: no taskbar, screen, sound, radio or program.
pub const STAGE: bool = cfg!(feature = "stage");
pub fn testing() -> bool { TESTING.load(Relaxed) }
fn push(e: Ev) { QUEUE.with(|q| q.borrow_mut().push_back(e)) }
fn input() -> HWND { HWND(INPUT.load(Relaxed) as _) }

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if h.0 as isize != INPUT.load(Relaxed) { return DefWindowProcW(h, m, wp, lp) }
    let at = || { let s = f32::from_bits(SCALE.load(Relaxed)); ((lp.0 & 0xFFFF) as i16 as f32 / s, ((lp.0 >> 16 & 0xFFFF) as i16 as i32 - LIFT.load(Relaxed)) as f32 / s) };
    // Sent messages do not wake the loop, so a posted one follows.
    let sent = |e| { push(e); let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0)); };
    match m {
        WM_MOUSEMOVE => {
            if !INSIDE.swap(true, Relaxed) && !TESTING.load(Relaxed) { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); }
            let (x, y) = at(); push(Ev::Move(x, y))
        }
        WM_MOUSELEAVE => { INSIDE.store(false, Relaxed); push(Ev::Leave) }
        WM_LBUTTONDOWN => { let (x, y) = at(); push(Ev::Down(x, y)) }
        WM_LBUTTONUP => { let (x, y) = at(); push(Ev::Up(x, y)) }
        WM_MBUTTONUP => { let (x, y) = at(); push(Ev::Middle(x, y)) }
        WM_RBUTTONUP => { let (x, y) = at(); push(Ev::Right(x, y)) }
        WM_MOUSEWHEEL => push(Ev::Wheel((wp.0 >> 16) as i16 as i32 / 120)),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => { if let Ok(c) = LoadCursorW(None, IDC_ARROW) { SetCursor(Some(c)); } return LRESULT(1) }
        WM_TIMER => push(Ev::Timer(wp.0)),
        WM_TRACK => push(Ev::Track(*Box::from_raw(lp.0 as *mut Option<sys::Track>))),
        WM_NEWS => push(Ev::News(*Box::from_raw(lp.0 as *mut apps::News))),
        WM_TRAY => { let (r, px) = *Box::from_raw(lp.0 as *mut (tray::Request, Option<apps::Pixels>)); push(Ev::Tray(r, px)) }
        WM_WIN => push(Ev::Win),
        // Any program can send this, so it is only read as words and a number.
        WM_COPYDATA => {
            let d = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
            if d.dwData != files::SAID || d.lpData.is_null() || d.cbData > 4096 { return LRESULT(0) }
            if let Ok(s) = serde_json::from_slice(std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize)) { sent(Ev::Files(s)) }
            return LRESULT(1)
        }
        WM_NUMBER => push(Ev::Number(wp.0, lp.0 != 0)),
        WM_LEVEL => push(Ev::Level(match wp.0 { 0 => Some(0), 1 => Some(1), 2 => Some(-1), _ => None }, lp.0 != 0)),
        WM_WALL => push(Ev::Mood(*Box::from_raw(lp.0 as *mut Option<wall::Mood>))),
        WM_AI => push(Ev::Ai(*Box::from_raw(lp.0 as *mut ai::Usage))),
        WM_AGENTS => push(Ev::Agents(*Box::from_raw(lp.0 as *mut Vec<agents::Agent>))),
        WM_BELL => push(Ev::Bell(*Box::from_raw(lp.0 as *mut bell::Notes))),
        WM_BEAT => push(Ev::Beat(wp.0 as u64)),
        WM_WEATHER => push(Ev::Weather(*Box::from_raw(lp.0 as *mut weather::News))),
        WM_DOWN => push(Ev::Minimised(HWND(lp.0 as _))),
        WM_UP => push(Ev::Restored(HWND(lp.0 as _))),
        WM_CAME => push(Ev::Came(HWND(lp.0 as _))),
        WM_HOGS => push(Ev::Hogs(*Box::from_raw(lp.0 as *mut Vec<busy::Hog>))),
        WM_SENSE => push(Ev::Senses(*Box::from_raw(lp.0 as *mut (Vec<sense::Use>, bool)))),
        WM_TELL => push(Ev::Tell(*Box::from_raw(lp.0 as *mut tell::News))),
        #[cfg(feature = "stage")]
        WM_POINTER => { let (x, y) = at(); push(Ev::Pointer(x, y, wp.0)) }
        WM_FALL if testing() => push(Ev::Fall(wp.0 == 1)),
        WM_GEAR => push(Ev::Gear(*Box::from_raw(lp.0 as *mut gear::News))),
        WM_RADIO => push(Ev::Radio(*Box::from_raw(lp.0 as *mut radio::Radios))),
        WM_SWITCH => if let Some(s) = keys::SAYS.get(wp.0) { push(Ev::Switch(*s)) },
        WM_CHAR => if let Some(c) = char::from_u32(wp.0 as u32) { push(Ev::Char(c)) },
        WM_KEYDOWN => push(Ev::Key(windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(wp.0 as u16))),
        WM_ACTIVATE => if wp.0 & 0xFFFF == 0 { sent(Ev::Inactive) },
        WM_VOLUME => push(Ev::Volume),
        WM_OUTSIDE | WM_HOTKEY => push(Ev::Outside),
        WM_FRONT => push(Ev::Foreground),
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
            let what = if m == WM_SETTINGCHANGE && lp.0 != 0 { windows::core::PCWSTR(lp.0 as _).to_string().unwrap_or_default() } else { String::new() };
            if m != WM_SETTINGCHANGE || what == "ImmersiveColorSet" { sent(Ev::Look) } else if wp.0 as u32 == SPI_SETWORKAREA.0 { sent(Ev::WorkArea) } else if wp.0 as u32 == SPI_SETDESKWALLPAPER.0 { sent(Ev::Wallpaper) }
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => sent(Ev::Screen),
        WM_CLOSE => sent(Ev::Quit),
        // Windows is about to end everything. Explorer is still there, and what it is told now it remembers for the next time.
        WM_ENDSESSION => if wp.0 != 0 { taskbar::part(); gear::night_left(); fall::end(0) },
        _ if m != 0 && m == M_TASKBAR.load(Relaxed) => if !tray::asked_just_now() { sent(Ev::NewTaskbar) },
        _ if m != 0 && m == M_SHELL.load(Relaxed) => if wp.0 == 0x8006 { sent(Ev::Flash(HWND(lp.0 as _))) },
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    LRESULT(0)
}

/// Runs only while a panel is open, to close it with a click anywhere else.
pub unsafe extern "system" fn outside(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        let p = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
        if WindowFromPoint(p) != input() { let _ = PostMessageW(Some(input()), WM_OUTSIDE, WPARAM(0), LPARAM(0)); }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn event(_: HWINEVENTHOOK, e: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != 0 || child != 0 { return }
    if e == EVENT_OBJECT_SHOW && taskbar::left_hidden_here() && taskbar::is_bar(h) { taskbar::hide_again() }
    // Buttons on headphones change the volume without a key, and then Windows still opens its little window.
    if matches!(e, EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED) && keys::LOUD.load(Relaxed) && sys::popup(h) {
        let _ = ShowWindowAsync(h, SW_HIDE);
        let _ = PostMessageW(Some(input()), WM_LEVEL, WPARAM(3), LPARAM(0));
    }
    if e == EVENT_SYSTEM_MINIMIZESTART || e == EVENT_SYSTEM_MINIMIZEEND { let _ = PostMessageW(Some(input()), if e == EVENT_SYSTEM_MINIMIZESTART { WM_DOWN } else { WM_UP }, WPARAM(0), LPARAM(h.0 as isize)); }
    if e == EVENT_SYSTEM_FOREGROUND { let _ = PostMessageW(Some(input()), WM_FRONT, WPARAM(0), LPARAM(0)); }
    // Many of these come at once; one look afterwards is enough.
    SetTimer(Some(input()), bar::T_WINS, 70, None);
}

/// What a start is to do.
#[derive(Debug, PartialEq)]
struct Plan { replace: bool, /// Somebody has just chosen this, so it is to stay that way.
    keep: bool }
/// `last`: that is how it was used last; `hidden`: a bar that runs now, and makes room for this one, stands in for the taskbar.
fn plan(args: &[String], last: bool, hidden: bool, fell: bool) -> Plan {
    let now = args.iter().any(|a| a == "--replace") || hidden;
    Plan { replace: now || last, keep: now && !last && !fell }
}
/// Is there a bar already?
pub fn running() -> bool { unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, taskbar::only_one()) }.is_ok_and(|h| { let _ = unsafe { CloseHandle(h) }; true }) }

fn run(replace: bool, fell: bool, keep: bool) -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        for name in [w!("GlassbarDraw"), taskbar::class()] { RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: name, ..Default::default() }); }
        let base = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        // One window shows everything and lets every click through; the other is as good as invisible and takes the clicks.
        let draw = CreateWindowExW(base | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT, w!("GlassbarDraw"), w!("Glassbar"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst), None)?;
        let inp = CreateWindowExW(base, taskbar::class(), w!("Glassbar input"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst), None)?;
        SetLayeredWindowAttributes(inp, COLORREF(0), 1, LWA_ALPHA)?;
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(draw, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
        INPUT.store(inp.0 as isize, Relaxed);
        SCALE.store(1f32.to_bits(), Relaxed);
        M_TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        M_SHELL.store(RegisterWindowMessageW(w!("SHELLHOOK")), Relaxed);

        // Before the taskbar is hidden, or its coming back right afterwards would go unnoticed.
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE), (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            SetWinEventHook(a, b, None, Some(event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        let mut bar = Bar::new(draw, inp, replace, WM_TRACK, WM_VOLUME)?;
        let _ = RegisterShellHookWindow(inp);
        if fell { let _ = bar.say('\u{E72C}', "Started again after a problem".into(), 10); }
        if keep { bar.keep(true)? }
        boot::tidy();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            while let Some(e) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
                SCALE.store(bar.scale().to_bits(), Relaxed); LIFT.store(bar.lift(), Relaxed);
                if let Err(e) = bar.on(e) { log(&format!("{e:?}")) }
            }
            SCALE.store(bar.scale().to_bits(), Relaxed); LIFT.store(bar.lift(), Relaxed);
        }
        bar.close();
        Ok(())
    }
}

pub fn log(s: &str) {
    use std::io::Write;
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config::dir().join("log.txt")) { let _ = writeln!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {s}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond); }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    TESTING.store(std::env::var_os("GLASSBAR_TEST").is_some(), Relaxed);
    match args.first().map(String::as_str) {
        Some("--files") => { if let Err(e) = files::run(args.get(1).cloned()) { log(&format!("files could not start: {e:?}")) } return }
        Some("--launch") => return taskbar::launched(&args[1..]),
        Some("--guard-start") => return taskbar::guard_start(args.get(1).map(String::as_str).unwrap_or("0")),
        Some("--guard") => return taskbar::guard(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)),
        Some("--restore") => {
            taskbar::restore();
            // Whoever needs this does not want it hidden again tomorrow.
            if let Some(mut c) = config::load().filter(|c| c.replace) { if c.boot_along { boot::undo(); } (c.replace, c.boot_along) = (false, false); config::save(&c) }
            return
        }
        Some("--quit") => { unsafe { if let Ok(h) = FindWindowW(taskbar::class(), None) { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } } return }
        _ => {}
    }
    let (free, fell) = (args.iter().any(|a| a == "--free"), args.iter().any(|a| a == "--fell"));
    let signin = args.iter().any(|a| a == boot::SIGN_IN);
    // Windows starts it in two ways, and one is enough. If it was switched off in the list, neither counts.
    if signin && (!boot::on() || running()) { return }
    if signin && !free && !testing() { return taskbar::first_seconds() }
    // A test wants to hold on to the process that it has started.
    if !free && !testing() && taskbar::launch(&args) { return }
    let args: Vec<String> = args.into_iter().filter(|a| a != "--free" && a != "--fell" && a != boot::SIGN_IN).collect();
    unsafe {
        let mut hidden = false;
        let Ok(one) = CreateMutexW(None, true, taskbar::only_one()) else { return };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if signin { return }
            // A bar is running already. This one is what was asked for last, and perhaps newer, so it takes its place.
            hidden = args.is_empty() && !fell && taskbar::left_hidden();
            if let Ok(h) = FindWindowW(taskbar::class(), None) { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); }
            if !matches!(WaitForSingleObject(one, 8000), WAIT_OBJECT_0 | WAIT_ABANDONED) { log("the running bar did not end"); return }
            // Time for its guard to see that it has ended, and to leave.
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        let p = plan(&args, config::load().is_some_and(|c| c.replace), hidden, fell);
        // At sign-in the bar can be earlier than Explorer, and then there is nothing yet that it could stand in for.
        if signin && !taskbar::awaited(std::time::Duration::from_secs(60)) { log("no Windows taskbar has come") }
        // The last run ended without giving the taskbar back, and so did its guard.
        if taskbar::left_hidden() && !p.replace { taskbar::restore(); }
        gear::night_left();
        fall::watch();
        taskbar::guarded();
        // First of all, so that at sign-in nobody sees it come and go.
        if signin && p.replace { taskbar::hide(); }
        if let Err(e) = run(p.replace, fell, p.keep) { log(&format!("could not start: {e:?}")) }
        if taskbar::left_hidden() { taskbar::restore(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_start_goes_on_as_it_was() {
        let p = |a: &str, last, hidden, fell| { let p = plan(&a.split_whitespace().map(String::from).collect::<Vec<_>>(), last, hidden, fell); (p.replace, p.keep) };
        assert_eq!(p("", false, false, false), (false, false)); // the very first time
        assert_eq!(p("", true, false, false), (true, false)); // it was the taskbar, and it is again
        assert_eq!(p("--replace", false, false, false), (true, true)); // chosen now, so it stays
        assert_eq!(p("--replace", true, false, false), (true, false)); // nothing new, so what somebody has switched off since stays off
        assert_eq!(p("", false, true, false), (true, true)); // takes over from an older bar that did not remember it
        assert_eq!(p("--replace", false, false, true), (true, false)); // up again after a fall: nobody has chosen anything
    }
}
