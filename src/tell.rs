//! What the pill says by itself: short messages that come and go. And the changes on this computer that are worth one: where the
//! sound comes out, the internet, the lock keys and a new song. Windows tells of the first two; the keys are looked at, not listened to.

use crate::bar::*;
use crate::gear;
use crate::gfx::*;
use crate::quick::Page;
use crate::sense;
use crate::sys::{self, Track};
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::{implement, w, Interface, Result, GUID, PCWSTR};
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32WithDefault;
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------- messages ----------

#[derive(Clone, PartialEq, Debug)]
pub enum Mark { Icon(char), /// What stands on a key.
    Key(&'static str), /// The picture of the song.
    Cover }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hue { Accent, Green, Amber, Grey }
impl Hue {
    /// The badge, and what is drawn on it.
    pub fn colours(self, l: &Look) -> (Rgba, Rgba) {
        let ink = if l.fg.0 > 128 { (16, 19, 28, 1.) } else { (255, 255, 255, 1.) };
        match self { Hue::Accent => (l.accent, l.on_accent), Hue::Green => (sense::colour(l, true), ink), Hue::Amber => (l.amber, ink), Hue::Grey => (l.soft2, l.fg) }
    }
}

/// Where a click on the message leads.
#[derive(Clone, PartialEq, Debug)]
pub enum To { Pill, Agent(String), Page(Page), /// Back to how it was, in this window of the file manager.
    Undo(isize) }

/// Of each kind there is one message at most; a newer one takes the place of the older.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Word, Agent, Sense, Sound, Net, Key, Song, File }

#[derive(Clone, Debug)]
pub struct Msg { pub kind: Kind, pub mark: Mark, pub hue: Hue, pub line: String, pub small: String, pub to: To, ms: u64, pub born: Instant, until: Instant }
impl Msg {
    pub fn new(kind: Kind, mark: Mark, hue: Hue, line: impl Into<String>, small: impl Into<String>, ms: u64) -> Msg {
        let t = Instant::now();
        Msg { kind, mark, hue, line: line.into(), small: small.into(), to: To::Pill, ms, born: t, until: t }
    }
    pub fn to(mut self, to: To) -> Msg { self.to = to; self }
}

/// For so long a message is left alone before the next one comes.
const FAIR: Duration = Duration::from_millis(1900);
/// With less than this left, an older message does not come back.
const WORTH: Duration = Duration::from_millis(1200);

#[derive(Default)]
pub struct Talk {
    /// Being said. Only the last one is seen; those before it come back when it is over, if they still have time left.
    now: Vec<Msg>,
    /// Waiting for their turn.
    next: VecDeque<Msg>,
    pub badge: Option<Layer>,
    /// The one that has made its entrance, and whether it was a song.
    shown: Option<(Instant, bool)>,
    /// It left with a message on it that is over. Then it is to be painted anew.
    stale: Option<Instant>,
    /// How wide the pill is without any message.
    pub room: f32,
    /// Where the pointer was when the pill came up alone.
    pub from: Option<(f32, f32)>,
    pub tune: Tune,
}
impl Talk {
    /// It is there until `step` takes it away, and not until a clock says so, or it would be half gone in between.
    pub fn top(&self) -> Option<&Msg> { self.now.last() }
    fn begin(&mut self, mut m: Msg, t: Instant) {
        self.now.retain(|n| n.kind != m.kind);
        (m.born, m.until) = (t, t + Duration::from_millis(m.ms));
        self.now.push(m)
    }
    fn put(&mut self, m: Msg, t: Instant) {
        self.step(t);
        self.next.retain(|n| n.kind != m.kind);
        // What answers a click or a key comes at once. The rest waits until the one before it has been read.
        if matches!(m.kind, Kind::Word | Kind::Key | Kind::File) || self.now.last().is_none_or(|n| n.kind == m.kind || t >= n.born + FAIR) { self.begin(m, t) } else { self.next.push_back(m) }
    }
    /// What is over goes, and what has waited comes. Returns when to look again.
    fn step(&mut self, t: Instant) -> Option<Instant> {
        if self.now.last().is_some_and(|m| m.until <= t) {
            self.now.pop();
            while self.now.last().is_some_and(|m| m.until < t + WORTH) { self.now.pop(); }
        }
        if self.now.last().is_none_or(|m| t >= m.born + FAIR) { if let Some(m) = self.next.pop_front() { self.begin(m, t) } }
        let top = self.now.last()?;
        Some(if self.next.is_empty() { top.until } else { top.until.min(top.born + FAIR) })
    }
    pub fn drop(&mut self, k: Kind) { self.now.retain(|m| m.kind != k); self.next.retain(|m| m.kind != k) }
}

/// Notices when what plays is something new.
#[derive(Default)]
pub struct Tune { known: Option<String>, begun: bool }
impl Tune {
    pub fn hear(&mut self, t: Option<&Track>) -> bool {
        // What was there before the bar is nothing new.
        let first = !std::mem::replace(&mut self.begun, true);
        let Some(t) = t.filter(|t| t.playing || first) else { return false };
        let song = format!("{}\n{}", t.title, t.artist);
        let new = self.known.as_ref() != Some(&song);
        if new { self.known = Some(song) }
        new && !first
    }
}

// ---------- where the sound comes out ----------

/// Something that sound comes out of.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct Port { pub name: String, /// As Windows numbers them: 1 speakers, 3 headphones, 5 a headset, 9 a screen.
    pub form: u32, /// It comes and goes by itself, unlike what is built in.
    pub own: bool, /// In use.
    pub now: bool }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Turn { Came, Left, Here }

