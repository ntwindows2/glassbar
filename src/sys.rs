//! Load, battery, network, volume and what is playing.

use crate::apps::Pixels;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Instant;
use windows::core::{implement, Interface, Result};
use windows::Graphics::Imaging::*;
use windows::Storage::Streams::IRandomAccessStream;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetBestInterface, GetIfEntry2, GetIfTable2, MIB_IF_ROW2};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowRect, PostMessageW};

#[derive(Default)]
pub struct Load { idle: u64, all: u64 }
impl Load {
    /// Processor and memory in percent; the processor since the last call.
    pub fn read(&mut self) -> (u32, u32) {
        let n = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        let (mut i, mut k, mut u) = Default::default();
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)); let _ = GlobalMemoryStatusEx(&mut m); }
        let (idle, all) = (n(i), n(k) + n(u)); // kernel time includes idle time
        let (di, da) = (idle - self.idle, all - self.all);
        *self = Load { idle, all };
        (if da == 0 { 0 } else { (100 - (di * 100 / da).min(100)) as u32 }, m.dwMemoryLoad)
    }
}

/// What goes in and out through the network cards.
#[derive(Default)]
pub struct Traffic { /// Each card with what it had counted at the last look.
    cards: Vec<(u32, u64, u64)>, at: Option<Instant>, looks: u32, /// Bytes in and out since the cards came up.
    pub all: (u64, u64) }
impl Traffic {
    /// Bytes in and out in a second, on average since the last call. `None` while nothing is connected.
    pub fn read(&mut self) -> Option<(u64, u64)> {
        if self.looks % 10 == 0 || self.cards.is_empty() {
            let now = cards();
            self.cards.retain(|c| now.contains(&c.0));
            // Of a new one only what comes from now on counts.
            for i in now { if !self.cards.iter().any(|c| c.0 == i) { self.cards.push((i, u64::MAX, u64::MAX)) } }
        }
        self.looks = self.looks.wrapping_add(1);
        let now = Instant::now();
        let secs = self.at.replace(now).map_or(1., |t| now.duration_since(t).as_secs_f64());
        let mut new = (0, 0);
        self.all = (0, 0);
        for c in &mut self.cards {
            let mut r = MIB_IF_ROW2 { InterfaceIndex: c.0, ..Default::default() };
            if unsafe { GetIfEntry2(&mut r) }.is_err() { continue }
            // One that was switched off and on counts from nothing again.
            new = (new.0 + r.InOctets.saturating_sub(c.1), new.1 + r.OutOctets.saturating_sub(c.2));
            (c.1, c.2) = (r.InOctets, r.OutOctets);
            self.all = (self.all.0 + c.1, self.all.1 + c.2);
        }
        (!self.cards.is_empty()).then(|| rate(new, secs))
    }
}
fn rate(b: (u64, u64), secs: f64) -> (u64, u64) { let s = secs.max(0.05); ((b.0 as f64 / s) as u64, (b.1 as f64 / s) as u64) }
/// The cards that are really there and connected. Windows has many more, for virtual machines, tunnels and bridges, and those
/// pass the same bytes on to each other; but in the end everything goes through a real one, and only once. Which way leads to
/// the internet is no help: there can be two, and Windows takes now one and now the other.
fn cards() -> Vec<u32> {
    let mut out = vec![];
    unsafe {
        let mut t = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() { return out }
        // The first bit says that it is hardware, the second that it only looks on.
        for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) { if r.InterfaceAndOperStatusFlags._bitfield & 3 == 1 && r.OperStatus == IfOperStatusUp && r.MediaConnectState == MediaConnectStateConnected { out.push(r.InterfaceIndex) } }
        FreeMibTable(t as _);
        // Inside of a virtual machine there may be none. Then it is the one that Windows would take; this only looks it up.
        let mut i = 0;
        if out.is_empty() && GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut i) == 0 { out.push(i) }
    }
    out
}
/// "640 KB", "1.2 MB", "35 MB", "14.2 GB".
pub fn amount(b: u64) -> String {
    let k = b as f64 / 1024.;
    if k < 999.5 { format!("{k:.0} KB") } else if k < 9.95 * 1024. { format!("{:.1} MB", k / 1024.) } else if k < 999.5 * 1024. { format!("{:.0} MB", k / 1024.) } else if k < 999.5 * 1048576. { format!("{:.1} GB", k / 1048576.) } else { format!("{:.1} TB", k / 1073741824.) }
}

