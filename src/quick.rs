//! The pages of the quick panel: networks, Bluetooth, sound outputs and the screen, each behind its button.

use crate::bar::*;
use crate::gear::{self, Dev, Job, Net, News, Night, Out};
use crate::gfx::*;
use crate::radio::Kind;
use crate::start::{pasted, shell, PASTE};
use crate::bell::{self, Note, Notes};
use crate::boot;
use crate::dusk;
use crate::config::{Config, Hide};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::Power::*;
use windows::core::{w, Result};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Page { #[default] Main, Wifi, Blue, Sound, Screen, More, Bell, Setup, /// What the pill announces.
    Tell }

const W: f32 = 340.;
const HEAD: f32 = 58.;
const ROW: f32 = 50.;
const FOOT: f32 = 58.;
const MOST: usize = 6;

#[derive(Default)]
pub struct Quick {
    pub page: Page,
    nets: Option<std::result::Result<Vec<Net>, String>>,
    /// The network whose password is being typed, and what there is of it.
    pub typing: Option<(Net, String)>,
    /// The password can be read while it is typed.
    clear: bool,
    /// The saved network that one more click forgets.
    sure: Option<String>,
    busy: Option<String>,
    note: String,
    devs: Option<Vec<Dev>>,
    outs: Option<Vec<Out>>,
    pub bright: Option<u32>,
    pub night: Night,
    /// On its way to be on, or off, and since when.
    pub fade: Option<(bool, std::time::Instant)>,
    pub dark: bool,
    pub top: usize,
    /// The outer `None`: not read yet.
    notes: Option<Notes>,
    faces: HashMap<String, ID2D1Bitmap>,
    awake: bool,
    /// The microphone: on, off, or not there.
    mic: Option<bool>,
    opts: Vec<Opt>,
}
/// A line with a switch: what it does, its sign, name, a word about it, and whether it is on. `None` is something to press.
#[derive(Clone)]
struct Opt { id: i32, sign: char, name: &'static str, sub: String, on: Option<bool> }

/// In few words, what the pill announces.
fn tells(c: &Config) -> String {
    let on: Vec<&str> = [(c.tell_sound, "headphones"), (c.tell_net, "internet"), (c.tell_keys, "Caps Lock"), (c.tell_songs, "songs")].into_iter().filter(|t| t.0).map(|t| t.1).collect();
    let t = if on.is_empty() { "nothing".into() } else { on.join(", ") };
    t[..1].to_uppercase() + &t[1..]
}

impl Quick {
    pub fn new() -> Quick { Quick { dark: gear::dark(), ..Default::default() } }
    fn rows(&self) -> usize {
        match self.page {
            Page::Wifi => self.nets.as_ref().and_then(|n| n.as_ref().ok()).map_or(0, |n| n.len()),
            Page::Blue => self.devs.as_ref().map_or(0, |d| d.len()),
            Page::Sound => self.outs.as_ref().map_or(0, |o| o.len()),
            Page::Bell => self.notes().len(),
            Page::More | Page::Setup | Page::Tell => self.opts.len(),
            _ => 0,
        }
    }
    fn notes(&self) -> &[Note] { self.notes.as_ref().and_then(|n| n.as_deref()).unwrap_or(&[]) }
    pub fn waiting(&self) -> usize { self.notes().len() }
    fn row(&self) -> f32 { if self.page == Page::Bell { 68. } else { ROW } }
    fn most(&self) -> usize { if self.page == Page::Bell { 5 } else { MOST } }
    pub fn height(&self) -> f32 {
        if self.typing.is_some() { return HEAD + 150. }
        if self.page == Page::Screen { return HEAD + 176. + dusk::HEIGHT + 8. + FOOT }
        // Room for a sentence where there is no list, and for one below the list when there is something to say.
        HEAD + (self.rows().clamp(1, self.most()) as f32 * self.row()).max(ROW * 2.) + if self.note.is_empty() { 0. } else { 26. } + FOOT
    }
}

impl Bar {
    pub fn page(&mut self, p: Page) -> Result<()> {
        self.stop_typing();
        let q = &mut self.quick;
        q.page = p;
        q.sure = None;
        q.top = 0;
        q.note.clear();
        self.hot = None;
        let _ = match p {
            Page::Wifi => self.gear.wifi.send(Job::Scan),
            Page::Blue => self.gear.blue.send(Job::Blue),
            Page::Sound => self.gear.rest.send(Job::Outs),
            Page::Screen => self.gear.rest.send(Job::Bright),
            _ => Ok(()),
        };
        if p == Page::Bell { let _ = self.bell.send(bell::Ask::Look); }
        if p == Page::More { self.quick.mic = gear::mic(); }
        self.opts();
        self.quick_again()
    }
    /// Paint the panel anew and give it the height it needs now.
    pub fn quick_again(&mut self) -> Result<()> { if self.open == Some(TRAY) { self.panel(TRAY)?; self.layout(Go::Spring)? } Ok(()) }
    pub fn stop_typing(&mut self) { if self.quick.typing.take().is_some() { self.start_closed() } }

