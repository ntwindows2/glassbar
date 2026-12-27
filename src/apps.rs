//! Every installed program, as the Start menu knows them. Reading them and their icons takes a while, so it has a thread.

use crate::config::{dir, Pin};
use crate::wins::pixels;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::SearchPathW;
use windows::Win32::System::Registry::*;
use std::sync::mpsc::{channel, Sender};
use windows::core::{Result, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub type Pixels = (Vec<u8>, u32, u32);
#[derive(Clone, Debug, PartialEq)]
pub struct App { pub name: String, pub id: String }
/// What comes before the path of a program that the Start menu does not know.
const FILE: &str = "file:";
/// And before that of a page of the Control Panel.
const PAGE: &str = "page:";
impl App {
    fn file(&self) -> Option<&str> { self.id.strip_prefix(FILE) }
    pub fn open(&self) -> String { match (self.file(), self.id.strip_prefix(PAGE)) { (Some(p), _) => p.into(), (_, Some(p)) => format!("shell:{p}"), _ => format!("shell:AppsFolder\\{}", self.id) } }
    pub fn is_page(&self) -> bool { self.id.starts_with(PAGE) }
    /// A program that just lies somewhere. It is found by its name, but not shown among all apps.
    pub fn loose(&self) -> bool { self.is_page() || self.file().is_some_and(|p| p.to_lowercase().ends_with(".exe")) }
}

fn bare(s: &str) -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }
fn known(id: &windows::core::GUID) -> Option<PathBuf> { unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(|p| PathBuf::from(take(p))) }
fn ends(p: &Path, all: &[&str]) -> bool { p.extension().is_some_and(|e| all.iter().any(|a| e.eq_ignore_ascii_case(a))) }
/// What only puts a program on the computer, or takes it away.
fn helper(p: &str) -> bool { let p = p.to_lowercase(); ["package cache", "unins", "setup", "install", "\\windows\\system32\\msiexec", "update.exe", "webview"].iter().any(|w| p.contains(w)) }
/// Shortcuts, and programs that need none, down to some folders deep.
fn lying(d: &Path, deep: u32, out: &mut Vec<App>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten().take(3000) {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) { if deep > 0 { lying(&p, deep - 1, out) } continue }
        if ends(&p, &["lnk", "url", "exe", "appref-ms"]) { let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned(); if !helper(&name) { out.push(App { name, id: format!("{FILE}{}", p.display()) }) } }
    }
}
/// Programs in the list of what is installed, by the file that their icon comes from.
fn installed(out: &mut Vec<App>) {
    unsafe {
        for (root, flag) in [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, KEY_WOW64_64KEY)] {
            let mut k = HKEY::default();
            if RegOpenKeyExW(root, windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall"), None, KEY_READ | flag, &mut k).is_err() { continue }
            for i in 0.. {
                let (mut b, mut n) = ([0u16; 256], 256);
                if RegEnumKeyExW(k, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break }
                let text = |what: windows::core::PCWSTR| { let mut t = [0u16; 1024]; let mut z = size_of_val(&t) as u32; RegGetValueW(k, windows::core::PCWSTR(b.as_ptr()), what, RRF_RT_REG_SZ, None, Some(t.as_mut_ptr() as _), Some(&mut z)).is_ok().then(|| String::from_utf16_lossy(&t[..(z as usize / 2).saturating_sub(1)])) };
                let (Some(name), Some(icon)) = (text(windows::core::w!("DisplayName")), text(windows::core::w!("DisplayIcon"))) else { continue };
                // "C:\\...\\program.exe",0
                let path = icon.trim().rsplit_once(',').filter(|x| x.1.trim().parse::<i32>().is_ok()).map_or(icon.trim(), |x| x.0).trim_matches('"');
                if path.to_lowercase().ends_with(".exe") && !helper(path) && Path::new(path).is_file() { out.push(App { name, id: format!("{FILE}{path}") }) }
            }
            let _ = RegCloseKey(k);
        }
    }
}
/// Adds what is not there yet, neither by its name nor by its file.
fn join(all: &mut Vec<App>, more: Vec<App>) {
    // "Microsoft Something" is often just "Something" there.
    let bare = |s: &str| { let b = bare(s); b.strip_prefix("microsoft").filter(|r| r.len() > 3).map(String::from).unwrap_or(b) };
    let mut names: HashSet<String> = all.iter().map(|a| bare(&a.name)).collect();
    let mut ids: HashSet<String> = all.iter().map(|a| a.id.to_lowercase()).collect();
    for a in more {
        // "Program 21.0.13 (x64)" is the "Program" of the Start menu.
        let whole = bare(&a.name);
        let short = bare(a.name.split(|c: char| c == '(' || c.is_ascii_digit()).next().unwrap_or_default());
        if whole.is_empty() || names.contains(&whole) || short.len() > 3 && names.contains(&short) || !ids.insert(a.id.to_lowercase()) { continue }
        names.insert(whole);
        all.push(a);
    }
}
/// A command such as "cmd", "regedit" or "services.msc": where it is, if there is one.
pub fn command(q: &str) -> Option<String> {
    let q = q.trim();
    if q.len() < 2 || q.contains(['\\', '/', ':', '"', '*', '?', '<', '>', '|', ' ']) { return None }
    let tries: Vec<String> = if q.contains('.') { vec![q.into()] } else { ["msc", "exe", "cpl"].iter().map(|e| format!("{q}.{e}")).collect() };
    if !["exe", "msc", "cpl", "bat", "cmd"].iter().any(|e| ends(Path::new(&tries[0]), &[e])) { return None }
    tries.iter().find_map(|t| unsafe {
        let mut b = [0u16; 1024];
        let n = SearchPathW(None, &HSTRING::from(t.as_str()), None, Some(&mut b), None) as usize;
        if n > 0 && n < b.len() { return Some(String::from_utf16_lossy(&b[..n])) }
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().find_map(|r| {
            let mut z = size_of_val(&b) as u32;
            let mut b = [0u16; 1024];
            RegGetValueW(*r, &HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{t}")), None, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut z)).is_ok().then(|| String::from_utf16_lossy(&b[..(z as usize / 2).saturating_sub(1)]).trim_matches('"').to_string()).filter(|p| Path::new(p).exists())
        })
    })
}

pub enum Ask { Apps, Icon(String) }
pub enum News { Apps(Vec<App>), Icon(String, Option<Pixels>) }

fn take(p: PWSTR) -> String { unsafe { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s } }

fn list(folder: &windows::core::GUID, how: SIGDN) -> Result<Vec<App>> {
    unsafe {
        let f: IShellItem = SHGetKnownFolderItem(folder, KF_FLAG_DEFAULT, None)?;
        let e: IEnumShellItems = f.BindToHandler(None, &BHID_EnumItems)?;
        let mut out = vec![];
        loop {
            let mut one = [None];
            let mut n = 0;
            if e.Next(&mut one, Some(&mut n)).is_err() || n == 0 { break }
            let Some(i) = one[0].take() else { break };
            if let (Ok(a), Ok(b)) = (i.GetDisplayName(SIGDN_NORMALDISPLAY), i.GetDisplayName(how)) { out.push(App { name: take(a), id: take(b) }) }
        }
        Ok(out)
    }
}
fn all() -> Result<Vec<App>> {
        let mut out = list(&FOLDERID_AppsFolder, SIGDN_PARENTRELATIVEPARSING)?;
        // Help files and web links of programs are in there too.
        out.retain(|a: &App| { let i = a.id.to_lowercase(); !a.name.is_empty() && !i.starts_with("http") && ![".chm", ".url", ".html", ".htm", ".txt", ".pdf"].iter().any(|e| i.ends_with(e)) });
        let mut more = vec![];
        for (id, deep) in [(&FOLDERID_Desktop, 2), (&FOLDERID_PublicDesktop, 1)] { if let Some(d) = known(id) { lying(&d, deep, &mut more) } }
        installed(&mut more);
        join(&mut out, more);
        out.extend(list(&FOLDERID_ControlPanelFolder, SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default().into_iter().filter(|a| !a.name.trim().is_empty() && a.id.starts_with("::")).map(|a| App { id: format!("{PAGE}{}", a.id), ..a }).filter(|a| unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(a.open()), None) }.is_ok()));
        #[cfg(feature = "stage")]
        out.retain(|a| !a.loose() && crate::stage::get().apps.contains(&a.name));
        out.sort_by_key(|a| a.name.to_lowercase());
        Ok(out)
}

