//! Opening programs, pages and files the way the Windows taskbar does it: by asking Explorer.
//!
//! What Explorer opens belongs to nobody else. It also knows what was installed since the bar was started, which the bar itself,
//! like every running program, does not.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, BSTR, HSTRING, PCWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Since when something is on its way, and which window was in front then.
static AWAITED: Mutex<Option<(Instant, isize)>> = Mutex::new(None);
/// A new window has appeared. If it may be what was opened, this says which window was in front at that time.
pub fn arrived() -> Option<isize> { AWAITED.lock().ok()?.take().filter(|a| a.0.elapsed() < Duration::from_secs(8)).map(|a| a.1) }

pub fn open(what: &str) { open_in(what, None) }
/// `dir`: the folder in which a program begins.
pub fn open_in(what: &str, dir: Option<&std::path::Path>) {
    if crate::STAGE { return }
    if let Ok(mut a) = AWAITED.lock() { *a = Some((Instant::now(), unsafe { GetForegroundWindow() }.0 as isize)) }
    let (what, dir) = (what.to_string(), dir.map(|d| d.to_string_lossy().into_owned()));
    unsafe {
        // The click was made here, so only from here can the right to come to the front be handed on.
        let mut p = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut p));
        let _ = AllowSetForegroundWindow(p);
    }
    // Asking takes a moment, and nothing on the bar should wait for it.
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if by_explorer(&what, dir.as_deref()).is_err() { by_itself(w!("open"), &what, dir.as_deref()) }
    });
}
/// Windows itself starts what runs as administrator, so there is nobody to ask.
pub fn as_admin(what: &str) { if !crate::STAGE { by_itself(w!("runas"), what, None) } }

fn by_itself(verb: PCWSTR, what: &str, dir: Option<&str>) {
    let (what, dir) = (HSTRING::from(what), dir.map(HSTRING::from));
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, lpVerb: verb, lpFile: PCWSTR(what.as_ptr()), lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe { let _ = ShellExecuteExW(&mut i); }
}
/// The desktop is a window of Explorer like any other folder, and through it Explorer can be asked for things.
unsafe fn by_explorer(what: &str, dir: Option<&str>) -> Result<()> {
    let desk = GetShellWindow();
    if desk.is_invalid() || IsHungAppWindow(desk).as_bool() { return Err(E_FAIL.into()) }
    let (no, mut h) = (VARIANT::default(), 0);
    let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
    let desk = all.FindWindowSW(&VARIANT::from(0i32), &no, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
    let top: IShellBrowser = desk.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
    let ground: IDispatch = top.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
    let app: IShellDispatch2 = ground.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
    app.ShellExecute(&BSTR::from(what), &no, &dir.map_or(VARIANT::default(), |d| VARIANT::from(BSTR::from(d))), &VARIANT::from("open"), &VARIANT::from(SW_SHOWNORMAL.0))
}
