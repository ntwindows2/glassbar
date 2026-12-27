//! A window that is minimised pours down into its icon, and comes up out of it again.
//!
//! Windows keeps a picture of every window, also of one that is minimised, and shows it wherever it is told to. It is read
//! from there, best already when the pointer comes near the button, and bent on the graphics card. Without one, it is shown
//! in many thin strips instead. All of it has a thread and a window of its own, right below the bar.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::w;
use crate::bend::{Bend, Shape};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::*;

/// `from`: where the window stands; `to`: the middle of its icon and how wide that is. All in pixels of the screen.
pub struct Way { pub h: isize, pub from: RECT, pub to: (f32, f32, f32), pub up: bool }
pub enum Ask { /// The second part: it is still open, and is to be minimised here.
    Go(Way, bool), /// The window has appeared or gone in some other way.
    Drop(isize), /// The screen, the window of the bar, and how large a unit is.
    Screen(RECT, isize, f32), /// The windows that may flow, and where they stand.
    Spots(Vec<(isize, RECT)>) }

const DOWN: f32 = 0.46;
const UP: f32 = 0.36;
/// How long the picture stays over a window that has just come back, until that has drawn itself.
const HOLD: f32 = 0.12;

fn cut(t: f32) -> f32 { t.clamp(0., 1.) }
fn ease(t: f32) -> f32 { let t = cut(t); if t < 0.5 { 4. * t * t * t } else { 1. - (2. - 2. * t).powi(3) / 2. } }
fn smooth(t: f32) -> f32 { let t = cut(t); t * t * (3. - 2. * t) }
fn mix(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }

/// The shape on its way, `t` from 0 (the window) to 1 (in the icon): upper and lower end, and how opaque it is.
/// First the lower edge reaches for the icon and the sides bend, then everything runs down along that shape.
pub fn ends(from: &RECT, to: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    (mix(from.top as f32, to.1, ease((t - 0.22) / 0.78)), mix(from.bottom as f32, to.1, ease(t / 0.62)), 1. - smooth((t - 0.92) / 0.08))
}
/// Its left and right edge at the height `y`.
pub fn sides(from: &RECT, to: (f32, f32, f32), t: f32, y: f32) -> (f32, f32) {
    let top = from.top as f32;
    let k = smooth((y - top) / (to.1 - top).max(1.)) * smooth(t / 0.4);
    (mix(from.left as f32, to.0 - to.2 / 2., k), mix(from.right as f32, to.0 + to.2 / 2., k))
}

/// Cuts the shape between `a` and `b` into at most `most` strips, each with its place and height: thin where it bends, and
/// thick where it runs straight. `high` is the height of the whole picture; `first` is how much of the first strip is left,
/// from 0 to 1. Another one for every picture lets the steps at the edges run into each other.
pub fn rows(from: &RECT, to: (f32, f32, f32), t: f32, (a, b): (i32, i32), high: i32, most: usize, first: f32) -> Vec<(i32, i32)> {
    let whole = (from.right - from.left) as f32;
    let press = high as f32 / (b - a).max(1) as f32;
    // So far may two neighbours stand apart, and so much may be missing between them.
    let mut step = 1.5;
    loop {
        let (mut out, mut y) = (Vec::with_capacity(most), a);
        while y < b && out.len() <= most {
            let (l, r) = sides(from, to, t, y as f32);
            let (l2, r2) = sides(from, to, t, y as f32 + 4.);
            let bend = ((l2 - l).abs().max((r2 - r).abs()) / 4.).max((1. - (r - l) / whole * press).abs() * 0.5).max(0.01);
            let h = ((step / bend) as i32).clamp(1, 48);
            let h = (if out.is_empty() { (h as f32 * first) as i32 } else { h }).max(1).min(b - y);
            out.push((y, h));
            y += h;
        }
        if out.len() <= most { return out }
        step *= 1.25;
        // Nothing sensible fits: evenly, then.
        if step > 500. { let h = ((b - a) / most as i32 + 1).max(1); return (0..most as i32).map(|i| a + i * h).take_while(|y| *y < b).map(|y| (y, h.min(b - y))).collect() }
    }
}

