//! The file manager: a window of glass with folders, in a process of its own. Should it ever fall over, the bar stands.

pub mod disk;
mod draw;
pub mod edit;
pub mod hand;
pub mod pics;
pub mod sizes;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use view::{After, App, Ev, Keys, News};
use windows::core::{w, Result, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, GetMonitorInfoW, MonitorFromRect, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_NEWS: u32 = WM_APP + 1;
pub const WM_MOOD: u32 = WM_APP + 2;
/// The pill of the bar was clicked.
pub const WM_UNDO: u32 = WM_APP + 3;
/// Only for tests: a key together with others that are held, and a look at what is shown.
const WM_PRESS: u32 = WM_APP + 98;
const WM_STATE: u32 = WM_APP + 97;
const WM_CARRY: u32 = WM_APP + 96;
pub const CLASS: PCWSTR = w!("GlassbarFiles");
pub const APP_ID: &str = "Glassbar.Files";

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// What putting down here would do: copy, move, or nothing.
    pub static LAND: Cell<Option<bool>> = const { Cell::new(None) };
    /// What of the top line can be clicked, and which part of that makes the window large. The rest moves the window.
    pub static TOP: RefCell<(f32, Vec<crate::gfx::Rect>, crate::gfx::Rect)> = const { RefCell::new((1., vec![], crate::gfx::rect(0., 0., 0., 0.))) };
}
fn push(e: Ev) { QUEUE.with(|q| q.borrow_mut().push_back(e)) }
/// Deals with what has come in. While it is busy with one thing it does not begin with another.
fn drain() {
    APP.with(|a| {
        let Ok(mut a) = a.try_borrow_mut() else { return };
        let Some(a) = a.as_mut() else { return };
        while let Some(e) = QUEUE.with(|q| q.borrow_mut().pop_front()) { if let Err(e) = a.on(e) { crate::log(&format!("files: {e:?}")) } }
        if let Err(e) = a.flush() { crate::log(&format!("files: {e:?}")) }
    })
}
/// What takes over the pointer or asks something, and lets messages through meanwhile.
fn afterwards(h: HWND) {
    while let Some(x) = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().and_then(|a| a.after.pop_front()))) {
        unsafe {
            match x {
                After::Drag(v) => { let _ = ReleaseCapture(); hand::drag(h, &v); push(Ev::Dragged) }
                After::Menu(_) | After::Properties(_) | After::With(_) if crate::testing() => {}
                After::Menu(v) => { let mut p = POINT::default(); let _ = GetCursorPos(&mut p); if let Ok(Some(what)) = hand::windows_menu(h, &v, p) { push(Ev::Verb(what)) } }
                After::Properties(v) => { let _ = hand::verb(h, &v, windows::core::s!("properties")); }
                After::With(v) => { let _ = hand::verb(h, &v, windows::core::s!("openas")); }
                After::Min => { let _ = ShowWindow(h, SW_MINIMIZE); }
                After::Max => { let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
                After::Close => { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); }
            }
        }
        drain()
    }
}

