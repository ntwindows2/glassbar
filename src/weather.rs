//! The weather of one place that the user has chosen. It comes from Open-Meteo, which needs no account; what is sent there
//! is the name that was typed, and afterwards the position of that town. Without a chosen town nothing is sent at all.

use crate::bar::{Act, Look, Sky};
use crate::gfx::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::{w, Result, HSTRING};
use windows::Devices::Geolocation::Geolocator;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Place { pub name: String, #[serde(default)] pub land: String, pub lat: f64, pub lon: f64 }
#[derive(Clone, PartialEq, Debug)]
pub struct Day { pub date: (i32, i32, i32), pub code: u32, pub high: f32, pub low: f32, pub rain: Option<u32> }
#[derive(Clone, PartialEq, Debug)]
pub struct Weather { pub temp: f32, pub feels: f32, pub code: u32, pub day: bool, pub days: Vec<Day> }

pub enum Ask { Find(String), Now(Place), Here }
/// `None`: there was no answer.
pub enum News { Found(String, Option<Vec<Place>>), Now(Place, Option<Weather>), Here(std::result::Result<(f64, f64), Lost>) }
/// Why Windows does not say where this computer is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lost { Refused, Unknown }

/// Where this computer is, from Windows. To a tenth of a degree, about ten kilometres: enough for the weather, and no more
/// than that leaves this function.
fn here() -> std::result::Result<(f64, f64), Lost> {
    let r = (|| -> Result<(f64, f64)> {
        let g = Geolocator::new()?;
        let p = g.GetGeopositionAsyncWithAgeAndTimeout(Duration::from_secs(1800).into(), Duration::from_secs(20).into())?.join()?.Coordinate()?.Point()?.Position()?;
        Ok(((p.Latitude * 10.).round() / 10., (p.Longitude * 10.).round() / 10.))
    })();
    r.map_err(|e| if e.code() == E_ACCESSDENIED { Lost::Refused } else { Lost::Unknown })
}
/// How far two places are apart, in kilometres.
pub fn apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (x, y) = (a.0.to_radians(), b.0.to_radians());
    let h = ((y - x) / 2.).sin().powi(2) + x.cos() * y.cos() * ((b.1 - a.1).to_radians() / 2.).sin().powi(2);
    2. * 6371. * h.sqrt().min(1.).asin()
}
/// Windows gives a position without a name. Near the town that was chosen it has that one.
pub fn named(at: (f64, f64), city: &Option<Place>) -> Place {
    let name = city.as_ref().filter(|c| apart(at, (c.lat, c.lon)) < 35.).map_or("Your location", |c| &c.name);
    Place { name: name.into(), land: String::new(), lat: at.0, lon: at.1 }
}