/// Percent and whether it is charging; `None` on a computer without a battery.
pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Net { None, Wifi, Cable }
pub fn network() -> Net {
    match NetworkInformation::GetInternetConnectionProfile() {
        Ok(p) => if p.IsWlanConnectionProfile().unwrap_or(false) { Net::Wifi } else { Net::Cable },
        Err(_) => Net::None,
    }
}

/// The volume of whatever the sound comes out of now.
pub struct Volume { e: IMMDeviceEnumerator, cur: Option<(String, IAudioEndpointVolume, IAudioEndpointVolumeCallback)>, hwnd: HWND, msg: u32 }
impl Volume {
    pub fn new(hwnd: HWND, msg: u32) -> Result<Volume> {
        let mut v = Volume { e: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? }, cur: None, hwnd, msg };
        v.follow();
        Ok(v)
    }
    /// Switch to the current output device if it has changed. Returns whether it has.
    pub fn follow(&mut self) -> bool {
        unsafe {
            let Ok(d) = self.e.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return self.cur.take().is_some() };
            let id = d.GetId().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
            if self.cur.as_ref().is_some_and(|c| c.0 == id) { return false }
            if let Some(c) = self.cur.take() { let _ = c.1.UnregisterControlChangeNotify(&c.2); }
            let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return true };
            let cb: IAudioEndpointVolumeCallback = Changed { hwnd: self.hwnd.0 as isize, msg: self.msg }.into();
            let _ = v.RegisterControlChangeNotify(&cb);
            self.cur = Some((id, v, cb));
            true
        }
    }
    /// 0..100 and whether it is muted.
    pub fn get(&self) -> Option<(u32, bool)> {
        if knob() { let k = KNOB.load(Relaxed); return Some((k & 0xFF, k >> 8 != 0)) }
        let v = &self.cur.as_ref()?.1;
        unsafe { Some(((v.GetMasterVolumeLevelScalar().ok()? * 100.).round() as u32, v.GetMute().ok()?.as_bool())) }
    }
    pub fn set(&self, to: f32) {
        if crate::STAGE { return }
        if knob() { KNOB.store((to.clamp(0., 1.) * 100.).round() as u32, Relaxed); return self.turned() }
        if let Some(c) = &self.cur { unsafe { let _ = c.1.SetMasterVolumeLevelScalar(to.clamp(0., 1.), std::ptr::null()); if to > 0. { let _ = c.1.SetMute(false, std::ptr::null()); } } }
    }
    /// One press on a key. What is muted stays muted when it is turned down.
    pub fn step(&self, up: bool) {
        let Some((v, quiet)) = self.get() else { return };
        self.set(crate::level::next(v, up) as f32 / 100.);
        if quiet && !up { self.mute() }
    }
    /// What Windows would say after a change.
    fn turned(&self) { CHANGED.store(unsafe { GetTickCount64() }, Relaxed); unsafe { let _ = PostMessageW(Some(self.hwnd), self.msg, WPARAM(0), LPARAM(0)); } }
    pub fn mute(&self) { if crate::STAGE { return } if knob() { KNOB.fetch_xor(256, Relaxed); return self.turned() } if let (Some(c), Some((_, m))) = (&self.cur, self.get()) { unsafe { let _ = c.1.SetMute(!m, std::ptr::null()); } } }
}
/// When the volume was changed last, by whom ever.
static CHANGED: AtomicU64 = AtomicU64::new(0);
/// Tests turn a knob of their own, and never what is really heard.
pub fn knob() -> bool { crate::testing() && std::env::var_os("GLASSBAR_TEST_KNOB").is_some() }
static KNOB: AtomicU32 = AtomicU32::new(66);

