//! Open windows and the programs they belong to: names, icons, and what can be done with them.

use crate::config::Pin;
use std::collections::HashMap;
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_MOUSE};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Win { pub h: HWND, pub title: String, pub exe: String, pub app_id: String }

fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
fn title(h: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
fn exe_of(h: HWND) -> String { let mut pid = 0; unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); } path_of(pid) }
/// Where the program of a process lies; empty when Windows does not say.
pub fn path_of(pid: u32) -> String {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}
fn read_id(s: &IPropertyStore) -> String { unsafe { s.GetValue(&PKEY_AppUserModel_ID).map(|v| v.to_string()).unwrap_or_default() } }

/// Would a taskbar show it?
fn wanted(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() { return false }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW) { return false }
        if !ex.contains(WS_EX_APPWINDOW) && (ex.contains(WS_EX_NOACTIVATE) || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) { return false }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        cloaked == 0 && GetWindowTextLengthW(h) > 0 && !matches!(class(h).as_str(), "Progman" | "WorkerW")
    }
}

/// Who owns a window never changes, so it is only looked up once.
#[derive(Default)]
pub struct Owners(HashMap<isize, (String, String)>);

/// Front to back.
pub fn list(own: &mut Owners) -> Vec<Win> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL { (*(l.0 as *mut Vec<HWND>)).push(h); true.into() }
    let mut all: Vec<HWND> = vec![];
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)); }
    all.retain(|h| wanted(*h));
    own.0.retain(|k, _| all.iter().any(|h| h.0 as isize == *k));
    all.into_iter().filter_map(|h| {
        let (exe, app_id) = own.0.entry(h.0 as isize).or_insert_with(|| {
            // Our own file manager stands where the one of Windows does.
            if class(h) == "GlassbarFiles" { return (explorer(), String::new()) }
            let id = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(h) }.map(|s| read_id(&s)).unwrap_or_default();
            (exe_of(h), id)
        }).clone();
        // A frame whose app has not arrived yet tells nothing.
        if exe.is_empty() && app_id.is_empty() { own.0.remove(&(h.0 as isize)); return None }
        Some(Win { h, title: title(h), exe, app_id })
    }).filter(on_stage).collect()
}
#[cfg(not(feature = "stage"))]
fn on_stage(_: &Win) -> bool { true }
#[cfg(feature = "stage")]
fn on_stage(w: &Win) -> bool { crate::stage::get().only.iter().any(|t| w.title.starts_with(t.as_str())) }

pub fn belongs(p: &Pin, w: &Win) -> bool {
    if !p.app_id.is_empty() && !w.app_id.is_empty() { return p.app_id.eq_ignore_ascii_case(&w.app_id) }
    !p.exe.is_empty() && p.exe.eq_ignore_ascii_case(&w.exe) && !w.exe.to_ascii_lowercase().ends_with("applicationframehost.exe")
}

fn explorer() -> String { format!("{}\\explorer.exe", std::env::var("WINDIR").unwrap_or("C:\\Windows".into())) }
/// Is this the icon for folders?
pub fn is_folders(p: &Pin) -> bool { p.app_id == "Microsoft.Windows.Explorer" || p.exe.eq_ignore_ascii_case(&explorer()) }
fn stem(p: &str) -> String { std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }

/// Every process: its number, that of the one that started it, and the name of its file.
pub fn processes() -> Vec<(u32, u32, String)> {
    let mut out = vec![];
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(s, &mut e).is_ok();
        while more { out.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0)]))); more = Process32NextW(s, &mut e).is_ok(); }
        let _ = CloseHandle(s);
    }
    out
}
/// What a program calls itself, or else the name of its file.
pub fn called(path: &str) -> String {
    let own = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(path), None).and_then(|i| i.GetString(&PKEY_FileDescription)).map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }) };
    own.ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| stem(path))
}

/// What to show, and later start, for a window that no pin claims.
pub fn describe(w: &Win) -> Pin {
    unsafe {
        let take = |p: PWSTR| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s };
        if !w.app_id.is_empty() {
            let open = format!("shell:AppsFolder\\{}", w.app_id);
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(open.as_str()), None) {
                if let Ok(n) = i.GetDisplayName(SIGDN_NORMALDISPLAY) { return Pin { name: take(n), open, exe: w.exe.clone(), app_id: w.app_id.clone() } }
            }
        }
        Pin { name: called(&w.exe), open: w.exe.clone(), exe: w.exe.clone(), app_id: w.app_id.clone() }
    }
}

/// The programs pinned to the Windows taskbar, for the first start.
pub fn windows_pins() -> Vec<Pin> {
    let base = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut files: Vec<_> = std::fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))).collect();
    files.sort();
    files.iter().filter_map(|f| unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(f.as_os_str()), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        let _ = l.GetPath(&mut b, std::ptr::null_mut(), 0);
        let mut exe = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
        let app_id = l.cast::<IPropertyStore>().map(|s| read_id(&s)).unwrap_or_default();
        let open = f.to_string_lossy().into_owned();
        let name = stem(&open);
        if exe.is_empty() && (name == "File Explorer" || app_id == "Microsoft.Windows.Explorer") {
            exe = format!("{}\\explorer.exe", std::env::var("WINDIR").unwrap_or("C:\\Windows".into()));
        }
        Some(Pin { name, open, exe, app_id })
    }).collect()
}