pub fn found(t: &str) -> Option<Vec<Place>> {
    let v: Value = serde_json::from_str(t).ok()?;
    let s = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    // Without a match the list is left out.
    let all = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    Some(all.iter().filter_map(|p| {
        let (part, land) = (s(p, "admin1"), s(p, "country"));
        let name = s(p, "name");
        let land = [part, land].into_iter().filter(|x| !x.is_empty() && *x != name).collect::<Vec<_>>().join(", ");
        Some(Place { name, land, lat: p.get("latitude")?.as_f64()?, lon: p.get("longitude")?.as_f64()? })
    }).filter(|p| !p.name.is_empty()).collect())
}
pub fn read(t: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(t).ok()?;
    let (c, d) = (v.get("current")?, v.get("daily")?);
    let n = |k: &str| c.get(k).and_then(Value::as_f64);
    let at = |k: &str, i: usize| d.get(k).and_then(|a| a.get(i)).and_then(Value::as_f64);
    let days = d.get("time")?.as_array()?.iter().enumerate().filter_map(|(i, t)| {
        let mut p = t.as_str()?.split('-').map(|x| x.parse::<i32>().ok());
        let date = (p.next()??, p.next()??, p.next()??);
        if !(1..=12).contains(&date.1) { return None }
        Some(Day { date, code: at("weather_code", i)? as u32, high: at("temperature_2m_max", i)? as f32, low: at("temperature_2m_min", i)? as f32, rain: at("precipitation_probability_max", i).map(|x| x as u32) })
    }).collect();
    let temp = n("temperature_2m")? as f32;
    Some(Weather { temp, feels: n("apparent_temperature").map_or(temp, |x| x as f32), code: n("weather_code")? as u32, day: n("is_day") != Some(0.), days })
}
/// A picture and words for the numbers that weather services use.
pub fn looks(code: u32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 => (if day { "\u{2600}\u{FE0F}" } else { "\u{1F319}" }, "Clear"),
        1 => (if day { "\u{1F324}\u{FE0F}" } else { "\u{1F319}" }, "Mostly clear"),
        2 => (if day { "\u{26C5}" } else { "\u{2601}\u{FE0F}" }, "Partly cloudy"),
        3 => ("\u{2601}\u{FE0F}", "Cloudy"),
        45 | 48 => ("\u{1F32B}\u{FE0F}", "Fog"),
        51..=57 => ("\u{1F326}\u{FE0F}", "Drizzle"),
        61..=67 => ("\u{1F327}\u{FE0F}", "Rain"),
        71..=77 | 85 | 86 => ("\u{1F328}\u{FE0F}", "Snow"),
        80..=82 => ("\u{1F327}\u{FE0F}", "Showers"),
        95..=99 => ("\u{26C8}\u{FE0F}", "Thunderstorm"),
        _ => ("\u{1F321}\u{FE0F}", ""),
    }
}
pub fn degrees(c: f32, fahrenheit: bool) -> String { let v = if fahrenheit { c * 1.8 + 32. } else { c }.round() as i32; format!("{v}\u{B0}") }

