//! Colours from the wallpaper: what kind of picture it is, and what glass and accent go with it.

use crate::gfx::Rgba;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::time::SystemTime;
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_BACKGROUND};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The colour of a picture as a whole, and the one that catches the eye, if there is one. Hue in turns, the rest from 0 to 1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mood { pub hue: f32, pub sat: f32, pub eye: Option<f32> }

fn hsl(c: (f32, f32, f32)) -> (f32, f32, f32) {
    let (r, g, b) = c;
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((hi + lo) / 2., hi - lo);
    if d < 1e-5 { return (0., 0., l) }
    let h = if hi == r { ((g - b) / d).rem_euclid(6.) } else if hi == g { (b - r) / d + 2. } else { (r - g) / d + 4. };
    (h / 6., d / (1. - (2. * l - 1.).abs()).max(1e-5), l)
}
fn rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1. - (2. * l - 1.).abs()) * s;
    let f = |n: f32| { let k = (n + h.rem_euclid(1.) * 12.) % 12.; ((l - c / 2. * (k - 3.).min(9. - k).clamp(-1., 1.)) * 255.).round().clamp(0., 255.) as u8 };
    (f(0.), f(8.), f(4.))
}
/// How bright a colour looks, from 0 to 1.
fn light_of(c: (u8, u8, u8)) -> f32 { let f = |v: u8| { let v = v as f32 / 255.; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2) }
pub fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 { let (x, y) = (light_of(a), light_of(b)); (x.max(y) + 0.05) / (x.min(y) + 0.05) }

/// Looks at a small copy of the picture, as BGRA, `w` pixels wide.
pub fn mood(px: &[u8], w: usize) -> Mood {
    let h = px.len() / 4 / w.max(1);
    let (mut sum, mut all, mut bins) = ([0f32; 3], 0f32, [0f32; 24]);
    for (i, c) in px.chunks_exact(4).enumerate() {
        let c = (c[2] as f32 / 255., c[1] as f32 / 255., c[0] as f32 / 255.);
        // The bar stands at the lower edge, so what is there counts more.
        let k = if i / w.max(1) * 4 >= h * 3 { 3. } else { 1. };
        sum[0] += c.0 * k; sum[1] += c.1 * k; sum[2] += c.2 * k; all += k;
        let (hue, _, _) = hsl(c);
        let chroma = c.0.max(c.1).max(c.2) - c.0.min(c.1).min(c.2);
        bins[(hue * 24.) as usize % 24] += chroma * chroma * k;
    }
    let all = all.max(1.);
    let (hue, sat, _) = hsl((sum[0] / all, sum[1] / all, sum[2] / all));
    let near = |i: usize| bins[i] + (bins[(i + 1) % 24] + bins[(i + 23) % 24]) * 0.6;
    let top = (0..24).max_by(|a, b| near(*a).total_cmp(&near(*b))).unwrap();
    // The middle of the three neighbouring shares, across the end of the circle.
    let (a, b, c) = (bins[(top + 23) % 24], bins[top], bins[(top + 1) % 24]);
    let eye = (near(top) / all > 0.004).then(|| ((top as f32 + 0.5 + (c - a) / (a + b + c).max(1e-6)) / 24.).rem_euclid(1.));
    Mood { hue: eye.filter(|_| sat < 0.06).unwrap_or(hue), sat, eye }
}

/// Glass, glass of an open panel, accent, and what is written on the accent.
pub fn colours(m: &Mood, light: bool) -> ((u8, u8, u8), (u8, u8, u8), Option<Rgba>, Rgba) {
    // The hue is the wallpaper's, but how dark or light it is stays the same, or words would become hard to read.
    let s = (m.sat * 1.1).min(0.5);
    // Seen through the glass, a window of the opposite brightness must not swallow the words either. Yellow looks lighter
    // than blue of the same kind, so each hue goes as far as it has to.
    let through = |c: (u8, u8, u8)| { let (k, back, fg) = if light { (0.66, 0., (23, 26, 36)) } else { (0.62, 255., (245, 247, 251)) }; let m = |v: u8| (v as f32 * k + back * (1. - k)) as u8; contrast(fg, (m(c.0), m(c.1), m(c.2))) };
    let settle = |s: f32, mut l: f32| { while through(rgb(m.hue, s, l)) < 4.1 && (0.04..0.985).contains(&l) { l += if light { 0.005 } else { -0.005 } } rgb(m.hue, s, l) };
    let (tint, open) = if light { (settle(s.min(0.45), 0.94), rgb(m.hue, s.min(0.4), 0.95)) } else { (settle(s, 0.115), rgb(m.hue, s * 0.9, 0.1)) };
    let accent = m.eye.map(|h| {
        let mut l = if light { 0.42 } else { 0.66 };
        while contrast(rgb(h, 0.8, l), open) < 5. && (0.1..0.9).contains(&l) { l += if light { -0.02 } else { 0.02 } }
        rgb(h, 0.8, l)
    });
    let on = accent.unwrap_or(if light { (0, 0, 0) } else { (255, 255, 255) });
    let (dark, white) = ((16, 19, 28), (255, 255, 255));
    let on = if contrast(on, dark) > contrast(on, white) { dark } else { white };
    (tint, open, accent.map(|a| (a.0, a.1, a.2, 1.)), (on.0, on.1, on.2, 1.))
}

/// Accent and glass from the cover of a song; none from one without colour.
pub fn of_cover(p: &crate::apps::Pixels, l: &crate::bar::Look) -> Option<(Rgba, Rgba)> {
    let mut m = mood(&p.0, p.1 as usize);
    m.hue = m.eye?;
    m.sat = m.sat.max(0.42);
    let (tint, _, accent, _) = colours(&m, l.fg.0 < 128);
    Some((accent?, (tint.0, tint.1, tint.2, l.skin.tint.3)))
}

