//! How loud, how bright: the pill shows it, instead of the little window that Windows opens for its volume keys.
//!
//! The keys come here before Windows sees them, so that window has no reason to open. The same keys together with Ctrl change
//! the brightness of the screen, which most keyboards have no keys for.

use crate::bar::*;
use crate::gear::Job;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

#[derive(Default)]
pub struct Level {
    /// The pill shows how bright it is, not how loud.
    pub light: bool,
    /// It was asked for with a key, so the pill comes for it even when the bar is out of the way.
    pub called: bool,
    /// How much brighter or darker it is to become as soon as it is known how bright it is.
    owed: i32,
    waiting: bool,
    asked: Option<Instant>,
}

/// One press on a volume key: two hundredths, on even numbers, as Windows does it.
pub fn next(v: u32, up: bool) -> u32 { if up { (v / 2 * 2 + 2).min(100) } else { (v.div_ceil(2) * 2).saturating_sub(2) } }

impl Bar {
    /// `way`: 1 and -1 for the two keys, 0 for the one that mutes.
    pub fn level_key(&mut self, way: i32, light: bool) -> Result<()> {
        if light && way != 0 { return self.dim(way * 5) }
        let Some(v) = &self.vol else { return Ok(()) };
        if way == 0 { v.mute() } else { v.step(way > 0) }
        self.level_show(false, true)
    }
    pub fn level_show(&mut self, light: bool, called: bool) -> Result<()> {
        let still = self.vol_until.is_some_and(|u| u > Instant::now());
        self.level.light = light;
        self.level.called = called || self.level.called && still;
        self.vol_until = Some(Instant::now() + VOLUME_TIME);
        unsafe { SetTimer(Some(self.input), T_LEVEL, VOLUME_TIME.as_millis() as u32 + 20, None); }
        self.face(TRAY)?;
        if self.open == Some(TRAY) && self.sliding.is_none() { self.panel(TRAY)? }
        self.pill()?;
        self.settle()
    }
    pub fn level_end(&mut self) -> Result<()> {
        let now = Instant::now();
        if let Some(u) = self.vol_until.filter(|u| *u > now) { unsafe { SetTimer(Some(self.input), T_LEVEL, (u - now).as_millis() as u32 + 20, None); } return Ok(()) }
        // Alone the pill leaves as it is, and only out of sight it gets something else to show.
        if std::mem::take(&mut self.level.called) && self.peek && self.talk.top().is_none() {
            self.vol_until = Some(now + Duration::from_millis(320));
            unsafe { SetTimer(Some(self.input), T_LEVEL, 340, None); }
            return self.settle()
        }
        self.vol_until = None;
        self.pill()?;
        self.settle()
    }

    /// Brighter or darker. How bright it is now is asked first, because a screen has buttons of its own.
    fn dim(&mut self, by: i32) -> Result<()> {
        self.level.owed += by;
        if self.level.waiting { return Ok(()) }
        if self.quick.bright.is_some() && self.level.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) { return self.dim_now() }
        self.level.waiting = true;
        let _ = self.gear.rest.send(Job::Bright);
        Ok(())
    }
    /// After every answer about the brightness, whoever wanted to know.
    pub fn dim_now(&mut self) -> Result<()> {
        self.level.waiting = false;
        let by = std::mem::take(&mut self.level.owed);
        if by == 0 { return Ok(()) }
        self.level.asked = Some(Instant::now());
        let Some(b) = self.quick.bright else { return self.say('\u{E706}', "This screen cannot be dimmed from here".into(), 4) };
        let to = (b as i32 + by).clamp(0, 100) as u32;
        self.quick.bright = Some(to);
        let _ = self.gear.rest.send(Job::SetBright(to));
        self.level_show(true, true)
    }
}

#[cfg(test)]
mod tests {
    use super::next;
    #[test]
    fn one_press() {
        assert_eq!([next(66, true), next(66, false), next(65, true), next(65, false)], [68, 64, 66, 64]);
        assert_eq!([next(100, true), next(99, true), next(0, false), next(1, false), next(0, true)], [100, 100, 0, 0, 2]);
    }
}
