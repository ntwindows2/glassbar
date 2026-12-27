//! Icons that programs keep in the notification area.
//!
//! Programs send them to whatever window of the class `Shell_TrayWnd` comes first. While the bar replaces the taskbar
//! it has such a window in front of Explorer's, reads each request, and passes it on unchanged. So Explorer stays up to
//! date, and takes over without a gap when the bar ends. Microsoft does not document how a request is laid out; the
//! ManagedShell project (Apache-2.0) does.

use crate::apps::Pixels;
use crate::taskbar;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Request { pub what: u32, pub hwnd: isize, pub id: u32, pub flags: u32, pub callback: u32, pub icon: isize, pub tip: String, pub state: u32, pub mask: u32, pub version: u32, pub guid: u128 }

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SET_VERSION: u32 = 4;
const F_MESSAGE: u32 = 1;
const F_ICON: u32 = 2;
const F_TIP: u32 = 4;
const F_STATE: u32 = 8;
const F_GUID: u32 = 0x20;

/// Reads one request. Anything at all may arrive here, so nothing about its length is taken for granted.
pub fn parse(b: &[u8]) -> Option<Request> {
    let n = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if n(0)? != 0x34753423 { return None }
    let d = 8; // signature and kind come first, then the data as a 32-bit program would lay it out
    // Handles travel as 32 bits and are sign-extended.
    let handle = |at| n(at).map(|v| v as i32 as isize);
    let mut r = Request { what: n(4)?, hwnd: handle(d + 4)?, id: n(d + 8)?, flags: n(d + 12)?, callback: n(d + 16)?, icon: handle(d + 20)?, ..Default::default() };
    if let Some(t) = b.get(d + 24..d + 280) {
        let u: Vec<u16> = t.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        r.tip = String::from_utf16_lossy(&u);
    }
    r.state = n(d + 280).unwrap_or(0);
    r.mask = n(d + 284).unwrap_or(0);
    r.version = n(d + 800).unwrap_or(0);
    if r.flags & F_GUID != 0 { r.guid = b.get(d + 936..d + 952).map(|x| u128::from_le_bytes(x.try_into().unwrap())).unwrap_or(0) }
    Some(r)
}

pub struct Icon { pub hwnd: isize, pub id: u32, pub guid: u128, pub callback: u32, pub version: u32, pub tip: String, pub hidden: bool, pub px: Option<Pixels>, pub bmp: Option<ID2D1Bitmap> }

/// Volume, network, battery and notifications of Windows itself: the bar has its own.
fn system(g: u128) -> bool {
    let d1 = (g & 0xFFFF_FFFF) as u32;
    (0x7820AE73..=0x7820AE76).contains(&d1) && (g >> 32) as u16 == 0x23E3
}

/// Bring the list up to date. Returns whether anything that can be seen has changed.
pub fn apply(list: &mut Vec<Icon>, r: Request, px: Option<Pixels>) -> bool {
    if system(r.guid) { return false }
    let at = list.iter().position(|i| if r.guid != 0 { i.guid == r.guid } else { i.hwnd == r.hwnd && i.id == r.id });
    match (r.what, at) {
        (DELETE, Some(i)) => { list.remove(i); true }
        (SET_VERSION, Some(i)) => { list[i].version = r.version; false }
        (ADD | MODIFY, _) => {
            // A change to an icon that is not known is news too: it was there before the bar.
            let new = at.is_none();
            let i = at.unwrap_or_else(|| { list.push(Icon { hwnd: r.hwnd, id: r.id, guid: r.guid, callback: 0, version: 0, tip: String::new(), hidden: false, px: None, bmp: None }); list.len() - 1 });
            let it = &mut list[i];
            // Who names its icon by GUID may leave the window out later.
            if r.hwnd != 0 { it.hwnd = r.hwnd; it.id = r.id }
            let mut seen = new;
            if r.flags & F_MESSAGE != 0 { it.callback = r.callback }
            if r.flags & F_TIP != 0 && it.tip != r.tip { it.tip = r.tip; seen = true }
            if r.flags & F_STATE != 0 && r.mask & 1 != 0 { let h = r.state & 1 != 0; seen |= h != it.hidden; it.hidden = h }
            if r.flags & F_ICON != 0 { if let Some(p) = px { it.px = Some(p); it.bmp = None; seen = true } }
            seen
        }
        _ => false,
    }
}