/// Is this the little window in which Windows shows how loud it is? Others of its kind belong to other things, so it also has to be
/// small, and to come right after a change.
pub fn popup(h: HWND) -> bool {
    unsafe {
        let mut c = [0u16; 40];
        let n = GetClassNameW(h, &mut c) as usize;
        if String::from_utf16_lossy(&c[..n]) != "XamlExplorerHostIslandWindow" || GetTickCount64().saturating_sub(CHANGED.load(Relaxed)) > 1200 { return false }
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).is_ok() && (1..700).contains(&(r.right - r.left)) && (1..250).contains(&(r.bottom - r.top))
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct Changed { hwnd: isize, msg: u32 }
impl IAudioEndpointVolumeCallback_Impl for Changed_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        CHANGED.store(unsafe { GetTickCount64() }, Relaxed);
        unsafe { PostMessageW(Some(HWND(self.hwnd as _)), self.msg, WPARAM(0), LPARAM(0)) }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Track { pub title: String, pub artist: String, pub playing: bool, pub art: Option<Arc<Pixels>>, /// Seconds played and in all, and when that was.
    pub at: Option<(f64, f64, Instant)> }
impl Track {
    /// Where it is now, and how long it is.
    pub fn time(&self) -> Option<(f64, f64)> { self.at.map(|(p, end, t)| ((p + if self.playing { t.elapsed().as_secs_f64() } else { 0. }).min(end), end)) }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Do { Toggle, Next, Prev, Seek(f64), Session, Read, Time }

const SECOND: f64 = 1e7;
type Session = GlobalSystemMediaTransportControlsSession;

/// The cover, small and square: the middle of it if it is wider or higher.
fn cover(p: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Pixels> {
    let stream: IRandomAccessStream = p.Thumbnail()?.OpenReadAsync()?.join()?.cast()?;
    let d = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (d.PixelWidth()?.max(1), d.PixelHeight()?.max(1));
    let k = 128. / w.min(h) as f64;
    let (w, h) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(w)?;
    t.SetScaledHeight(h)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    let px = d.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)?.join()?.DetachPixelData()?;
    if px.len() < (w * h * 4) as usize { return Err(windows::Win32::Foundation::E_FAIL.into()) }
    Ok((px.to_vec(), w, h))
}
fn time(s: &Session, playing: bool) -> Option<(f64, f64, Instant)> {
    let t = s.GetTimelineProperties().ok()?;
    let end = t.EndTime().ok()?.Duration as f64 / SECOND;
    if end <= 0. { return None }
    // A player says where it was at some moment; what has gone by since then is added.
    let f = unsafe { GetSystemTimeAsFileTime() };
    let now = ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64;
    let since = (now - t.LastUpdatedTime().ok()?.UniversalTime) as f64 / SECOND;
    let since = if playing && (0. ..86400.).contains(&since) { since } else { 0. };
    Some(((t.Position().ok()?.Duration as f64 / SECOND + since).min(end), end, Instant::now()))
}

/// Media has a thread of its own, because players take their time to answer.
/// News arrives as `msg` with a boxed `Option<Track>` in `lparam`.
pub fn media(hwnd: HWND, msg: u32) -> Sender<Do> {
    let (tx, rx) = channel();
    let (back, hwnd) = (tx.clone(), hwnd.0 as isize);
    std::thread::spawn(move || {
        // A test may want to see the pill without the song that happens to play.
        if crate::testing() && std::env::var_os("GLASSBAR_TEST_NO_SONG").is_some() { while rx.recv().is_ok() {} return }
        let run = || -> Result<()> {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            let m = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
            let t = back.clone();
            m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Do::Session); Ok(()) }))?;
            let _ = back.send(Do::Session);
            let mut cur: Option<(Session, [i64; 3])> = None;
            let mut art: Option<(String, Arc<Pixels>)> = None;
            while let Ok(d) = rx.recv() {
                if d == Do::Session {
                    if let Some((s, [a, b, c])) = cur.take() { let _ = s.RemoveMediaPropertiesChanged(a); let _ = s.RemovePlaybackInfoChanged(b); let _ = s.RemoveTimelinePropertiesChanged(c); }
                    art = None;
                    if let Ok(s) = m.GetCurrentSession() {
                        let (t, u, v) = (back.clone(), back.clone(), back.clone());
                        let ids = [s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Do::Read); Ok(()) })),
                            s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { let _ = u.send(Do::Time); Ok(()) })),
                            s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = v.send(Do::Time); Ok(()) }))].map(|r| r.unwrap_or(0));
                        cur = Some((s, ids));
                    }
                }
                let s = cur.as_ref().map(|c| &c.0);
                match (d, s) {
                    (Do::Toggle, Some(s)) => { let _ = s.TryTogglePlayPauseAsync().and_then(|a| a.join()); }
                    (Do::Next, Some(s)) => { let _ = s.TrySkipNextAsync().and_then(|a| a.join()); }
                    (Do::Prev, Some(s)) => { let _ = s.TrySkipPreviousAsync().and_then(|a| a.join()); }
                    (Do::Seek(t), Some(s)) => { let _ = s.TryChangePlaybackPositionAsync((t * SECOND) as i64).and_then(|a| a.join()); }
                    _ => {}
                }
                let now = s.and_then(|s| {
                    let p = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()).ok()?;
                    let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).ok()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
                    let title = p.Title().unwrap_or_default().to_string();
                    if title.is_empty() { return None }
                    let artist = p.Artist().unwrap_or_default().to_string();
                    // The cover often comes a moment after the title, as a change of its own.
                    let key = format!("{title}\n{artist}");
                    if d == Do::Read || art.as_ref().is_none_or(|a| a.0 != key) { art = cover(&p).ok().map(|c| (key, Arc::new(c))) }
                    Some(Track { title, artist, playing, art: art.as_ref().map(|a| a.1.clone()), at: time(s, playing) })
                });
                let b = Box::into_raw(Box::new(now));
                if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
            }
            Ok(())
        };
        // Right after signing in, the part of Windows that knows about music may not be there yet.
        for i in 0.. { match run() { Ok(()) => return, Err(e) if i == 40 => return crate::log(&format!("media: {e:?}")), Err(_) => std::thread::sleep(std::time::Duration::from_secs(3)) } }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_song_goes_on_only_while_it_plays() {
        let t = |playing, p| Track { playing, at: Some((p, 60., Instant::now() - std::time::Duration::from_secs(5))), ..Default::default() }.time().unwrap().0;
        assert!((t(true, 10.) - 15.).abs() < 0.2 && t(false, 10.) == 10. && t(true, 58.) == 60.);
        assert!(Track::default().time().is_none());
    }
    #[test]
    fn amounts_and_speed() {
        assert_eq!([0, 500, 640 << 10, 1023 << 10, 1258291, 35 << 20, 1000 << 20, 15247000000, 2 << 40].map(amount), ["0 KB", "0 KB", "640 KB", "1.0 MB", "1.2 MB", "35 MB", "1.0 GB", "14.2 GB", "2.0 TB"]);
        assert_eq!((rate((4000, 200), 2.), rate((0, 0), 0.)), ((2000, 100), (0, 0)));
    }
    #[test]
    fn the_cards_here_count() {
        let mut t = Traffic::default();
        let Some(first) = t.read() else { return println!("nothing is connected") };
        assert_eq!(first, (0, 0));
        std::thread::sleep(std::time::Duration::from_millis(400));
        let v = t.read();
        println!("cards {:?}: {v:?} a second, {} in and {} out in all", t.cards.iter().map(|c| c.0).collect::<Vec<_>>(), amount(t.all.0), amount(t.all.1));
        assert!(!t.cards.is_empty() && v.is_some());
    }
}