/// What people would call it, and whether it is a thing of its own.
fn named(what: &str, made: &str, bus: &str, form: u32) -> (String, bool) {
    let (far, plug) = (bus.starts_with("BTH") || bus == "USB", matches!(form, 3 | 5));
    // Bluetooth headphones are there twice: for music, and for calls.
    let made = made.split(" Hands-Free").next().unwrap_or(made).trim_end_matches(" Stereo").trim();
    // For what is built in, that is only the name of a driver.
    let name = if far && !made.is_empty() && !made.starts_with("USB ") { made } else if plug { "Headphones" }
        else { what.split_once(" - ").filter(|w| w.0.bytes().all(|b| b.is_ascii_digit())).map_or(what, |w| w.1) };
    (if name.is_empty() { "Speakers" } else { name }.into(), far || plug)
}

/// Follows what is there, and says what is worth a word.
struct Ears { ports: Vec<Port>, hush: Option<Instant> }
impl Ears {
    fn look(&mut self, new: Vec<Port>, t: Instant) -> Option<(Turn, Port)> {
        let old = std::mem::replace(&mut self.ports, new);
        let new = &self.ports;
        let only = |a: &[Port], b: &[Port]| a.iter().filter(|p| p.own && !b.iter().any(|q| q.name == p.name)).max_by_key(|p| (p.now, p.form == 3)).cloned();
        let used = |l: &[Port]| l.iter().find(|p| p.now).cloned();
        let turn = only(new, &old).map(|p| (Turn::Came, p)).or_else(|| only(&old, new).map(|p| (Turn::Left, p)));
        // With what comes or goes the sound moves too, sometimes a moment later. That is one event, not two.
        if turn.is_some() { self.hush = Some(t + Duration::from_secs(6)); return turn }
        let p = used(new).filter(|p| used(&old).is_none_or(|o| o.name != p.name))?;
        self.hush.is_none_or(|h| t >= h).then_some((Turn::Here, p))
    }
}

const fn key(a: u128, pid: u32) -> PROPERTYKEY { PROPERTYKEY { fmtid: GUID::from_u128(a), pid } }
const WHAT: PROPERTYKEY = key(0xa45c254e_df1c_4efd_8020_67d146a850e0, 2);
const BUS: PROPERTYKEY = key(0xa45c254e_df1c_4efd_8020_67d146a850e0, 24);
const MADE: PROPERTYKEY = key(0x026e516e_b814_414b_83cd_856d6fef4822, 2);

