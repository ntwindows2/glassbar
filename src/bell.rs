//! The notifications that Windows keeps, to be read and dismissed in the bar.

use crate::apps::Pixels;
use crate::wins;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

#[derive(Clone)]
pub struct Note { pub id: u32, pub app: String, /// How Windows calls the program; empty when it cannot be opened.
    pub open: String, pub title: String, pub text: String, /// Seconds since 1970.
    pub at: i64, pub px: Option<Arc<Pixels>> }
pub enum Ask { Look, Drop(u32), Clear }
/// `None`: Windows does not let us read them.
pub type Notes = Option<Vec<Note>>;

/// Seconds since 1970 from the ticks since 1601 that Windows counts.
fn unix(t: i64) -> i64 { t / 10_000_000 - 11_644_473_600 }
/// The first line is the title, and the others are the text.
fn words(lines: Vec<String>) -> (String, String) {
    let mut l = lines.into_iter().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty());
    (l.next().unwrap_or_default(), l.collect::<Vec<_>>().join(" "))
}
type Icons = HashMap<String, (String, Option<Arc<Pixels>>)>;
fn read(n: &UserNotification, icons: &mut Icons) -> Result<Note> {
    let (app, id) = n.AppInfo().map(|a| (a.DisplayInfo().and_then(|d| d.DisplayName()).unwrap_or_default().to_string(), a.AppUserModelId().unwrap_or_default().to_string())).unwrap_or_default();
    let (open, px) = icons.entry(id.clone()).or_insert_with(|| {
        let open = format!("shell:AppsFolder\\{id}");
        // Parts of Windows send notifications without being a program that can be opened.
        if id.is_empty() || unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(open.as_str()), None) }.is_err() { return (String::new(), None) }
        let px = wins::pixels(&open, 64).map(Arc::new);
        (open, px)
    }).clone();
    let lines = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?).and_then(|b| b.GetTextElements()).map(|t| t.into_iter().filter_map(|t| t.Text().ok()).map(|t| t.to_string()).collect()).unwrap_or_default();
    let (title, text) = words(lines);
    Ok(Note { id: n.Id()?, app: if app.is_empty() { "Windows".into() } else { app }, open, title, text, at: unix(n.CreationTime()?.UniversalTime), px })
}
fn list(l: &UserNotificationListener, icons: &mut Icons) -> Result<Vec<Note>> {
    let mut all: Vec<Note> = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?.into_iter().filter_map(|n| read(&n, icons).ok()).collect();
    all.sort_by_key(|n| -n.at);
    Ok(all)
}

/// One after the other: Windows has a call for all at once, but refuses it to programs that were not installed as an app.
fn clear(l: &UserNotificationListener, which: impl Fn(&UserNotification) -> bool) -> Result<()> {
    for n in l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?.into_iter().filter(|n| which(n)) { if let Err(e) = n.Id().and_then(|id| l.RemoveNotification(id)) { crate::log(&format!("notification not removed: {e:?}")) } }
    Ok(())
}

pub fn start(hwnd: HWND, msg: u32) -> Sender<Ask> {
    let (tx, rx) = channel();
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let mut icons = Icons::new();
        while let Ok(a) = rx.recv() {
            let notes: Notes = UserNotificationListener::Current().ok().filter(|l| l.GetAccessStatus().is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed)).and_then(|l| {
                let _ = match a { Ask::Drop(id) => l.RemoveNotification(id), Ask::Clear => clear(&l, |_| true), Ask::Look => Ok(()) };
                list(&l, &mut icons).ok()
            });
            #[cfg(feature = "stage")]
            let notes: Notes = Some(crate::stage::notes());
            let b = Box::into_raw(Box::new(notes));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_and_words() {
        assert_eq!((unix(116_444_736_000_000_000), unix(116_444_736_600_000_000)), (0, 60));
        assert_eq!(words(vec![" ".into(), "Hello\r\nyou".into(), "one".into(), "two ".into()]), ("Hello you".into(), "one two".into()));
        assert_eq!(words(vec![]), (String::new(), String::new()));
    }
    /// Only reads.
    #[test]
    fn reads_what_is_here() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let l = UserNotificationListener::Current().unwrap();
        if l.GetAccessStatus().unwrap() != UserNotificationListenerAccessStatus::Allowed { return }
        let t = std::time::Instant::now();
        let n = list(&l, &mut Icons::new()).unwrap();
        println!("{} notifications in {:?}", n.len(), t.elapsed());
        for n in n { println!("{} | opens {} | icon {} | title {} text {}", n.app, !n.open.is_empty(), n.px.is_some(), n.title.len(), n.text.len()) }
    }
    /// Sends three of its own, without a pop-up, and clears only those.
    #[test]
    fn clears_all_of_them() {
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastTemplateType};
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let l = UserNotificationListener::Current().unwrap();
        if l.GetAccessStatus().unwrap() != UserNotificationListenerAccessStatus::Allowed { return }
        let id = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe";
        let by = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id)).unwrap();
        for k in 0..3 {
            let x = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText01).unwrap();
            x.GetElementsByTagName(&HSTRING::from("text")).unwrap().Item(0).unwrap().AppendChild(&x.CreateTextNode(&HSTRING::from(format!("Glassbar test {k}"))).unwrap()).unwrap();
            let t = ToastNotification::CreateToastNotification(&x).unwrap();
            t.SetSuppressPopup(true).unwrap();
            by.Show(&t).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        let count = || { let n = list(&l, &mut Icons::new()).unwrap(); (n.iter().filter(|n| n.title.starts_with("Glassbar test")).count(), n.iter().filter(|n| !n.title.starts_with("Glassbar test")).count()) };
        let before = count();
        clear(&l, |n| read(n, &mut Icons::new()).is_ok_and(|n| n.title.starts_with("Glassbar test"))).unwrap();
        println!("own and others: {before:?}, afterwards {:?}", count());
        assert_eq!((before.0, count()), (3, (0, before.1)));
    }
}