fn held() -> Keys { let d = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0; Keys { ctrl: d(VK_CONTROL), shift: d(VK_SHIFT), alt: d(VK_MENU) } }
fn scale() -> f32 { TOP.with(|t| t.borrow().0) }

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let px = || ((lp.0 & 0xFFFF) as i16 as i32, (lp.0 >> 16 & 0xFFFF) as i16 as i32);
    let at = || { let (x, y) = px(); (x as f32 / scale(), y as f32 / scale()) };
    // The same for messages that count from the corner of the screen.
    let far = || { let (x, y) = px(); let mut p = POINT { x, y }; let _ = ScreenToClient(h, &mut p); (p.x as f32 / scale(), p.y as f32 / scale()) };
    if let Some(r) = hand::menu_message(m, wp, lp) { return r }
    match m {
        // The whole window is ours, also where others have a title.
        WM_NCCALCSIZE if wp.0 != 0 => {
            if IsZoomed(h).as_bool() {
                // A large window reaches over the edges of the screen by its frame.
                let r = &mut (*(lp.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                let d = GetDpiForWindow(h);
                let (x, y) = (GetSystemMetricsForDpi(SM_CXFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d), GetSystemMetricsForDpi(SM_CYFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d));
                (r.left, r.right, r.top, r.bottom) = (r.left + x, r.right - x, r.top + y, r.bottom - y);
            }
            return LRESULT(0)
        }
        WM_NCHITTEST => {
            let ((x, y), mut r) = (far(), RECT::default());
            let _ = GetClientRect(h, &mut r);
            let (w, b, e) = (r.right as f32 / scale(), r.bottom as f32 / scale(), 6.);
            if !IsZoomed(h).as_bool() {
                let hit = match (x < e, x >= w - e, y < e, y >= b - e) { (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT, (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT, (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT, (_, _, true, _) => HTTOP, (_, _, _, true) => HTBOTTOM, _ => 0 };
                if hit != 0 { return LRESULT(hit as isize) }
            }
            return LRESULT(TOP.with(|t| { let t = t.borrow(); if t.2.has(x, y) { HTMAXBUTTON } else if y < draw::TABS && !t.1.iter().any(|r| r.has(x, y)) { HTCAPTION } else { HTCLIENT } }) as isize)
        }
        WM_NCMOUSEMOVE => { let (x, y) = far(); push(Ev::Move(x, y)); let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 }); drain(); return DefWindowProcW(h, m, wp, lp) }
        WM_NCMOUSELEAVE => push(Ev::Leave),
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {}
        WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => { let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
        WM_MOUSEMOVE => { if !crate::testing() { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); } let (x, y) = at(); push(Ev::Move(x, y)) }
        WM_MOUSELEAVE => push(Ev::Leave),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { if !crate::testing() { SetCapture(h); } let (x, y) = at(); push(Ev::Down(x, y, Keys { ctrl: wp.0 & 8 != 0, shift: wp.0 & 4 != 0, alt: false }, m == WM_LBUTTONDBLCLK)) }
        WM_LBUTTONUP => { let (x, y) = at(); push(Ev::Up(x, y)); if !crate::testing() { let _ = ReleaseCapture(); } }
        WM_CAPTURECHANGED => push(Ev::Lost),
        WM_RBUTTONUP => { let (x, y) = at(); push(Ev::Right(x, y)) }
        WM_MBUTTONUP => { let (x, y) = at(); push(Ev::Middle(x, y)) }
        WM_XBUTTONUP => { push(Ev::Hop(wp.0 >> 16 & 1 == 1)); return LRESULT(1) }
        WM_MOUSEWHEEL => push(Ev::Wheel((wp.0 >> 16) as i16 as f32 / 120.)),
        WM_SETCURSOR if lp.0 as u32 & 0xFFFF == HTCLIENT => { let text = APP.with(|a| a.try_borrow().is_ok_and(|a| a.as_ref().is_some_and(|a| a.over_text))); if let Ok(c) = LoadCursorW(None, if text { IDC_IBEAM } else { IDC_ARROW }) { SetCursor(Some(c)); } return LRESULT(1) }
        WM_CHAR => if let Some(c) = char::from_u32(wp.0 as u32) { push(Ev::Char(c)) },
        WM_KEYDOWN => push(Ev::Key(VIRTUAL_KEY(wp.0 as u16), held())),
        // With Alt some keys are ours, and the others stay with Windows.
        WM_SYSKEYDOWN if matches!(VIRTUAL_KEY(wp.0 as u16), VK_LEFT | VK_RIGHT | VK_UP | VK_RETURN) || wp.0 == b'D' as usize => push(Ev::Key(VIRTUAL_KEY(wp.0 as u16), held())),
        WM_SYSCHAR if lp.0 >> 29 & 1 == 1 && wp.0 != 32 => {}
        WM_SYSCOMMAND if wp.0 & 0xFFF0 == SC_KEYMENU as usize && lp.0 != 32 => {}
        WM_SIZE => { if wp.0 as u32 != SIZE_MINIMIZED { let (x, y) = px(); push(Ev::Size(x, y, GetDpiForWindow(h) as f32 / 96.)) } }
        WM_DPICHANGED => { let r = *(lp.0 as *const RECT); let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); let mut c = RECT::default(); let _ = GetClientRect(h, &mut c); push(Ev::Size(c.right, c.bottom, (wp.0 & 0xFFFF) as f32 / 96.)) }
        WM_GETMINMAXINFO => { let s = GetDpiForWindow(h) as f32 / 96.; (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (520. * s) as i32, y: (340. * s) as i32 }; }
        WM_ACTIVATE => push(Ev::Focus(wp.0 & 0xFFFF != 0)),
        WM_TIMER => push(Ev::Timer(wp.0)),
        WM_NEWS => push(Ev::News(*Box::from_raw(lp.0 as *mut News))),
        WM_MOOD => push(Ev::News(News::Mood(*Box::from_raw(lp.0 as *mut Option<crate::wall::Mood>)))),
        WM_UNDO => push(Ev::Undo),
        WM_DEVICECHANGE => { push(Ev::Drives); return LRESULT(1) }
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => push(Ev::Look),
        WM_PRESS if crate::testing() => push(Ev::Key(VIRTUAL_KEY(wp.0 as u16), Keys { ctrl: lp.0 & 1 != 0, shift: lp.0 & 2 != 0, alt: lp.0 & 4 != 0 })),
        WM_STATE if crate::testing() => { drain(); APP.with(|a| if let Ok(a) = a.try_borrow() { if let Some(a) = a.as_ref() { let _ = std::fs::write(crate::config::dir().join("state.json"), a.state()); } }); return LRESULT(1) }
        // As if somebody carried these files over the window: 1 with Ctrl, 2 with Shift, 4 puts them down.
        WM_CARRY if crate::testing() => {
            let v: Vec<PathBuf> = std::fs::read_to_string(crate::config::dir().join("carry.txt")).unwrap_or_default().trim_start_matches('\u{FEFF}').lines().map(PathBuf::from).collect();
            let (x, y) = at();
            LAND.set(None);
            push(Ev::Over(v, x, y, Keys { ctrl: wp.0 & 1 != 0, shift: wp.0 & 2 != 0, alt: false }, wp.0 & 4 != 0));
            drain();
            return LRESULT(match LAND.get() { None => 0, Some(true) => 1, Some(false) => 2 })
        }
        WM_ERASEBKGND => return LRESULT(1),
        // What is being copied is finished first. Until then nobody sees the window any more.
        WM_CLOSE => {
            if APP.with(|a| a.try_borrow_mut().is_ok_and(|mut a| a.as_mut().is_some_and(|a| a.leave()))) { let _ = ShowWindow(h, SW_HIDE); } else { let _ = DestroyWindow(h); }
        }
        WM_DESTROY => { let _ = RevokeDragDrop(h); PostQuitMessage(0) }
        _ => return DefWindowProcW(h, m, wp, lp),
    }
    // While a window is moved, or a menu is open, the loop below does not come to it.
    drain();
    LRESULT(0)
}

struct Here(HWND);
impl hand::Ground for Here {
    fn over(&self, v: &[PathBuf], mut at: POINT, ctrl: bool, shift: bool, drop: bool) -> Option<bool> {
        unsafe { let _ = ScreenToClient(self.0, &mut at); }
        let (x, y) = (at.x as f32 / scale(), at.y as f32 / scale());
        LAND.set(None);
        push(Ev::Over(v.to_vec(), x, y, Keys { ctrl, shift, alt: false }, drop));
        drain();
        LAND.get()
    }
    fn left(&self) { push(Ev::OverLeft); drain() }
}

/// Where the window was last, if that can still be seen.
fn place(c: &view::Kept) -> (i32, i32, i32, i32) {
    unsafe {
        if crate::testing() { return if std::env::var_os("GLASSBAR_TEST_ASK").is_some() { (200, 120, 1120, 660) } else { (-30000, 100, 1120, 660) } }
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if let Some((x, y, w, h)) = c.at {
            // Beside one that is there already.
            let n = { let mut n = 0; let mut o = HWND::default(); while let Ok(x) = FindWindowExW(None, Some(o), CLASS, None) { n += 1; o = x } n % 6 * 30 };
            let r = RECT { left: x + n, top: y + n, right: x + n + w, bottom: y + n + 60 };
            if !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() { return (x + n, y + n, w, h) }
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let (r, s) = (i.rcWork, dx as f32 / 96.);
        let (w, h) = (((1120. * s) as i32).min((r.right - r.left) * 9 / 10), ((700. * s) as i32).min((r.bottom - r.top) * 9 / 10));
        (r.left + (r.right - r.left - w) / 2, r.top + (r.bottom - r.top - h) / 2, w, h)
    }
}

pub fn run(first: Option<String>) -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        OleInitialize(None)?;
        let _ = SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID));
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: CLASS, ..Default::default() });
        let kept = view::Kept::load();
        let (x, y, w, ht) = place(&kept);
        let quiet = if !crate::testing() { WS_EX_APPWINDOW } else if std::env::var_os("GLASSBAR_TEST_SEEN").is_some() { WS_EX_NOACTIVATE | WS_EX_APPWINDOW } else { WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW };
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | quiet, CLASS, w!("Files"), WS_OVERLAPPEDWINDOW, x, y, w, ht, None, None, Some(inst), None)?;
        let on = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let max = kept.max;
        let app = App::new(h, kept, first)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        // Now that everything is there, the frame can go.
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let mut c = RECT::default();
        let _ = GetClientRect(h, &mut c);
        push(Ev::Size(c.right, c.bottom, GetDpiForWindow(h) as f32 / 96.));
        drain();
        let t: IDropTarget = hand::Target { ground: Box::new(Here(h)), held: Default::default() }.into();
        let _ = RegisterDragDrop(h, &t);
        let _ = ShowWindow(h, if crate::testing() { SW_SHOWNOACTIVATE } else if max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        if !crate::testing() { crate::wins::focus(h) }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
            drain();
            afterwards(h);
        }
        APP.with(|a| a.borrow_mut().take());
        OleUninitialize();
        Ok(())
    }
}