fn ports() -> Vec<Port> {
    if let Some(p) = world().and_then(|w| w.ports) { return p }
    (|| -> Result<Vec<Port>> { unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let now = e.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|d| d.GetId()).map(gear::text).unwrap_or_default();
        let c = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..c.GetCount()?).map(|i| {
            let d = c.Item(i)?;
            let p = d.OpenPropertyStore(STGM_READ)?;
            let s = |k: &PROPERTYKEY| p.GetValue(k).map(|v| v.to_string()).unwrap_or_default();
            let form = p.GetValue(&PKEY_AudioEndpoint_FormFactor).map_or(1, |v| PropVariantToUInt32WithDefault(&v, 1));
            let (name, own) = named(&s(&WHAT), &s(&MADE), &s(&BUS), form);
            Ok(Port { name, form, own, now: gear::text(d.GetId()?) == now })
        }).collect()
    } })().unwrap_or_default()
}
/// What a Bluetooth device last said of its battery, and how long ago that was. The device manager keeps it.
fn charge(name: &str) -> Option<(u8, Duration)> {
    windows_core::link!("cfgmgr32.dll" "system" fn CM_Get_Device_ID_ListW(filter: PCWSTR, list: *mut u16, len: u32, flags: u32) -> u32);
    windows_core::link!("cfgmgr32.dll" "system" fn CM_Locate_DevNodeW(dev: *mut u32, id: PCWSTR, flags: u32) -> u32);
    windows_core::link!("cfgmgr32.dll" "system" fn CM_Get_DevNode_PropertyW(dev: u32, key: *const PROPERTYKEY, kind: *mut u32, to: *mut u8, size: *mut u32, flags: u32) -> u32);
    const BY_BUS_AND_HERE: u32 = 0x101;
    const NAME: PROPERTYKEY = key(0xa45c254e_df1c_4efd_8020_67d146a850e0, 14);
    const FULL: PROPERTYKEY = key(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5, 2);
    const WHEN: PROPERTYKEY = key(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5, 7);
    let mut best: Option<(u8, u64)> = None;
    for bus in [w!("BTHENUM"), w!("BTHLEDEVICE"), w!("BTHLE")] {
        let mut all = vec![0u16; 1 << 16];
        if unsafe { CM_Get_Device_ID_ListW(bus, all.as_mut_ptr(), all.len() as u32, BY_BUS_AND_HERE) } != 0 { continue }
        for id in all.split_inclusive(|c| *c == 0).take_while(|i| i.len() > 1) {
            let mut dev = 0;
            if unsafe { CM_Locate_DevNodeW(&mut dev, PCWSTR(id.as_ptr()), 0) } != 0 { continue }
            let get = |k: &PROPERTYKEY| { let (mut b, mut n, mut kind) = ([0u8; 512], 512, 0); (unsafe { CM_Get_DevNode_PropertyW(dev, k, &mut kind, b.as_mut_ptr(), &mut n, 0) } == 0).then(|| b[..n as usize].to_vec()) };
            let Some(v) = get(&FULL).and_then(|b| b.first().copied()).filter(|v| *v <= 100) else { continue };
            // "Blue Buds 2 Hands-Free AG"
            let words: Vec<u16> = get(&NAME).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if !String::from_utf16_lossy(&words).starts_with(name) { continue }
            let at = get(&WHEN).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes);
            if best.is_none_or(|b| at >= b.1) { best = Some((v, at)) }
        }
    }
    let (v, at) = best?;
    // In steps of 100 ns, counted from the year 1601.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    Some((v, Duration::from_micros(now.saturating_sub(at) / 10)))
}
/// How full the battery is, if the device has said so since it connected.
fn power(name: &str) -> Option<u8> {
    if let Some(w) = world() { return w.power }
    charge(name).filter(|c| c.1 < Duration::from_secs(120)).map(|c| c.0)
}

// ---------- the internet ----------

#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
pub struct Link { /// The kind of card it goes through, by its official number: 6 cable, 71 Wi-Fi, 243 and 244 mobile.
    pub card: u32, pub name: String, /// 3: all of it; 2: a page to sign in; less: nothing.
    pub level: i32 }
