//! Only with `--features stage`: the bar on a stage of its own, for the pictures and videos in the README. It paints its own
//! wallpaper, stands wherever it is told to, also beside the screen, draws its own pointer, and what it shows is made up.
//! The file that `GLASSBAR_STAGE` names says how. None of this is in the program that people use.

use crate::apps::Pixels;
use crate::bar::*;
use crate::bell::Note;
use crate::busy::Hog;
use crate::gear::{Dev, Net, Out};
use crate::gfx::*;
use serde::Deserialize;
use std::cell::RefCell;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows::core::{implement, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG, RECT};
use windows::Win32::Graphics::Direct2D::CLSID_D2D1GaussianBlur;
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::UI::Composition::ContainerVisual;
use windows_numerics::Vector3;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Stage {
    pub scale: f32, pub size: (i32, i32), pub at: (i32, i32), /// How soft the glass is, and how far below the top words stand, in points.
    pub blur: f32, words: f32, paper: String, arrow: String, covers: std::collections::HashMap<String, String>,
    /// Only windows whose titles begin like this, and only programs with these names.
    pub only: Vec<String>, pub apps: Vec<String>,
    /// Name, signal, locked, in use, known.
    nets: Vec<(String, u32, bool, bool, bool)>,
    /// Name, connected, plays sound.
    devs: Vec<(String, bool, bool)>, outs: Vec<(String, bool)>,
    /// Program, title, text, minutes ago.
    notes: Vec<(String, String, String, i64)>,
    /// Name, file with its icon, percent of the processor, megabytes, percent of the graphics card.
    hogs: Vec<(String, String, f32, u64, f32)>,
}
pub fn get() -> &'static Stage {
    static S: OnceLock<Stage> = OnceLock::new();
    S.get_or_init(|| {
        let file = std::env::var("GLASSBAR_STAGE").expect("GLASSBAR_STAGE names the file that describes the stage");
        serde_json::from_str(&std::fs::read_to_string(&file).expect("the stage can be read")).expect("the stage makes sense")
    })
}

