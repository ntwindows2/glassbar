//! How busy the graphics card is, counted the way Task Manager counts it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Performance::*;

/// Percent, or `NONE` on a computer that does not say.
pub static NOW: AtomicU32 = AtomicU32::new(NONE);
pub const NONE: u32 = u32::MAX;
pub fn now() -> Option<u32> { Some(NOW.load(Relaxed)).filter(|v| *v != NONE) }

/// Who kept which engine busy when it was last asked: the process, the engine, and percent.
pub static WHO: Mutex<Vec<(u32, String, f64)>> = Mutex::new(vec![]);
/// "pid_12_luid_0x0_0x1_phys_0_eng_0_engtype_3D"
pub fn who(name: &str) -> Option<(u32, &str)> { let (p, e) = name.strip_prefix("pid_")?.split_once("_luid_")?; Some((p.parse().ok()?, e)) }

/// Every program has a counter for each engine of each card. An engine is as busy as all programs make it, and a card as
/// busy as its busiest engine.
pub fn busiest<'a>(all: impl Iterator<Item = (&'a str, f64)>) -> f64 {
    let mut sum: HashMap<&str, f64> = HashMap::new();
    for (name, v) in all { *sum.entry(name.split_once("_luid_").map_or(name, |s| s.1)).or_default() += v }
    sum.into_values().fold(0., f64::max).min(100.)
}

/// Asking takes a few milliseconds with some hundred counters, so a thread does it, whenever it is told to.
pub fn start() -> SyncSender<()> {
    let (tx, rx) = sync_channel(1);
    std::thread::spawn(move || unsafe {
        let (mut q, mut c) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        // Right after signing in the counters may not be there yet, and on some computers there are none.
        for i in 0.. {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) == 0 { if PdhAddEnglishCounterW(q, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut c) == 0 { break } PdhCloseQuery(q); }
            if i == 40 { return }
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        PdhCollectQueryData(q);
        let mut buf: Vec<u64> = vec![];
        while rx.recv().is_ok() {
            if PdhCollectQueryData(q) != 0 { continue }
            let (mut size, mut n) = (0, 0);
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, None) != PDH_MORE_DATA { continue }
            buf.resize(size as usize / 8 + 1, 0);
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, Some(buf.as_mut_ptr() as _)) != 0 { continue }
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, n as usize);
            let named: Vec<(String, f64)> = items.iter().map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect();
            if let Ok(mut w) = WHO.lock() { *w = named.iter().filter(|x| x.1 > 0.05).filter_map(|x| who(&x.0).map(|(p, e)| (p, e.to_string(), x.1))).collect() }
            if !named.is_empty() { NOW.store(busiest(named.iter().map(|x| (x.0.as_str(), x.1))).round() as u32, Relaxed) }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_busiest_engine_counts() {
        let l = [("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 20.), ("pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 15.), ("pid_1_luid_0x0_0x1_phys_0_eng_1_engtype_Copy", 30.), ("pid_1_luid_0x0_0x2_phys_0_eng_0_engtype_3D", 5.)];
        assert_eq!(busiest(l.into_iter()), 35.);
        assert_eq!((who(l[1].0), who("pid_x_luid_1"), who("total")), (Some((2, "0x0_0x1_phys_0_eng_0_engtype_3D")), None, None));
        assert_eq!((busiest([].into_iter()), busiest([("x", 250.)].into_iter())), (0., 100.));
    }
    #[test]
    fn it_answers_here() {
        let t = start();
        for _ in 0..3 { std::thread::sleep(std::time::Duration::from_millis(300)); let _ = t.try_send(()); }
        std::thread::sleep(std::time::Duration::from_millis(300));
        println!("gpu {:?}", now());
    }
}