impl Link {
    fn sign(&self) -> char { match self.card { 71 => '\u{E701}', 6 => '\u{E839}', 243 | 244 => '\u{EC3B}', _ => '\u{E705}' } }
}
fn link() -> Link {
    if let Some(l) = world().and_then(|w| w.link) { return l }
    (|| -> Result<Link> {
        let p = NetworkInformation::GetInternetConnectionProfile()?;
        let card = p.NetworkAdapter()?.IanaInterfaceType()?;
        Ok(Link { card, name: if card == 6 { "Network cable".into() } else { p.ProfileName()?.to_string() }, level: p.GetNetworkConnectivityLevel()?.0 })
    })().unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way { Lost, Back, Other, Door }
/// After the start and after sleep everything comes back by itself, and nobody has to be told.
const CALM: Duration = Duration::from_secs(20);
/// Follows the way to the internet. A short break is not worth a word.
struct Road { said: Link, now: Link, since: Instant, calm: Instant }
impl Road {
    fn new(l: Link, t: Instant) -> Road { Road { said: l.clone(), now: l, since: t, calm: t + CALM } }
    fn open(&self) -> bool { self.said != self.now }
    fn look(&mut self, l: Link, t: Instant) -> Option<(Way, Link)> {
        if l != self.now { (self.now, self.since) = (l, t) }
        if !self.open() { return None }
        let on = self.now.level == 3;
        if t < self.calm { if on { self.said = self.now.clone() } return None }
        if t < self.since + Duration::from_millis(if on { 1200 } else { 3000 }) { return None }
        let was = std::mem::replace(&mut self.said, self.now.clone());
        let way = match (was.level, self.now.level) { (3, 3) => Way::Other, (_, 3) => Way::Back, (_, 2) => Way::Door, (2.., _) => Way::Lost, _ => return None };
        Some((way, self.now.clone()))
    }
}

// ---------- the thread that notices ----------

/// Caps Lock, Num Lock and Scroll Lock.
fn locks() -> [bool; 3] {
    if let Some(k) = world().and_then(|w| w.keys) { return k }
    [VK_CAPITAL, VK_NUMLOCK, VK_SCROLL].map(|k| unsafe { GetKeyState(k.0 as i32) } & 1 != 0)
}

pub enum News { Sound(Turn, Port), Power(String, u8), Net(Way, Link), Key(usize, bool) }

/// A test has a world of its own, in a file, so nobody has to pull a cable for it.
#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct World { ports: Option<Vec<Port>>, link: Option<Link>, keys: Option<[bool; 3]>, power: Option<u8>, song: Option<(String, String)> }
fn world() -> Option<World> {
    static LAST: std::sync::Mutex<Option<World>> = std::sync::Mutex::new(None);
    if !crate::testing() { return None }
    let file = std::env::var_os("GLASSBAR_TEST_WORLD")?;
    let mut last = LAST.lock().ok()?;
    // While it is being written it stays as it was.
    if let Some(w) = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()) { *last = Some(w) }
    last.clone()
}
/// A song for a test, with a picture in the colours of its name.
fn song(n: &(String, String)) -> Track {
    let k = n.0.bytes().map(u32::from).sum::<u32>();
    let px = (0..64 * 64u32).flat_map(|i| { let (x, y) = (i % 64, i / 64); [(40 + k * 7 % 160 + x) as u8, (30 + k * 3 % 90 + y / 2) as u8, (90 + k * 11 % 130 + (x + y) / 4) as u8, 255] }).collect();
    let art = (px, 64, 64);
    #[cfg(feature = "stage")]
    let art = crate::stage::cover(&n.0).unwrap_or(art);
    Track { title: n.0.clone(), artist: n.1.clone(), playing: true, art: Some(std::sync::Arc::new(art)), at: Some((42., 214., Instant::now())) }
}

/// Whether the lock keys are to be looked at.
pub static KEYS: AtomicBool = AtomicBool::new(false);

enum Poke { Sound, Net }
#[implement(IMMNotificationClient)]
struct Ear(Sender<Poke>);
impl IMMNotificationClient_Impl for Ear_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { let _ = self.0.send(Poke::Sound); Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { let _ = self.0.send(Poke::Sound); Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { let _ = self.0.send(Poke::Sound); Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> { if flow == eRender && role == eMultimedia { let _ = self.0.send(Poke::Sound); } Ok(()) }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> { Ok(()) }
}

/// For how long this computer has slept in all.
fn slept() -> Duration {
    windows_core::link!("kernel32.dll" "system" fn QueryUnbiasedInterruptTime(t: *mut u64) -> windows_core::BOOL);
    let mut awake = 0;
    unsafe { let _ = QueryUnbiasedInterruptTime(&mut awake); Duration::from_millis(GetTickCount64().saturating_sub(awake / 10_000)) }
}

pub fn start(hwnd: HWND, msg: u32) {
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let send = |n: News| { let b = Box::into_raw(Box::new(n)); if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) } };
        let (tx, rx) = channel();
        let (ear, t): (IMMNotificationClient, _) = (Ear(tx.clone()).into(), tx.clone());
        let list = unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) };
        if let Err(e) = list.as_ref().map_err(|e| e.clone()).and_then(|l| unsafe { l.RegisterEndpointNotificationCallback(&ear) }) { crate::log(&format!("sound outputs: {e:?}")) }
        if let Err(e) = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| { let _ = t.send(Poke::Net); Ok(()) })) { crate::log(&format!("network: {e:?}")) }

        let start = Instant::now();
        let (mut ears, mut road, mut keys) = (Ears { ports: ports(), hush: None }, Road::new(link(), start), locks());
        let (mut due, mut fill, mut rest): (Option<Instant>, Vec<(Instant, String)>, _) = (None, vec![], slept());
        let (mut quiet, mut played) = (start, None);
        let test = world().is_some();
        if test { road.calm = start }
        loop {
            let wait = if test || KEYS.load(Relaxed) { 80 } else if due.is_some() || !fill.is_empty() || road.open() { 250 } else { 30_000 };
            let poke = rx.recv_timeout(Duration::from_millis(wait));
            let t = Instant::now();
            // What is plugged in is found anew after sleep; what is still as it was then is no news.
            let s = slept();
            if s > rest + Duration::from_secs(3) { (quiet, road.calm) = (t + Duration::from_secs(8), t + CALM); due = Some(quiet) }
            rest = s;
            match poke {
                // One device makes several changes, one right after the other.
                Ok(Poke::Sound) => due = Some(quiet.max(t + Duration::from_millis(700))),
                Ok(Poke::Net) => if let Some((w, l)) = road.look(link(), t) { send(News::Net(w, l)) },
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if test {
                if ports() != ears.ports { due = due.or(Some(t + Duration::from_millis(700))) }
                if let Some(n) = world().and_then(|w| w.song).filter(|n| played.as_ref() != Some(n)) {
                    let b = Box::into_raw(Box::new(Some(song(&n))));
                    unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), crate::WM_TRACK, WPARAM(0), LPARAM(b as isize)); }
                    played = Some(n)
                }
            }
            if road.open() || test { if let Some((w, l)) = road.look(link(), t) { send(News::Net(w, l)) } }
            if due.is_some_and(|d| d <= t) {
                due = None;
                if let Some((turn, p)) = ears.look(ports(), t) {
                    // The battery is known a moment after the connection.
                    fill = if turn == Turn::Came { [900, 2200, 3600].map(|ms| (t + Duration::from_millis(ms), p.name.clone())).into() } else { vec![] };
                    send(News::Sound(turn, p));
                }
            }
            if fill.first().is_some_and(|f| f.0 <= t) { let n = fill.remove(0).1; if let Some(v) = power(&n) { fill.clear(); send(News::Power(n, v)) } }
            if KEYS.load(Relaxed) {
                let now = locks();
                for i in 0..3 { if now[i] != keys[i] { send(News::Key(i, now[i])) } }
                keys = now;
            } else if test { keys = locks() }
        }
    });
}

