//! A month at a time. The counting is done here; Windows only gives the names.

use crate::bar::*;
use crate::gfx::*;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;
use windows::Win32::System::SystemInformation::GetLocalTime;

const HEAD: f32 = 44.;
const NAMES: f32 = 24.;
const WEEK: f32 = 32.;

fn leap(y: i32) -> bool { y % 4 == 0 && y % 100 != 0 || y % 400 == 0 }
pub fn days(y: i32, m: i32) -> i32 { match m { 2 => 28 + leap(y) as i32, 4 | 6 | 9 | 11 => 30, _ => 31 } }
/// 0 is Monday.
pub fn weekday(y: i32, m: i32, d: i32) -> i32 {
    let y = if m < 3 { y - 1 } else { y };
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][m as usize - 1];
    (y + y / 4 - y / 100 + y / 400 + t + d + 6).rem_euclid(7)
}
/// So many months on or back.
pub fn shift(y: i32, m: i32, by: i32) -> (i32, i32) { let n = y * 12 + m - 1 + by; (n.div_euclid(12), n.rem_euclid(12) + 1) }
/// How many empty places come before the first, and how many weeks the month touches, for weeks that begin on `first`.
pub fn shape(y: i32, m: i32, first: i32) -> (i32, i32) { let skip = (weekday(y, m, 1) - first).rem_euclid(7); (skip, (skip + days(y, m) + 6) / 7) }

fn today() -> (i32, i32, i32) { let t = unsafe { GetLocalTime() }; (t.wYear as i32, t.wMonth as i32, t.wDay as i32) }
/// The day on which weeks begin where the user lives.
fn first() -> i32 { let mut b = [0u16; 4]; unsafe { GetLocaleInfoEx(None, LOCALE_IFIRSTDAYOFWEEK, Some(&mut b)); } (b[0] as i32 - 48).clamp(0, 6) }
pub fn name(y: i32, m: i32, d: i32, how: windows::core::PCWSTR) -> String {
    let t = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    let mut b = [0u16; 80];
    let n = unsafe { GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), Some(&t), how, Some(&mut b), None) }.max(1) as usize - 1;
    String::from_utf16_lossy(&b[..n])
}

/// Always room for six weeks, though few months need it: or the arrows would move away under the pointer.
pub const HEIGHT: f32 = HEAD + NAMES + 6. * WEEK + 10.;

pub fn draw(p: &Paint, l: &Look, w: f32, top: f32, by: i32, hot: Option<Act>, hits: &mut Vec<(Rect, Act)>) {
    let (ty, tm, td) = today();
    let (y, m) = shift(ty, tm, by);
    let begin = first();
    let skip = shape(y, m, begin).0;
    let card = rect(16., top, w - 32., HEIGHT);
    p.fill(card, 16., l.soft);
    let title = rect(card.x + 8., top + 6., 220., 34.);
    // Away from this month, its name leads back to today.
    if by != 0 { if hot == Some(Act::Today) { p.fill(title, 11., l.soft2) } hits.push((title, Act::Today)) }
    p.text(&name(y, m, 1, windows::core::w!("MMMM yyyy")), rect(title.x + 10., title.y, 200., 34.), 14., true, l.fg, Align::Left);
    for (k, (c, a)) in [('\u{E76B}', Act::Month(-1)), ('\u{E76C}', Act::Month(1))].into_iter().enumerate() {
        let r = rect(card.right() - 84. + k as f32 * 38., top + 6., 36., 34.);
        if hot == Some(a) { p.fill(r, 11., l.soft2) }
        p.icon(c, r, 11., l.fg);
        hits.push((r, a));
    }
    let cw = (card.w - 16.) / 7.;
    let at = |i: i32, row: f32| rect(card.x + 8. + (i % 7) as f32 * cw, top + HEAD + NAMES + row * WEEK, cw, WEEK);
    for i in 0..7 {
        // The first of January 2024 was a Monday.
        let r = at(i, 0.);
        let short: String = name(2024, 1, 1 + (begin + i) % 7, windows::core::w!("ddd")).chars().take(3).collect();
        p.text(&short, rect(r.x, top + HEAD, cw, NAMES), 11., false, l.dim, Align::Center);
    }
    for d in 1..=days(y, m) {
        let i = skip + d - 1;
        let r = at(i, (i / 7) as f32);
        let now = by == 0 && d == td;
        if now { p.fill(rect(r.x + cw / 2. - 14., r.y + 2., 28., 28.), 14., l.accent) }
        let weekend = weekday(y, m, d) > 4;
        p.text(&d.to_string(), r, 13., now, if now { l.on_accent } else if weekend { l.dim } else { l.fg }, Align::Center);
    }
    // Anywhere on it the wheel turns the months.
    hits.push((card, Act::Cal));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_days() {
        assert_eq!((weekday(2026, 12, 26), weekday(2024, 1, 1), weekday(2000, 2, 29), weekday(1900, 1, 1)), (5, 0, 1, 0));
        assert_eq!((days(2024, 2), days(2026, 2), days(1900, 2), days(2000, 2), days(2026, 4)), (29, 28, 28, 29, 30));
    }
    #[test]
    fn months_go_over_the_year() { assert_eq!((shift(2026, 12, 1), shift(2026, 1, -1), shift(2026, 12, -24)), ((2027, 1), (2025, 12), (2024, 12))) }
    #[test]
    fn every_month_joins_the_next() {
        let (mut y, mut m) = (1999, 1);
        while y < 2105 {
            let (a, b) = shift(y, m, 1);
            assert_eq!((weekday(y, m, 1) + days(y, m)) % 7, weekday(a, b, 1), "{y}-{m}");
            for f in 0..7 { let (skip, rows) = shape(y, m, f); assert!((0..7).contains(&skip) && (4..=6).contains(&rows) && skip + days(y, m) <= rows * 7 && skip + days(y, m) > (rows - 1) * 7) }
            (y, m) = (a, b);
        }
    }
}