/// Another window.
pub fn start(at: Option<&str>) {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(exe);
    c.arg("--files").args(at).current_dir(disk::home()).creation_flags(windows::Win32::System::Threading::DETACHED_PROCESS.0);
    // The click was made here, so only from here can the right to come to the front be handed on.
    if let Ok(p) = c.spawn() { unsafe { let _ = AllowSetForegroundWindow(p.id()); } }
}

/// What the bar is told: how far something is, or what was done.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Said { pub from: isize, pub part: Option<f32>, pub text: String, pub undo: bool }
pub const SAID: usize = 0x676C_6601;
fn tell_bar(h: HWND, work: Option<&(String, f32)>, note: Option<&(String, bool)>) {
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    let s = match (work, note) { (Some(w), _) => Said { from: h.0 as isize, part: Some(w.1), text: w.0.clone(), undo: false }, (_, Some(n)) => Said { from: h.0 as isize, part: None, text: n.0.clone(), undo: n.1 }, _ => Said { from: h.0 as isize, ..Default::default() } };
    let Ok(t) = serde_json::to_vec(&s) else { return };
    unsafe {
        let Ok(b) = FindWindowW(crate::taskbar::class(), None) else { return };
        let d = COPYDATASTRUCT { dwData: SAID, cbData: t.len() as u32, lpData: t.as_ptr() as _ };
        let mut r = 0;
        SendMessageTimeoutW(b, WM_COPYDATA, WPARAM(h.0 as usize), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 150, Some(&mut r));
    }
}