// ---------- on the pill ----------

/// Does the window in front show this song anyway?
fn looks_at(title: &str) -> bool {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), &mut b) } as usize;
    !title.is_empty() && String::from_utf16_lossy(&b[..n]).contains(title)
}

impl Bar {
    /// The message that is to be seen now. The volume comes before it if it was changed since.
    pub fn message(&self) -> Option<&Msg> { self.talk.top().filter(|m| self.vol_until.is_none_or(|u| u <= Instant::now() || u - VOLUME_TIME <= m.born)) }
    pub fn saying(&self) -> bool { self.talk.top().is_some() || self.level.called && self.vol_until.is_some_and(|u| u > Instant::now()) }
    /// A short answer to something that was just done.
    pub fn say(&mut self, c: char, t: String, secs: u64) -> Result<()> { self.speak(Msg::new(Kind::Word, Mark::Icon(c), if c == '\u{E783}' { Hue::Amber } else { Hue::Accent }, t, "", secs * 1000)) }
    pub fn speak(&mut self, m: Msg) -> Result<()> { self.talk.put(m, Instant::now()); self.talk_tick() }
    /// The file manager says how far it is, or what it has done.
    pub fn files_say(&mut self, s: crate::files::Said) -> Result<()> {
        self.copying(s.part)?;
        if s.part.is_some() { return Ok(()) }
        self.talk.drop(Kind::File);
        if s.text.is_empty() { return self.talk_tick() }
        let (a, b) = s.text.split_once(" · ").unwrap_or((&s.text, ""));
        let small = [b, if s.undo { "click to undo" } else { "" }].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.speak(Msg::new(Kind::File, Mark::Icon('\u{E8B7}'), Hue::Accent, a, small, 8000).to(if s.undo { To::Undo(s.from) } else { To::Pill }))
    }
    /// The same for what can wait: a film or a game is not disturbed for it.
    fn announce(&mut self, m: Msg) -> Result<()> { if self.full || self.away { return Ok(()) } self.speak(m) }
    /// Messages come and go on time.
    pub fn talk_tick(&mut self) -> Result<()> {
        let now = Instant::now();
        if let Some(t) = self.talk.step(now) { unsafe { SetTimer(Some(self.input), T_TALK, (t - now).as_millis() as u32 + 16, None); } }
        let (top, was) = (self.talk.top().map(|m| (m.born, m.mark == Mark::Cover)), self.talk.shown);
        if top.is_none() && was.is_some() && self.peek {
            // Alone it leaves as it is.
            (self.talk.shown, self.talk.stale) = (None, Some(now + Duration::from_millis(300)));
            unsafe { SetTimer(Some(self.input), T_TALK, 320, None); }
        } else if top != was || self.talk.stale.is_some_and(|t| t <= now || !self.gone) {
            (self.talk.shown, self.talk.stale) = (top, None);
            self.pill()?;
            self.enter(top.is_some(), top.or(was).is_some_and(|t| t.1))?;
        }
        self.settle()
    }
    /// The entrance of a message, or of what comes back after it.
    fn enter(&mut self, new: bool, song: bool) -> Result<()> {
        if self.open == Some(PILL) { return Ok(()) }
        // The picture of a song stays where it is, so only that jumps and nothing fades.
        if !song { self.g.arrive(&self.stage.as_ref().unwrap().0[PILL].face.v.cast()?)? }
        let Some(m) = self.message().filter(|_| new).cloned() else { return Ok(()) };
        if let Some(b) = &self.talk.badge { self.g.pop(&b.v.cast()?, if song { 0.72 } else { 0.3 })? }
        if let Some(g) = self.song.glow.as_ref().filter(|_| !song) { if m.hue == Hue::Grey { self.g.fade(&g.cast()?, 0., 200, 0)? } else { self.g.flash(&g.cast()?)? } }
        Ok(())
    }
    /// The pill is clicked while it says something.
    pub fn follow_message(&mut self) -> Result<()> {
        let Some((to, kind)) = self.message().map(|m| (m.to.clone(), m.kind)) else { return self.toggle(PILL) };
        match to {
            To::Pill => self.toggle(PILL),
            To::Agent(id) => self.jump(&id),
            To::Undo(h) => { self.talk.drop(kind); unsafe { let _ = PostMessageW(Some(HWND(h as _)), crate::files::WM_UNDO, WPARAM(0), LPARAM(0)); } self.talk_tick() }
            To::Page(p) => {
                self.talk.drop(kind);
                self.talk_tick()?;
                if self.open != Some(TRAY) { self.toggle(TRAY)? }
                self.page(p)
            }
        }
    }

