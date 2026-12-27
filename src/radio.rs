//! Wi-Fi and Bluetooth, on and off. Asking Windows takes a moment, so this has a thread of its own.

use std::sync::mpsc::{channel, Sender};
use windows::core::Result;
use windows::Devices::Radios::*;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Wi-Fi and Bluetooth: on, off, or `None` where the computer has none.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Radios { pub wifi: Option<bool>, pub blue: Option<bool>, pub refused: bool }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Wifi, Blue }
pub enum Ask { Look, Set(Kind, bool) }

fn find(k: RadioKind, all: &[Radio]) -> Option<&Radio> { all.iter().find(|r| r.Kind().is_ok_and(|x| x == k)) }
fn on(r: Option<&Radio>) -> Option<bool> { r.and_then(|r| r.State().ok()).map(|s| s == RadioState::On) }
fn list() -> Result<Vec<Radio>> { Ok(Radio::GetRadiosAsync()?.join()?.into_iter().collect()) }

pub fn start(hwnd: HWND, msg: u32) -> Sender<Ask> {
    let (tx, rx) = channel();
    let (back, hwnd) = (tx.clone(), hwnd.0 as isize);
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
        let mut all: Vec<Radio> = vec![];
        let _ = back.send(Ask::Look);
        while let Ok(a) = rx.recv() {
            // A stick can be plugged in at any time.
            if let Ok(now) = list() {
                if now.len() != all.len() {
                    for r in &now { let t = back.clone(); let _ = r.StateChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Ask::Look); Ok(()) })); }
                    all = now;
                }
            }
            // On the stage both are always on, whatever is real.
            #[cfg(feature = "stage")]
            { let b = Box::into_raw(Box::new(Radios { wifi: Some(true), blue: Some(true), refused: false })); let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }; continue }
            let mut refused = false;
            if let Ask::Set(k, to) = a {
                let r = find(if k == Kind::Wifi { RadioKind::WiFi } else { RadioKind::Bluetooth }, &all);
                refused = !r.is_some_and(|r| r.SetStateAsync(if to { RadioState::On } else { RadioState::Off }).and_then(|a| a.join()).is_ok_and(|s| s == RadioAccessStatus::Allowed));
            }
            let b = Box::into_raw(Box::new(Radios { wifi: on(find(RadioKind::WiFi, &all)), blue: on(find(RadioKind::Bluetooth, &all)), refused }));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Only sets what is already so: nobody's mouse or network may go away because of a test.
    #[test]
    fn windows_lets_us_switch() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        assert_eq!(Radio::RequestAccessAsync().unwrap().join().unwrap(), RadioAccessStatus::Allowed);
        for r in list().unwrap() {
            let s = r.State().unwrap();
            println!("{} kind {} state {}", r.Name().unwrap(), r.Kind().unwrap().0, s.0);
            if s == RadioState::On || s == RadioState::Off { assert_eq!(r.SetStateAsync(s).unwrap().join().unwrap(), RadioAccessStatus::Allowed); assert_eq!(r.State().unwrap(), s) }
        }
    }
}