pub fn start(hwnd: HWND, msg: u32) -> Sender<Ask> {
    let (tx, rx) = channel();
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        while let Ok(a) = rx.recv() {
            let n = match a { Ask::Apps => News::Apps(all().unwrap_or_default()), Ask::Icon(o) => { let p = pixels(&o, 64); News::Icon(o, p) } };
            let b = Box::into_raw(Box::new(n));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

/// A program from the list as something for the bar. The path of the program is what its windows are recognised by.
pub fn pin(a: &App) -> Pin {
    if let Some(p) = a.file() { return Pin { name: a.name.clone(), open: p.into(), exe: if a.loose() { p.into() } else { crate::wins::target(p) }, app_id: String::new() } }
    // System.Link.TargetParsingPath
    const TARGET: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2 };
    let exe = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(a.open()), None).and_then(|i| i.GetString(&TARGET)).map(take).unwrap_or_default() };
    Pin { name: a.name.clone(), open: a.open(), exe, app_id: a.id.clone() }
}

/// How often each program was started from here.
pub fn counts() -> HashMap<String, u32> { std::fs::read_to_string(dir().join("used.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() }
pub fn save_counts(c: &HashMap<String, u32>) { if let Ok(t) = serde_json::to_string(c) { let _ = std::fs::write(dir().join("used.json"), t); } }

#[cfg(test)]
mod tests {
    use super::*;
    fn a(n: &str, id: &str) -> App { App { name: n.into(), id: id.into() } }
    #[test]
    fn nothing_twice() {
        let mut l = vec![a("Google Chrome", "Chrome"), a("7-Zip File Manager", "7z")];
        join(&mut l, vec![a("google chrome", "file:C:\\x.lnk"), a("Google Chrome 21.5 (x64)", "file:C:\\c.exe"), a("A Game", "file:D:\\g.lnk"), a("A Game", "file:D:\\h.lnk"), a("Other", "file:d:\\G.lnk"), a("...", "file:e")]);
        assert_eq!(l.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Google Chrome", "7-Zip File Manager", "A Game"]);
        assert!(a("x", "file:C:\\x.EXE").loose() && !a("x", "file:C:\\x.lnk").loose() && !a("x", "y.exe").loose());
        assert_eq!((a("x", "file:C:\\x.lnk").open(), a("x", "y").open()), ("C:\\x.lnk".into(), "shell:AppsFolder\\y".into()));
    }
    #[test]
    fn commands() {
        assert!(command("cmd").is_some_and(|p| p.to_lowercase().ends_with("cmd.exe")) && command("services").is_some_and(|p| p.ends_with("services.msc")) && command("regedit").is_some());
        for q in ["", "c", "no-such-thing", "notes.txt", "..\\cmd", "a b"] { assert_eq!(command(q), None, "{q}") }
    }
    #[test]
    fn reads_what_is_here() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let t = std::time::Instant::now();
        let l = all().unwrap();
        println!("{} apps in {:?}; added:", l.len(), t.elapsed());
        for a in l.iter().filter(|a| a.file().is_some()) { println!("  {} = {}", a.name, a.open()) }
        // Each page of the Control Panel can be found again by what it would be opened with.
        let pages: Vec<&App> = l.iter().filter(|a| a.is_page()).collect();
        println!("{} pages", pages.len());
        for p in &pages { assert!(unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.open()), None) }.is_ok(), "{p:?}") }
        assert!(l.len() > 5 && pages.len() > 10 && pages.iter().any(|p| p.open().contains("1206F5F1-0569-412C-8FEC-3204630DFB70")));
    }
}