    pub fn tell_news(&mut self, n: News) -> Result<()> {
        match n {
            News::Sound(turn, p) => {
                // The volume is that of what is in use now.
                if let Some(v) = &mut self.vol { v.follow(); }
                self.face(TRAY)?;
                if self.open == Some(TRAY) && self.quick.page == Page::Sound { let _ = self.gear.rest.send(gear::Job::Outs); }
                if !self.cfg.tell_sound { return Ok(()) }
                let sign = match p.form { 3 => '\u{E7F6}', 5 => '\u{E95B}', 9 => '\u{E7F4}', _ => '\u{E7F5}' };
                let (small, hue) = match turn { Turn::Came => ("Connected", Hue::Green), Turn::Left => ("Disconnected", Hue::Grey), Turn::Here => ("Plays here now", Hue::Accent) };
                self.announce(Msg::new(Kind::Sound, Mark::Icon(sign), hue, p.name, small, 5000).to(To::Page(Page::Sound)))
            }
            News::Power(name, v) => {
                let Some(m) = self.talk.now.iter_mut().chain(&mut self.talk.next).find(|m| m.kind == Kind::Sound && m.line == name && m.hue == Hue::Green) else { return Ok(()) };
                m.small = format!("Connected · battery {v}%");
                // Long enough to be read, also if it has come late.
                m.until = m.until.max(Instant::now() + Duration::from_millis(2500));
                self.pill()?;
                self.talk_tick()
            }
            News::Net(way, l) => {
                self.net = sys::network();
                self.face(TRAY)?;
                if !self.cfg.tell_net { return Ok(()) }
                let (sign, hue, line, small) = match way {
                    Way::Lost => ('\u{F384}', Hue::Amber, "No internet".into(), "Connection lost"),
                    Way::Back => (l.sign(), Hue::Green, l.name, "Back online"),
                    Way::Other => (l.sign(), Hue::Green, l.name, "Connected"),
                    Way::Door => (l.sign(), Hue::Amber, l.name, "Wants you to sign in"),
                };
                self.announce(Msg::new(Kind::Net, Mark::Icon(sign), hue, line, small, 5000).to(To::Page(Page::Wifi)))
            }
            News::Key(i, on) => {
                let (name, sign) = [("Caps Lock", if on { "A" } else { "a" }), ("Num Lock", "1"), ("Scroll Lock", "\u{2195}")][i];
                self.announce(Msg::new(Kind::Key, Mark::Key(sign), if on { Hue::Accent } else { Hue::Grey }, format!("{name} {}", if on { "on" } else { "off" }), "", 1600))
            }
        }
    }
    /// A song has begun, and its picture had a moment to arrive.
    pub fn song_began(&mut self) -> Result<()> {
        let Some(t) = self.track.clone().filter(|t| t.playing) else { return Ok(()) };
        // Who looks at the player does not need the pill to come up for it.
        if !self.cfg.tell_songs || self.open == Some(PILL) || self.gone && looks_at(&t.title) { return Ok(()) }
        self.announce(Msg::new(Kind::Song, Mark::Cover, Hue::Accent, t.title, if t.artist.is_empty() { "Now playing".into() } else { t.artist }, 4500))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn msg(kind: Kind, line: &str, ms: u64) -> Msg { Msg::new(kind, Mark::Icon('x'), Hue::Accent, line, "", ms) }
    fn after(t: Instant, ms: u64) -> Instant { t + Duration::from_millis(ms) }
    fn top(k: &Talk) -> &str { k.top().map_or("", |m| &m.line) }

    #[test]
    fn one_message_after_the_other() {
        let (mut k, t) = (Talk::default(), Instant::now());
        k.put(msg(Kind::Sound, "buds", 5000), t);
        k.put(msg(Kind::Song, "song", 4500), after(t, 300));
        assert_eq!(top(&k), "buds");
        // The one that waits gets its turn as soon as the first one was read, and then has all of its time.
        assert_eq!(k.step(after(t, 400)), Some(after(t, 1900)));
        assert_eq!(k.step(after(t, 1900)), Some(after(t, 6400)));
        assert_eq!(top(&k), "song");
        // Of the first one too little is left to come back for.
        assert_eq!((k.step(after(t, 6400)), top(&k)), (None, ""));
    }
    #[test]
    fn a_key_comes_at_once_and_what_was_there_comes_back() {
        let (mut k, t) = (Talk::default(), Instant::now());
        k.put(msg(Kind::Agent, "needs you", 12000), t);
        k.put(msg(Kind::Key, "caps on", 1600), after(t, 200));
        assert_eq!(top(&k), "caps on");
        k.put(msg(Kind::Key, "caps off", 1600), after(t, 900));
        assert_eq!((top(&k), k.now.len()), ("caps off", 2));
        assert_eq!(k.step(after(t, 2500)), Some(after(t, 12000)));
        assert_eq!(top(&k), "needs you");
        k.drop(Kind::Agent);
        assert_eq!(k.step(after(t, 2600)), None);
    }
    #[test]
    fn a_newer_one_replaces_its_own_kind() {
        let (mut k, t) = (Talk::default(), Instant::now());
        k.put(msg(Kind::Net, "lost", 5000), t);
        for (ms, s) in [(100, "one"), (200, "two"), (300, "three")] { k.put(msg(Kind::Song, s, 4500), after(t, ms)) }
        assert_eq!((k.next.len(), top(&k)), (1, "lost"));
        k.put(msg(Kind::Net, "back", 5000), after(t, 1000));
        assert_eq!((k.now.len(), top(&k)), (1, "back"));
        k.step(after(t, 2900));
        assert_eq!((top(&k), k.next.len()), ("three", 0));
        // What was covered by the song is over in the meantime.
        assert_eq!(k.step(after(t, 7400)), None);
    }
    #[test]
    fn names_that_people_know() {
        let n = |a, b, c, f| named(a, b, c, f);
        assert_eq!(n("Headphones", "Blue Buds 2", "BTHENUM", 3), ("Blue Buds 2".into(), true));
        assert_eq!(n("Headset", "Blue Buds 2 Hands-Free", "BTHHFENUM", 5), ("Blue Buds 2".into(), true));
        assert_eq!(n("Speakers", "Some-PC Hands-Free HF Audio", "BTHHFENUM", 1), ("Some-PC".into(), true));
        assert_eq!(n("Speakers", "Wired Buds", "USB", 1), ("Wired Buds".into(), true));
        assert_eq!(n("Speakers", "USB Audio Device", "USB", 1), ("Speakers".into(), true));
        assert_eq!(n("Realtek HD Audio 2nd output", "Realtek(R) Audio", "HDAUDIO", 3), ("Headphones".into(), true));
        assert_eq!(n("Speakers", "Realtek(R) Audio", "HDAUDIO", 1), ("Speakers".into(), false));
        assert_eq!(n("1 - Desk Screen", "AMD High Definition Audio Device", "HDAUDIO", 9), ("Desk Screen".into(), false));
        assert_eq!(n("", "", "", 1), ("Speakers".into(), false));
    }
    fn port(name: &str, form: u32, own: bool, now: bool) -> Port { Port { name: name.into(), form, own, now } }
    #[test]
    fn headphones_come_and_go() {
        let t = Instant::now();
        let speakers = |now| port("Speakers", 1, false, now);
        let mut e = Ears { ports: vec![speakers(true)], hush: None };
        // First for calls, then for music, and then the sound moves over: all that is one connection.
        let (turn, p) = e.look(vec![speakers(true), port("Buds", 5, true, false)], t).unwrap();
        assert_eq!((turn, p.name.as_str()), (Turn::Came, "Buds"));
        assert_eq!(e.look(vec![speakers(true), port("Buds", 5, true, false), port("Buds", 3, true, false)], after(t, 900)), None);
        assert_eq!(e.look(vec![speakers(false), port("Buds", 5, true, false), port("Buds", 3, true, true)], after(t, 1800)), None);
        // Somebody chooses another output by hand.
        let (turn, p) = e.look(vec![speakers(true), port("Buds", 5, true, false), port("Buds", 3, true, false)], after(t, 60_000)).unwrap();
        assert_eq!((turn, p.name.as_str()), (Turn::Here, "Speakers"));
        let (turn, p) = e.look(vec![speakers(true)], after(t, 90_000)).unwrap();
        assert_eq!((turn, p.form), (Turn::Left, 3));
        // A screen that goes to sleep takes its speakers with it. Only where the sound goes then counts.
        assert_eq!(e.look(vec![speakers(true), port("Screen", 9, false, false)], after(t, 120_000)), None);
        assert_eq!(e.look(vec![speakers(false), port("Screen", 9, false, true)], after(t, 130_000)).unwrap().0, Turn::Here);
        assert_eq!(e.look(vec![], after(t, 140_000)), None);
    }
    fn net(card: u32, name: &str, level: i32) -> Link { Link { card, name: name.into(), level } }
    #[test]
    fn only_a_real_break_is_told() {
        let t = Instant::now();
        let (home, cable, none) = (net(71, "Home", 3), net(6, "Network cable", 3), Link::default());
        let mut r = Road::new(none.clone(), t);
        // At the start it connects by itself.
        assert_eq!((r.look(home.clone(), after(t, 4000)), r.open()), (None, false));
        assert_eq!(r.look(none.clone(), after(t, 30_000)), None);
        assert_eq!((r.look(home.clone(), after(t, 32_000)), r.open()), (None, false));
        assert_eq!(r.look(none.clone(), after(t, 40_000)), None);
        assert_eq!(r.look(none.clone(), after(t, 43_000)).unwrap().0, Way::Lost);
        assert_eq!(r.look(none.clone(), after(t, 50_000)), None);
        assert_eq!(r.look(net(71, "Hotel", 2), after(t, 60_000)), None);
        assert_eq!(r.look(net(71, "Hotel", 2), after(t, 63_000)).unwrap().0, Way::Door);
        assert_eq!(r.look(net(71, "Hotel", 3), after(t, 70_000)), None);
        assert_eq!(r.look(net(71, "Hotel", 3), after(t, 71_200)).unwrap(), (Way::Back, net(71, "Hotel", 3)));
        r.look(cable.clone(), after(t, 80_000));
        assert_eq!(r.look(cable.clone(), after(t, 81_200)).unwrap(), (Way::Other, cable.clone()));
        // Awake again: it is only told if it stays away.
        r.calm = after(t, 120_000);
        assert_eq!(r.look(none.clone(), after(t, 100_000)), None);
        assert_eq!(r.look(none.clone(), after(t, 119_000)), None);
        assert_eq!(r.look(none, after(t, 120_000)).unwrap().0, Way::Lost);
    }
    #[test]
    fn a_new_song_and_only_that() {
        let mut u = Tune::default();
        let s = |title: &str, playing| Track { title: title.into(), playing, ..Default::default() };
        assert!(!u.hear(Some(&s("A", true))) && !u.hear(Some(&s("A", false))) && !u.hear(Some(&s("A", true))));
        assert!(u.hear(Some(&s("B", true))) && !u.hear(Some(&s("B", true))));
        assert!(!u.hear(None) && !u.hear(Some(&s("C", false))) && u.hear(Some(&s("C", true))));
        let mut u = Tune::default();
        assert!(!u.hear(None) && u.hear(Some(&s("A", true))));
    }
    #[test]
    fn reads_what_is_here() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        println!("outputs {:?}\nnetwork {:?}\nCaps, Num, Scroll {:?}, slept {:?}", ports(), link(), locks(), slept());
        assert!(ports().iter().filter(|p| p.now).count() <= 1);
    }
    /// `cargo test batteries -- --ignored --nocapture`, with the names of devices in GLASSBAR_NAMES, parted by commas.
    #[test]
    #[ignore]
    fn batteries() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        for n in std::env::var("GLASSBAR_NAMES").unwrap_or_default().split(',') { let t = Instant::now(); println!("{n}: {:?}, to be shown: {:?}, asked in {:?}", charge(n), power(n), t.elapsed()) }
    }
}
