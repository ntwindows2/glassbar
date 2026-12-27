//! What happens when the bar falls over: it writes down why and ends at once, and its guard starts it again. Not for ever,
//! though: what keeps falling is left alone.

use crate::config::dir;
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// The number that Rust ends with after a mistake it has noticed itself.
const PANIC: u32 = 101;
const OFTEN: usize = 3;
const WHILE: i64 = 600;

/// Did it end by a mistake? Quitting leaves a 0, and being ended from outside, by Task Manager for instance, a 1.
pub fn fell(code: u32) -> bool { code == PANIC || (0xC000_0000..0xD000_0000).contains(&code) && !matches!(code, 0xC000_013A | 0xC000_0142) }
/// May it start once more, after all these falls?
pub fn again(falls: &[i64], now: i64) -> bool { falls.iter().filter(|t| (0..WHILE).contains(&(now - **t))).count() < OFTEN }
/// Notes a fall, and says whether to go on.
pub fn note(now: i64) -> bool {
    let file = dir().join("falls.txt");
    let mut all: Vec<i64> = std::fs::read_to_string(&file).unwrap_or_default().lines().filter_map(|l| l.trim().parse().ok()).collect();
    let on = again(&all, now);
    all.push(now);
    let from = all.len().saturating_sub(20);
    let _ = std::fs::write(file, all[from..].iter().map(|t| format!("{t}\n")).collect::<String>());
    on
}

/// Here and now, without asking anybody.
pub fn end(code: u32) -> ! { unsafe { let _ = TerminateProcess(GetCurrentProcess(), code); } std::process::abort() }
/// From now on a fall is written down. Windows would first look for a debugger, or show a window, and as long as that takes
/// there would be no taskbar at all.
pub fn watch() {
    std::panic::set_hook(Box::new(|p| {
        crate::log(&p.to_string());
        // What works beside the bar may end alone. Without the main part there is no bar.
        if std::thread::current().name() == Some("main") { end(PANIC) }
    }));
    unsafe { SetUnhandledExceptionFilter(Some(filter)); }
}
unsafe extern "system" fn filter(p: *const EXCEPTION_POINTERS) -> i32 {
    let r = &*(*p).ExceptionRecord;
    let base = GetModuleHandleW(None).map_or(0, |m| m.0 as usize);
    crate::log(&format!("fell over: {:#x} at {:#x}, {:#x} from the start of the program", r.ExceptionCode.0, r.ExceptionAddress as usize, (r.ExceptionAddress as usize).wrapping_sub(base)));
    end(r.ExceptionCode.0 as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_counts_as_a_fall() {
        for c in [101, 0xC000_0005, 0xC000_0409, 0xC000_00FD, 0xC000_0374, 0xCFFF_FFFF] { assert!(fell(c), "{c:#x}") }
        for c in [0, 1, 2, 0xFFFF_FFFF, 0xC000_013A, 0x4001_0004] { assert!(!fell(c), "{c:#x}") }
    }
    #[test]
    fn not_for_ever() {
        assert!(again(&[], 1000) && again(&[900, 950], 1000) && !again(&[900, 950, 990], 1000));
        // What is long ago is forgotten, and so is what a wrong clock has put into the future.
        assert!(again(&[100, 200, 990], 1000) && again(&[2000, 3000, 4000, 990], 1000));
    }
}