/// An icon as premultiplied BGRA pixels.
fn pixels(icon: HICON) -> Option<Pixels> {
    unsafe {
        const N: i32 = 32;
        let dc = CreateCompatibleDC(None);
        let draw = |how: DI_FLAGS| -> Option<Vec<u8>> {
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: N, biHeight: -N, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut p = std::ptr::null_mut();
            let b = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut p, None, 0).ok()?;
            let old = SelectObject(dc, b.into());
            let ok = DrawIconEx(dc, 0, 0, icon, N, N, 0, None, how).is_ok();
            let _ = GdiFlush();
            let v = ok.then(|| std::slice::from_raw_parts(p as *const u8, (N * N * 4) as usize).to_vec());
            SelectObject(dc, old);
            let _ = DeleteObject(b.into());
            v
        };
        let mut px = draw(DI_NORMAL);
        if let Some(p) = px.as_mut().filter(|p| p.chunks(4).all(|c| c[3] == 0)) {
            // An old icon without transparency of its own: its mask says where it is, in black.
            if let Some(m) = draw(DI_MASK) { for (c, k) in p.chunks_mut(4).zip(m.chunks(4)) { if k[0] == 0 { c[3] = 255 } else { c.fill(0) } } }
        }
        let _ = DeleteDC(dc);
        px.map(|p| (p, N as u32, N as u32))
    }
}

pub const LEFT: [u32; 3] = [WM_LBUTTONDOWN, WM_LBUTTONUP, 0x400];
pub const RIGHT: [u32; 3] = [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU];

/// What a program expects to hear about its icon: the two numbers that come with its message.
pub fn note(version: u32, id: u32, event: u32, x: i32, y: i32) -> (usize, isize) {
    let two = |a: u32, b: u32| (a & 0xFFFF) | (b << 16);
    if version >= 4 { (two(x as u32, y as u32) as usize, two(event, id) as i32 as isize) } else { (id as usize, event as isize) }
}
/// Tell the owner of an icon what was done to it, at a point of the screen.
pub fn tell(i: &Icon, events: &[u32], x: i32, y: i32) {
    unsafe {
        let h = HWND(i.hwnd as _);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // or its menu could not come to the front
        for e in events {
            // The third message of a click is only known to programs that asked for the newer behaviour.
            if (*e == 0x400 || *e == WM_CONTEXTMENU) && i.version < 3 { continue }
            let (w, l) = note(i.version, i.id, *e, x, y);
            let _ = PostMessageW(Some(h), i.callback, WPARAM(w), LPARAM(l));
        }
    }
}

static HOST: AtomicIsize = AtomicIsize::new(0);
static BAR: AtomicIsize = AtomicIsize::new(0);
static ASKED: AtomicU64 = AtomicU64::new(0);
/// Where the icons are on screen, for programs that open something next to theirs.
pub static PLACE: AtomicU64 = AtomicU64::new(0);

/// A test names its own process here, so that its clicks can never reach the icon of another program.
fn wanted(h: isize) -> bool {
    let Some(only) = std::env::var("GLASSBAR_TEST_TRAY").ok().and_then(|p| p.parse::<u32>().ok()) else { return true };
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(HWND(h as _), Some(&mut p)); }
    p == only
}
/// Tests set this to try the icons without replacing the taskbar or disturbing other programs.
pub fn trial() -> bool { std::env::var_os("GLASSBAR_TEST_TRAY").is_some() }
fn host() -> Option<HWND> { let h = HOST.load(Relaxed); (h != 0).then_some(HWND(h as _)) }

