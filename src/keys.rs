//! The Windows key on its own opens the launcher. The hook has a thread to itself and does nothing slow, because
//! every key that is typed anywhere passes through it.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::mpsc::channel;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Marks the keys this program presses itself.
pub const OURS: usize = 0x474C_4153;

#[derive(Default)]
pub struct Tap { down: bool, used: bool }
impl Tap {
    /// `win`: is it the Windows key; `held`: does Windows think it is held already. Returns true when it was tapped alone.
    pub fn step(&mut self, win: bool, press: bool, held: bool) -> bool {
        if !win { if press { self.used = true } return false }
        if press {
            // Releases get lost behind the lock screen, so a press of a key that is not held starts anew.
            if !self.down || !held { *self = Tap { down: true, used: false } }
            return false
        }
        let alone = self.down && !self.used;
        self.down = false;
        alone
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Say { Next, Prev, Left, Right, Up, Down, Close, Take, Cancel }
pub const SAYS: [Say; 9] = [Say::Next, Say::Prev, Say::Left, Say::Right, Say::Up, Say::Down, Say::Close, Say::Take, Say::Cancel];

/// Follows Alt+Tab. A key whose press was kept from Windows has its release kept as well, or the other way round.
#[derive(Default)]
pub struct Tabs { pub on: bool, kept: Vec<u16> }
impl Tabs {
    /// Returns whether to keep the key from everybody else, and what it means.
    pub fn step(&mut self, key: VIRTUAL_KEY, press: bool, alt: bool, ctrl: bool, shift: bool) -> (bool, Option<Say>) {
        if !press {
            if let Some(i) = self.kept.iter().position(|k| *k == key.0) { self.kept.remove(i); return (true, None) }
            let done = self.on && matches!(key, VK_MENU | VK_LMENU | VK_RMENU);
            if done { self.on = false }
            return (false, done.then_some(Say::Take));
        }
        // With Ctrl it is AltGr, or the list of Windows that stays open.
        let say = match key {
            VK_TAB if alt && !ctrl => { self.on = true; if shift { Say::Prev } else { Say::Next } }
            _ if !self.on => return (false, None),
            // The release of Alt was never seen.
            _ if !alt && !matches!(key, VK_MENU | VK_LMENU | VK_RMENU) => { self.on = false; return (false, Some(Say::Cancel)) }
            VK_ESCAPE => { self.on = false; Say::Cancel }
            VK_LEFT => Say::Left, VK_RIGHT => Say::Right, VK_UP => Say::Up, VK_DOWN => Say::Down, VK_DELETE => Say::Close,
            _ => return (false, None),
        };
        if !self.kept.contains(&key.0) { self.kept.push(key.0) }
        (true, Some(say))
    }
}

/// Follows the Windows key with a digit. What means something to the bar is kept from Windows, press and release alike.
#[derive(Default)]
pub struct Digits { kept: Vec<u16> }
impl Digits {
    pub fn is(key: VIRTUAL_KEY) -> bool { (0x31..=0x39).contains(&key.0) }
    /// The letter for folders goes the same way. It stands far behind the last place on the bar.
    pub const FOLDERS: usize = 0x45 - 0x31;
    /// `win`: is the Windows key held; `other`: so is Ctrl or Alt, which is something else. Returns whether to keep it, and
    /// the place on the bar that is meant, counted from 0.
    pub fn step(&mut self, key: VIRTUAL_KEY, press: bool, win: bool, other: bool) -> (bool, Option<usize>) {
        let had = self.kept.iter().position(|k| *k == key.0);
        if !press { if let Some(i) = had { self.kept.remove(i); } return (had.is_some(), None) }
        // It repeats for as long as it is held, but is meant once.
        if had.is_some() { return (true, None) }
        if !win || other { return (false, None) }
        self.kept.push(key.0);
        (true, Some((key.0 - 0x31) as usize))
    }
}

static BAR: AtomicIsize = AtomicIsize::new(0);
static WIN: AtomicBool = AtomicBool::new(false);
static ALT: AtomicBool = AtomicBool::new(false);
static FOLDERS: AtomicBool = AtomicBool::new(false);
thread_local! { static TABS: std::cell::RefCell<Tabs> = std::cell::RefCell::default(); }
thread_local! { static DIGITS: std::cell::RefCell<Digits> = std::cell::RefCell::default(); }
thread_local! { static TAP: std::cell::RefCell<Tap> = std::cell::RefCell::default(); }

pub fn press(keys: &[(VIRTUAL_KEY, bool)]) {
    let all: Vec<INPUT> = keys.iter().map(|(k, up)| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, dwExtraInfo: OURS, dwFlags: if *up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } }).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32); }
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != OURS {
            let key = VIRTUAL_KEY(k.vkCode as u16);
            let win = key == VK_LWIN || key == VK_RWIN;
            let held = win && GetAsyncKeyState(key.0 as i32) < 0;
            let press_ = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if LOUD.load(Relaxed) && matches!(key, VK_VOLUME_UP | VK_VOLUME_DOWN | VK_VOLUME_MUTE) {
                let way = match key { VK_VOLUME_UP => 1, VK_VOLUME_DOWN => 2, _ => 0 };
                if press_ { let _ = PostMessageW(Some(HWND(BAR.load(Relaxed) as _)), crate::WM_LEVEL, WPARAM(way), LPARAM((GetAsyncKeyState(VK_CONTROL.0 as i32) < 0) as isize)); }
                TAP.with(|t| { t.borrow_mut().step(false, press_, false); });
                return LRESULT(1);
            }
            if ALT.load(Relaxed) {
                let down = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
                let (keep, say, began) = TABS.with(|t| { let mut t = t.borrow_mut(); let was = t.on; let r = t.step(key, press_, k.flags.contains(LLKHF_ALTDOWN), down(VK_CONTROL), down(VK_SHIFT)); (r.0, r.1, t.on && !was) });
                // The program in front saw Alt go down. With another key in between, letting it go will not open its menu.
                if began { press(&[(VIRTUAL_KEY(0xE8), false), (VIRTUAL_KEY(0xE8), true)]) }
                if let Some(s) = say { let _ = PostMessageW(Some(HWND(BAR.load(Relaxed) as _)), crate::WM_SWITCH, WPARAM(SAYS.iter().position(|x| *x == s).unwrap()), LPARAM(0)); }
                if keep { TAP.with(|t| { t.borrow_mut().step(false, press_, false); }); return LRESULT(1) }
            }
            if WIN.load(Relaxed) && Digits::is(key) || FOLDERS.load(Relaxed) && key.0 as usize == 0x31 + Digits::FOLDERS {
                let down = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
                let (keep, n) = DIGITS.with(|d| d.borrow_mut().step(key, press_, down(VK_LWIN) || down(VK_RWIN), down(VK_CONTROL) || down(VK_MENU)));
                if let Some(n) = n {
                    // Windows only sees its own key, so something has to come in between, or it would open Start.
                    press(&[(VIRTUAL_KEY(0xE8), false), (VIRTUAL_KEY(0xE8), true)]);
                    let _ = PostMessageW(Some(HWND(BAR.load(Relaxed) as _)), crate::WM_NUMBER, WPARAM(n), LPARAM(down(VK_SHIFT) as isize));
                }
                if keep { TAP.with(|t| { t.borrow_mut().step(false, press_, false); }); return LRESULT(1) }
            }
            if WIN.load(Relaxed) && TAP.with(|t| t.borrow_mut().step(win, press_, held)) {
                // A key that means nothing goes in between, so Windows does not see its key pressed alone and leaves Start shut.
                press(&[(VIRTUAL_KEY(0xE8), false), (VIRTUAL_KEY(0xE8), true), (key, true)]);
                let _ = PostMessageW(Some(HWND(BAR.load(Relaxed) as _)), crate::WM_WIN, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Are the volume keys ours? Without anything to turn up they stay with Windows.
pub static LOUD: AtomicBool = AtomicBool::new(false);

pub struct Keys(u32);
impl Keys {
    pub fn start(bar: HWND, win: bool, alt: bool, loud: bool, folders: bool) -> Option<Keys> {
        if !win && !alt && !loud && !folders { return None }
        FOLDERS.store(folders, Relaxed);
        WIN.store(win, Relaxed);
        ALT.store(alt, Relaxed);
        BAR.store(bar.0 as isize, Relaxed);
        let (tx, rx) = channel();
        std::thread::spawn(move || unsafe {
            let mut m = MSG::default();
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // makes the queue, so the thread can be told to stop
            let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).ok();
            let _ = tx.send(h.map(|_| GetCurrentThreadId()));
            if let Some(h) = h { while GetMessageW(&mut m, None, 0, 0).as_bool() {} let _ = UnhookWindowsHookEx(h); }
        });
        rx.recv().ok().flatten().map(Keys)
    }
}
impl Drop for Keys { fn drop(&mut self) { unsafe { let _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)); } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alt_tab_from_start_to_end() {
        let mut t = Tabs::default();
        let mut go = |k, press, alt, shift| t.step(k, press, alt, false, shift);
        assert_eq!(go(VK_TAB, true, false, false), (false, None)); // a plain Tab is nobody's business
        assert_eq!(go(VK_LMENU, true, false, false), (false, None));
        assert_eq!(go(VK_TAB, true, true, false), (true, Some(Say::Next)));
        assert_eq!(go(VK_TAB, false, true, false), (true, None));
        assert_eq!(go(VK_TAB, true, true, true), (true, Some(Say::Prev)));
        assert_eq!(go(VK_LMENU, false, true, false), (false, Some(Say::Take)));
        assert_eq!(go(VK_TAB, false, false, false), (true, None)); // let go after Alt
        assert_eq!(go(VK_ESCAPE, true, true, false), (false, None)); // Alt+Esc without a list stays with Windows
    }
    #[test]
    fn alt_tab_given_up() {
        let mut t = Tabs::default();
        t.step(VK_TAB, true, true, false, false);
        assert_eq!(t.step(VK_ESCAPE, true, true, false, false), (true, Some(Say::Cancel)));
        assert_eq!(t.step(VK_LMENU, false, true, false, false), (false, None));
        assert_eq!(t.step(VK_TAB, true, true, true, false), (false, None)); // Ctrl+Alt+Tab
        t.step(VK_TAB, true, true, false, false);
        assert_eq!(t.step(VIRTUAL_KEY(0x41), true, false, false, false), (false, Some(Say::Cancel)));
        assert!(!t.on);
    }
    #[test]
    fn a_digit_with_the_windows_key() {
        let (mut d, three) = (Digits::default(), VIRTUAL_KEY(0x33));
        assert_eq!(d.step(three, true, false, false), (false, None)); // just a 3
        assert_eq!(d.step(three, false, false, false), (false, None));
        assert_eq!(d.step(three, true, true, false), (true, Some(2)));
        assert_eq!(d.step(three, true, true, false), (true, None)); // held for a while
        assert_eq!(d.step(three, false, false, false), (true, None)); // let go after the Windows key
        assert_eq!(d.step(three, true, true, true), (false, None)); // Win+Ctrl+3 stays with Windows
        assert!(Digits::is(VIRTUAL_KEY(0x31)) && Digits::is(VIRTUAL_KEY(0x39)) && !Digits::is(VIRTUAL_KEY(0x30)) && !Digits::is(VIRTUAL_KEY(0x41)));
    }
    #[test]
    fn only_a_tap_counts() {
        let mut t = Tap::default();
        t.step(true, true, false);
        assert!(!t.step(true, true, true)); // it repeats while it is held
        assert!(t.step(true, false, true));
        t.step(true, true, false); t.step(false, true, false); t.step(false, false, false); // Win+E
        assert!(!t.step(true, false, true));
        assert!(!t.step(true, false, true)); // a release without a press
        t.step(true, true, false); t.step(false, true, false); // Win+L: the release never comes
        t.step(true, true, false);
        assert!(t.step(true, false, true));
    }
}
