//! Starting with Windows, in two ways that belong together.
//!
//! The list that Task Manager shows under "Startup apps" is where people look for it and can switch it off. But Windows takes
//! its time with that list, and until then its own taskbar would be there. So a task beside it starts the bar in the very
//! moment of signing in. Whoever comes second sees that the bar is there and leaves; and neither starts anything when the
//! entry in the list is gone or switched off.

use windows::core::{w, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::Variant::VARIANT;

const NAME: PCWSTR = w!("Glassbar");
/// Below this stand the list itself and what was switched off in Task Manager.
const HOME: &str = r"Software\Microsoft\Windows\CurrentVersion";
/// What the bar is told when Windows starts it. How it was used last, it remembers by itself.
pub const SIGN_IN: &str = "--signin";

fn run(home: &str) -> HSTRING { format!(r"{home}\Run").into() }
fn approved(home: &str) -> HSTRING { format!(r"{home}\Explorer\StartupApproved\Run").into() }
fn exe() -> Option<String> { Some(std::env::current_exe().ok()?.display().to_string()) }
fn command() -> Option<String> { Some(format!("\"{}\" {SIGN_IN}", exe()?)) }

/// What stands in the list under our name.
fn entry(home: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &run(home), NAME, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}
/// The program that an entry starts.
fn program(entry: &str) -> &str { match entry.strip_prefix('"') { Some(r) => r.split('"').next().unwrap_or_default(), None => entry.split(" --").next().unwrap_or_default() } }

fn is_on(home: &str) -> bool {
    // An entry of a copy that lies somewhere else is not ours.
    if !entry(home).zip(exe()).is_some_and(|(e, x)| program(&e).eq_ignore_ascii_case(&x)) { return false }
    let mut a = [0u8; 12];
    let mut n = 12;
    let known = unsafe { RegGetValueW(HKEY_CURRENT_USER, &approved(home), NAME, RRF_RT_REG_BINARY, None, Some(a.as_mut_ptr() as _), Some(&mut n)) }.is_ok();
    // An odd number there means that it was switched off in Task Manager.
    !(known && a[0] & 1 == 1)
}
fn write(home: &str) -> bool {
    let Some(c) = command() else { return false };
    let t: Vec<u16> = c.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &run(home), NAME, REG_SZ.0, Some(t.as_ptr() as _), t.len() as u32 * 2).is_ok() }
}
fn set_in(home: &str, on: bool) -> bool {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &approved(home), NAME);
        if on { return write(home) }
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &run(home), NAME);
        !is_on(home)
    }
}
/// An entry of an older version, or of a program that has been moved here since, is brought up to date.
fn mend(home: &str) {
    let Some(e) = entry(home) else { return };
    let gone = !std::path::Path::new(program(&e)).exists();
    if (gone || is_on(home)) && Some(&e) != command().as_ref() { write(home); }
}

/// A test copy has a corner of its own, so it never changes what really starts.
fn trial() -> bool { std::env::var_os("GLASSBAR_TEST").is_some() || crate::taskbar::testing() }
fn home() -> &'static str { if trial() { r"Software\GlassbarTrial" } else { HOME } }
pub fn on() -> bool { is_on(home()) }
/// Returns whether it could be done.
pub fn set(on: bool) -> bool {
    let done = set_in(home(), on);
    // The task makes it quicker; it also works without. Asking Windows for it takes a moment, so nobody waits for that.
    let on = on && done;
    std::thread::spawn(move || if let Err(e) = task(on) { crate::log(&format!("quick start: {e:?}")) });
    done
}
/// The same as switching it off, for a program that ends right after.
pub fn undo() { set_in(home(), false); let _ = task(false); }
/// Once, after every start.
pub fn tidy() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(if trial() { 1 } else { 6 }));
        mend(home());
        if on() && !quick() { if let Err(e) = task(true) { crate::log(&format!("quick start: {e:?}")) } }
    });
}

// ---------- the task ----------