struct Run { strips: Vec<isize>, size: (i32, i32), shown: usize, seen: u32 }
impl Run {
    fn new(win: HWND, way: &Way) -> Option<Run> {
        // Each strip of a large window is much work for Windows, and more of them would make it jerk.
        let area = (way.from.right - way.from.left) as f32 * (way.from.bottom - way.from.top) as f32;
        let n = (120. + 140. * cut(1. - area / 2.5e6)) as usize;
        let mut strips = Vec::with_capacity(n);
        for _ in 0..n { match unsafe { DwmRegisterThumbnail(win, HWND(way.h as _)) } { Ok(t) => strips.push(t), Err(_) => break } }
        let mut r = Run { strips, size: (0, 0), shown: 0, seen: 0 };
        let z = unsafe { DwmQueryThumbnailSourceSize(*r.strips.first()?) }.ok()?;
        r.size = (z.cx, z.cy);
        (r.strips.len() == n && z.cx > 8 && z.cy > 8).then_some(r)
    }
    /// Put every strip where it belongs at `t`.
    fn draw(&mut self, way: &Way, screen: &RECT, t: f32, fade: f32) {
        let (from, to) = (way.from, way.to);
        let (top, low, seen) = ends(&from, to, t);
        let alpha = (seen * fade * 255.) as u8;
        let (a, b) = (top.round() as i32, (low.round() as i32).max(top.round() as i32 + 1));
        let rows = rows(&from, to, t, (a, b), self.size.1, self.strips.len(), (self.seen as f32 * 0.618).fract());
        let n = rows.len();
        for (i, s) in self.strips.iter().enumerate() {
            let on = i < n;
            if !on && i >= self.shown { break }
            let (y, h) = rows.get(i).copied().unwrap_or((a, 1));
            let (l, r) = sides(&from, to, t, y as f32 + h as f32 / 2.);
            let (l, r) = (l.round() as i32, (r.round() as i32).max(l.round() as i32 + 1));
            // Windows never distorts a picture, so a strip shows as much of it as keeps its proportions.
            // One pixel more than its part, or rounding would leave a line open between two of them.
            let h = (h + 2).min(b + 1 - y);
            let tall = ((h * self.size.0) as f32 / (r - l) as f32).ceil().clamp(1., self.size.1 as f32) as i32;
            let mid = (y - a) as f32 / (b - a) as f32 * self.size.1 as f32;
            let sy = (mid as i32).clamp(0, self.size.1 - tall);
            let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: l - screen.left, top: y - screen.top, right: r - screen.left, bottom: y + h - screen.top },
                rcSource: RECT { left: 0, top: sy, right: self.size.0, bottom: sy + tall }, opacity: alpha, fVisible: on.into(), fSourceClientAreaOnly: false.into() };
            unsafe { let _ = DwmUpdateThumbnailProperties(*s, &p); }
        }
        self.shown = n;
        self.seen += 1;
    }
}
impl Drop for Run { fn drop(&mut self) { for s in &self.strips { unsafe { let _ = DwmUnregisterThumbnail(*s); } } } }