/// Runs something that needs Explorer's taskbar to be the first one.
pub fn behind<T>(f: impl FnOnce() -> T) -> T {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        if let Some(h) = host() { let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, flags); }
        let r = f();
        if let Some(h) = host() { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, flags); }
        r
    }
}
/// Explorer raises its own window now and then; whoever is in front gets the icons.
pub fn stay_in_front() {
    unsafe {
        let Some(h) = host() else { return };
        if FindWindowW(&HSTRING::from(taskbar::host_class()), None).ok() != Some(h) { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); lend(h) }
    }
}
/// Programs that show progress on their taskbar button look for this mark, and some do not survive its absence.
fn lend(h: HWND) {
    unsafe {
        let Some(t) = taskbar::explorer() else { return };
        let p = GetPropW(t, w!("TaskbandHWND"));
        if !p.is_invalid() { let _ = SetPropW(h, w!("TaskbandHWND"), Some(p)); }
    }
}
/// Ask all programs to send their icons again, as they do when Explorer has restarted.
pub fn ask() {
    if taskbar::testing() || trial() { return }
    ASKED.store(unsafe { GetTickCount64() }, Relaxed);
    unsafe { let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0)); }
}
/// Was this "the taskbar is new" our own doing?
pub fn asked_just_now() -> bool { unsafe { GetTickCount64() }.saturating_sub(ASKED.load(Relaxed)) < 2000 }

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pass = || {
        let Some(t) = taskbar::explorer() else { return LRESULT(0) };
        let mut r = 0usize;
        SendMessageTimeoutW(t, m, wp, lp, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut r));
        LRESULT(r as isize)
    };
    match m {
        WM_COPYDATA if lp.0 != 0 => {
            let c = &*(lp.0 as *const COPYDATASTRUCT);
            let b = if c.lpData.is_null() { &[][..] } else { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
            // Where is my icon? The answer is about the bar, not about Explorer.
            if c.dwData == 3 {
                let p = PLACE.load(Relaxed);
                return LRESULT(match b.get(4..8).map(|x| x[0]) { Some(1) => (p & 0xFFFF_FFFF) as u32 as isize, Some(2) => (p >> 32) as isize, _ => 0 });
            }
            if c.dwData == 1 {
                if let Some(r) = parse(b).filter(|r| wanted(r.hwnd)) {
                    // The picture is copied now, because its owner may throw it away as soon as this returns.
                    let px = if r.flags & F_ICON != 0 && r.icon != 0 { pixels(HICON(r.icon as _)) } else { None };
                    let b = Box::into_raw(Box::new((r, px)));
                    if PostMessageW(Some(HWND(BAR.load(Relaxed) as _)), crate::WM_TRAY, WPARAM(0), LPARAM(b as isize)).is_err() { drop(Box::from_raw(b)) }
                }
            }
            let r = pass();
            // In a test there is no Explorer behind, so the answer is ours.
            if taskbar::testing() { LRESULT(1) } else { r }
        }
        WM_CLOSE => { HOST.store(0, Relaxed); let _ = RemovePropW(h, w!("TaskbandHWND")); let _ = DestroyWindow(h); LRESULT(0) }
        WM_DESTROY => { if GetParent(h).is_err() { PostQuitMessage(0) } LRESULT(0) }
        // Everything else that programs ask of the taskbar goes to the real one.
        WM_COMMAND | WM_USER..=0xBFFF => pass(),
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

pub struct Tray;
impl Tray {
    pub fn start(bar: HWND) -> Tray {
        BAR.store(bar.0 as isize, Relaxed);
        std::thread::spawn(|| unsafe {
            let Ok(inst) = GetModuleHandleW(None) else { return };
            let name = HSTRING::from(taskbar::host_class());
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: windows::core::PCWSTR(name.as_ptr()), ..Default::default() });
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(DefWindowProcW_), hInstance: inst.into(), lpszClassName: w!("TrayNotifyWnd"), ..Default::default() });
            let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, &name, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else { return };
            // Programs look for the notification area inside.
            let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("TrayNotifyWnd"), None, WS_CHILD, 0, 0, 0, 0, Some(h), None, Some(inst.into()), None);
            // Programs with fewer rights may talk to the taskbar as well.
            let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
            lend(h);
            HOST.store(h.0 as isize, Relaxed);
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            ask();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
        });
        // It has to stand before anything else goes on, or what follows would meet it halfway.
        for _ in 0..100 { if host().is_some() { break } std::thread::sleep(Duration::from_millis(5)) }
        Tray
    }
}
impl Drop for Tray { fn drop(&mut self) { if let Some(h) = host() { unsafe { SendMessageW(h, WM_CLOSE, None, None); } } } }
#[allow(non_snake_case)]
unsafe extern "system" fn DefWindowProcW_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { DefWindowProcW(h, m, w, l) }

