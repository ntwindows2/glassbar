//! The night light by itself: when the sun sets and rises, or at hours of one's own.

use crate::agents::now;
use crate::bar::*;
use crate::config;
use crate::gfx::*;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use windows::core::Result;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Plan { Off, Sun, Hours }

const DAY: i64 = 86400;
/// When it is time, the colours change so slowly that nobody notices.
const SLOW: f32 = 60.;

/// Sunrise and sunset around the noon of a day, in seconds since 1970. Near the poles there may be neither, and then it says
/// whether it is dark all day. After the "sunrise equation", which is right to a minute or two.
pub fn sun(lat: f64, lon: f64, day: i64) -> std::result::Result<(i64, i64), bool> {
    let sin = |d: f64| d.to_radians().sin();
    // Days since the noon of the first of January 2000, for this place.
    let j = (day - 10957) as f64 - lon / 360.;
    let m = (357.5291 + 0.98560028 * j).rem_euclid(360.);
    let way = (m + 1.9148 * sin(m) + 0.02 * sin(2. * m) + 0.0003 * sin(3. * m) + 282.9372).rem_euclid(360.);
    let noon = j + 0.0053 * sin(m) - 0.0069 * sin(2. * way);
    let tilt = (sin(way) * sin(23.4397)).asin();
    let c = (sin(-0.833) - sin(lat) * tilt.sin()) / (lat.to_radians().cos() * tilt.cos());
    if c >= 1. { return Err(true) }
    if c <= -1. { return Err(false) }
    let half = c.acos() / std::f64::consts::TAU;
    let at = |d: f64| (d * DAY as f64).round() as i64 + 946_728_000;
    Ok((at(noon - half), at(noon + half)))
}

/// All changes around now: when, and whether the light goes on then. `shift` is how far the clock here is ahead of UTC.
pub fn turns(plan: Plan, hours: (u32, u32), place: Option<(f64, f64)>, shift: i64, now: i64) -> Vec<(i64, bool)> {
    let today = (now + shift).div_euclid(DAY);
    let mut all = vec![];
    for day in today - 2..=today + 2 {
        let midnight = day * DAY - shift;
        match (plan, place) {
            (Plan::Hours, _) if hours.0 != hours.1 => all.extend([(midnight + hours.0 as i64 * 60, true), (midnight + hours.1 as i64 * 60, false)]),
            (Plan::Sun, Some((lat, lon))) => match sun(lat, lon, day) { Ok((up, down)) => all.extend([(up, false), (down, true)]), Err(dark) => all.push((midnight, dark)) },
            _ => {}
        }
    }
    all.sort();
    all
}
/// The change that holds now.
pub fn last(all: &[(i64, bool)], now: i64) -> Option<(i64, bool)> { all.iter().rev().find(|t| t.0 <= now).copied() }
/// When it goes on, or off, the next time.
pub fn next(all: &[(i64, bool)], now: i64, on: bool) -> Option<i64> { all.iter().find(|t| t.0 > now && t.1 == on).map(|t| t.0) }

/// "20:30" in minutes.
pub fn minutes(s: &str) -> Option<u32> { let (h, m) = s.trim().split_once(':')?; let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?); (h < 24 && m < 60).then_some(h * 60 + m) }
pub fn hours(m: u32) -> String { format!("{:02}:{:02}", m / 60 % 24, m % 60) }

fn shift() -> i64 {
    let mut t = TIME_ZONE_INFORMATION::default();
    let k = unsafe { GetTimeZoneInformation(&mut t) };
    -60 * (t.Bias + match k { 2 => t.DaylightBias, 1 => t.StandardBias, _ => 0 }) as i64
}
/// A time of the day the way the user reads clocks.
fn clock(minutes: i64) -> String {
    let t = SYSTEMTIME { wYear: 2024, wMonth: 1, wDay: 1, wHour: (minutes / 60 % 24) as u16, wMinute: (minutes % 60) as u16, ..Default::default() };
    let mut b = [0u16; 40];
    let n = unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, Some(&t), None, Some(&mut b)) }.max(1) as usize - 1;
    String::from_utf16_lossy(&b[..n])
}