/// A window that nobody sees. Windows draws the picture of another window into it, from where it can be read.
struct Glance { win: HWND, dc: HDC, bmp: HBITMAP, bits: *mut u8, size: (i32, i32) }
impl Glance {
    fn new(inst: HINSTANCE) -> windows::core::Result<Glance> {
        let win = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("GlassbarFlow"), w!("Glassbar glance"), WS_POPUP, -30000, -30000, 16, 16, None, None, Some(inst), None)? };
        Ok(Glance { win, dc: unsafe { CreateCompatibleDC(None) }, bmp: HBITMAP::default(), bits: std::ptr::null_mut(), size: (0, 0) })
    }
    /// The picture of a window, also of one that is minimised, and its size. Of a very large one it is a little smaller:
    /// in motion nobody can tell, and it is there sooner.
    fn take(&mut self, h: isize, from: &RECT) -> Option<(&[u8], u32, u32)> {
        unsafe {
            let (w, g) = ((from.right - from.left) as f32, (from.bottom - from.top) as f32);
            if w < 8. || g < 8. { return None }
            let k = (1.7e6 / (w * g)).sqrt().min(1.);
            let size = ((w * k) as i32, (g * k) as i32);
            if size != self.size {
                let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
                let mut bits = std::ptr::null_mut();
                let b = CreateDIBSection(Some(self.dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
                SelectObject(self.dc, b.into());
                let _ = DeleteObject(self.bmp.into());
                (self.bmp, self.bits, self.size) = (b, bits as _, size);
            }
            let _ = SetWindowPos(self.win, None, -30000, -30000, size.0, size.1, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW);
            let t = DwmRegisterThumbnail(self.win, HWND(h as _)).ok()?;
            let ok = DwmUpdateThumbnailProperties(t, &DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY, rcDestination: RECT { left: 0, top: 0, right: size.0, bottom: size.1 }, opacity: 255, fVisible: true.into(), ..Default::default() }).is_ok();
            // It is there from the next picture of the screen on.
            let _ = DwmFlush();
            let got = ok && PrintWindow(self.win, self.dc, PRINT_WINDOW_FLAGS(2)).as_bool();
            let _ = DwmUnregisterThumbnail(t);
            let _ = ShowWindow(self.win, SW_HIDE);
            let _ = GdiFlush();
            let px = std::slice::from_raw_parts(self.bits, (size.0 * size.1 * 4) as usize);
            // A program that shows nothing in its picture is better left to Windows.
            (got && px.chunks_exact(4).step_by(997).any(|c| c[0] | c[1] | c[2] != 0)).then_some((px, size.0 as u32, size.1 as u32))
        }
    }
}

enum Skin { Bent(ID3D11ShaderResourceView), /// Without a graphics card that can do it.
    Strips(Box<Run>) }
struct Trip { way: Way, began: Instant, skin: Skin, round: f32, told: bool, seen: u32 }
impl Trip {
    fn shape(&self, screen: &RECT, t: f32, fade: f32) -> Shape {
        let (f, to) = (&self.way.from, self.way.to);
        let (top, low, seen) = ends(f, to, t);
        let (x, y) = (screen.left as f32, screen.top as f32);
        Shape { from: [f.left as f32 - x, f.top as f32 - y, f.right as f32 - x, f.bottom as f32 - y], to: [to.0 - x, to.1 - y, to.2, seen * fade], at: [top - y, low - y, smooth(t / 0.4), self.round],
            size: [(screen.right - screen.left) as f32, (screen.bottom - screen.top - 1) as f32, (f.right - f.left) as f32, (f.bottom - f.top) as f32] }
    }
}

/// The answer, `msg` with the window in `lparam`: it has come up, and the real one can be shown.
pub fn start(input: HWND, msg: u32) -> Flow {
    let (tx, rx) = channel();
    let (me, who) = channel();
    let input = input.0 as isize;
    std::thread::spawn(move || {
        // With its first look for messages a thread gets a place for them.
        unsafe { let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE); let _ = me.send(GetCurrentThreadId()); }
        if let Err(e) = work(rx, input, msg) { crate::log(&format!("flow: {e:?}")) }
    });
    Flow { tx, thread: who.recv().unwrap_or(0) }
}
/// The way to the thread. That one has windows too, and Windows wants an answer from them at any time: when it shuts down, a
/// window that keeps silent makes it end the whole bar as a program that hangs. So the thread waits for both at once.
pub struct Flow { tx: Sender<Ask>, thread: u32 }
impl Flow { pub fn send(&self, a: Ask) { let _ = self.tx.send(a); unsafe { let _ = PostThreadMessageW(self.thread, WM_NULL, WPARAM(0), LPARAM(0)); } } }
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT { DefWindowProcW(h, m, w, l) }