#[cfg(test)]
mod tests {
    use super::*;
    fn raw(what: u32, hwnd: u32, id: u32, flags: u32, tip: &str, guid: u128) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x34753423); put(4, what); put(12, hwnd); put(16, id); put(20, flags); put(24, 0x8001); put(808, 4);
        for (i, c) in tip.encode_utf16().enumerate() { b[32 + i * 2..34 + i * 2].copy_from_slice(&c.to_le_bytes()) }
        b[944..960].copy_from_slice(&guid.to_le_bytes());
        b
    }
    #[test]
    fn an_icon_comes_changes_and_goes() {
        let mut l = vec![];
        assert!(apply(&mut l, parse(&raw(ADD, 7, 1, F_MESSAGE | F_TIP, "Mail", 0)).unwrap(), None));
        assert_eq!((l.len(), l[0].tip.as_str(), l[0].callback), (1, "Mail", 0x8001));
        assert!(!apply(&mut l, parse(&raw(MODIFY, 7, 1, F_TIP, "Mail", 0)).unwrap(), None));
        assert!(apply(&mut l, parse(&raw(MODIFY, 7, 1, F_TIP, "Mail (3)", 0)).unwrap(), None));
        assert!(!apply(&mut l, parse(&raw(SET_VERSION, 7, 1, 0, "", 0)).unwrap(), None));
        assert_eq!((l[0].version, l[0].tip.as_str()), (4, "Mail (3)"));
        assert!(!apply(&mut l, parse(&raw(DELETE, 7, 2, 0, "", 0)).unwrap(), None));
        assert!(apply(&mut l, parse(&raw(DELETE, 7, 1, 0, "", 0)).unwrap(), None) && l.is_empty());
    }
    #[test]
    fn a_guid_keeps_its_window() {
        let mut l = vec![];
        apply(&mut l, parse(&raw(ADD, 7, 1, F_GUID, "", 99)).unwrap(), None);
        apply(&mut l, parse(&raw(MODIFY, 0, 0, F_GUID | F_TIP, "x", 99)).unwrap(), None);
        assert_eq!((l.len(), l[0].hwnd, l[0].tip.as_str()), (1, 7, "x"));
    }
    #[test]
    fn garbage_does_no_harm() {
        let b = raw(ADD, 7, 1, 0xFF, "Mail", 5);
        for n in 0..b.len() { let _ = parse(&b[..n]); }
        assert!(parse(&[0xFF; 2000]).is_none() && parse(&[]).is_none());
        assert_eq!(parse(&raw(ADD, 0xFFFF_FFFE, 1, 0, "", 0)).unwrap().hwnd, -2);
    }
    #[test]
    fn both_ways_to_report_a_click() {
        assert_eq!(note(0, 5, WM_LBUTTONUP, 10, 20), (5, WM_LBUTTONUP as isize));
        assert_eq!(note(4, 5, WM_CONTEXTMENU, 10, 20), (10 | 20 << 16, (WM_CONTEXTMENU | 5 << 16) as isize));
    }
}