/// Closes itself when it is no longer needed.
struct Net(*mut core::ffi::c_void);
impl Net { fn new(h: *mut core::ffi::c_void) -> Result<Net> { if h.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(Net(h)) } } }
impl Drop for Net { fn drop(&mut self) { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
/// The text at an address, over a connection whose certificate Windows has checked.
fn get(host: &str, path: &str) -> Result<String> {
    unsafe {
        let s = Net::new(WinHttpOpen(w!("glassbar"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 8000, 8000, 8000, 10000)?;
        let c = Net::new(WinHttpConnect(s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let r = Net::new(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(r.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut())?;
        if code != 200 { return Err(E_FAIL.into()) }
        let (mut all, mut b) = (vec![], [0u8; 8192]);
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut n)?;
            if n == 0 || all.len() > 1 << 20 { break }
            all.extend_from_slice(&b[..n as usize]);
        }
        Ok(String::from_utf8_lossy(&all).into_owned())
    }
}
fn find(q: &str) -> Option<Vec<Place>> { found(&get("geocoding-api.open-meteo.com", &format!("/v1/search?name={}&count=5&language=en&format=json", crate::find::escape(q))).ok()?) }
fn now(p: &Place) -> Option<Weather> { read(&get("api.open-meteo.com", &format!("/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,apparent_temperature,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=4", p.lat, p.lon)).ok()?) }

pub fn start(hwnd: HWND, msg: u32) -> Sender<Ask> {
    let (tx, rx) = channel();
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        while let Ok(mut a) = rx.recv() {
            // While somebody types, only what stands there after a short rest is looked up.
            while matches!(a, Ask::Find(_)) { match rx.recv_timeout(Duration::from_millis(400)) { Ok(b) => a = b, Err(_) => break } }
            let n = match a { Ask::Find(q) => { let r = find(&q); News::Found(q, r) } Ask::Now(p) => { let r = now(&p); News::Now(p, r) } Ask::Here => News::Here(here()) };
            let b = Box::into_raw(Box::new(n));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

/// The card in the panel of the pill: now, and the next three days.
#[allow(clippy::too_many_arguments)]
pub fn draw(p: &Paint, l: &Look, w: f32, s: &Sky, place: &Option<Place>, fahrenheit: bool, hot: Option<Act>, hits: &mut Vec<(Rect, Act)>) {
    let r = rect(16., 118., w - 32., 76.);
    p.fill(r, 16., if hot == Some(Act::Weather) { l.soft2 } else { l.soft });
    hits.push((r, Act::Weather));
    let icon = |c: &str, r: Rect, size: f32| p.text(c, r, size, false, l.fg, Align::Center);
    let Some(c) = place else {
        icon("\u{26C5}", rect(26., r.y, 44., r.h), 26.);
        p.text("Weather", rect(80., r.y + 16., 240., 22.), 14., true, l.fg, Align::Left);
        p.text(match (s.follow, s.lost) { (true, None) => "Finding your place…", (true, Some(Lost::Refused)) => "Location is off in Windows, click to choose", (true, _) => "Your place was not found, click to choose", _ => "Click to choose your town" }, rect(80., r.y + 38., 240., 20.), 12., false, l.dim, Align::Left);
        return
    };
    let Some(n) = &s.now else {
        p.text(&c.name, rect(32., r.y + 16., 280., 22.), 14., true, l.fg, Align::Left);
        p.text("Waiting for the weather…", rect(32., r.y + 38., 280., 20.), 12., false, l.dim, Align::Left);
        return
    };
    let (sign, words) = looks(n.code, n.day);
    icon(sign, rect(24., r.y, 48., r.h), 30.);
    p.text(&degrees(n.temp, fahrenheit), rect(80., r.y + 7., 60., 26.), 19., true, l.fg, Align::Left);
    p.text(&format!("feels {}", degrees(n.feels, fahrenheit)), rect(124., r.y + 10., 76., 22.), 11., false, l.dim, Align::Left);
    p.text(words, rect(80., r.y + 33., 116., 18.), 12., true, l.fg, Align::Left);
    if s.follow { p.icon('\u{E81D}', rect(78., r.y + 51., 14., 16.), 10., l.accent) }
    let x = if s.follow { 95. } else { 80. };
    p.text(&c.name, rect(x, r.y + 50., 196. - x, 17.), 11., false, l.dim, Align::Left);
    for (k, d) in n.days.iter().skip(1).take(3).enumerate() {
        let q = rect(r.right() - 168. + k as f32 * 54., r.y + 6., 54., 64.);
        let day: String = crate::cal::name(d.date.0, d.date.1, d.date.2, windows::core::w!("ddd")).chars().take(3).collect();
        p.text(&day, rect(q.x, q.y, q.w, 16.), 11., false, l.dim, Align::Center);
        icon(looks(d.code, true).0, rect(q.x, q.y + 16., q.w, 26.), 17.);
        p.text(&format!("{} {}", degrees(d.high, fahrenheit), degrees(d.low, fahrenheit)), rect(q.x, q.y + 44., q.w, 18.), 11., true, l.fg, Align::Center);
    }
}
/// Typing the name of a town, and those that go by it.
#[allow(clippy::too_many_arguments)]
pub fn draw_search(p: &Paint, g: &Gfx, l: &Look, w: f32, top: f32, s: &Sky, hot: Option<Act>, hits: &mut Vec<(Rect, Act)>) {
    let r = rect(16., top, w - 32., crate::cal::HEIGHT);
    p.fill(r, 16., l.soft);
    let mut q = s.typing.clone().unwrap_or_default();
    while g.measure(&q, 14., false) > r.w - 60. { q.remove(0); }
    p.fill(rect(28., top + 48., r.w - 24., 2.), 1., l.accent);
    if q.is_empty() { p.text("Type the name of your town", rect(36., top + 8., 280., 38.), 14., false, l.dim, Align::Left) } else { p.text(&q, rect(30., top + 8., r.w - 28., 38.), 14., false, l.fg, Align::Left) }
    p.fill(rect(31. + if q.is_empty() { 0. } else { g.measure(&q, 14., false) }, top + 17., 2., 20.), 1., l.accent);
    let say = |t: &str| p.para(t, rect(36., top + 74., r.w - 40., 80.), 13., l.dim);
    match &s.found {
        None if q.trim().chars().count() > 1 => say("Looking…"),
        None => {
            // The way back to the place where this computer is.
            let q = rect(22., top + 56., r.w - 12., 40.);
            let (a, t, sub) = if s.lost == Some(Lost::Refused) { (Act::Page("ms-settings:privacy-location"), "Location is off in Windows", "Click to open its settings") } else { (Act::Here, "Use my location", if s.follow { "In use now" } else { "Windows says where this PC is" }) };
            if hot == Some(a) { p.fill(q, 11., l.soft2) }
            p.icon('\u{E81D}', rect(q.x + 8., q.y, 26., q.h), 16., l.accent);
            p.text(t, rect(q.x + 42., q.y + 3., q.w - 60., 19.), 13., true, l.fg, Align::Left);
            p.text(sub, rect(q.x + 42., q.y + 20., q.w - 60., 16.), 11., false, l.dim, Align::Left);
            hits.push((q, a));
            p.para("Only the position, to about ten kilometres, or the town you type goes to Open-Meteo, a free weather service.", rect(36., top + 116., r.w - 40., 80.), 12., l.dim)
        }
        Some(None) => say("There is no answer. Is the internet there?"),
        Some(Some(f)) if f.is_empty() => say("No town goes by that name"),
        Some(Some(f)) => for (i, c) in f.iter().take(5).enumerate() {
            let q = rect(22., top + 56. + i as f32 * 42., r.w - 12., 40.);
            if hot == Some(Act::City(i)) { p.fill(q, 11., l.soft2) }
            p.text(&c.name, rect(q.x + 12., q.y + 3., q.w - 24., 19.), 13., true, l.fg, Align::Left);
            p.text(&c.land, rect(q.x + 12., q.y + 20., q.w - 24., 16.), 11., false, l.dim, Align::Left);
            hits.push((q, Act::City(i)));
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn places() {
        let t = r#"{"results":[{"name":"London","latitude":51.50853,"longitude":-0.12574,"country":"United Kingdom","admin1":"England"},{"name":"X"},{"name":"Singapore","latitude":1,"longitude":103,"country":"Singapore"}]}"#;
        let f = found(t).unwrap();
        assert_eq!((f.len(), f[0].land.as_str(), f[1].land.as_str()), (2, "England, United Kingdom", ""));
        assert_eq!((found("{\"generationtime_ms\":1}"), found("oops")), (Some(vec![]), None));
    }
    #[test]
    fn today_and_the_next_days() {
        let t = r#"{"current":{"temperature_2m":-0.4,"apparent_temperature":-4.6,"weather_code":71,"is_day":0},"daily":{"time":["2026-12-27","2026-12-28"],"weather_code":[71,3],"temperature_2m_max":[1.2,3],"temperature_2m_min":[-5,-1],"precipitation_probability_max":[90,null]}}"#;
        let w = read(t).unwrap();
        assert!(!w.day && w.code == 71 && w.days.len() == 2 && w.days[0].rain == Some(90) && w.days[1].rain.is_none() && w.days[1].date == (2026, 12, 28));
        assert_eq!((degrees(w.temp, false), degrees(-0.4, true), degrees(25., true)), ("0\u{B0}".into(), "31\u{B0}".into(), "77\u{B0}".into()));
        for bad in ["", "{}", r#"{"current":{},"daily":{"time":[]}}"#] { assert_eq!(read(bad), None) }
    }
    #[test]
    fn near_the_chosen_town_it_has_its_name() {
        let c = Some(Place { name: "London".into(), land: "England".into(), lat: 51.50853, lon: -0.12574 });
        assert_eq!((named((51.5, -0.1), &c).name.as_str(), named((48.9, 2.3), &c).name.as_str(), named((1., 2.), &None).name.as_str()), ("London", "Your location", "Your location"));
        assert!((apart((51.5, -0.1), (48.9, 2.3)) - 336.).abs() < 10. && apart((0., 179.9), (0., -179.9)) < 30.);
    }
    /// Says only whether it worked, never where.
    #[test]
    #[ignore]
    fn windows_knows_the_place() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let t = std::time::Instant::now();
        println!("place: {:?} in {:?}", here().map(|p| if p == (0., 0.) { "empty" } else { "found" }), t.elapsed());
    }
    #[test]
    fn every_number_has_a_picture() { for c in 0..120 { assert!(!looks(c, true).0.is_empty()) } }
    /// Asks the real service about a place that has nothing to do with this computer.
    #[test]
    #[ignore]
    fn the_service_answers() {
        let p = find("London").unwrap();
        println!("{p:?}\n{:?}", now(&p[0]).unwrap());
    }
}