/// Is the pointer about to minimise this window? The button stands third from the right, whoever draws it.
pub fn near(r: &RECT, p: (i32, i32), scale: f32) -> bool {
    let (x, y) = ((r.right - p.0) as f32 / scale, (p.1 - r.top) as f32 / scale);
    (76. ..190.).contains(&x) && (-2. ..46.).contains(&y)
}

fn work(rx: Receiver<Ask>, input: isize, msg: u32) -> windows::core::Result<()> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: w!("GlassbarFlow"), ..Default::default() });
        let win = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("GlassbarFlow"), w!("Glassbar flow"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst), None)?;
        let mut glance = Glance::new(inst)?;
        // So that a test can look at it.
        let show = std::env::var_os("GLASSBAR_TEST_SLOW").is_some();
        let slow = std::env::var("GLASSBAR_TEST_SLOW").ok().and_then(|s| s.parse::<f32>().ok()).unwrap_or(1.);
        let came = |h: isize| { let _ = PostMessageW(Some(HWND(input as _)), msg, WPARAM(0), LPARAM(h)); };
        let (mut trips, mut screen, mut above, mut scale): (Vec<Trip>, RECT, isize, f32) = (vec![], RECT::default(), 0, 1.);
        let (mut spots, mut still): (Vec<(isize, RECT)>, Still) = (vec![], Still::default());
        // The card is only asked for when it is needed, and given back after a while.
        let (mut bend, mut broken, mut used): (Option<Bend>, bool, Instant) = (None, false, Instant::now());
        // The window whose button the pointer is at, its picture, and when that was taken.
        let mut ready: Option<(isize, ID3D11ShaderResourceView, Instant)> = None;
        let mut close: Option<isize> = None;
        loop {
            // Until there is something to do, or to answer, or it is time to look at the pointer again.
            if trips.is_empty() { MsgWaitForMultipleObjectsEx(None, if !spots.is_empty() { 45 } else if bend.is_some() { 1000 } else { INFINITE }, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
            loop {
                let a = match rx.try_recv() { Ok(a) => a, Err(TryRecvError::Empty) => break, Err(_) => return Ok(()) };
                match a {
                    Ask::Screen(r, h, s) => { (screen, above, scale) = (r, h, s); bend = None; ready = None }
                    Ask::Spots(s) => spots = s,
                    Ask::Drop(h) => trips.retain(|r| r.way.h != h || r.way.up && r.told),
                    Ask::Go(way, press) => {
                        let (h, up) = (way.h, way.up);
                        // One that Windows is already moving itself stays with it, and one that was sent on its way here is on it.
                        if !up && !press && (!still.has(h) || trips.iter().any(|t| t.way.h == h && !t.way.up)) { continue }
                        let len = |up: bool| slow * if up { UP } else { DOWN };
                        // The same window again, half way: it turns round where it is.
                        let half = trips.iter().position(|r| r.way.h == h).map(|i| { let r = trips.remove(i); let p = cut(r.began.elapsed().as_secs_f32() / len(r.way.up)); if r.way.up == up { p } else { 1. - p } }).unwrap_or(0.);
                        let mut now: Vec<isize> = trips.iter().map(|t| t.way.h).chain([h]).chain(close).collect();
                        now.dedup();
                        still.only(&now);
                        // A whole desk that is cleared at once goes as Windows does it.
                        let clock = Instant::now();
                        let mut skin = None;
                        if trips.len() < 3 {
                            let size = ((screen.right - screen.left) as u32, (screen.bottom - screen.top - 1) as u32);
                            if bend.is_none() && !broken { match Bend::new(win, size.0, size.1) { Ok(b) => bend = Some(b), Err(e) => { broken = true; crate::log(&format!("no card for the flow: {e:?}")) } } }
                            skin = match &bend {
                                Some(b) => match ready.take().filter(|r| r.0 == h && r.2.elapsed() < Duration::from_millis(900)) { Some(r) => Some(r.1), None => glance.take(h, &way.from).and_then(|(p, w, g)| b.picture(p, w, g).ok()) }.map(Skin::Bent),
                                None => Run::new(win, &way).map(|r| Skin::Strips(Box::new(r))),
                            };
                        }
                        if show { crate::log(&format!("flow ready after {:.1} ms", clock.elapsed().as_secs_f32() * 1000.)) }
                        used = Instant::now();
                        match skin {
                            Some(skin) => {
                                let full = way.from.right - way.from.left >= screen.right - screen.left;
                                let t = Trip { began: Instant::now() - Duration::from_secs_f32(half * len(up)), skin, round: if full { 0.01 } else { 8. * scale }, told: false, seen: 0, way };
                                trips.push(t);
                                let _ = SetWindowPos(win, Some(HWND(above as _)), screen.left, screen.top, screen.right - screen.left, screen.bottom - screen.top - 1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                                // First the picture stands there, then the window goes, so there is no moment without either.
                                if let (Some(b), true) = (&bend, press && !up) { for _ in 0..2 { let _ = b.frame(trips.iter().filter_map(|t| if let Skin::Bent(p) = &t.skin { Some((p, t.shape(&screen, 0., 1.))) } else { None })); } if let Some(t) = trips.last_mut() { t.began = Instant::now() } }
                            }
                            None => if up { came(h) }
                        }
                        if press && !up { let _ = ShowWindowAsync(HWND(h as _), SW_MINIMIZE); }
                    }
                }
            }
            if trips.is_empty() {
                // Nothing moves: look where the pointer is.
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let at = spots.iter().filter(|s| near(&s.1, (p.x, p.y), scale)).map(|s| s.0).find(|h| GetAncestor(WindowFromPoint(p), GA_ROOT).0 as isize == *h && !IsIconic(HWND(*h as _)).as_bool());
                // A test does not move the mouse of the user, so there the pointer is always at the button.
                let at = if show { spots.iter().map(|s| s.0).find(|h| !IsIconic(HWND(*h as _)).as_bool()) } else { at };
                if at != close { close = at; still.only(at.as_slice()); if at.is_none() { ready = None } }
                if let Some(h) = at {
                    used = Instant::now();
                    if bend.is_none() && !broken { match Bend::new(win, (screen.right - screen.left) as u32, (screen.bottom - screen.top - 1) as u32) { Ok(b) => bend = Some(b), Err(_) => broken = true } }
                    if let (Some(b), Some(s)) = (&bend, spots.iter().find(|s| s.0 == h)) { if ready.as_ref().is_none_or(|r| r.0 != h || r.2.elapsed() > Duration::from_millis(300)) { ready = glance.take(h, &s.1).and_then(|(p, w, g)| b.picture(p, w, g).ok()).map(|v| (h, v, Instant::now())) } }
                }
                if bend.is_some() && used.elapsed() > Duration::from_secs(20) { bend = None; ready = None }
                continue
            }
            used = Instant::now();
            let mut shapes = vec![];
            for (i, r) in trips.iter_mut().enumerate() {
                let s = r.began.elapsed().as_secs_f32() / slow;
                let (t, fade) = if r.way.up { (1. - cut(s / UP), 1. - smooth((s - UP - HOLD * 0.5) / (HOLD * 0.5))) } else { (cut(s / DOWN), 1.) };
                if r.way.up && s >= UP && !r.told { r.told = true; came(r.way.h) }
                r.seen += 1;
                let shape = r.shape(&screen, t, fade);
                match &mut r.skin { Skin::Strips(x) => x.draw(&r.way, &screen, t, fade), Skin::Bent(_) => shapes.push((i, shape)) }
            }
            let drawn = match &bend { Some(b) if !shapes.is_empty() => b.frame(shapes.iter().filter_map(|(i, s)| if let Skin::Bent(p) = &trips[*i].skin { Some((p, *s)) } else { None })), _ => DwmFlush() };
            // The card can be taken away, by a new driver for instance.
            if drawn.is_err() { for r in trips.drain(..).filter(|r| r.way.up && !r.told) { came(r.way.h) } bend = None; ready = None }
            trips.retain(|r| {
                let on = r.began.elapsed().as_secs_f32() / slow < if r.way.up { UP + HOLD } else { DOWN };
                if show && !on { crate::log(&format!("flow {}: {} pictures", if r.way.up { "up" } else { "down" }, r.seen)) }
                on
            });
            if trips.is_empty() {
                if let Some(b) = &bend { let _ = b.frame(std::iter::empty()); }
                let _ = ShowWindow(win, SW_HIDE);
                still.only(close.as_slice());
            }
        }
    }
}

/// The windows whose own movement is switched off for the moment, because this one takes its place.
#[derive(Default)]
pub struct Still(HashSet<isize>);
impl Still {
    fn set(h: isize, on: bool) -> bool { let v = windows::core::BOOL::from(on); unsafe { DwmSetWindowAttribute(HWND(h as _), DWMWA_TRANSITIONS_FORCEDISABLED, &v as *const _ as _, 4) }.is_ok() }
    /// Exactly these from now on. A window of a program that runs as administrator refuses, and keeps its own.
    pub fn only(&mut self, all: &[isize]) {
        self.0.retain(|h| all.contains(h) || { Self::set(*h, false); false });
        for h in all { if !self.0.contains(h) && Self::set(*h, true) { self.0.insert(*h); } }
    }
    pub fn has(&self, h: isize) -> bool { self.0.contains(&h) }
}
impl Drop for Still { fn drop(&mut self) { self.only(&[]) } }

#[cfg(test)]
mod tests {
    use super::*;
    const FROM: RECT = RECT { left: 300, top: 100, right: 1100, bottom: 700 };
    const TO: (f32, f32, f32) = (640., 1400., 34.);
    #[test]
    fn begins_as_the_window_and_ends_in_the_icon() {
        assert_eq!(ends(&FROM, TO, 0.), (100., 700., 1.));
        for y in [100., 400., 700.] { assert_eq!(sides(&FROM, TO, 0., y), (300., 1100.)) }
        let (a, b, o) = ends(&FROM, TO, 1.);
        assert!(a == 1400. && b == 1400. && o < 0.001);
        assert_eq!(sides(&FROM, TO, 1., 1400.), (623., 657.));
    }
    #[test]
    fn only_the_button_counts() {
        assert!(near(&FROM, (1100 - 115, 115), 1.) && near(&FROM, (1100 - 172, 122), 1.5));
        for p in [(1090, 110), (1100 - 60, 110), (700, 110), (985, 300), (985, 60)] { assert!(!near(&FROM, p, 1.), "{p:?}") }
    }
    #[test]
    fn strips_without_gaps() {
        let big = RECT { left: 0, top: 0, right: 2560, bottom: 1400 };
        for from in [FROM, big] { for most in [60, 120, 260] { for i in 0..=60 {
            let t = i as f32 / 60.;
            let (a, b, _) = ends(&from, TO, t);
            let (a, b) = (a.round() as i32, (b.round() as i32).max(a.round() as i32 + 1));
            let r = rows(&from, TO, t, (a, b), from.bottom - from.top, most, (i as f32 * 0.37).fract());
            assert!(!r.is_empty() && r.len() <= most && r[0].0 == a && r.last().map(|x| x.0 + x.1) == Some(b), "{most} {t}");
            assert!(r.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0) && r.iter().all(|x| x.1 > 0));
        } } }
        // At rest it is straight, and few are enough.
        assert!(rows(&big, TO, 0., (0, 1400), 1400, 120, 1.).len() < 40);
    }
    #[test]
    fn never_inside_out() {
        for i in 0..=100 {
            let t = i as f32 / 100.;
            let (a, b, _) = ends(&FROM, TO, t);
            assert!(b >= a - 0.01, "{t}");
            let mut w = f32::MAX;
            for k in 0..=50 { let (l, r) = sides(&FROM, TO, t, a + (b - a) * k as f32 / 50.); assert!(r - l > 30. && r - l <= w + 0.01, "{t} {k}"); w = r - l }
        }
    }
}