impl Bar {
    fn hours(&self) -> (u32, u32) { (minutes(&self.cfg.night_from).unwrap_or(1200), minutes(&self.cfg.night_to).unwrap_or(420)) }
    fn turns(&self) -> Vec<(i64, bool)> { turns(self.cfg.night_plan, self.hours(), self.place().map(|p| (p.lat, p.lon)), shift(), now()) }
    /// By hand or by the plan: from now on it is like this, until the plan has something new to say.
    pub fn night_is(&mut self, on: bool) { (self.cfg.night, self.cfg.night_set, self.quick.fade) = (on, now(), None); config::save(&self.cfg) }
    /// Once a second.
    pub fn night_tick(&mut self) -> Result<()> {
        if let Some((on, t)) = self.quick.fade {
            let k = (t.elapsed().as_secs_f32() / SLOW).min(1.);
            let w = self.cfg.warmth as f32 * if on { k } else { 1. - k };
            if k < 1. { self.quick.night.set(Some(w.round() as u32)); return Ok(()) }
            self.quick.fade = None;
            self.quick.night.set(on.then_some(self.cfg.warmth));
        }
        // Windows forgets the colours when the screen sleeps or changes.
        if self.ticks % 20 == 0 && self.quick.night.on() { self.quick.night.set(Some(self.cfg.warmth)); }
        if self.ticks % 5 != 0 { return Ok(()) }
        // What was chosen by hand holds until the next time that the plan would change it.
        let Some((when, on)) = last(&self.turns(), now()).filter(|t| t.0 > self.cfg.night_set) else { return Ok(()) };
        let was = self.cfg.night;
        self.night_is(on);
        if was == on { return Ok(()) }
        // Later than that, as after the computer has slept, there is no reason to be slow.
        if now() - when < 120 && self.quick.night.set(Some(if on { 0 } else { self.cfg.warmth })) { self.quick.fade = Some((on, Instant::now())) }
        else if !self.quick.night.set(on.then_some(self.cfg.warmth)) { self.cfg.night = false }
        self.quick_again()
    }
    pub fn plan(&mut self, p: Plan) -> Result<()> {
        self.cfg.night_plan = p;
        // What it means shows at once.
        self.cfg.night_set = 0;
        config::save(&self.cfg);
        self.sky.next = None;
        self.replan()
    }
    fn replan(&mut self) -> Result<()> {
        if let Some((_, on)) = last(&self.turns(), now()) { if on != self.cfg.night { return self.night(on) } self.night_is(on) }
        self.quick_again()
    }
    /// The hour at which it goes on, or off, a little earlier or later.
    pub fn later(&mut self, off: bool, by: i32) -> Result<()> {
        let h = self.hours();
        let to = hours(((if off { h.1 } else { h.0 }) as i32 + by).rem_euclid(1440) as u32);
        if off { self.cfg.night_to = to } else { self.cfg.night_from = to }
        self.replan()
    }
    /// What the plan means, in words; and the two hours, where they can be chosen.
    pub fn plan_words(&self) -> (String, Option<(String, String)>) {
        let (all, now) = (self.turns(), now());
        let at = |t: i64| clock((t + shift()).rem_euclid(DAY) / 60);
        match self.cfg.night_plan {
            Plan::Off => ("Only when you switch it on".into(), None),
            Plan::Hours => { let h = self.hours(); (String::new(), Some((clock(h.0 as i64), clock(h.1 as i64)))) }
            Plan::Sun => (match (next(&all, now, true), next(&all, now, false)) {
                (Some(a), Some(b)) => format!("On at {}, off at {}", at(a), at(b)),
                _ if all.is_empty() => "Your place is not known yet".into(),
                _ => if last(&all, now).is_some_and(|t| t.1) { "The sun does not rise these days".into() } else { "The sun does not set these days".into() },
            }, None),
        }
    }
}

