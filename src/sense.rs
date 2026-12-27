//! Who listens and who watches: the programs that use the microphone or the camera right now. Windows keeps that for its own
//! settings page and tells when it changes, so nobody has to ask again and again.

use crate::bar::*;
use crate::gfx::*;
use crate::start::shell;
use crate::tell::{Hue, Kind, Mark, Msg};
use crate::wins;
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const HOME: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Use { /// The path of a program, or the family that an app belongs to.
    pub who: String, pub name: String, pub mic: bool, pub cam: bool }
impl Use {
    /// "camera and microphone"
    pub fn what(&self) -> &'static str { match (self.cam, self.mic) { (true, true) => "camera and microphone", (true, false) => "camera", _ => "microphone" } }
    pub fn sign(&self) -> char { if self.cam { '\u{E722}' } else { '\u{E720}' } }
}

fn keys(at: &str) -> Vec<String> {
    let (mut k, mut out) = (HKEY::default(), vec![]);
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(at), None, KEY_READ, &mut k).is_err() { return out }
        for i in 0.. {
            let (mut b, mut n) = ([0u16; 512], 512);
            if RegEnumKeyExW(k, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break }
            out.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = RegCloseKey(k);
    }
    out
}
fn time(at: &str, what: PCWSTR) -> Option<u64> {
    let (mut v, mut n) = (0u64, 8u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(at), what, RRF_RT_REG_QWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) }.is_ok().then_some(v)
}
/// All that began to use one of them and did not stop.
fn begun(home: &str) -> Vec<Use> {
    let mut out: Vec<Use> = vec![];
    for (what, cam) in [("microphone", false), ("webcam", true)] {
        let base = format!(r"{home}\{what}");
        let apps = keys(&base).into_iter().filter(|k| k != "NonPackaged").map(|k| (format!(r"{base}\{k}"), k));
        // A path cannot be the name of a key, so Windows writes it with other signs.
        let programs = keys(&format!(r"{base}\NonPackaged")).into_iter().map(|k| (format!(r"{base}\NonPackaged\{k}"), k.replace('#', "\\")));
        for (key, who) in apps.chain(programs) {
            if time(&key, w!("LastUsedTimeStart")).unwrap_or(0) == 0 || time(&key, w!("LastUsedTimeStop")) != Some(0) { continue }
            let i = out.iter().position(|u| u.who.eq_ignore_ascii_case(&who)).unwrap_or_else(|| { out.push(Use { who, ..Default::default() }); out.len() - 1 });
            if cam { out[i].cam = true } else { out[i].mic = true }
        }
    }
    out
}
fn family(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 256], 256);
        let r = GetPackageFamilyName(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        (r == ERROR_SUCCESS && n > 1).then(|| String::from_utf16_lossy(&b[..n as usize - 1]))
    }
}
/// A program that fell over never says that it has stopped. So only those count that still run.
fn alive(all: Vec<Use>) -> Vec<Use> {
    if all.is_empty() { return all }
    let list = wins::processes();
    all.into_iter().filter(|u| list.iter().any(|p| match u.who.rsplit_once('\\') {
        Some((_, file)) => p.2.eq_ignore_ascii_case(file) && { let w = wins::path_of(p.0); w.is_empty() || w.eq_ignore_ascii_case(&u.who) },
        None => family(p.0).is_some_and(|f| f.eq_ignore_ascii_case(&u.who)),
    })).collect()
}

/// Answers with a boxed list whenever it changes. The second part says that this was so before anybody looked.
pub fn start(hwnd: HWND, msg: u32) {
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // A test has a corner of its own, so it does not have to open a microphone.
        let home = std::env::var("GLASSBAR_TEST_SENSES").unwrap_or_else(|_| HOME.into());
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(home.as_str()), None, KEY_READ, &mut k).is_err() { return }
        let Ok(changed) = CreateEventW(None, false, false, None) else { return };
        let (mut last, mut asked, mut first): (Vec<Use>, bool, bool) = (vec![], false, true);
        loop {
            // Asked for before it is read, so nothing that happens in between is lost.
            if !asked && RegNotifyChangeKeyValue(k, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, Some(changed), true).is_err() { return }
            asked = true;
            let mut now = alive(begun(&home));
            for u in &mut now { if u.who.contains('\\') { u.name = last.iter().find(|l| l.who == u.who).map_or_else(|| wins::called(&u.who), |l| l.name.clone()) } }
            if now != last {
                last = now.clone();
                let b = Box::into_raw(Box::new((now, first)));
                if PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)).is_err() { drop(Box::from_raw(b)) }
            }
            first = false;
            // While one is in use, it is seen to now and then that the program still runs.
            if WaitForSingleObject(changed, if last.is_empty() { INFINITE } else { 4000 }).0 == 0 { asked = false; std::thread::sleep(Duration::from_millis(80)) }
        }
    });
}