fn xml(s: &str) -> String { s.chars().map(|c| match c { '&' => "&amp;".into(), '<' => "&lt;".into(), '>' => "&gt;".into(), '"' => "&quot;".into(), c => c.to_string() }).collect() }
/// Who is signed in, the way Windows writes it. A task for one person needs no administrator.
fn me() -> Option<String> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).ok()?;
        let (mut n, mut b) = (0, [0u64; 32]);
        let r = GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr() as _), size_of_val(&b) as u32, &mut n);
        let _ = CloseHandle(t);
        r.ok()?;
        let mut p = PWSTR::null();
        ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut p).ok()?;
        let s = p.to_string().ok();
        LocalFree(Some(HLOCAL(p.0 as _)));
        s
    }
}
/// Several people may use one computer, and each has a task of their own.
fn title() -> BSTR { format!("Glassbar{} for {}", if trial() { " trial" } else { "" }, std::env::var("USERNAME").unwrap_or_default()).into() }
/// `live`: the task of a test does not start by itself.
fn plan(exe: &str, who: &str, live: bool) -> String {
    let who = xml(who);
    format!(r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Author>Glassbar</Author><Description>Puts the glass taskbar in place as soon as you sign in. Belongs to "Start with Windows" in Glassbar.</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>{live}</Enabled><UserId>{who}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="me"><UserId>{who}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><AllowHardTerminate>false</AllowHardTerminate><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>5</Priority></Settings>
<Actions Context="me"><Exec><Command>{}</Command><Arguments>{SIGN_IN}</Arguments></Exec></Actions>
</Task>"#, xml(&format!("\"{exe}\"")))
}
fn folder() -> windows::core::Result<ITaskFolder> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let no = VARIANT::default();
        s.Connect(&no, &no, &no, &no)?;
        s.GetFolder(&BSTR::from("\\"))
    }
}
fn task(on: bool) -> windows::core::Result<()> {
    unsafe {
        let f = folder()?;
        if !on { let _ = f.DeleteTask(&title(), 0); return Ok(()) }
        let (Some(x), Some(who)) = (exe(), me()) else { return Ok(()) };
        let no = VARIANT::default();
        f.RegisterTask(&title(), &BSTR::from(plan(&x, &who, !trial())), TASK_CREATE_OR_UPDATE.0, &no, &no, TASK_LOGON_INTERACTIVE_TOKEN, &no).map(|_| ())
    }
}
/// Is the task there, and does it start this program? One that somebody has switched off by hand stays as it is.
fn quick() -> bool {
    unsafe {
        let Ok(t) = folder().and_then(|f| f.GetTask(&title())) else { return false };
        !t.Enabled().is_ok_and(|e| e.as_bool()) || t.Xml().is_ok_and(|x| exe().is_some_and(|e| x.to_string().contains(&xml(&e)) && x.to_string().contains(SIGN_IN)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// In a corner of the registry of its own, so the real list is never touched.
    #[test]
    fn on_off_and_switched_off_elsewhere() {
        let home = r"Software\GlassbarTest";
        let put = |t: &str| { let t: Vec<u16> = t.encode_utf16().chain([0]).collect(); unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &run(home), NAME, REG_SZ.0, Some(t.as_ptr() as _), t.len() as u32 * 2).ok().unwrap() } };
        assert!(!is_on(home));
        assert!(set_in(home, true) && is_on(home));
        assert_eq!(entry(home), command());
        assert!(entry(home).unwrap().ends_with("\" --signin"));
        let off = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &approved(home), NAME, REG_BINARY.0, Some(off.as_ptr() as _), 12).ok().unwrap() }
        assert!(!is_on(home));
        mend(home);
        assert!(!is_on(home)); // what somebody has switched off is not switched on by tidying up
        assert!(set_in(home, true) && is_on(home)); // choosing it here switches it on again
        assert!(set_in(home, false) && !is_on(home) && entry(home).is_none());
        // The way older versions wrote it.
        put(&format!("\"{}\" --replace", exe().unwrap()));
        assert!(is_on(home));
        mend(home);
        assert_eq!(entry(home), command());
        // A program that was moved takes its entry along; one of another copy that is still there is left alone.
        put(r#""C:\elsewhere\glassbar.exe" --signin"#);
        assert!(!is_on(home));
        mend(home);
        assert!(is_on(home));
        let other = format!("\"{}\\notepad.exe\"", std::env::var("WINDIR").unwrap());
        put(&other);
        mend(home);
        assert!(!is_on(home) && entry(home) == Some(other));
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\GlassbarTest")).ok().unwrap() }
    }
    #[test]
    fn what_an_entry_starts() {
        assert_eq!(program(r#""C:\My Bar\glassbar.exe" --signin"#), r"C:\My Bar\glassbar.exe");
        assert_eq!(program(r"C:\Bar\glassbar.exe --replace"), r"C:\Bar\glassbar.exe");
        assert_eq!(program(""), "");
    }
    #[test]
    fn the_plan_of_the_task() {
        let p = plan(r"C:\Tom & Ann\glassbar.exe", "S-1-5-21-1", true);
        assert!(p.contains(r"<Command>&quot;C:\Tom &amp; Ann\glassbar.exe&quot;</Command><Arguments>--signin</Arguments>"), "{p}");
        // Without a name it would be for everybody, which only an administrator may do; and by default it would be ended after three days.
        assert!(p.contains("<Enabled>true</Enabled><UserId>S-1-5-21-1</UserId></LogonTrigger>") && p.contains("<ExecutionTimeLimit>PT0S<"));
        assert!(me().is_some_and(|m| m.starts_with("S-1-")));
    }
    /// Asks Windows for a real task, one that does nothing by itself, and takes it away again.
    #[test]
    #[ignore]
    fn a_task_of_its_own() {
        unsafe { std::env::set_var("GLASSBAR_TEST", "1") }
        task(true).unwrap();
        assert!(quick());
        task(false).unwrap();
        assert!(!quick());
    }
}
