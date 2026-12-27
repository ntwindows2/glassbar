//! How the sound of this computer goes up and down, for the pill to move with. It listens to what is sent to the speakers,
//! never to the microphone; nothing of it is kept, and only five numbers leave this file.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const BARS: usize = 5;
/// Where each bar listens, from the bass drum to the cymbals.
const AT: [(f32, f32); BARS] = [(70., 0.8), (210., 0.9), (650., 0.8), (2100., 0.8), (7000., 0.8)];
/// What counts as loud there, at the least. A song that stays below it is a quiet one, and looks like it.
const LOUD: [f32; BARS] = [0.05, 0.04, 0.03, 0.018, 0.008];
const STEP: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, Default)]
struct Band { b: f32, a1: f32, a2: f32, /// The filter twice, one behind the other, so a bar hears little of its neighbours.
    m: [[f32; 4]; 2], sum: f32 }
impl Band {
    fn new(at: f32, q: f32, rate: f32) -> Band {
        let w = std::f32::consts::TAU * (at / rate).min(0.45);
        let al = w.sin() / (2. * q);
        Band { b: al / (1. + al), a1: -2. * w.cos() / (1. + al), a2: (1. - al) / (1. + al), ..Default::default() }
    }
    fn feed(&mut self, mut x: f32) {
        for m in &mut self.m {
            let y = self.b * (x - m[1]) - self.a1 * m[2] - self.a2 * m[3];
            *m = [x, m[0], y, m[2]];
            x = y;
        }
        self.sum += x * x;
    }
}
pub struct Ear { bands: [Band; BARS], n: u32, most: [f32; BARS], mean: [f32; BARS], out: [f32; BARS] }
impl Ear {
    pub fn new(rate: f32) -> Ear { Ear { bands: AT.map(|(f, q)| Band::new(f, q, rate)), n: 0, most: LOUD, mean: [0.; BARS], out: [0.; BARS] } }
    pub fn feed(&mut self, x: f32) { let x = if x.is_finite() { x.clamp(-4., 4.) } else { 0. }; for b in &mut self.bands { b.feed(x) } self.n += 1; }
    /// How high the bars stand now, from 0 to 1: up at once, down gently.
    pub fn take(&mut self) -> [f32; BARS] {
        let now: [f32; BARS] = std::array::from_fn(|i| (std::mem::take(&mut self.bands[i].sum) / self.n.max(1) as f32).sqrt());
        // The loudest of the last while is the full height, so every song uses the whole of it.
        for i in 0..BARS { self.most[i] = (self.most[i] * 0.9975).max(now[i]).max(LOUD[i]) }
        let song = (0..BARS).map(|i| self.most[i] / LOUD[i]).fold(1., f32::max);
        for i in 0..BARS {
            // What is faint beside the rest of the song stays low.
            let full = self.most[i].max(LOUD[i] * song * 0.35);
            // Dense music is loud all the time; what moves the bars is how much a beat stands out from the last seconds.
            self.mean[i] += (now[i] - self.mean[i]) * 0.02;
            let base = self.mean[i] * 0.65;
            let v = if now[i] < LOUD[i] * 0.01 { 0. } else { ((now[i] - base) / (full - base)).clamp(0., 1.) };
            let o = &mut self.out[i];
            *o += (v - *o) * if v > *o { 0.8 } else { 0.3 };
            if *o < 0.004 { *o = 0. }
        }
        self.n = 0;
        self.out
    }
}

pub fn pack(v: [f32; BARS]) -> u64 { v.iter().enumerate().fold(0, |a, (i, x)| a | ((x.clamp(0., 1.) * 255.) as u64) << (i * 8)) }
pub fn unpack(v: u64) -> [f32; BARS] { std::array::from_fn(|i| (v >> (i * 8) & 255) as f32 / 255.) }
/// Said instead of numbers when this sound output cannot be listened to.
pub const DEAF: u64 = u64::MAX;

struct Line { client: IAudioClient, cap: IAudioCaptureClient, id: String, ch: usize, bits: u16, rate: u32 }
fn output(e: &IMMDeviceEnumerator) -> Result<(IMMDevice, String)> { unsafe { let d = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?; let p = d.GetId()?; let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); Ok((d, s)) } }
impl Line {
    fn open(e: &IMMDeviceEnumerator) -> Result<Line> {
        unsafe {
            let (d, id) = output(e)?;
            let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
            let f = client.GetMixFormat()?;
            let (ch, bits, rate) = ((*f).nChannels as usize, (*f).wBitsPerSample, (*f).nSamplesPerSec);
            let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, f, None);
            CoTaskMemFree(Some(f as _));
            r?;
            if ch == 0 || !matches!(bits, 16 | 32) { return Err(E_FAIL.into()) }
            let cap = client.GetService()?;
            client.Start()?;
            Ok(Line { client, cap, id, ch, bits, rate })
        }
    }
    fn read(&self, ear: &mut Ear, gain: f32) -> Result<()> {
        unsafe {
            while self.cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.cap.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                let quiet = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null();
                for i in 0..n as usize {
                    let one = |c: usize| if self.bits == 32 { (p as *const f32).add(i * self.ch + c).read_unaligned() } else { (p as *const i16).add(i * self.ch + c).read_unaligned() as f32 / 32768. };
                    ear.feed(if quiet { 0. } else { (0..self.ch.min(2)).map(one).sum::<f32>() / self.ch.min(2) as f32 * gain });
                }
                self.cap.ReleaseBuffer(n)?;
            }
            Ok(())
        }
    }
}
impl Drop for Line { fn drop(&mut self) { unsafe { let _ = self.client.Stop(); } } }