/// Which wallpaper there is now; when any of it changes, it is another one.
#[derive(Clone, PartialEq, Debug)]
pub struct Paper { file: Option<PathBuf>, when: Option<SystemTime>, copy: Option<SystemTime>, plain: u32 }
pub fn paper() -> Paper {
    let mut b = [0u16; 520];
    unsafe { let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    let name = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
    let when = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    // A test brings a picture of its own, so it does not have to change the wallpaper of the desk.
    if let Some(p) = std::env::var_os("GLASSBAR_TEST_PAPER").map(PathBuf::from) { return Paper { when: when(&p), file: Some(p), copy: None, plain: 0 } }
    // Windows keeps a copy of what it shows, also while pictures take turns.
    let copy = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    let file = (!name.is_empty()).then(|| PathBuf::from(&name)).map(|p| if p.exists() { p } else { copy.clone() });
    Paper { when: file.as_ref().and_then(when), copy: when(&copy), plain: unsafe { GetSysColor(COLOR_BACKGROUND) }, file }
}
const SMALL: (u32, u32) = (96, 54);
fn read(p: &Paper) -> Option<Mood> {
    let Some(f) = &p.file else { let c = p.plain.to_le_bytes(); return Some(mood(&[c[2], c[1], c[0], 255], 1)) };
    (|| -> Result<Mood> {
        unsafe {
            let w: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let d = w.CreateDecoderFromFilename(&HSTRING::from(f.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let s = w.CreateBitmapScaler()?;
            s.Initialize(&d.GetFrame(0)?, SMALL.0, SMALL.1, WICBitmapInterpolationModeFant)?;
            let c = w.CreateFormatConverter()?;
            c.Initialize(&s, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0., WICBitmapPaletteTypeCustom)?;
            let mut px = vec![0u8; (SMALL.0 * SMALL.1 * 4) as usize];
            c.CopyPixels(std::ptr::null(), SMALL.0 * 4, &mut px)?;
            Ok(mood(&px, SMALL.0 as usize))
        }
    })().ok()
}
/// Pictures can be large, so they are looked at on a thread. The answer is a boxed `Option<Mood>`.
pub fn start(hwnd: HWND, msg: u32) -> Sender<Paper> {
    let (tx, rx) = channel();
    let hwnd = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        while let Ok(p) = rx.recv() {
            // While one is written it cannot be read yet.
            let m = (0..4).find_map(|i| { if i > 0 { std::thread::sleep(std::time::Duration::from_millis(400)) } read(&p) });
            let b = Box::into_raw(Box::new(m));
            if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flat(r: u8, g: u8, b: u8) -> Vec<u8> { [b, g, r, 255].repeat(96 * 54) }
    #[test]
    fn there_and_back() { for c in [(200u8, 30u8, 40u8), (10, 120, 250), (90, 91, 90), (255, 255, 255), (0, 0, 0), (240, 200, 10)] { let (h, s, l) = hsl((c.0 as f32 / 255., c.1 as f32 / 255., c.2 as f32 / 255.)); let d = rgb(h, s, l); assert!(c.0.abs_diff(d.0) < 3 && c.1.abs_diff(d.1) < 3 && c.2.abs_diff(d.2) < 3, "{c:?} {d:?}") } }
    #[test]
    fn grey_has_no_accent() { assert!(mood(&flat(8, 8, 8), 96).eye.is_none() && mood(&flat(200, 200, 200), 96).eye.is_none()) }
    #[test]
    fn a_spot_of_colour_is_seen() {
        let mut p = flat(12, 12, 12);
        for i in 0..500 { p[i * 4..i * 4 + 3].copy_from_slice(&[230, 90, 20]) } // blue
        let e = mood(&p, 96).eye.unwrap();
        assert!((0.55..0.65).contains(&e), "{e}");
    }
    /// Whatever the wallpaper: words on the glass, and on the accent, stay easy to read.
    #[test]
    fn always_readable() {
        for h in 0..60 { for s in [0., 0.2, 0.6, 1.] { for light in [false, true] {
            let m = Mood { hue: h as f32 / 60., sat: s, eye: Some(((h * 7) % 60) as f32 / 60.) };
            let (tint, open, accent, on) = colours(&m, light);
            let (fg, dim) = if light { ((23, 26, 36), (66, 74, 92)) } else { ((245, 247, 251), (201, 207, 219)) };
            let a = accent.unwrap();
            assert!(contrast(fg, tint) > 10. && contrast(fg, open) > 10. && contrast(dim, open) > 6., "{m:?} {light}");
            assert!(contrast((a.0, a.1, a.2), open) >= 4.5 && contrast((on.0, on.1, on.2), (a.0, a.1, a.2)) >= 4.5, "{m:?} {light} {accent:?}");
            // Over a window of the opposite brightness, seen through the glass.
            let back = if light { 0. } else { 255. };
            let k = if light { 0.66 } else { 0.62 };
            let mix = |v: u8| (v as f32 * k + back * (1. - k)) as u8;
            assert!(contrast(fg, (mix(tint.0), mix(tint.1), mix(tint.2))) > 4.0, "{m:?} {light} over the opposite");
        } } }
    }
    #[test]
    fn this_wallpaper_can_be_read() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } let p = paper(); let m = read(&p); println!("{p:?}\n{m:?} {:?}", m.map(|m| colours(&m, false))); assert!(m.is_some()) }
}