/// Width, height, and then blue, green, red and how solid it is for each point.
pub fn picture(path: &str) -> Option<Pixels> {
    let b = std::fs::read(path).ok()?;
    let n = |i: usize| b.get(i..i + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    Some((b.get(8..)?.to_vec(), n(0)?, n(4)?))
}

/// Is there a wallpaper of its own? Without one it stands in front of the real screen.
pub fn painted() -> bool { !get().paper.is_empty() }
pub fn cover(title: &str) -> Option<Pixels> { picture(get().covers.get(title)?) }

/// Where the bar takes its screen to be.
pub fn screen() -> (RECT, f32) { let s = get(); (RECT { left: s.at.0, top: s.at.1, right: s.at.0 + s.size.0, bottom: s.at.1 + s.size.1 }, s.scale.max(0.5)) }

thread_local! { static SET: RefCell<Vec<Layer>> = const { RefCell::new(vec![]) }; }

/// The wallpaper, below everything.
pub fn paper(g: &Gfx, root: &ContainerVisual, lift: f32) -> Result<()> {
    let s = get();
    let Some((px, w, h)) = picture(&s.paper) else { return Ok(()) };
    let b = g.bitmap(&px, w, h)?;
    let mut l = Layer::new(g)?;
    l.paint(g, s.size.0 as f32 / g.scale, s.size.1 as f32 / g.scale, |p| p.cover(&b, rect(0., 0., s.size.0 as f32 / g.scale, s.size.1 as f32 / g.scale), 0.))?;
    l.v.SetOffset(Vector3 { X: 0., Y: -lift / g.scale, Z: 0. })?;
    root.Children()?.InsertAtBottom(&l.v)?;
    SET.with(|v| *v.borrow_mut() = vec![l]);
    Ok(())
}
/// The pointer, above everything, and the ring that shows a click.
pub fn pointer(g: &Gfx, root: &ContainerVisual) -> Result<()> {
    let (mut ring, mut arrow) = (Layer::new(g)?, Layer::new(g)?);
    ring.paint(g, 44., 44., |p| { p.fill(rect(4., 4., 36., 36.), 18., (255, 255, 255, 0.22)); p.outline(rect(4., 4., 36., 36.), 18., 2.5, (255, 255, 255, 0.85)) })?;
    ring.v.SetCenterPoint(Vector3 { X: 22., Y: 22., Z: 0. })?;
    if let Some((px, w, h)) = picture(&get().arrow) { let b = g.bitmap(&px, w, h)?; arrow.paint(g, 24., 32., |p| p.image(&b, rect(0., 0., 24., 32.)))?; }
    let words = Layer::new(g)?;
    for l in [&words, &ring, &arrow] { l.v.SetOpacity(0.)?; root.Children()?.InsertAtTop(&l.v)? }
    SET.with(|v| { let mut v = v.borrow_mut(); if v.is_empty() { v.push(Layer::new(g)?) } v.truncate(1); v.extend([ring, arrow, words]); Ok(()) })
}
/// A line of words in the sky, from the file beside the stage: a heading, and what there is to say about it.
fn caption(g: &Gfx, l: &mut Layer, wide: f32, high: f32) -> Result<()> {
    let t = std::fs::read_to_string(std::env::var("GLASSBAR_STAGE").unwrap_or_default() + ".words").unwrap_or_default();
    let Some((a, b)) = t.split_once('\n') else { return g.fade(&l.v.cast()?, 0., 260, 0) };
    l.paint(g, wide, 130., |p| {
        for (dy, c) in [(1.5, (0, 0, 0, 0.35)), (0., (255, 255, 255, 1.))] { p.text(a, rect(0., 6. + dy, wide, 58.), 44., true, c, Align::Center); p.text(b.trim(), rect(0., 68. + dy, wide, 34.), 21., false, (c.0, c.1, c.2, c.3 * 0.86), Align::Center) }
    })?;
    l.v.SetOffset(Vector3 { X: 0., Y: STRIP - high + get().words, Z: 0. })?;
    g.arrive(&l.v.cast()?)
}

impl Bar {
    /// The pointer is there. `how`: 0 moves, 1 clicks, 2 hides it, 3 shows other words.
    pub fn pointed(&mut self, x: f32, y: f32, how: usize) -> Result<()> {
        if how == 3 { return SET.with(|v| match v.borrow_mut().get_mut(3) { Some(l) => caption(&self.g, l, self.width, self.height()), None => Ok(()) }) }
        SET.with(|v| -> Result<()> {
            let v = v.borrow();
            let [_, ring, arrow, _] = &v[..] else { return Ok(()) };
            arrow.v.SetOpacity(if how == 2 { 0. } else { 1. })?;
            arrow.v.SetOffset(Vector3 { X: x - 2., Y: y - 2., Z: 0. })?;
            if how == 1 { ring.v.SetOffset(Vector3 { X: x - 22., Y: y - 22., Z: 0. })?; self.g.ripple(&ring.v.cast()?)? }
            Ok(())
        })?;
        // As Windows would tell it: about what is on the bar, and once when the pointer leaves that.
        let s = self.scale();
        let on = how != 2 && unsafe { let r = CreateRectRgn(0, 0, 0, 0); GetWindowRgn(self.input, r); let on = PtInRegion(r, (x * s) as i32, (y * s) as i32 + self.lift()).as_bool(); let _ = DeleteObject(r.into()); on };
        if on { self.on(Ev::Move(x, y)) } else if self.inside || self.hot.is_some() { self.on(Ev::Leave) } else { Ok(()) }
    }
}

/// Windows softens what is behind a window by itself, but not what is painted in the same one.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Blur(f32, IGraphicsEffectSource);
impl IGraphicsEffectSource_Impl for Blur_Impl {}
impl IGraphicsEffect_Impl for Blur_Impl {
    fn Name(&self) -> Result<HSTRING> { Ok(HSTRING::from("blur")) }
    fn SetName(&self, _: &HSTRING) -> Result<()> { Ok(()) }
}
impl IGraphicsEffectD2D1Interop_Impl for Blur_Impl {
    fn GetEffectId(&self) -> Result<GUID> { Ok(CLSID_D2D1GaussianBlur) }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> { Err(E_INVALIDARG.into()) }
    fn GetPropertyCount(&self) -> Result<u32> { Ok(3) }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> { match i { 0 => PropertyValue::CreateSingle(self.0)?.cast(), 1 => PropertyValue::CreateUInt32(1)?.cast(), 2 => PropertyValue::CreateUInt32(1)?.cast(), _ => Err(E_BOUNDS.into()) } }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> { if i == 0 { Ok(self.1.clone()) } else { Err(E_BOUNDS.into()) } }
    fn GetSourceCount(&self) -> Result<u32> { Ok(1) }
}
pub fn soft(of: IGraphicsEffectSource) -> IGraphicsEffectSource { let s = get(); Blur(s.blur * s.scale.max(0.5), of).into() }

pub fn nets() -> Vec<Net> { get().nets.iter().map(|(n, signal, locked, here, known)| Net { name: n.clone(), ssid: n.as_bytes().to_vec(), signal: *signal, locked: *locked, here: *here, known: known.then(|| n.clone()), auth: 7 }).collect() }
pub fn devs() -> Vec<Dev> { get().devs.iter().zip(1..).map(|((n, on, sound), id)| Dev { name: n.clone(), on: *on, sound: *sound, id }).collect() }
pub fn outs() -> Vec<Out> { get().outs.iter().map(|(n, now)| Out { name: n.clone(), id: n.clone(), now: *now }).collect() }
pub fn notes() -> Vec<Note> { get().notes.iter().zip(1..).map(|((app, title, text, ago), id)| Note { id, app: app.clone(), open: String::new(), title: title.clone(), text: text.clone(), at: crate::agents::now() - ago * 60, px: None }).collect() }
/// They are never quite as busy as a moment ago.
pub fn hogs(t: Duration) -> Vec<Hog> {
    let s = t.as_secs_f32();
    get().hogs.iter().enumerate().map(|(i, (name, icon, cpu, mb, gpu))| {
        let k = 1. + 0.18 * (s * 0.9 + i as f32 * 1.7).sin();
        Hog { key: name.to_lowercase(), name: name.clone(), cpu: cpu * k, mem: (mb << 20) + ((k * 9e6) as u64), gpu: gpu * k, px: crate::wins::pixels(icon, 64).map(Arc::new) }
    }).collect()
}

/// Music for the bars of the pill, a hundred beats a minute: a drum, a bass that answers it, a tune, and something bright.
pub fn beat(t: Duration) -> [f32; 5] {
    let b = t.as_secs_f32() / 0.6;
    let fall = |at: f32, speed: f32| (-at.rem_euclid(1.) * speed).exp();
    let tune = [0.55, 0.8, 0.65, 0.95, 0.5, 0.7, 0.9, 0.6][(b * 2.) as usize % 8];
    let quiet = 0.72 + 0.28 * (b * 0.39).sin();
    [0.98 * fall(b, 4.2), 0.25 + 0.7 * fall(b + 0.5, 3.), tune * (0.55 + 0.45 * fall(b * 2., 2.2)), 0.2 + 0.65 * fall(b * 2. + 0.25, 3.4), 0.12 + 0.75 * fall(b * 4., 3.) * if (b * 2.) as usize % 4 == 1 { 1. } else { 0.55 }].map(|v| v * quiet)
}
