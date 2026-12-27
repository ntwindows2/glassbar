//! Starting with Windows, by way of the list that Task Manager shows under "Startup apps".

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Registry::*;

const NAME: PCWSTR = w!("Glassbar");
/// Below this stand the list itself and what was switched off in Task Manager.
const HOME: &str = r"Software\Microsoft\Windows\CurrentVersion";

fn run(home: &str) -> HSTRING { format!(r"{home}\Run").into() }
fn approved(home: &str) -> HSTRING { format!(r"{home}\Explorer\StartupApproved\Run").into() }
fn command(replace: bool) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"{}", exe.display(), if replace { " --replace" } else { "" }))
}

fn is_on(home: &str) -> bool {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, &run(home), NAME, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) }.is_err() { return false }
    let have = String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]).to_lowercase();
    // An entry of a copy that lies somewhere else is not ours.
    if !command(false).is_some_and(|c| have.starts_with(&c.to_lowercase())) { return false }
    let mut a = [0u8; 12];
    let mut n = 12;
    let known = unsafe { RegGetValueW(HKEY_CURRENT_USER, &approved(home), NAME, RRF_RT_REG_BINARY, None, Some(a.as_mut_ptr() as _), Some(&mut n)) }.is_ok();
    // An odd number there means that it was switched off in Task Manager.
    !(known && a[0] & 1 == 1)
}
fn set_in(home: &str, on: bool, replace: bool) -> bool {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &approved(home), NAME);
        if !on { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &run(home), NAME); return !is_on(home) }
        let Some(c) = command(replace) else { return false };
        let t: Vec<u16> = c.encode_utf16().chain([0]).collect();
        RegSetKeyValueW(HKEY_CURRENT_USER, &run(home), NAME, REG_SZ.0, Some(t.as_ptr() as _), t.len() as u32 * 2).is_ok()
    }
}
/// A test copy has a corner of its own, so it never changes what really starts.
fn home() -> &'static str { if std::env::var_os("GLASSBAR_TEST").is_some() || crate::taskbar::testing() { r"Software\GlassbarTrial" } else { HOME } }
pub fn on() -> bool { is_on(home()) }
/// Returns whether it could be done.
pub fn set(on: bool, replace: bool) -> bool { set_in(home(), on, replace) }

#[cfg(test)]
mod tests {
    use super::*;
    /// In a corner of the registry of its own, so the real list is never touched.
    #[test]
    fn on_off_and_switched_off_elsewhere() {
        let home = r"Software\GlassbarTest";
        let read = || { let mut b = [0u16; 1024]; let mut n = 2048; unsafe { RegGetValueW(HKEY_CURRENT_USER, &run(home), NAME, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)).ok().unwrap() }; String::from_utf16_lossy(&b[..n as usize / 2 - 1]) };
        assert!(!is_on(home));
        assert!(set_in(home, true, true) && is_on(home));
        assert!(read().starts_with('"') && read().ends_with("\" --replace"), "{}", read());
        assert!(set_in(home, true, false) && read().ends_with(".exe\""));
        let off = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &approved(home), NAME, REG_BINARY.0, Some(off.as_ptr() as _), 12).ok().unwrap() }
        assert!(!is_on(home));
        assert!(set_in(home, true, false) && is_on(home)); // choosing it here switches it on again
        assert!(set_in(home, false, false) && !is_on(home));
        let other: Vec<u16> = "\"C:\\elsewhere\\glassbar.exe\"\0".encode_utf16().collect();
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &run(home), NAME, REG_SZ.0, Some(other.as_ptr() as _), other.len() as u32 * 2).ok().unwrap() }
        assert!(!is_on(home));
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\GlassbarTest")).ok().unwrap() }
    }
}