pub struct Beat { on: Arc<AtomicBool>, who: std::thread::Thread }
impl Beat {
    /// Nothing is listened to while nobody watches.
    pub fn listen(&self, on: bool) { if self.on.swap(on, Relaxed) != on && on { self.who.unpark() } }
}
/// Answers with five packed numbers in `wparam`, thirty times a second, for as long as there is something to hear.
pub fn start(hwnd: HWND, msg: u32) -> Beat {
    let on = Arc::new(AtomicBool::new(false));
    let (go, hwnd) = (on.clone(), hwnd.0 as isize);
    let t = std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let say = |v: u64| unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(v as usize), LPARAM(0)); };
        let Ok(e) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return };
        let mut failed = 0;
        #[cfg(feature = "stage")]
        loop {
            while !go.load(Relaxed) { std::thread::park() }
            let t = Instant::now();
            while go.load(Relaxed) { std::thread::sleep(STEP); say(pack(crate::stage::beat(t.elapsed()))) }
            say(0)
        }
        // Tests play something that is next to silent, and turn it up here.
        let gain = std::env::var("GLASSBAR_TEST_GAIN").ok().and_then(|g| g.parse::<f32>().ok()).unwrap_or(1.);
        loop {
            while !go.load(Relaxed) { std::thread::park(); failed = 0 }
            let Ok(line) = Line::open(&e) else {
                failed += 1;
                if failed == 3 { say(DEAF) }
                std::thread::park_timeout(Duration::from_millis(if failed < 3 { 300 } else { 5000 }));
                continue;
            };
            let (mut ear, mut last, mut seen) = (Ear::new(line.rate as f32), 0, Instant::now());
            while go.load(Relaxed) {
                std::thread::sleep(STEP);
                if line.read(&mut ear, gain).is_err() { break }
                let v = pack(ear.take());
                if v != 0 || last != 0 { say(v) }
                last = v;
                // Headphones can be plugged in at any time.
                if seen.elapsed() > Duration::from_secs(2) { seen = Instant::now(); if output(&e).is_ok_and(|o| o.1 != line.id) { break } }
            }
            say(0);
        }
    });
    Beat { on, who: t.thread().clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hear(f: impl Fn(f32) -> f32, secs: f32) -> [f32; BARS] { let mut e = Ear::new(48000.); let mut out = [0.; BARS]; for i in 0..(secs * 48000.) as usize { e.feed(f(i as f32 / 48000.)); if i % 1584 == 1583 { out = e.take() } } out }
    fn tone(hz: f32, loud: f32) -> impl Fn(f32) -> f32 { move |t| (t * hz * std::f32::consts::TAU).sin() * loud }
    #[test]
    fn every_bar_hears_its_own() {
        for (i, (hz, _)) in AT.iter().enumerate() { let v = hear(tone(*hz, 0.3), 1.); assert!(v[i] > 0.9, "{hz}: {v:?}"); for k in 0..BARS { if k.abs_diff(i) > 1 { assert!(v[k] < 0.75 && v[k] < v[i], "{hz}: {v:?}") } } }
    }
    #[test]
    fn loud_quiet_and_silent() {
        assert_eq!(hear(|_| 0., 1.), [0.; BARS]);
        assert!(hear(tone(650., 0.004), 2.)[2] < 0.35 && hear(tone(650., 0.2), 2.)[2] > 0.9);
        // After a song has ended the bars come down.
        assert!(hear(|t| if t < 1. { tone(70., 0.5)(t) } else { 0. }, 2.5).iter().all(|v| *v < 0.01));
        assert!(hear(|t| if t < 0.1 { f32::NAN } else { tone(70., 0.5)(t) }, 1.)[0] > 0.9);
    }
    #[test]
    fn packed_and_back() { let v = [0., 0.25, 0.5, 0.75, 1.]; for (a, b) in unpack(pack(v)).iter().zip(v) { assert!((a - b).abs() < 0.005) } assert_ne!(pack([1.; BARS]), DEAF) }
    #[test]
    fn this_output_can_be_heard() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        if output(&e).is_err() { return }
        let l = Line::open(&e).unwrap();
        println!("{} channels, {} bits, {} Hz", l.ch, l.bits, l.rate);
        let mut ear = Ear::new(l.rate as f32); std::thread::sleep(Duration::from_millis(60)); l.read(&mut ear, 1.).unwrap();
    }
    /// For looking at it: what is heard for two seconds, with `GLASSBAR_TEST_GAIN`.
    #[test]
    #[ignore]
    fn show_what_is_heard() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let e: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.unwrap();
        let gain = std::env::var("GLASSBAR_TEST_GAIN").ok().and_then(|g| g.parse().ok()).unwrap_or(1.);
        let l = Line::open(&e).unwrap();
        let mut ear = Ear::new(l.rate as f32);
        for _ in 0..60 { std::thread::sleep(STEP); l.read(&mut ear, gain).unwrap(); let n = ear.n; println!("{n:5} {}", ear.take().map(|v| format!("{:<11}", "#".repeat((v * 10.) as usize))).join("|")) }
    }
}