    pub fn gear_news(&mut self, n: News) -> Result<()> {
        let q = &mut self.quick;
        match n {
            News::Nets(n) => { q.nets = Some(n); self.net = crate::sys::network(); self.face(TRAY)? }
            News::Joined(r) => { q.busy = None; q.note = r.err().unwrap_or_default() }
            News::Blue(d) => q.devs = Some(d),
            News::Linked(ok) => { q.busy = None; q.note = if ok { String::new() } else { "It did not answer. Is it switched on?".into() } }
            News::Outs(o) => { q.outs = Some(o); if let Some(v) = &mut self.vol { v.follow(); } self.face(TRAY)? }
            News::Bright(b) => { q.bright = b; self.dim_now()? }
        }
        let q = &mut self.quick;
        q.top = q.top.min(q.rows().saturating_sub(q.most()));
        // While a password is typed or a slider held, nothing moves under the hand.
        if q.typing.is_some() || self.sliding.is_some() { return Ok(()) }
        self.quick_again()
    }

    /// The lines of the two pages that are nothing but switches.
    fn opts(&mut self) {
        let (c, q, r) = (&self.cfg, &self.quick, self.radios);
        let o = |id, sign, name, sub: &str, on| Opt { id, sign, name, sub: sub.into(), on };
        let list = match q.page {
            Page::More => {
                let flight = r.wifi != Some(true) && r.blue != Some(true);
                let mut l = vec![];
                if r.wifi.or(r.blue).is_some() { l.push(o(100, '\u{E709}', "Flight mode", "Wi-Fi and Bluetooth off", Some(flight))) }
                l.push(o(101, '\u{E7B5}', "Keep awake", "The screen stays on", Some(q.awake)));
                if let Some(on) = q.mic { l.push(o(102, if on { '\u{E720}' } else { '\u{F781}' }, "Microphone", if on { "Programs can hear you" } else { "Muted for every program" }, Some(on))) }
                l.push(o(103, '\u{E7F0}', "Live captions", "Words for whatever is spoken on this PC", None));
                l.push(o(104, '\u{E722}', "Screenshot", "Choose a part of the screen", None));
                l
            }
            Page::Setup => {
                let mut l = vec![
                    o(4, '\u{E90E}', "Replace the Windows taskbar", if !self.replace { "" } else if boot::on() { "Also after a restart" } else { "Until the next restart" }, Some(self.replace)), o(13, '\u{E7E8}', "Start with Windows", "", Some(boot::on())),
                    o(110, '\u{E92F}', "Hide the bar", match c.hide { Hide::Never => "Never", Hide::Reached => "When a window reaches it", Hide::Always => "Always" }, None),
                    o(15, '\u{E740}', "Come up in full screen too", "", Some(c.over_full_screen)), o(16, '\u{E790}', "Colours from the wallpaper", "", Some(c.wallpaper_colours)), o(31, '\u{E8B7}', "Folders open in glass", if c.own_files { "The folder icon and Win+E" } else { "In Windows Explorer" }, Some(c.own_files)), o(22, '\u{E73F}', "Windows flow into their icon", "", Some(c.flow)), o(21, '\u{E8D6}', "Pill moves with the music", "", Some(c.music_moves)),
                    o(120, '\u{E789}', "Pill announces changes", &tells(c), None), o(30, '\u{E767}', "Pill shows the volume keys", if self.replace { "With Ctrl: brightness" } else { "While it replaces the taskbar" }, Some(c.volume_keys)), o(19, '\u{E706}', "Weather", "", Some(c.show_weather)),
                    o(5, '\u{E9D9}', "Processor, memory and graphics", "", Some(c.show_stats)), o(23, '\u{E896}', "Download and upload speed", "", Some(c.show_net)), o(24, '\u{E720}', "Microphone and camera in use", "", Some(c.show_senses)), o(18, '\u{E99A}', "AI agents", "", Some(c.show_agents)), o(17, '\u{E9D2}', "AI usage", "", Some(c.show_ai)), o(6, '\u{E916}', "Calm motion", "", Some(c.calm)), o(25, '\u{E72C}', "Start again after a crash", "", Some(c.restart))];
                if self.replace && c.hide == Hide::Never { l.push(o(14, '\u{E8A0}', "Keep windows above the bar", "", Some(c.keep_space))) }
                l
            }
            Page::Tell => vec![o(26, '\u{E7F6}', "Headphones and speakers", "When they connect or leave", Some(c.tell_sound)), o(27, '\u{E774}', "Internet", "When it is lost, and when it is back", Some(c.tell_net)),
                o(28, '\u{E765}', "Caps Lock and Num Lock", "When they go on or off", Some(c.tell_keys)), o(29, '\u{E8D6}', "New songs", "Title and artist when a song begins", Some(c.tell_songs))],
            _ => vec![],
        };
        self.quick.opts = list;
    }
    fn choose(&mut self, id: i32) -> Result<()> {
        match id {
            100 => {
                let to = self.radios.wifi != Some(true) && self.radios.blue != Some(true);
                for (k, now) in [(Kind::Wifi, self.radios.wifi), (Kind::Blue, self.radios.blue)] { if now == Some(!to) { self.act(Act::Radio(k))? } }
            }
            101 => {
                let on = !self.quick.awake;
                // Windows forgets this by itself when the bar ends.
                let ok = unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS }) }.0 != 0;
                self.quick.awake = on && ok;
            }
            102 => { gear::set_mic(self.quick.mic == Some(false)); self.quick.mic = gear::mic() }
            103 => { self.close_panel()?; shell(w!("open"), "LiveCaptions.exe"); return Ok(()) }
            104 => { self.close_panel()?; shell(w!("open"), "ms-screenclip:"); return Ok(()) }
            120 => return self.page(Page::Tell),
            110 => self.option(match self.cfg.hide { Hide::Never => 11, Hide::Reached => 12, Hide::Always => 10 })?,
            id => self.option(id)?,
        }
        self.opts();
        self.quick_again()
    }
    pub fn bell_news(&mut self, n: Notes) -> Result<()> {
        for x in n.iter().flatten() { if let Some(px) = &x.px { if !self.quick.faces.contains_key(&x.open) { if let Ok(b) = self.g.bitmap(&px.0, px.1, px.2) { self.quick.faces.insert(x.open.clone(), b); } } } }
        let q = &mut self.quick;
        q.notes = Some(n);
        if q.page == Page::Bell { q.top = q.top.min(q.rows().saturating_sub(q.most())) }
        if matches!(q.page, Page::Bell | Page::Main) && self.sliding.is_none() { self.quick_again()? }
        Ok(())
    }
    /// Dismiss one notification, or all of them.
    pub fn drop_note(&mut self, id: Option<u32>) -> Result<()> {
        // Gone at once; what Windows answers corrects it if it turns out otherwise.
        if let Some(Some(n)) = &mut self.quick.notes { match id { Some(id) => n.retain(|n| n.id != id), None => n.clear() } }
        let _ = self.bell.send(id.map_or(bell::Ask::Clear, bell::Ask::Drop));
        let q = &mut self.quick;
        q.top = q.top.min(q.rows().saturating_sub(q.most()));
        self.hot = None;
        self.quick_again()
    }

    pub fn quick_row(&mut self, i: usize) -> Result<()> {
        let q = &mut self.quick;
        if q.busy.is_some() { return Ok(()) }
        q.note.clear();
        q.sure = None;
        match q.page {
            Page::Wifi => {
                let Some(n) = q.nets.as_ref().and_then(|n| n.as_ref().ok()).and_then(|n| n.get(i)).cloned() else { return Ok(()) };
                if n.here { let _ = self.gear.wifi.send(Job::Leave); }
                else if !gear::simple(&n) { q.note = "This network needs the Windows settings".into(); shell(w!("open"), "ms-settings:network-wifi") }
                else if n.locked && n.known.is_none() {
                    q.typing = Some((n, String::new()));
                    q.clear = false;
                    let front = unsafe { GetForegroundWindow() };
                    self.start.prev = if front == self.input { 0 } else { front.0 as isize };
                    self.grab(front);
                } else { q.busy = Some(n.name.clone()); let _ = self.gear.wifi.send(Job::Join(n, None)); }
            }
            Page::Blue => {
                let Some(d) = q.devs.as_ref().and_then(|d| d.get(i)).cloned() else { return Ok(()) };
                if d.sound { q.busy = Some(d.name.clone()); let _ = self.gear.blue.send(Job::Link(d.id, !d.on)); }
                else if !d.on { q.note = "Switch it on, and it connects by itself".into() }
            }
            Page::Sound => if let Some(o) = q.outs.as_ref().and_then(|o| o.get(i)) { let _ = self.gear.rest.send(Job::Use(o.id.clone())); },
            Page::Bell => if let Some(o) = q.notes().get(i).map(|n| n.open.clone()).filter(|o| !o.is_empty()) { self.close_panel()?; shell(w!("open"), &o); return Ok(()) },
            Page::More | Page::Setup | Page::Tell => if let Some(id) = q.opts.get(i).map(|o| o.id) { return self.choose(id) },
            _ => {}
        }
        self.quick_again()
    }
    /// Forget a saved network and its password. The first click only asks.
    pub fn forget(&mut self, i: usize) -> Result<()> {
        let q = &mut self.quick;
        let Some(n) = q.nets.as_ref().and_then(|n| n.as_ref().ok()).and_then(|n| n.get(i)).cloned() else { return Ok(()) };
        q.note.clear();
        if q.sure.as_deref() != Some(&n.name) { q.sure = Some(n.name) } else { q.sure = None; let _ = self.gear.wifi.send(Job::Forget(n)); }
        self.quick_again()
    }
    pub fn reveal(&mut self) -> Result<()> { self.quick.clear = !self.quick.clear; self.quick_again() }
    pub fn quick_join(&mut self) -> Result<()> {
        let Some((n, key)) = self.quick.typing.clone() else { return Ok(()) };
        if !gear::fits(&key) { self.quick.note = "A password has at least 8 characters".into(); return self.quick_again() }
        self.stop_typing();
        self.quick.note.clear();
        self.quick.busy = Some(n.name.clone());
        let _ = self.gear.wifi.send(Job::Join(n, Some(key)));
        self.quick_again()
    }
    pub fn quick_typed(&mut self, c: char) -> Result<()> {
        let Some((_, key)) = &mut self.quick.typing else { return Ok(()) };
        match c {
            '\r' => return self.quick_join(),
            '\u{8}' => { key.pop(); }
            '\u{7f}' => key.clear(),
            PASTE => for c in pasted().chars() { if key.len() + c.len_utf8() <= 64 { key.push(c) } },
            c if c.is_control() => return Ok(()),
            c => if key.len() < 64 { key.push(c) }
        }
        self.quick.note.clear();
        self.quick_again()
    }
    pub fn quick_scroll(&mut self, d: i32) -> Result<()> {
        let most = self.quick.rows().saturating_sub(self.quick.most());
        let to = (self.quick.top as i32 - d).clamp(0, most as i32) as usize;
        if to == self.quick.top { return Ok(()) }
        self.quick.top = to;
        self.panel(TRAY)
    }
    pub fn night(&mut self, on: bool) -> Result<()> {
        let ok = self.quick.night.set(on.then_some(self.cfg.warmth));
        self.night_is(on && ok);
        if on && !ok { self.say('\u{E783}', "This screen does not allow it".into(), 5)? }
        self.quick_again()
    }
    pub fn quick_slide(&mut self, a: Act, part: f32) -> Result<()> {
        let v = (part.clamp(0., 1.) * 100.).round() as u32;
        match a {
            Act::Bright => { self.quick.bright = Some(v); let _ = self.gear.rest.send(Job::SetBright(v)); }
            Act::Warm => { self.cfg.warmth = v; self.quick.night.set(Some(v)); (self.cfg.night, self.cfg.night_set, self.quick.fade) = (true, crate::agents::now(), None); }
            _ => {}
        }
        self.panel(TRAY)
    }

    pub fn quick_panel(&mut self) -> Result<()> {
        let (l, hot, q, radios) = (self.look, self.hot, &self.quick, self.radios);
        let (h, warmth, night) = (q.height(), self.cfg.warmth, self.cfg.night);
        let (plan, words) = (self.cfg.night_plan, if q.page == Page::Screen { self.plan_words() } else { Default::default() });
        let mut hits: Vec<(Rect, Act)> = vec![];
        let me = &mut self.stage.as_mut().unwrap().0[TRAY];
        me.panel.paint(&self.g, W, h, |p| {
            let cell = |r: Rect, a: Act, rad: f32, base: Rgba, hits: &mut Vec<(Rect, Act)>| { p.fill(r, rad, if hot == Some(a) { l.soft2 } else { base }); hits.push((r, a)) };
            let none = (0, 0, 0, 0.);
            let title = match (&q.typing, q.page) { (Some((n, _)), _) => n.name.as_str(), (_, Page::Wifi) => "Wi-Fi", (_, Page::Blue) => "Bluetooth", (_, Page::Sound) => "Sound output", (_, Page::More) => "More switches", (_, Page::Bell) => "Notifications", (_, Page::Setup) => "Bar settings", (_, Page::Tell) => "Pill announces changes", _ => "Display" };
            let back = rect(12., 10., 38., 38.);
            cell(back, if q.typing.is_some() { Act::Go(Page::Wifi) } else if q.page == Page::Tell { Act::Go(Page::Setup) } else { Act::Go(Page::Main) }, 11., none, &mut hits);
            p.icon('\u{E72B}', back, 14., l.fg);
            p.text(title, rect(58., 10., W - 58. - 76., 38.), 15., true, l.fg, Align::Left);

            if let Some((_, key)) = &q.typing {
                p.fill(rect(16., HEAD, W - 32., 44.), 13., l.soft);
                p.fill(rect(28., HEAD + 41., W - 56., 2.), 1., l.accent);
                // Dots, as many as fit; nobody has to read the password over a shoulder. Of a long one that is shown, the end counts.
                let mut dots = if q.clear { key.clone() } else { "\u{2022}".repeat(key.chars().count().min(24)) };
                while self.g.measure(&dots, 16., true) > W - 106. { dots.remove(0); }
                if key.is_empty() { p.text("Password, or Ctrl+V", rect(36., HEAD, 200., 44.), 14., false, l.dim, Align::Left) } else { p.text(&dots, rect(30., HEAD, W - 100., 44.), 16., true, l.fg, Align::Left) }
                let eye = rect(W - 58., HEAD + 4., 38., 34.);
                cell(eye, Act::Reveal, 10., none, &mut hits);
                p.icon(if q.clear { '\u{ED1A}' } else { '\u{E7B3}' }, eye, 16., if q.clear { l.accent } else { l.dim });
                let x = 31. + if key.is_empty() { 0. } else { self.g.measure(&dots, 16., true) };
                p.fill(rect(x, HEAD + 12., 2., 20.), 1., l.accent);
                p.text(if q.note.is_empty() { "Press Enter to connect" } else { &q.note }, rect(20., HEAD + 50., W - 40., 24.), 12., false, if q.note.is_empty() { l.dim } else { l.amber }, Align::Left);
                let r = rect(W - 16. - 112., HEAD + 88., 112., 42.);
                p.fill(r, 13., if gear::fits(key) { l.accent } else { l.soft2 });
                p.text("Connect", r, 13., true, if gear::fits(key) { l.on_accent } else { l.dim }, Align::Center);
                hits.push((r, Act::Join));
                return;
            }
            if let Some((kind, Some(on))) = match q.page { Page::Wifi => Some((Kind::Wifi, radios.wifi)), Page::Blue => Some((Kind::Blue, radios.blue)), _ => None } { switch(p, &l, rect(W - 16. - 46., 16., 46., 26.), on); hits.push((rect(W - 74., 8., 66., 42.), Act::Radio(kind))) }

            let foot = h - FOOT + 8.;
            let say = |t: &str| p.text(t, rect(20., HEAD, W - 40., ROW * 2.), 13., false, l.dim, Align::Center);
            // One line of a list: a sign, a name, what is to be said about it, and a tick for the one in use.
            let line = |i: usize, sign: char, name: &str, sub: &str, on: bool, weak: bool, hits: &mut Vec<(Rect, Act)>| {
                let r = rect(12., HEAD + (i - q.top) as f32 * ROW, W - 24., ROW - 4.);
                cell(r, Act::Row(i), 13., if on { l.soft } else { none }, hits);
                p.icon(sign, rect(r.x + 8., r.y, 30., r.h), 17., if on { l.accent } else if weak { l.dim } else { l.fg });
                let y = if sub.is_empty() { r.y } else { r.y + 5. };
                p.text(name, rect(r.x + 48., y, r.w - 86., if sub.is_empty() { r.h } else { 20. }), 13., true, l.fg, Align::Left);
                if !sub.is_empty() { p.text(sub, rect(r.x + 48., r.y + 24., r.w - 86., 17.), 11., false, if on { l.accent } else { l.dim }, Align::Left) }
                if on { p.icon('\u{E73E}', rect(r.right() - 36., r.y, 28., r.h), 13., l.accent) }
            };
            let is_busy = |n: &str| q.busy.as_deref() == Some(n);
            match q.page {
                Page::Wifi => match (&q.nets, radios.wifi) {
                    (_, Some(false)) => say("Wi-Fi is off"),
                    (None, _) => say("Looking for networks…"),
                    (Some(Err(e)), _) => say(e),
                    (Some(Ok(n)), _) if n.is_empty() => say("No networks found yet"),
                    (Some(Ok(n)), _) => for (i, n) in n.iter().enumerate().skip(q.top).take(MOST) {
                        let sign = match n.signal { 0..=25 => '\u{E872}', 26..=50 => '\u{E873}', 51..=75 => '\u{E874}', _ => '\u{E701}' };
                        let (sure, over) = (q.sure.as_deref() == Some(&n.name), matches!(hot, Some(Act::Row(k) | Act::Forget(k)) if k == i));
                        // Before the line itself, so that it is hit first.
                        let bin = rect(W - 24. - if n.here { 78. } else { 40. }, HEAD + (i - q.top) as f32 * ROW + 5., 36., 36.);
                        if n.known.is_some() && (over || sure) { hits.push((bin, Act::Forget(i))) }
                        let sub = if sure { "Click the bin again to forget it" } else if is_busy(&n.name) { "Connecting…" } else if n.here { "Connected, click to disconnect" } else if n.known.is_some() { "Saved" } else if n.locked { "Needs a password" } else { "Open, not protected" };
                        line(i, sign, &n.name, sub, n.here, false, &mut hits);
                        if n.known.is_some() && (over || sure) {
                            if sure { p.fill(bin, 10., (208, 58, 64, 1.)) } else if hot == Some(Act::Forget(i)) { p.fill(bin, 10., l.soft2) }
                            p.icon('\u{E74D}', bin, 14., if sure { (255, 255, 255, 1.) } else { l.fg })
                        }
                    },
                },
                Page::Blue => match (&q.devs, radios.blue) {
                    (_, Some(false)) => say("Bluetooth is off"),
                    (_, None) => say("There is no Bluetooth on this PC"),
                    (None, _) => say("Looking for your devices…"),
                    (Some(d), _) if d.is_empty() => say("No devices paired yet"),
                    (Some(d), _) => for (i, d) in d.iter().enumerate().skip(q.top).take(MOST) {
                        let sub = if is_busy(&d.name) { if d.on { "Disconnecting…" } else { "Connecting…" } } else if d.on && d.sound { "Connected, click to disconnect" } else if d.on { "Connected" } else if d.sound { "Click to connect" } else { "Not connected" };
                        line(i, if d.sound { '\u{E7F6}' } else { '\u{E702}' }, &d.name, sub, d.on, !d.on, &mut hits)
                    },
                },
                Page::Sound => match &q.outs {
                    None => say("Looking for outputs…"),
                    Some(o) if o.is_empty() => say("Nothing to play sound on"),
                    Some(o) => for (i, o) in o.iter().enumerate().skip(q.top).take(MOST) {
                        // "Speakers (Realtek Audio)": what it is, and what it belongs to.
                        let (a, b) = o.name.split_once(" (").map(|(a, b)| (a, b.strip_suffix(')').unwrap_or(b))).unwrap_or((&o.name, ""));
                        line(i, if a.starts_with("Head") { '\u{E7F6}' } else { '\u{E7F5}' }, a, b, o.now, false, &mut hits)
                    },
                },
                Page::Bell => match &q.notes {
                    None => say("Looking for notifications…"),
                    Some(None) => say("Windows does not let programs read them"),
                    Some(Some(n)) if n.is_empty() => say("Nothing new"),
                    Some(Some(n)) => for (i, n) in n.iter().enumerate().skip(q.top).take(q.most()) {
                        let r = rect(12., HEAD + (i - q.top) as f32 * q.row(), W - 24., q.row() - 6.);
                        let x = rect(r.right() - 32., r.y + 2., 30., 28.);
                        p.fill(r, 13., if hot == Some(Act::Row(i)) || hot == Some(Act::Drop(n.id)) { l.soft2 } else { l.soft });
                        match q.faces.get(&n.open) { Some(b) => p.image(b, rect(r.x + 10., r.y + 10., 22., 22.)), None => p.icon('\u{EA8F}', rect(r.x + 8., r.y + 8., 26., 26.), 16., l.dim) }
                        p.text(&n.title, rect(r.x + 42., r.y + 4., r.w - 78., 20.), 13., true, l.fg, Align::Left);
                        p.text(&n.text, rect(r.x + 42., r.y + 23., r.w - 54., 17.), 11.5, false, l.fg, Align::Left);
                        p.text(&format!("{}, {} ago", n.app, crate::agents::span(crate::agents::now() - n.at)), rect(r.x + 42., r.y + 41., r.w - 54., 16.), 11., false, l.dim, Align::Left);
                        if hot == Some(Act::Drop(n.id)) { p.fill(x, 9., (208, 58, 64, 1.)) }
                        p.icon('\u{E711}', x, 10., if hot == Some(Act::Drop(n.id)) { (255, 255, 255, 1.) } else { l.dim });
                        hits.push((x, Act::Drop(n.id)));
                        hits.push((r, Act::Row(i)));
                    },
                },
                Page::More | Page::Setup | Page::Tell => for (i, o) in q.opts.iter().enumerate().skip(q.top).take(MOST) {
                    let r = rect(12., HEAD + (i - q.top) as f32 * ROW, W - 24., ROW - 4.);
                    cell(r, Act::Row(i), 13., none, &mut hits);
                    p.icon(o.sign, rect(r.x + 8., r.y, 30., r.h), 17., if o.on == Some(true) { l.accent } else { l.fg });
                    let room = r.w - 48. - if o.on.is_some() { 62. } else { 36. };
                    p.text(o.name, rect(r.x + 48., if o.sub.is_empty() { r.y } else { r.y + 5. }, room, if o.sub.is_empty() { r.h } else { 20. }), 13., true, l.fg, Align::Left);
                    if !o.sub.is_empty() { p.text(&o.sub, rect(r.x + 48., r.y + 24., room, 17.), 11., false, l.dim, Align::Left) }
                    match o.on { Some(on) => switch(p, &l, rect(r.right() - 52., r.y + 11., 42., 24.), on), None => p.icon('\u{E76C}', rect(r.right() - 34., r.y, 24., r.h), 10., l.dim) }
                },
                _ => {
                    let s = slider();
                    for (k, (sign, name, act, v, live)) in [('\u{E706}', "Brightness", Act::Bright, q.bright.unwrap_or(0), q.bright.is_some()), ('\u{E708}', "Night light warmth", Act::Warm, warmth, night)].into_iter().enumerate() {
                        let y = HEAD + k as f32 * 88.;
                        p.fill(rect(16., y, W - 32., 80.), 16., l.soft);
                        p.text(name, rect(30., y + 8., 200., 22.), 13., true, l.fg, Align::Left);
                        if k == 0 && !live { p.text("This monitor does not let programs change it", rect(30., y + 34., W - 60., 30.), 12., false, l.dim, Align::Left); continue }
                        if k == 1 { switch(p, &l, rect(W - 28. - 42., y + 8., 42., 24.), live); hits.push((rect(W - 80., y, 64., 36.), Act::Night)) }
                        p.icon(sign, rect(24., y + 36., 34., 34.), 16., l.fg);
                        bar(p, &l, s, y + 53., v, live);
                        hits.push((rect(s.x - 10., y + 36., s.w + 20., 40.), act));
                        p.text(&v.to_string(), rect(W - 60., y + 36., 32., 34.), 13., true, l.fg, Align::Right);
                    }
                    dusk::draw(p, &l, W, HEAD + 176., plan, &words, hot, &mut hits);
                }
            }
            if q.rows() > q.most() {
                let (all, th) = (q.rows() as f32, q.most() as f32 * q.row() - 8.);
                p.fill(rect(W - 8., HEAD + th * q.top as f32 / all, 4., th * q.most() as f32 / all), 2., l.soft2);
            }
            if !q.note.is_empty() { p.text(&q.note, rect(20., foot - 30., W - 40., 24.), 12., false, l.amber, Align::Left) }
            let more = match q.page {
                Page::Wifi => ("Search again", Act::Go(Page::Wifi)),
                Page::Blue => ("Pair a new device", Act::Page("ms-settings:bluetooth")),
                Page::Sound => ("Sound settings", Act::Page("ms-settings:sound")),
                Page::Bell if q.notes().is_empty() => ("Notification settings", Act::Page("ms-settings:notifications")),
                Page::Bell => ("Clear all", Act::Clear),
                Page::More => ("Accessibility settings", Act::Page("ms-settings:easeofaccess")),
                Page::Setup => ("Open Windows Settings", Act::Page("ms-settings:")),
                Page::Tell => ("Back to Bar settings", Act::Go(Page::Setup)),
                _ => ("Display settings", Act::Page("ms-settings:display")),
            };
            let r = rect(16., foot, W - 32., 38.);
            cell(r, more.1, 12., l.soft, &mut hits);
            p.text(more.0, r, 13., true, l.fg, Align::Center);
        })?;
        me.hits = hits;
        Ok(())
    }
}

/// A switch that is on or off.
fn switch(p: &Paint, l: &Look, r: Rect, on: bool) {
    p.fill(r, r.h / 2., if on { l.accent } else { l.soft2 });
    let k = r.h - 8.;
    p.fill(rect(if on { r.right() - k - 4. } else { r.x + 4. }, r.y + 4., k, k), k / 2., if on { l.on_accent } else { l.fg });
}
/// The line of a slider, `y` being its middle.
pub fn bar(p: &Paint, l: &Look, s: Rect, y: f32, v: u32, live: bool) {
    let k = s.w * v.min(100) as f32 / 100.;
    p.fill(rect(s.x, y - 3., s.w, 6.), 3., l.soft2);
    p.fill(rect(s.x, y - 3., k, 6.), 3., if live { l.accent } else { l.dim });
    p.fill(rect(s.x + k - 8., y - 8., 16., 16.), 8., l.fg);
}