pub const HEIGHT: f32 = 104.;
/// The card on the page of the screen.
pub fn draw(p: &Paint, l: &Look, w: f32, top: f32, plan: Plan, (words, at): &(String, Option<(String, String)>), hot: Option<Act>, hits: &mut Vec<(Rect, Act)>) {
    p.fill(rect(16., top, w - 32., HEIGHT), 16., l.soft);
    p.text("Night light by itself", rect(30., top + 8., 240., 22.), 13., true, l.fg, Align::Left);
    let mut x = 26.;
    for (what, name, wide) in [(Plan::Off, "Never", 60.), (Plan::Sun, "Sunset to sunrise", 134.), (Plan::Hours, "Set hours", 82.)] {
        let (r, act, on) = (rect(x, top + 34., wide, 30.), Act::Plan(what), plan == what);
        p.fill(r, 10., if on { l.accent } else if hot == Some(act) { l.soft2 } else { l.soft });
        p.text(name, r, 12., true, if on { l.on_accent } else { l.fg }, Align::Center);
        hits.push((r, act));
        x += wide + 6.;
    }
    let y = top + 70.;
    let Some((from, to)) = at else { return p.text(words, rect(30., y, w - 60., 26.), 12., false, l.dim, Align::Left) };
    for (k, (name, t)) in [("On", from), ("Off", to)].into_iter().enumerate() {
        let x = 30. + k as f32 * 142.;
        p.text(name, rect(x, y, 24., 26.), 12., false, l.dim, Align::Left);
        p.text(t, rect(x + 48., y, 58., 26.), 13., true, l.fg, Align::Center);
        for (sign, x, by) in [('\u{E738}', x + 24., -30), ('\u{E710}', x + 106., 30)] {
            let (r, act) = (rect(x, y + 1., 24., 24.), Act::Later(k == 1, by));
            p.fill(r, 8., if hot == Some(act) { l.soft2 } else { l.soft });
            p.icon(sign, r, 9., l.fg);
            hits.push((r, act));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY0: i64 = 19723; // the first of January 2024
    fn near(a: i64, h: i64, m: i64, day: i64, what: &str) { let want = day * DAY + h * 3600 + m * 60; assert!((a - want).abs() < 240, "{what}: {} min off", (a - want) / 60) }
    /// Against what almanacs say, in UTC.
    #[test]
    fn known_sunrises() {
        // Tokyo, 27 December 2026: up at 6:49 and down at 16:34, nine hours ahead, so it rises the day before by UTC.
        let (d, s) = (20814, sun(35.68, 139.69, 20814).unwrap());
        near(s.0, 21, 49, d - 1, "Tokyo up"); near(s.1, 7, 34, d, "Tokyo down");
        // London, 20 June 2024: 4:43 and 21:21 in summer time.
        let (d, s) = (DAY0 + 171, sun(51.51, -0.13, DAY0 + 171).unwrap());
        near(s.0, 3, 43, d, "London up"); near(s.1, 20, 21, d, "London down");
        // New York, 21 December 2024: 7:17 and 16:32.
        let (d, s) = (DAY0 + 355, sun(40.71, -74.01, DAY0 + 355).unwrap());
        near(s.0, 12, 17, d, "New York up"); near(s.1, 21, 32, d, "New York down");
        // Sydney, on the same day: 5:41 and 20:05, eleven hours ahead.
        let s = sun(-33.87, 151.21, d).unwrap();
        near(s.0, 18, 41, d - 1, "Sydney up"); near(s.1, 9, 5, d, "Sydney down");
        assert_eq!((sun(69.65, 18.96, DAY0 + 355), sun(69.65, 18.96, DAY0 + 171)), (Err(true), Err(false)));
    }
    #[test]
    fn hours_of_ones_own() {
        let shift = 12600;
        let at = |h: i64, m: i64| DAY0 * DAY + h * 3600 + m * 60 - shift;
        let t = |now| turns(Plan::Hours, (1200, 420), None, shift, now);
        let see = |now| (last(&t(now), now).unwrap(), next(&t(now), now, true).unwrap(), next(&t(now), now, false).unwrap());
        // In the evening since eight, until seven tomorrow; in the night since eight yesterday; at noon since seven.
        assert_eq!(see(at(22, 0)), ((at(20, 0), true), at(44, 0), at(31, 0)));
        assert_eq!(see(at(3, 0)), ((at(-4, 0), true), at(20, 0), at(7, 0)));
        assert_eq!(see(at(12, 0)), ((at(7, 0), false), at(20, 0), at(31, 0)));
        assert_eq!(last(&t(at(20, 0)), at(20, 0)), Some((at(20, 0), true)));
        assert!(turns(Plan::Hours, (60, 60), None, 0, 0).is_empty() && turns(Plan::Off, (1200, 420), Some((0., 0.)), 0, 0).is_empty() && turns(Plan::Sun, (0, 1), None, 0, 0).is_empty());
    }
    #[test]
    fn the_sun_goes_on_and_off_in_turn() {
        let now = 20814 * DAY + 13 * 3600;
        let t = turns(Plan::Sun, (0, 0), Some((35.68, 139.69)), 32400, now);
        assert!(t.len() == 10 && t.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 != w[1].1));
        assert!(last(&t, now).unwrap().1);
        let dark = turns(Plan::Sun, (0, 0), Some((78.2, 15.6)), 3600, now);
        assert!(last(&dark, now) == Some((20814 * DAY - 3600, true)) && next(&dark, now, false).is_none());
    }
    #[test]
    fn hours_in_words() {
        assert_eq!((minutes("20:30"), minutes("7:05"), minutes("24:00"), minutes("x"), minutes("12")), (Some(1230), Some(425), None, None, None));
        assert_eq!((hours(1230), hours(5)), ("20:30".into(), "00:05".into()));
        println!("here it is {} seconds ahead, half past eight is {}", shift(), clock(1230));
    }
}