/// The program that a shortcut leads to; empty when it leads elsewhere.
pub fn target(lnk: &str) -> String {
    unsafe {
        let Ok(l) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return String::new() };
        if l.cast::<IPersistFile>().and_then(|f| f.Load(&HSTRING::from(lnk), STGM_READ)).is_err() { return String::new() }
        let mut b = [0u16; 1024];
        let _ = l.GetPath(&mut b, std::ptr::null_mut(), 0);
        String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])
    }
}

pub fn launch(p: &Pin) { crate::open::open(&p.open) }

/// The picture of a file or program as premultiplied BGRA pixels.
pub fn pixels(path: &str, size: i32) -> Option<(Vec<u8>, u32, u32)> { icon(&Pin { open: path.into(), ..Default::default() }, size) }
/// The icon as premultiplied BGRA pixels.
pub fn icon(p: &Pin, size: i32) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let get = |s: &str| -> Option<HBITMAP> {
            if s.is_empty() { return None }
            let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(s), None).ok()?;
            f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()
        };
        // The program itself first: a shortcut would carry the little arrow.
        let ends = |e: &str| p.exe.to_ascii_lowercase().ends_with(e);
        let direct = if ends("applicationframehost.exe") { None } else { get(&p.exe) };
        let bmp = if p.open.starts_with("shell:") { get(&p.open).or(direct) } else { direct.or_else(|| get(&p.open)) }?;
        read(bmp)
    }
}
/// The pixels of a picture that Windows has made. The picture itself is given back.
pub fn read(bmp: HBITMAP) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let mut i = BITMAP::default();
        GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut i as *mut _ as _));
        let (w, h) = (i.bmWidth, i.bmHeight.abs());
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let dc = GetDC(None);
        let n = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bmp.into());
        if n == 0 || w == 0 { return None }
        if px.chunks(4).all(|c| c[3] == 0) { px.chunks_mut(4).for_each(|c| c[3] = 255) }
        Some((px, w as u32, h as u32))
    }
}

/// Does Windows agree? For a moment there may be nobody in front.
fn come(h: HWND) -> bool { unsafe { SetForegroundWindow(h).as_bool() && { let f = GetForegroundWindow(); f == h || f.is_invalid() } } }
pub fn focus(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
        if come(h) { return }
        // Only whoever the last input was for may bring a window forward, and a key was for the window in front. An input of our
        // own changes that: a mouse that does not move.
        SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32);
        // Windows refuses this for programs that run as administrator, but lets us switch to them.
        if !come(h) { SwitchToThisWindow(h, true) }
    }
}
/// Does it stay in front of all others?
pub fn is_top(h: HWND) -> bool { WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32).contains(WS_EX_TOPMOST) }
/// Windows of programs that run as administrator refuse.
pub fn keep_top(h: HWND, on: bool) -> bool {
    if crate::STAGE { return true }
    unsafe { SetWindowPos(h, Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER) }.is_ok() && is_top(h) == on
}
pub fn minimize(h: HWND) { unsafe { let _ = ShowWindowAsync(h, SW_MINIMIZE); } }
pub fn close(h: HWND) { if crate::STAGE { return } unsafe { let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)); } }

/// How large a minimised window is when it comes back.
pub fn size_again(h: HWND) -> Option<(i32, i32)> {
    unsafe {
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut p).ok()?;
        let r = if p.flags.contains(WPF_RESTORETOMAXIMIZED) { let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut i); i.rcWork } else { p.rcNormalPosition };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w > 0 && h > 0).then_some((w, h))
    }
}

/// What can be seen of a window, without the invisible edges that are there to be grabbed.
pub fn place(h: HWND) -> Option<RECT> {
    unsafe {
        if IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() { return None }
        let mut r = RECT::default();
        DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).ok().map(|_| r)
    }
}

/// Has a game taken the screen for itself alone? Nothing can be shown over that without disturbing it.
pub fn exclusive() -> bool { unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN) }

/// Does the window in front cover this whole monitor, as a video or a game does?
pub fn fullscreen(screen: &RECT) -> bool {
    if crate::STAGE { return false }
    unsafe {
        let h = GetForegroundWindow();
        let mut r = RECT::default();
        if h.is_invalid() || GetWindowRect(h, &mut r).is_err() { return false }
        let covers = r.left <= screen.left && r.top <= screen.top && r.right >= screen.right && r.bottom >= screen.bottom;
        // What is full screen has taken its frame off. A maximised window keeps it, and so does one that merely fills
        // the screen: some programs never say that they are maximised.
        let framed = WINDOW_STYLE(GetWindowLongPtrW(h, GWL_STYLE) as u32).contains(WS_THICKFRAME);
        covers && !framed && !IsZoomed(h).as_bool() && IsWindowVisible(h).as_bool()
            && !matches!(class(h).as_str(), "Progman" | "WorkerW" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow" | "ForegroundStaging" | "MultitaskingViewFrame" | "GlassbarInput" | "GlassbarInputTest")
    }
}