/// Colours that mean the same everywhere: green for the camera, amber for the microphone.
pub fn colour(l: &Look, cam: bool) -> Rgba { if !cam { l.amber } else if l.fg.0 > 128 { (92, 208, 138, 1.) } else { (22, 130, 70, 1.) } }

impl Bar {
    pub fn senses(&self) -> &[Use] { if self.cfg.show_senses { &self.using } else { &[] } }
    pub fn senses_news(&mut self, (mut new, first): (Vec<Use>, bool)) -> Result<()> {
        // The name of an app is known to the launcher; its family is like "Microsoft.WindowsCamera_8wekyb3d8bbwe".
        for u in &mut new { if u.name.is_empty() {
            let id = u.who.to_lowercase() + "!";
            u.name = self.start.apps.iter().find(|a| a.id.to_lowercase().starts_with(&id)).map(|a| a.name.clone()).unwrap_or_else(|| u.who.split('_').next().unwrap_or_default().rsplit('.').next().unwrap_or_default().into());
        } }
        let old = std::mem::replace(&mut self.using, new.clone());
        self.face(TRAY)?;
        if self.open == Some(TRAY) { self.quick_again()? }
        // Some ask for it again and again, and nobody wants to be told every time. Nor in the middle of a film.
        let was = |u: &Use| old.iter().find(|o| o.who == u.who).cloned().unwrap_or_default();
        self.told_of.retain(|t| t.1.elapsed() < Duration::from_secs(600));
        for u in &new {
            let o = was(u);
            let fresh = Use { mic: u.mic && !o.mic, cam: u.cam && !o.cam, ..u.clone() };
            if first || !self.cfg.show_senses || self.full || !(fresh.mic || fresh.cam) || self.told_of.iter().any(|t| t.0 == fresh) { continue }
            self.told_of.push((fresh.clone(), Instant::now()));
            let what = fresh.what();
            self.speak(Msg::new(Kind::Sense, Mark::Icon(fresh.sign()), if fresh.cam { Hue::Green } else { Hue::Amber }, u.name.as_str(), format!("{}{} in use", what[..1].to_uppercase(), &what[1..]), 6000))?;
        }
        Ok(())
    }
    /// Go to the program that uses it, or to where Windows lets one forbid it.
    pub fn sense(&mut self, i: usize) -> Result<()> {
        let Some(u) = self.using.get(i).cloned() else { return Ok(()) };
        let id = u.who.to_lowercase() + "!";
        let h = self.items.iter().flat_map(|i| &i.wins).find(|w| w.exe.eq_ignore_ascii_case(&u.who) || w.app_id.to_lowercase().starts_with(&id)).map(|w| w.h);
        self.close_panel()?;
        match h { Some(h) => self.bring(h), None => shell(w!("open"), if u.cam { "ms-settings:privacy-webcam" } else { "ms-settings:privacy-microphone" }) }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(at: &str, from: u64, to: Option<u64>) { for (n, v) in [(w!("LastUsedTimeStart"), Some(from)), (w!("LastUsedTimeStop"), to)] { if let Some(v) = v { unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(at), n, REG_QWORD.0, Some(&v as *const _ as _), 8).ok().unwrap() } } } }
    /// In a corner of the registry of its own.
    #[test]
    fn begun_and_not_ended() {
        let home = r"Software\GlassbarTestSense";
        let me = std::env::current_exe().unwrap().display().to_string();
        let mine = me.replace('\\', "#");
        assert_eq!(begun(home), []);
        put(&format!(r"{home}\microphone\NonPackaged\{mine}"), 5, Some(0));
        put(&format!(r"{home}\webcam\NonPackaged\{mine}"), 5, Some(0));
        put(&format!(r"{home}\microphone\NonPackaged\C:#gone#gone.exe"), 5, Some(0));
        put(&format!(r"{home}\microphone\NonPackaged\C:#done#done.exe"), 5, Some(6));
        put(&format!(r"{home}\microphone\NonPackaged\C:#odd#odd.exe"), 5, None);
        put(&format!(r"{home}\webcam\Some.App_123abc"), 7, Some(0));
        let mut b = begun(home);
        b.sort_by(|a, b| a.who.cmp(&b.who));
        assert_eq!(b.iter().map(|u| (u.who.as_str(), u.what())).collect::<Vec<_>>(), [(r"C:\gone\gone.exe", "microphone"), (me.as_str(), "camera and microphone"), ("Some.App_123abc", "camera")]);
        // Only this program itself runs.
        assert_eq!(alive(b), [Use { who: me, name: String::new(), mic: true, cam: true }]);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\GlassbarTestSense")).ok().unwrap() }
    }
    #[test]
    fn reads_what_is_here() { let b = begun(HOME); println!("{} known to have used the microphone, in use now: {:?}", keys(&format!(r"{HOME}\microphone\NonPackaged")).len(), alive(b)) }
}
