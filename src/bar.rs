//! The bar: what is on it, where it goes, and what happens when it is touched.

use crate::boot;
use crate::busy::{self, Meter, Meters};
use crate::dusk::Plan;
use crate::sense::{self, Use};
use crate::agents::{self, Agent, State};
use crate::ai::{self, Usage};
use crate::bell;
use crate::beat::{self, Beat};
use crate::weather::{self, Place, Weather};
use crate::flow::{self, Way};
use crate::gpu;
use crate::wall::{self, Mood, Paper};
use crate::cal;
use crate::order::{self, Drag};
use crate::gear::{self, Gear};
use crate::quick::{Page, Quick};
use crate::radio::{self, Kind, Radios};
use crate::config::{self, Config, Hide, Pin};
use crate::switch::Switch;
use crate::gfx::*;
use crate::keys::{self, Keys, Say};
use crate::level::Level;
use crate::start::{pasted, shell, Launcher, PASTE, START_OPEN};
use crate::tray::{self, Icon, Tray};
use crate::apps::{self, Ask, News, Pixels};
use crate::sys::{self, Do, Load, Net, Track, Volume};
use crate::taskbar::{self, Strip};
use crate::tell::{self, Hue, Mark, Msg, Talk, To};
use crate::wins::{self, Owners, Win};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::{ContainerVisual, SpriteVisual, Visual};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_numerics::{Vector2, Vector3};

pub const T_TICK: usize = 1;
pub const T_WINS: usize = 2;
pub const T_SHOW: usize = 3;
pub const T_HIDE: usize = 4;
pub const T_THUMB: usize = 5;
pub const T_LATE: usize = 6;
pub const T_PANEL: usize = 7;
pub const T_BACK: usize = 8;
pub const T_SWITCH: usize = 9;
pub const T_AWAY: usize = 10;
pub const T_PUSH: usize = 11;
pub const T_DARK: usize = 12;
pub const T_TALK: usize = 13;
pub const T_SONG: usize = 14;
pub const T_LEVEL: usize = 15;
/// For how long the pill shows a new volume.
pub const VOLUME_TIME: Duration = Duration::from_millis(1600);
pub const HOTKEY_ESC: i32 = 1;

pub const BAR: f32 = 56.;
const GAP: f32 = 10.;
pub const MARGIN: f32 = 12.;
pub const ICON: f32 = 34.;
pub const IGAP: f32 = 10.;
pub const PAD: f32 = 10.;
const FOOT: f32 = 11.;
const REACH: f32 = 115.;
const PIC: f32 = 80.;
pub const STRIP: f32 = 640.;
pub const START: usize = 0;
pub const APPS: usize = 1;
pub const PILL: usize = 2;
pub const STATS: usize = 3;
pub const TRAY: usize = 4;
const PILL_OPEN: (f32, f32) = (384., 190.);
const TRAY_OPEN: (f32, f32) = (340., 286.);
const TRAY_COLS: usize = 7;
fn icon_at(k: usize) -> Rect { rect(18. + (k % TRAY_COLS) as f32 * 44., 234. + (k / TRAY_COLS) as f32 * 44., 40., 40.) }
const CARD: (f32, f32) = (232., 178.);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act { Start, App(usize), Pill, Load(Meter), Hog(usize), Sense(usize), Plan(Plan), Later(bool, i32), Tray, Play, Next, Prev, Volume, Mute, Page(&'static str), Pick(isize), Close(isize), /// Keep a window in front of all others, or no longer.
    Top(isize), Reveal, Forget(usize), Item(usize), Icon(usize), WinStart, Lock, Power, Card(usize), Radio(Kind), Music, Seek, Go(Page), Row(usize), Join, Night, Dark, Bright, Warm, Month(i32), Today, Cal, Ai, Tasks, Weather, Here, City(usize), Agent(usize), Drop(u32), Clear }

pub enum Ev { Files(crate::files::Said), Level(Option<i32>, bool), Move(f32, f32), Leave, Down(f32, f32), Up(f32, f32), Middle(f32, f32), Right(f32, f32), Wheel(i32), Timer(usize), Track(Option<Track>), Volume, Flash(HWND), Look, Screen, NewTaskbar, Outside, Foreground, Quit, Char(char), Key(VIRTUAL_KEY), Inactive, Win, /// A place on the bar, and whether one more window is wanted.
    Number(usize, bool), Switch(Say), Radio(Radios), Gear(gear::News), Mood(Option<Mood>), Wallpaper, Ai(Usage), Agents(Vec<Agent>), Bell(bell::Notes), Beat(u64), Minimised(HWND), Restored(HWND), Came(HWND), Hogs(Vec<busy::Hog>), Senses((Vec<Use>, bool)), Tell(tell::News), #[cfg(feature = "stage")] Pointer(f32, f32, usize), Fall(bool), Weather(weather::News), WorkArea, News(News), Tray(tray::Request, Option<Pixels>) }

/// What the island of the meters opens into.
#[derive(Clone, Copy, PartialEq)]
pub enum Side { Ai, Load }

#[derive(Clone, Copy)]
pub struct Look { pub fg: Rgba, pub dim: Rgba, pub soft: Rgba, pub soft2: Rgba, pub accent: Rgba, pub on_accent: Rgba, pub amber: Rgba, pub open: Rgba, pub skin: Skin }

impl Look {
    pub fn read(mood: Option<&Mood>) -> Look {
        let dword = |name: PCWSTR| -> Option<u32> {
            let (mut v, mut n) = (0u32, 4u32);
            unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).is_ok().then_some(v) }
        };
        let light = dword(w!("SystemUsesLightTheme")) == Some(1);
        let live = dword(w!("EnableTransparency")) != Some(0);
        let accent = UISettings::new().and_then(|u| u.GetColorValue(if light { UIColorType::AccentDark1 } else { UIColorType::AccentLight2 })).map(|c| (c.R, c.G, c.B, 1.)).unwrap_or((143, 194, 255, 1.));
        // The tint is what keeps the text readable, whatever window happens to be behind.
        let mut look = if light {
            Look { fg: (23, 26, 36, 1.), dim: (66, 74, 92, 1.), soft: (20, 24, 40, 0.07), soft2: (20, 24, 40, 0.14), accent, on_accent: (255, 255, 255, 1.), amber: (178, 94, 0, 1.),
                open: (250, 251, 255, if live { 0.84 } else { 1. }), skin: Skin { tint: (248, 250, 255, if live { 0.66 } else { 1. }), live, rim: 0.95, sheen: 0.35, shadow: 0.7 } }
        } else {
            Look { fg: (245, 247, 251, 1.), dim: (201, 207, 219, 1.), soft: (255, 255, 255, 0.09), soft2: (255, 255, 255, 0.18), accent, on_accent: (16, 19, 28, 1.), amber: (255, 176, 87, 1.),
                open: (18, 20, 34, if live { 0.8 } else { 1. }), skin: Skin { tint: (18, 20, 34, if live { 0.62 } else { 1. }), live, rim: 0.55, sheen: 0.1, shadow: 1. } }
        };
        if let Some(m) = mood {
            let (tint, open, accent, on) = wall::colours(m, light);
            look.skin.tint = (tint.0, tint.1, tint.2, look.skin.tint.3);
            look.open = (open.0, open.1, open.2, look.open.3);
            // A wallpaper without any colour leaves the accent to Windows.
            if let Some(a) = accent { look.accent = a; look.on_accent = on }
        }
        look
    }
}

pub struct Island { glass: Glass, pub face: Layer, pub panel: Layer, w: f32, pub hits: Vec<(Rect, Act)> }

pub struct Item { /// A ring around it while files are on their way.
    ring: Option<Layer>, pub pin: Pin, pinned: bool, pub wins: Vec<Win>, alert: bool, pub bmp: Option<ID2D1Bitmap>, pub seat: ContainerVisual, pic: Layer, dot: Layer, drawn: (u8, bool), new: bool }

pub struct Preview { glass: Glass, layer: Layer, item: Option<usize>, at: Rect, cards: Vec<(Rect, HWND, String)>, hits: Vec<(Rect, Act)>, thumbs: Vec<isize> }

pub struct Bar {
    pub g: Gfx,
    pub draw: HWND,
    pub input: HWND,
    root: ContainerVisual,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    pub stage: Option<(Vec<Island>, ContainerVisual, Preview, ContainerVisual)>,
    pub items: Vec<Item>,
    pub own: Owners,
    pub cfg: Config,
    pub look: Look,
    pub screen: RECT,
    pub width: f32,
    /// How far the top of the strip is below the top of the windows, in pixels.
    lift: i32,
    /// All of the bar but the pill, and the pill, which can come alone.
    pub deck: Option<(ContainerVisual, ContainerVisual)>,
    pub sheet: Option<(Glass, Layer)>,
    pub switch: Option<Switch>,
    pub gone: bool,
    /// The bar is gone, but the pill is there, because it has something to say.
    pub peek: bool,
    /// Where the pill stands: in the middle, or in its place on the bar.
    pub middle: bool,
    pub inside: bool,
    pub replace: bool,
    strip: Option<Strip>,
    /// Something fills the whole screen; and it is something the bar must not disturb.
    pub full: bool,
    pub away: bool,
    pub px: Option<f32>,
    pub drag: Option<Drag>,
    /// How many months the calendar is away from this one.
    month: i32,
    pub hot: Option<Act>,
    pub open: Option<usize>,
    hook: Option<HHOOK>,
    pub sliding: Option<Act>,
    load: Load,
    pub usage: (u32, u32),
    pub meters: Meters,
    pub side: Side,
    /// Who uses the microphone or the camera, and of whom that was already said.
    pub using: Vec<Use>,
    pub told_of: Vec<(Use, Instant)>,
    pub net: Net,
    pub vol: Option<Volume>,
    pub track: Option<Track>,
    art: Option<(std::sync::Arc<Pixels>, ID2D1Bitmap)>,
    media: Sender<Do>,
    pub vol_until: Option<Instant>,
    pub level: Level,
    pub talk: Talk,
    pub start: Launcher,
    pub ask: Sender<Ask>,
    pub caret: Option<SpriteVisual>,
    pub back: isize,
    icons: Vec<Icon>,
    pub radios: Radios,
    mood: Option<Mood>,
    paper: Option<Paper>,
    walls: Sender<Paper>,
    ai: Usage,
    pub agents: Agents,
    pub bell: Sender<bell::Ask>,
    beat: Beat,
    pub song: Song,
    flow: flow::Flow,
    told: Vec<(isize, RECT)>,
    /// Where each window stood when it was last seen.
    spots: std::collections::HashMap<isize, RECT>,
    pub sky: Sky,
    ai_ask: std::sync::mpsc::SyncSender<()>,
    gpu_ask: std::sync::mpsc::SyncSender<()>,
    pub gpu: Option<u32>,
    pub gear: Gear,
    pub quick: Quick,
    air: Sender<radio::Ask>,
    tray: Option<Tray>,
    keys: Option<Keys>,
    pub origin: (i32, i32),
    pressed: Option<(usize, Instant)>,
    clock: String,
    pub ticks: u32,
    front: isize,
    moved: Instant,
}

fn local(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut b = [0u16; 80];
    let n = f(&mut b).max(1) as usize - 1;
    String::from_utf16_lossy(&b[..n])
}
fn time_text() -> String { local(|b| unsafe { GetTimeFormatEx(None, TIME_NOSECONDS, None, None, Some(b)) }) }
fn date_text() -> String { local(|b| unsafe { GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), None, w!("ddd d MMM"), Some(b), None) }) }
fn long_date() -> String { local(|b| unsafe { GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), None, w!("dddd, d MMMM"), Some(b), None) }) }
fn mmss(s: u64) -> String { if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }


/// How much each icon grows for a pointer at `px`, and how far the row reaches to the left and right for it.
/// The spot under the pointer never moves, so the icon that is pointed at is always the one that is hit.
pub fn swell(px: f32, first: f32, n: usize, gain: f32) -> (Vec<f32>, f32, f32) {
    let (mut left, mut all) = (0., 0.);
    let grow = (0..n).map(|i| {
        let x = first + i as f32 * (ICON + IGAP);
        let d = ((px - x - ICON / 2.).abs() / REACH).min(1.);
        let e = ICON * gain * ((d * std::f32::consts::PI).cos() + 1.) / 2.;
        left += e * ((px - x) / ICON).clamp(0., 1.);
        all += e;
        e
    }).collect();
    (grow, left, all - left)
}

impl Item {
    /// The picture of the program, or its first letter while there is none.
    fn face(&mut self, g: &Gfx, look: &Look) -> Result<()> {
        let (bmp, letter) = (self.bmp.clone(), self.pin.name.chars().next().unwrap_or('?').to_uppercase().to_string());
        self.pic.paint(g, PIC, PIC, |p| match &bmp {
            Some(b) => p.image(b, rect(2., 2., PIC - 4., PIC - 4.)),
            None => { p.fill(rect(4., 4., PIC - 8., PIC - 8.), 18., look.soft2); p.text(&letter, rect(0., 0., PIC, PIC), 36., true, look.fg, Align::Center) }
        })
    }
}

impl Bar {
    pub fn new(draw: HWND, input: HWND, replace: bool, msg_track: u32, msg_vol: u32) -> Result<Bar> {
        let g = Gfx::new()?;
        let (_target, root) = g.attach(draw)?;
        let cfg = config::load().unwrap_or_else(|| { let c = Config { pins: wins::windows_pins(), ..Default::default() }; config::save(&c); c });
        let mut b = Bar {
            g, draw, input, root, _target, stage: None, items: vec![], own: Owners::default(), cfg, look: Look::read(None), screen: RECT::default(), width: 0., lift: 0, deck: None, sheet: None, switch: None, gone: false, peek: false, middle: false, inside: false, replace: false, strip: None, full: false, away: false,
            px: None, drag: None, month: 0, hot: None, open: None, hook: None, sliding: None, load: Load::default(), usage: (0, 0), meters: Meters::new(input), side: Side::Load, using: vec![], told_of: vec![], net: sys::network(), vol: Volume::new(input, msg_vol).ok(), track: None, art: None,
            media: sys::media(input, msg_track), vol_until: None, level: Level::default(), talk: Talk::default(), start: Launcher::default(), ask: apps::start(input, crate::WM_NEWS), caret: None, back: 0, radios: Radios::default(), mood: None, paper: None, walls: wall::start(input, crate::WM_WALL), ai: Usage::default(), agents: Agents::new(input), bell: bell::start(input, crate::WM_BELL), beat: beat::start(input, crate::WM_BEAT), song: Song::default(), flow: flow::start(input, crate::WM_CAME), told: vec![], spots: Default::default(), sky: Sky::new(input), ai_ask: ai::start(input, crate::WM_AI), gpu_ask: gpu::start(), gpu: None, gear: gear::start(input, crate::WM_GEAR), quick: Quick::new(), air: radio::start(input, crate::WM_RADIO), icons: vec![], tray: None, keys: None, origin: (0, 0), pressed: None, clock: time_text(), ticks: 0, front: 0, moved: Instant::now(),
        };
        b.usage = b.load.read();
        sense::start(input, crate::WM_SENSE);
        tell::KEYS.store(b.cfg.tell_keys, std::sync::atomic::Ordering::Relaxed);
        tell::start(input, crate::WM_TELL);
        b.g.calm = b.calm();
        b.fit()?;
        if replace { b.set_replace(true)? }
        if tray::trial() { b.tray = Some(Tray::start(input)) }
        let _ = b.ask.send(Ask::Apps);
        b.wallpaper();
        let _ = b.ai_ask.try_send(());
        b.build()?;
        unsafe {
            let _ = ShowWindow(draw, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(input, SW_SHOWNOACTIVATE);
            SetTimer(Some(input), T_TICK, 1000, None);
        }
        if b.cfg.night { b.cfg.night = b.quick.night.set(Some(b.cfg.warmth)); }
        Ok(b)
    }
    fn calm(&self) -> bool {
        let mut on = windows::core::BOOL(1);
        unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
        self.cfg.calm || !on.as_bool()
    }

    /// Put both windows at the bottom of the main screen.
    fn fit(&mut self) -> Result<()> {
        unsafe {
            let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut i);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.g.scale = dx as f32 / 96.;
            #[cfg(feature = "stage")]
            { let (r, s) = crate::stage::screen(); (i.rcMonitor, i.rcWork, self.g.scale) = (r, r, s) }
            self.screen = i.rcMonitor;
            let bottom = if self.replace { i.rcMonitor.bottom } else { i.rcWork.bottom };
            let (w, h) = (i.rcMonitor.right - i.rcMonitor.left, (STRIP * self.g.scale) as i32);
            // One pixel short of the whole screen, or Windows might take the bar for a full-screen program.
            let top = i.rcMonitor.top + 1;
            self.lift = bottom - top - h;
            self.width = w as f32 / self.g.scale;
            self.origin = (i.rcMonitor.left, bottom - h);
            for x in [self.draw, self.input] { SetWindowPos(x, Some(HWND_TOPMOST), i.rcMonitor.left, top, w, bottom - top, SWP_NOACTIVATE)? }
            self.flow.send(flow::Ask::Screen(i.rcMonitor, self.draw.0 as isize, self.g.scale));
            self.root.SetOffset(Vector3 { X: 0., Y: self.lift as f32, Z: 0. })?;
            self.root.SetScale(Vector3 { X: self.g.scale, Y: self.g.scale, Z: 1. })
        }
    }
    fn set_replace(&mut self, on: bool) -> Result<()> {
        if crate::STAGE { return self.fit() }
        self.strip = None;
        self.tray = None;
        self.keys = None;
        self.icons.clear();
        // Without a guard, or without a note of how it was, the taskbar stays where it is.
        self.replace = on && taskbar::guarded() && taskbar::hide();
        if self.replace { self.reserve(); self.tray_when_ready(); self.listen_keys() } else if on || taskbar::left_hidden() { taskbar::restore(); }
        self.fit()
    }

    fn listen_keys(&mut self) {
        self.keys = None;
        self.loud();
        if self.replace { self.keys = Keys::start(self.input, self.cfg.win_key, self.cfg.alt_tab, self.cfg.volume_keys, self.cfg.own_files) }
    }
    /// Without anything that can be turned up, the keys stay with Windows.
    fn loud(&self) { keys::LOUD.store(self.replace && self.cfg.volume_keys && self.vol.as_ref().is_some_and(|v| v.get().is_some()), std::sync::atomic::Ordering::Relaxed) }
    /// The icons of programs come to the bar as soon as Explorer is done with its own taskbar. That matters only right after signing in.
    fn tray_when_ready(&mut self) { if self.tray.is_none() && (taskbar::complete() || self.ticks > 8) { self.tray = Some(Tray::start(self.input)) } }

    /// It was chosen that the bar is the taskbar from now on, or that it no longer is.
    pub fn keep(&mut self, on: bool) -> Result<()> {
        let was = boot::on();
        self.cfg.replace = on;
        // What stands in for the taskbar has to be there again after a restart. Whoever had it start with Windows before keeps that.
        let small = if on {
            if !was { self.cfg.boot_along = boot::set(true) }
            if was || self.cfg.boot_along { "Also after a restart" } else { "Until the next restart" }
        } else {
            if std::mem::take(&mut self.cfg.boot_along) { boot::set(false); }
            ""
        };
        config::save(&self.cfg);
        self.speak(tell::Msg::new(tell::Kind::Word, tell::Mark::Icon('\u{E90E}'), tell::Hue::Accent, if on { "This is your taskbar now" } else { "The Windows taskbar is back" }, small, 6000))
    }

    /// Keep maximised windows above the bar, unless it makes room for them itself.
    fn reserve(&mut self) {
        self.strip = None;
        if self.replace && self.cfg.keep_space && self.cfg.hide == Hide::Never { self.strip = Some(Strip::new(self.input, self.screen, ((BAR + MARGIN + 6.) * self.g.scale) as i32)) }
    }
    pub fn height(&self) -> f32 { STRIP + self.lift as f32 / self.g.scale }

    /// Everything that is drawn, from scratch: at the start, and when the theme or the scale changes.
    fn build(&mut self) -> Result<()> {
        self.close_preview();
        self.switch_end(false)?;
        self.root.Children()?.RemoveAll()?;
        #[cfg(feature = "stage")]
        crate::stage::paper(&self.g, &self.root, self.lift as f32)?;
        let deck = self.g.c.CreateContainerVisual()?;
        self.root.Children()?.InsertAtTop(&deck)?;
        let perch = self.g.c.CreateContainerVisual()?;
        self.root.Children()?.InsertAtTop(&perch)?;
        let k = self.look.skin;
        let mut isl = vec![];
        for n in 0..5 {
            let i = Island { glass: Glass::new(&self.g, 20., &k)?, face: Layer::new(&self.g)?, panel: Layer::new(&self.g)?, w: BAR, hits: vec![] };
            for v in [&i.face.v, &i.panel.v] {
                // Both stand on the bottom edge, in the middle, whatever size the glass has at the moment.
                v.SetAnchorPoint(Vector2 { X: 0.5, Y: 1. })?;
                v.SetRelativeOffsetAdjustment(Vector3 { X: 0.5, Y: 1., Z: 0. })?;
                i.glass.content.Children()?.InsertAtTop(v)?;
            }
            i.panel.v.SetOpacity(0.)?;
            if n == PILL { &perch } else { &deck }.Children()?.InsertAtTop(&i.glass.root)?;
            isl.push(i);
        }
        let wave = self.g.wave(self.look.accent)?;
        self.song = Song { deaf: self.song.deaf, colour: self.song.colour, ..Song::default() };
        isl[PILL].face.v.Children()?.InsertAtTop(&wave)?;
        let badge = Layer::new(&self.g)?;
        badge.v.SetOffset(Vector3 { X: 12., Y: 11., Z: 0. })?;
        badge.v.SetCenterPoint(Vector3 { X: 17., Y: 17., Z: 0. })?;
        isl[PILL].face.v.Children()?.InsertAtTop(&badge.v)?;
        self.talk.badge = Some(badge);
        self.agents.marks = (0..MARKS).map(|_| Layer::new(&self.g)).collect::<Result<_>>()?;
        self.agents.drawn.clear();
        for m in &self.agents.marks { m.v.SetCenterPoint(Vector3 { X: 8., Y: 8., Z: 0. })?; m.v.SetIsVisible(false)?; isl[STATS].face.v.Children()?.InsertAtTop(&m.v)? }
        let caret = self.g.caret(self.look.accent)?;
        isl[START].panel.v.Children()?.InsertAtTop(&caret)?;
        self.caret = Some(caret);
        let row = self.g.c.CreateContainerVisual()?;
        deck.Children()?.InsertAtTop(&row)?;
        self.deck = Some((deck, perch));
        self.deck_move(Go::Jump)?;
        let p = Preview { glass: Glass::new(&self.g, 18., &Skin { tint: self.look.open, ..k })?, layer: Layer::new(&self.g)?, item: None, at: Rect::default(), cards: vec![], hits: vec![], thumbs: vec![] };
        p.glass.content.Children()?.InsertAtTop(&p.layer.v)?;
        p.glass.root.SetOpacity(0.)?;
        self.root.Children()?.InsertAtTop(&p.glass.root)?;
        let s = (Glass::new(&self.g, 22., &Skin { tint: self.look.open, ..k })?, Layer::new(&self.g)?);
        s.0.content.Children()?.InsertAtTop(&s.1.v)?;
        s.0.root.SetOpacity(0.)?;
        self.root.Children()?.InsertAtTop(&s.0.root)?;
        self.sheet = Some(s);
        self.stage = Some((isl, row, p, wave));
        #[cfg(feature = "stage")]
        crate::stage::pointer(&self.g, &self.root)?;
        self.items.clear();
        let open = self.open.take();
        self.windows(true)?;
        for i in [START, PILL, STATS, TRAY] { self.face(i)? }
        self.marks()?;
        self.layout(Go::Jump)?;
        if let Some(i) = open {
            let (page, top) = (self.quick.page, self.quick.top);
            self.toggle(i)?;
            if i == TRAY && page != Page::Main { self.page(page)?; self.quick.top = top; self.panel(TRAY)? }
        }
        Ok(())
    }

    // ---------- programs ----------

    /// Match open windows with the icons on the bar.
    pub fn windows(&mut self, force: bool) -> Result<()> {
        // Nothing moves under a hand that holds an icon.
        if self.drag.is_some_and(|d| d.on) && !force { return Ok(()) }
        let all = wins::list(&mut self.own);
        let known: Vec<isize> = self.items.iter().flat_map(|i| &i.wins).map(|w| w.h.0 as isize).collect();
        let fresh = all.iter().map(|w| w.h).find(|h| !known.contains(&(h.0 as isize)));
        let mut pins: Vec<(Pin, bool)> = self.cfg.pins.iter().map(|p| (p.clone(), true)).collect();
        // Programs without a pin keep the order in which they came.
        for i in self.items.iter().filter(|i| !i.pinned) { if all.iter().any(|w| wins::belongs(&i.pin, w)) && !pins.iter().any(|p| p.0 == i.pin) { pins.push((i.pin.clone(), false)) } }
        for w in all.iter().rev() { if !pins.iter().any(|p| wins::belongs(&p.0, w)) { pins.push((wins::describe(w), false)) } }
        order::arrange(&mut pins, &self.cfg.order, |p| &p.0.open);
        let changed = force || pins.len() != self.items.len() || pins.iter().zip(&self.items).any(|(a, b)| a.0 != b.pin || a.1 != b.pinned);
        let row = self.stage.as_ref().unwrap().1.clone();
        if changed {
            self.close_preview();
            let mut old = std::mem::take(&mut self.items);
            for (pin, pinned) in pins {
                if let Some(i) = old.iter().position(|o| o.pin == pin) { let mut o = old.remove(i); o.pinned = pinned; self.items.push(o); continue }
                let bmp = wins::icon(&pin, 256).and_then(|(px, w, h)| self.g.bitmap(&px, w, h).ok());
                let mut it = Item { ring: None, pin, pinned, wins: vec![], alert: false, bmp, seat: self.g.c.CreateContainerVisual()?, pic: Layer::new(&self.g)?, dot: Layer::new(&self.g)?, drawn: (99, false), new: true };
                it.face(&self.g, &self.look)?;
                it.pic.v.SetOffset(Vector3::default())?;
                it.pic.v.SetAnchorPoint(Vector2 { X: 0.5, Y: 1. })?;
                it.seat.Children()?.InsertAtTop(&it.pic.v)?;
                it.dot.v.SetAnchorPoint(Vector2 { X: 0.5, Y: 0. })?;
                row.Children()?.InsertAtTop(&it.seat)?;
                row.Children()?.InsertAtTop(&it.dot.v)?;
                self.items.push(it);
            }
            for o in old { row.Children()?.Remove(&o.seat)?; row.Children()?.Remove(&o.dot.v)?; }
        }
        let mut left = all;
        for it in &mut self.items { let (mine, rest) = left.into_iter().partition(|w| wins::belongs(&it.pin, w)); it.wins = mine; left = rest; }
        self.stand();
        let front = unsafe { GetForegroundWindow() }.0 as isize;
        // While our own menu is up, the window before it still counts as the one in front.
        if front != self.input.0 as isize { self.front = front }
        self.dots()?;
        if changed { self.layout(Go::Spring)? }
        // What was opened from here comes to the front, as a rule by itself. Whoever has gone on to something else is not disturbed.
        if let Some((h, then)) = fresh.and_then(|h| Some((h, crate::open::arrived()?))) {
            let now = unsafe { GetForegroundWindow() };
            if now != h && (now.0 as isize == then || now == self.input || now.is_invalid()) { wins::focus(h) }
        }
        self.settle()
    }
    /// Right after signing in, Windows does not know every picture yet.
    fn late_icons(&mut self) -> Result<()> {
        for it in self.items.iter_mut().filter(|i| i.bmp.is_none()) {
            it.bmp = wins::icon(&it.pin, 256).and_then(|(px, w, h)| self.g.bitmap(&px, w, h).ok());
            if it.bmp.is_some() { it.face(&self.g, &self.look)? }
        }
        Ok(())
    }
    fn active(&self, i: usize) -> Option<HWND> { self.items[i].wins.iter().map(|w| w.h).find(|h| h.0 as isize == self.front && !unsafe { IsIconic(*h) }.as_bool()) }
    fn dots(&mut self) -> Result<()> {
        for i in 0..self.items.len() {
            let act = self.active(i).is_some();
            let (look, it) = (self.look, &mut self.items[i]);
            if act || it.wins.is_empty() { it.alert = false }
            let s = (if act { 9 } else { it.wins.len().min(3) as u8 }, it.alert);
            if s == it.drawn { continue }
            it.drawn = s;
            it.dot.paint(&self.g, 24., 4., |p| match s {
                (_, true) => p.fill(rect(7., 0., 10., 4.), 2., look.amber),
                (9, _) => p.fill(rect(5., 0., 14., 4.), 2., look.accent),
                (n, _) => for k in 0..n { p.fill(rect(12. - n as f32 * 3. + k as f32 * 6. + 1., 0., 4., 4.), 2., look.fg) },
            })?;
        }
        Ok(())
    }

    // ---------- where things are ----------

    fn shown(&self, i: usize) -> bool { !(i == STATS && self.on_bar().is_empty() && self.ai_width() == 0. || i == APPS && self.items.is_empty()) }
    fn size(&self, i: usize) -> (f32, f32) {
        match (self.open == Some(i), i) {
            (true, STATS) => (320., if self.side == Side::Load { busy::HEIGHT } else { self.ai_height() }),
            (true, START) => START_OPEN,
            (true, PILL) => (PILL_OPEN.0, self.cal_top() + cal::HEIGHT + 16.),
            (true, TRAY) => (TRAY_OPEN.0, self.tray_height()),
            (_, APPS) => (PAD * 2. + self.items.len() as f32 * (ICON + IGAP) - IGAP, BAR),
            _ => (self.stage.as_ref().unwrap().0[i].w, BAR),
        }
    }
    /// The place of every island while nothing is magnified.
    pub fn rest(&self) -> Vec<Rect> {
        let on: Vec<bool> = (0..5).map(|i| self.shown(i)).collect();
        let total: f32 = (0..5).filter(|i| on[*i]).map(|i| self.size(i).0 + GAP).sum::<f32>() - GAP;
        let mut x = ((self.width - total) / 2.).round().max(8.);
        (0..5).map(|i| {
            if !on[i] { return rect(x, STRIP, 0., 0.) }
            let (w, h) = self.size(i);
            let r = rect(x, STRIP - MARGIN - h, w, h);
            x += w + GAP;
            r
        }).collect()
    }
    pub fn layout(&mut self, go: Go) -> Result<()> {
        let mut at = self.rest();
        let first = at[APPS].x + PAD;
        let (grow, left, right) = match self.px { Some(px) => swell(px, first, self.items.len(), self.cfg.magnify.clamp(0., 1.)), None => (vec![0.; self.items.len()], 0., 0.) };
        for (i, r) in at.iter_mut().enumerate() {
            if i < APPS { r.x -= left } else if i > APPS { r.x += right } else { r.x -= left; r.w += left + right }
        }
        if self.middle { at[PILL].x = ((self.width - at[PILL].w) / 2.).round() }
        let isl = &mut self.stage.as_mut().unwrap().0;
        for (i, r) in at.iter().enumerate() {
            isl[i].glass.root.SetIsVisible(r.w > 0.)?;
            isl[i].glass.place(&self.g, *r, go)?;
        }
        let mut x = first - left;
        let floor = STRIP - MARGIN - FOOT;
        let held = self.drag.filter(|d| d.on);
        for (k, (it, e)) in self.items.iter_mut().zip(grow).enumerate() {
            let s = ICON + e;
            if let Some(d) = held.filter(|d| d.i == k) {
                // The one in the hand is a little larger, and goes where the pointer goes.
                let t = ICON * 1.2;
                self.g.v3(&it.seat.cast()?, "Offset", d.x, floor - 7., 0., Go::Jump)?;
                self.g.v3(&it.seat.cast()?, "Scale", t / PIC, t / PIC, 1., Go::Follow)?;
                self.g.v3(&it.dot.v.cast()?, "Offset", d.x, floor + 3., 0., Go::Jump)?;
                x += s + IGAP;
                continue;
            }
            let how = if std::mem::take(&mut it.new) { Go::Jump } else { go };
            self.g.v3(&it.seat.cast()?, "Offset", x + s / 2., floor, 0., how)?;
            self.g.v3(&it.seat.cast()?, "Scale", s / PIC, s / PIC, 1., how)?;
            self.g.v3(&it.dot.v.cast()?, "Offset", x + s / 2., floor + 3., 0., how)?;
            x += s + IGAP;
        }
        let (t, s) = (at[TRAY], self.g.scale);
        let two = |a: f32, b: f32| (a as i32 as u32 & 0xFFFF) as u64 | ((b as i32 as u32 & 0xFFFF) as u64) << 16;
        tray::PLACE.store(two(self.origin.0 as f32 + t.x * s, self.origin.1 as f32 + t.y * s) | two(t.w * s, t.h * s) << 32, std::sync::atomic::Ordering::Relaxed);
        self.region()
    }
    /// Only what is drawn takes the pointer; clicks beside it go to the windows below.
    pub fn region(&self) -> Result<()> {
        let (isl, _, p, _) = self.stage.as_ref().unwrap();
        let mut all: Vec<Rect> = if self.px.is_some() {
            let r = self.rest();
            let room = ICON * self.cfg.magnify * 3.;
            // One area while icons grow, or it would have to be cut anew with every move of the mouse.
            let (a, b) = (r[0].x - room, r[TRAY].right() + room);
            vec![rect(a, STRIP - MARGIN - BAR, b - a, BAR + MARGIN), rect(r[APPS].x - room, STRIP - MARGIN - BAR - 18., r[APPS].w + room * 2., 18.)]
        } else { vec![] };
        // Of a bar that has left, a thread along the edge remains, to call it back.
        if self.gone {
            all = vec![rect(0., STRIP - 2., self.width, 2.)];
            if self.peek { let r = isl[PILL].glass.at(); all.push(rect(r.x, r.y, r.w, STRIP - r.y)) }
        }
        else { all.extend(isl.iter().map(|i| i.glass.at()).filter(|r| r.w > 0.).map(|r| rect(r.x, r.y, r.w, STRIP - r.y))) }
        if let Some(w) = self.switch.as_ref().filter(|w| w.shown) { all.push(w.at) }
        // The way from the icon up to its preview belongs to both.
        if p.item.is_some() { all.push(rect(p.at.x, p.at.y, p.at.w, STRIP - MARGIN - BAR - p.at.y + 4.)) }
        unsafe {
            let rgn = CreateRectRgn(0, 0, 0, 0);
            for r in all {
                let s = self.g.scale;
                let q = CreateRectRgn((r.x * s) as i32, (r.y * s) as i32 + self.lift, (r.right() * s).ceil() as i32, (r.bottom() * s).ceil() as i32 + self.lift);
                CombineRgn(Some(rgn), Some(rgn), Some(q), RGN_OR);
                let _ = DeleteObject(q.into());
            }
            SetWindowRgn(self.input, Some(rgn), false);
        }
        Ok(())
    }

    // ---------- what is on the glass ----------

    fn hot(&self, a: Act) -> bool { self.hot == Some(a) }
    /// What matters most right now: an icon (`None` leaves room for the wave), words, and a bar from 0 to 1.
    fn headline(&self) -> (Option<char>, String, Option<f32>) {
        if let (Some(u), Some((v, m))) = (self.vol_until, self.vol.as_ref().and_then(|v| v.get())) {
            if u > Instant::now() && !self.level.light { return (Some(if m || v == 0 { '\u{E74F}' } else { ['\u{E993}', '\u{E994}', '\u{E995}'][(v as usize - 1) / 34] }), if m { "Muted".into() } else { v.to_string() }, Some(if m { 0. } else { v as f32 / 100. })) }
        }
        if let Some(b) = self.quick.bright.filter(|_| self.level.light && self.vol_until.is_some_and(|u| u > Instant::now())) { return (Some('\u{E706}'), b.to_string(), Some(b as f32 / 100.)) }
        if let Some(t) = self.track.as_ref().filter(|t| t.playing) { return (None, t.title.clone(), None) }
        // The date stands under the clock, so here there is room for the weather.
        (Some('\u{E787}'), self.sky_words().unwrap_or_else(long_date), None)
    }
    /// Is the song what the pill shows, and may it move with it?
    fn sings(&self) -> bool { self.cfg.music_moves && self.message().map_or_else(|| self.headline().0.is_none(), |m| m.mark == Mark::Cover) }
    /// The colour of the closed pill.
    fn pill_tint(&self) -> Rgba { match self.song.colour.filter(|_| self.sings()) { Some((_, t)) => t, None => self.look.skin.tint } }
    pub fn face(&mut self, i: usize) -> Result<()> {
        let l = self.look;
        let hov = match i { START => self.hot(Act::Start), PILL => self.hot(Act::Pill), STATS => false, _ => self.hot(Act::Tray) };
        let back = |p: &Paint, w: f32| if hov { p.fill(rect(5., 5., w - 10., BAR - 10.), 15., l.soft) };
        let news = self.headline();
        let vol = self.vol.as_ref().and_then(|v| v.get());
        let ai = if self.cfg.show_ai { self.ai.clone() } else { Usage::default() };
        let (ai_w, marks, hot) = (self.ai_width(), self.marks_width(), self.hot);
        let (meters, card, speed) = (self.on_bar(), self.gpu.unwrap_or(0), self.meters.said.clone());
        let (mic, cam) = (self.senses().iter().any(|u| u.mic), self.senses().iter().any(|u| u.cam));
        let (g, usage, net, clock) = (&self.g, self.usage, self.net, self.clock.clone());
        let (sings, art) = (self.sings(), self.art.as_ref().map(|a| a.1.clone()));
        let (said, alone, wide) = (self.message().cloned(), self.gone, (self.width * 0.2).clamp(340., 420.));
        let (isl, _, _, wave) = self.stage.as_mut().unwrap();
        let me = &mut isl[i];
        let was = me.w;
        match i {
            START => me.face.paint(g, BAR, BAR, |p| {
                back(p, BAR);
                for (x, y, c) in [(18., 18., l.fg), (29.5, 18., l.fg), (18., 29.5, l.fg), (29.5, 29.5, l.accent)] { p.fill(rect(x, y, 8.5, 8.5), 2.8, c) }
            })?,
            PILL => {
                let (icon, text, bar) = news;
                let how = (said.as_ref().map_or(icon.is_none(), |m| m.mark == Mark::Cover), sings && !self.song.deaf);
                if self.song.swings != Some(how) { self.song.swings = Some(how); g.swing(wave, how.0, how.1)? }
                let badge = self.talk.badge.as_mut().unwrap();
                badge.v.SetIsVisible(said.is_some())?;
                if let Some(m) = said {
                    let (x, (fill, ink)) = (if how.0 { 96. } else { 56. }, m.hue.colours(&l));
                    wave.SetOffset(Vector3 { X: 56., Y: (BAR - 24.) / 2., Z: 0. })?;
                    let need = (x + g.measure(&m.line, 14., true).max(g.measure(&m.small, 12., false)) + 20.).clamp(120., wide);
                    // Beside the others it does not get smaller for a moment, or they would all move to and fro.
                    me.w = if alone { need } else { need.max(self.talk.room) }.ceil();
                    let w = me.w;
                    me.face.paint(g, w, BAR, |p| {
                        back(p, w);
                        let (tw, one) = (w - x - 14., m.small.is_empty());
                        p.text(&m.line, rect(x, if one { 0. } else { 9. }, tw, if one { BAR } else { 20. }), 14., true, l.fg, Align::Left);
                        p.text(&m.small, rect(x, 28., tw, 18.), 12., false, if matches!(m.hue, Hue::Green | Hue::Amber) { fill } else { l.dim }, Align::Left)
                    })?;
                    let all = rect(0., 0., 34., 34.);
                    badge.paint(g, 34., 34., |p| match (&m.mark, &art) {
                        (Mark::Cover, Some(b)) => p.cover(b, all, 10.),
                        (Mark::Cover, None) => { p.fill(all, 10., l.soft2); p.icon('\u{E8D6}', all, 16., l.accent) }
                        (Mark::Icon(c), _) => { p.fill(all, 17., fill); p.icon(*c, all, 17., ink) }
                        (Mark::Key(s), _) => { p.fill(all, 10., fill); p.text(s, all, 18., true, ink, Align::Center) }
                    })?;
                } else {
                let art = art.filter(|_| sings);
                let tw = g.measure(&text, 14., true);
                let from = if art.is_some() { 56. } else { 18. };
                wave.SetOffset(Vector3 { X: from, Y: (BAR - 24.) / 2., Z: 0. })?;
                let x = if icon.is_some() { 44. } else { from + 40. };
                me.w = if bar.is_some() { 220. } else { (x + tw + 18.).clamp(110., 340.).ceil() };
                let w = me.w;
                self.talk.room = w;
                me.face.paint(g, w, BAR, |p| {
                    back(p, w);
                    if let Some(b) = art.as_ref().filter(|_| icon.is_none()) { p.cover(b, rect(12., 11., 34., 34.), 10.) }
                    if let Some(c) = icon { p.icon(c, rect(14., 0., 24., BAR), 17., l.fg) }
                    match bar {
                        Some(v) => {
                            p.fill(rect(x, BAR / 2. - 3., 110., 6.), 3., l.soft2);
                            if v > 0. { p.fill(rect(x, BAR / 2. - 3., 110. * v, 6.), 3., l.accent) }
                            p.text(&text, rect(x + 112., 0., w - x - 126., BAR), 13., true, l.fg, Align::Right)
                        }
                        None => p.text(&text, rect(x, 0., w - x - 14., BAR), 14., true, l.fg, Align::Left),
                    }
                })?;
                }
            }
            STATS => {
                let end = meters.last().map_or(14., |m| m.1 + m.2);
                me.w = end + 2. + ai_w;
                let w = me.w;
                // Each part leads somewhere else, so only the one under the pointer lights up.
                let lit = |p: &Paint, a: Act, x: f32, w: f32| if hot == Some(a) { p.fill(rect(x - 8., 5., w, BAR - 10.), 14., l.soft) };
                me.face.paint(g, w, BAR, |p| {
                    for (m, x, wide) in meters {
                        lit(p, Act::Load(m), x, wide - 2.);
                        let (name, v) = match m { Meter::Cpu => ("CPU", usage.0), Meter::Ram => ("RAM", usage.1), Meter::Gpu => ("GPU", card), Meter::Net => {
                            let (down, up) = speed.clone().unwrap_or(("–".into(), "–".into()));
                            for (sign, v, y, first) in [('\u{E74B}', down, 11., true), ('\u{E74A}', up, 27., false)] {
                                p.icon(sign, rect(x - 2., y, 16., 17.), 9., if v.starts_with("0 ") || v == "–" { l.dim } else { l.accent });
                                p.text(&v, rect(x + 17., y, 70., 17.), if first { 12. } else { 11. }, first, if first { l.fg } else { l.dim }, Align::Left);
                            }
                            continue
                        } };
                        p.ring(x + 13., BAR / 2., 11., 3.5, v as f32 / 100., l.soft2, if v >= 90 { l.amber } else { l.accent });
                        p.text(&format!("{v}%"), rect(x + 32., 11., 40., 18.), 12., true, l.fg, Align::Left);
                        p.text(name, rect(x + 32., 27., 40., 16.), 11., false, l.dim, Align::Left);
                    }
                    if ai_w > 0. { lit(p, Act::Ai, end, ai_w + 2.) }
                    if ai_w > marks {
                        let x = end;
                        // A limit is shown as a part of it; where only tokens are known, their number.
                        let words = match (ai.most(), ai.tokens) { (Some(v), _) => { p.ring(x + 13., BAR / 2., 11., 3.5, v / 100., l.soft2, if v >= 90. { l.amber } else { l.accent }); format!("{v:.0}%") }
                            (None, t) => { p.icon('\u{E99A}', rect(x, 0., 26., BAR), 19., l.accent); ai::short(t.unwrap_or_default().0) } };
                        p.text(&words, rect(x + 32., 11., 46., 18.), 12., true, l.fg, Align::Left);
                        p.text("AI", rect(x + 32., 27., 40., 16.), 11., false, l.dim, Align::Left);
                    }
                })?;
                for (k, m) in self.agents.marks.iter().enumerate() { m.v.SetOffset(Vector3 { X: w - marks - 2. + k as f32 * 22., Y: (BAR - 16.) / 2., Z: 0. })? }
            }
            _ => {
                let mut icons = vec![];
                if cam { icons.push(('\u{E722}', sense::colour(&l, true))) }
                if mic { icons.push(('\u{E720}', sense::colour(&l, false))) }
                icons.push((match net { Net::Wifi => '\u{E701}', Net::Cable => '\u{E839}', Net::None => '\u{F384}' }, l.fg));
                if let Some((v, m)) = vol { icons.push((if m || v == 0 { '\u{E74F}' } else if v < 34 { '\u{E993}' } else if v < 67 { '\u{E994}' } else { '\u{E995}' }, l.fg)) }
                if let Some((b, c)) = sys::battery() { icons.push((char::from_u32(if c { 0xEBAB } else { 0xEBA0 } + (b as u32 / 10).min(10)).unwrap_or('\u{EBAA}'), l.fg)) }
                let day = date_text();
                let tw = g.measure(&clock, 14., true).max(g.measure(&day, 11., false));
                let x = 14. + icons.len() as f32 * 28.;
                me.w = (x + 6. + tw + 18.).ceil();
                let w = me.w;
                me.face.paint(g, w, BAR, |p| {
                    back(p, w);
                    for (i, (c, colour)) in icons.iter().enumerate() { p.icon(*c, rect(14. + i as f32 * 28., 0., 24., BAR), 17., *colour) }
                    p.text(&clock, rect(x + 6., 10., tw, 19.), 14., true, l.fg, Align::Left);
                    p.text(&day, rect(x + 6., 28., tw, 16.), 11., false, l.dim, Align::Left)
                })?;
            }
        }
        if (me.w - was).abs() > 0.5 && self.open != Some(i) { self.layout(Go::Spring)? }
        if i == PILL { self.tone()? }
        Ok(())
    }
    pub fn panel(&mut self, i: usize) -> Result<()> {
        if i == START { return self.launcher() }
        if i == STATS { return if self.side == Side::Load { self.load_panel() } else { self.ai_panel() } }
        if i == TRAY && self.quick.page != Page::Main { return self.quick_panel() }
        for c in &mut self.icons { if c.bmp.is_none() { if let Some((px, w, h)) = &c.px { c.bmp = self.g.bitmap(px, *w, *h).ok() } } }
        let icons = self.shown_icons();
        let (l, hot) = (self.look, self.hot);
        let month = self.month;
        let (top, sky, place, fahrenheit) = (self.cal_top(), self.cfg.show_weather, self.place(), self.cfg.fahrenheit);
        let state = &self.sky;
        let (w, h) = if i == PILL { (PILL_OPEN.0, self.cal_top() + cal::HEIGHT + 16.) } else { (TRAY_OPEN.0, self.tray_height()) };
        let list = &self.icons;
        let radios = self.radios;
        let (night, dark, bells) = (self.cfg.night, self.quick.dark, self.quick.waiting());
        let using = self.senses().to_vec();
        let mut hits: Vec<(Rect, Act)> = vec![];
        let track = self.track.clone();
        let art = self.art.as_ref().map(|a| a.1.clone());
        let shop = self.cfg.music_name.clone();
        let vol = self.vol.as_ref().and_then(|v| v.get());
        let bat = sys::battery();
        let me = &mut self.stage.as_mut().unwrap().0[i];
        me.panel.paint(&self.g, w, h, |p| {
            let cell = |r: Rect, a: Act, rad: f32, base: Rgba, hits: &mut Vec<(Rect, Act)>| { p.fill(r, rad, if hot == Some(a) { l.soft2 } else { base }); hits.push((r, a)) };
            let none = (0, 0, 0, 0.);
            if i == PILL {
                p.fill(rect(16., 16., w - 32., 90.), 16., l.soft);
                let sq = rect(28., 32., 56., 56.);
                match &art {
                    Some(b) => p.cover(b, sq, 13.),
                    None => { p.fill(sq, 13., l.accent); p.icon('\u{E8D6}', sq, 22., l.on_accent) }
                }
                let (t, a) = track.as_ref().map(|t| (t.title.as_str(), t.artist.as_str())).unwrap_or(("Nothing playing", "Open a player"));
                let room = if track.is_some() { w - 32. - 80. - 130. } else { 126. };
                p.text(t, rect(96., if track.is_some() { 32. } else { 40. }, room, 22.), 14., true, l.fg, Align::Left);
                p.text(a, rect(96., if track.is_some() { 53. } else { 61. }, room, 20.), 12., false, l.dim, Align::Left);
                if let Some(t) = &track {
                    for (k, (c, a)) in [('\u{E892}', Act::Prev), (if t.playing { '\u{E769}' } else { '\u{E768}' }, Act::Play), ('\u{E893}', Act::Next)].into_iter().enumerate() {
                        let r = rect(w - 28. - 120. + k as f32 * 40., 33., 40., 40.);
                        cell(r, a, 12., none, &mut hits);
                        p.icon(c, r, 16., l.fg);
                    }
                    if let Some((now, end)) = t.time() {
                        let s = seek();
                        let fat = if hot == Some(Act::Seek) { 6. } else { 4. };
                        p.fill(rect(s.x, 85. - fat / 2., s.w, fat), fat / 2., l.soft2);
                        p.fill(rect(s.x, 85. - fat / 2., (s.w * (now / end) as f32).max(fat), fat), fat / 2., l.accent);
                        p.text(&mmss(now as u64), rect(s.right() + 6., 75., w - 28. - s.right() - 6., 20.), 11., false, l.dim, Align::Right);
                        hits.push((s, Act::Seek));
                    }
                } else {
                    let r = rect(w - 28. - 128., 42., 128., 38.);
                    cell(r, Act::Music, 12., l.soft2, &mut hits);
                    p.text(&shop, rect(r.x + 6., r.y, r.w - 12., r.h), 13., true, l.fg, Align::Center);
                }
                if sky { weather::draw(p, &l, w, state, &place, fahrenheit, hot, &mut hits) }
                if state.typing.is_some() { weather::draw_search(p, &self.g, &l, w, top, state, hot, &mut hits) } else { cal::draw(p, &l, w, top, month, hot, &mut hits) }
            } else {
                // A switch changes something at once; where there is more to it, its corner leads to a page.
                let tiles: [(char, &str, Act, Option<bool>, Option<Page>); 6] = [('\u{E701}', "Wi-Fi", Act::Radio(Kind::Wifi), radios.wifi, Some(Page::Wifi)), ('\u{E702}', "Bluetooth", Act::Radio(Kind::Blue), radios.blue, Some(Page::Blue)),
                    ('\u{E708}', "Night light", Act::Night, Some(night), Some(Page::Screen)), ('\u{E7F4}', "Display", Act::Go(Page::Screen), None, Some(Page::Screen)),
                    ('\u{E995}', "Sound", Act::Go(Page::Sound), None, Some(Page::Sound)), ('\u{E793}', "Dark mode", Act::Dark, Some(dark), None)];
                let tw = (w - 32. - 16.) / 3.;
                for (k, (c, name, act, on, page)) in tiles.into_iter().enumerate() {
                    let r = rect(16. + (k % 3) as f32 * (tw + 8.), 16. + (k / 3) as f32 * 72., tw, 64.);
                    let corner = rect(r.right() - 34., r.y + 2., 32., 32.);
                    let act = match (on, page) { (None, Some(p)) => Act::Go(p), _ => act };
                    let lit = on == Some(true);
                    p.fill(r, 14., if lit { l.accent } else if hot == Some(act) { l.soft2 } else { l.soft });
                    if lit && hot == Some(act) { p.fill(r, 14., (255, 255, 255, 0.16)) }
                    let (fg, dim) = if lit { (l.on_accent, l.on_accent) } else { (l.fg, l.dim) };
                    if let Some(g) = page {
                        if on.is_some() {
                            if hot == Some(Act::Go(g)) && k < 3 { p.fill(corner, 11., if lit { (0, 0, 0, 0.16) } else { l.soft2 }) }
                            hits.push((corner, Act::Go(g)));
                        }
                        p.icon('\u{E76C}', corner, 10., dim);
                    }
                    hits.push((r, act));
                    p.icon(c, rect(r.x + 8., r.y + 8., 24., 24.), 17., fg);
                    p.text(name, rect(r.x + 12., r.y + 36., tw - 16., 20.), 12., true, fg, Align::Left);
                }
                let y = 164.;
                p.fill(rect(16., y, w - 32., 52.), 16., l.soft);
                let (v, m) = vol.unwrap_or((0, true));
                let r = rect(20., y + 6., 40., 40.);
                cell(r, Act::Mute, 12., none, &mut hits);
                p.icon(if m || v == 0 { '\u{E74F}' } else { '\u{E995}' }, r, 17., l.fg);
                let s = slider();
                p.fill(rect(s.x, y + 23., s.w, 6.), 3., l.soft2);
                let k = s.w * v as f32 / 100.;
                p.fill(rect(s.x, y + 23., k, 6.), 3., if m { l.dim } else { l.accent });
                p.fill(rect(s.x + k - 8., y + 18., 16., 16.), 8., l.fg);
                hits.push((rect(s.x - 10., y, s.w + 20., 52.), Act::Volume));
                p.text(&v.to_string(), rect(w - 60., y, 32., 52.), 13., true, l.fg, Align::Right);
                if !icons.is_empty() {
                    p.fill(rect(16., 228., w - 32., icons.len().div_ceil(TRAY_COLS) as f32 * 44. + 8.), 16., l.soft);
                    for (k, i) in icons.iter().enumerate() {
                        let r = icon_at(k);
                        cell(r, Act::Icon(*i), 11., none, &mut hits);
                        let q = rect(r.x + 10., r.y + 10., 20., 20.);
                        match &list[*i].bmp { Some(b) => p.image(b, q), None => p.fill(q, 6., l.soft2) }
                    }
                }
                for (k, u) in using.iter().enumerate() {
                    let r = rect(16., h - 60. - (using.len() - k) as f32 * 44., w - 32., 40.);
                    cell(r, Act::Sense(k), 13., l.soft, &mut hits);
                    p.icon(u.sign(), rect(r.x + 8., r.y, 30., r.h), 16., sense::colour(&l, u.cam));
                    p.text(&format!("{}: {}", u.name, u.what()), rect(r.x + 44., r.y, r.w - 74., r.h), 12.5, true, l.fg, Align::Left);
                    p.icon('\u{E76C}', rect(r.right() - 28., r.y, 20., r.h), 10., l.dim);
                }
                let y = h - 56.;
                // The name of the icon under the pointer goes where the date is.
                let tip = match hot { Some(Act::Icon(i)) => list.get(i).map(|c| c.tip.replace(['\r', '\n'], " ")).filter(|t| !t.trim().is_empty()), _ => None };
                let note = tip.unwrap_or_else(|| match bat { Some((b, true)) => format!("Battery {b}%, charging"), Some((b, _)) => format!("Battery {b}%"), None => date_text() });
                p.text(&note, rect(22., y, 150., 40.), 13., false, l.dim, Align::Left);
                for (k, (c, a)) in [('\u{E9E9}', Act::Go(Page::More)), ('\u{EA8F}', Act::Go(Page::Bell)), ('\u{E713}', Act::Go(Page::Setup))].into_iter().enumerate() {
                    let r = rect(w - 16. - 136. + k as f32 * 48., y, 40., 40.);
                    cell(r, a, 12., l.soft, &mut hits);
                    p.icon(c, r, 16., l.fg);
                    // How many notifications wait there.
                    if k == 1 && bells > 0 { let t = if bells > 9 { "9+".into() } else { bells.to_string() }; let b = rect(r.right() - 15., r.y - 4., 20., 17.); p.fill(b, 8.5, l.accent); p.text(&t, b, 10., true, l.on_accent, Align::Center) }
                }
            }
        })?;
        me.hits = hits;
        Ok(())
    }
    /// Another month of the calendar.
    fn turn(&mut self, by: i32) -> Result<()> { self.month = (self.month + by).clamp(-1200, 1200); self.panel(PILL) }
    fn repaint(&mut self, a: Option<Act>) -> Result<()> {
        match a {
            None | Some(Act::App(_)) => Ok(()),
            Some(Act::Start) => self.face(START),
            Some(Act::Pill) => self.face(PILL),
            Some(Act::Load(_) | Act::Ai) if self.open != Some(STATS) => self.face(STATS),
            Some(Act::Tray) => self.face(TRAY),
            Some(Act::Pick(_) | Act::Close(_) | Act::Top(_)) => self.paint_preview(),
            Some(_) => match self.open { Some(i) => self.panel(i), None => Ok(()) },
        }
    }

    // ---------- panels ----------

    pub fn toggle(&mut self, i: usize) -> Result<()> {
        let was = self.open.take();
        self.close_preview();
        if was == Some(START) { self.start_closed() }
        if was == Some(PILL) { self.sky_stop() }
        if was == Some(TRAY) { self.stop_typing(); if self.quick.night.on() { config::save(&self.cfg) } }
        if i == PILL { self.month = 0 }
        if i == TRAY && was != Some(TRAY) { self.quick.page = Page::Main; self.quick.dark = gear::dark(); }
        if let Some(w) = was {
            let me = &self.stage.as_ref().unwrap().0[w];
            self.g.fade(&me.panel.v.cast()?, 0., 110, 0)?;
            self.g.fade(&me.face.v.cast()?, 1., 180, 120)?;
            me.glass.tint(&self.g, if w == PILL { self.pill_tint() } else { self.look.skin.tint }, false)?;
            self.face(w)?;
        }
        if was != Some(i) && i == TRAY { let _ = self.air.send(radio::Ask::Look); let _ = self.bell.send(bell::Ask::Look); }
        if was != Some(i) && i < 5 {
            self.open = Some(i);
            if i == START { self.start_opened() }
            self.panel(i)?;
            let me = &self.stage.as_ref().unwrap().0[i];
            self.g.fade(&me.face.v.cast()?, 0., 100, 0)?;
            self.g.fade(&me.panel.v.cast()?, 1., 200, 110)?;
            me.glass.tint(&self.g, self.look.open, false)?;
        }
        unsafe {
            // Nor does a real click, or the key, mean anything on the stage.
            if self.open.is_some() && self.hook.is_none() && !crate::STAGE {
                self.hook = SetWindowsHookExW(WH_MOUSE_LL, Some(crate::outside), None, 0).ok();
                let _ = RegisterHotKey(Some(self.input), HOTKEY_ESC, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
            } else if self.open.is_none() {
                if let Some(h) = self.hook.take() { let _ = UnhookWindowsHookEx(h); let _ = UnregisterHotKey(Some(self.input), HOTKEY_ESC); }
            }
        }
        self.sliding = None;
        self.listen()?;
        self.layout(Go::Spring)?;
        self.settle()
    }
    pub fn close_panel(&mut self) -> Result<()> { match self.open { Some(i) => self.toggle(i), None => Ok(()) } }

    // ---------- previews ----------

    fn show_preview(&mut self, i: usize) -> Result<()> {
        if self.open.is_some() || i >= self.items.len() { return Ok(()) }
        self.close_preview();
        for w in &mut self.items[i].wins { let mut b = [0u16; 256]; let n = unsafe { GetWindowTextW(w.h, &mut b) } as usize; if n > 0 { w.title = String::from_utf16_lossy(&b[..n]) } }
        let rest = self.rest();
        let cx = rest[APPS].x + PAD + i as f32 * (ICON + IGAP) + ICON / 2.;
        let it = &self.items[i];
        let most = ((self.width - 40.) / (CARD.0 + 8.)).max(1.) as usize;
        let n = it.wins.len().min(most);
        let (w, h) = if n == 0 { (self.g.measure(&it.pin.name, 13., true) + 28., 34.) } else { (n as f32 * (CARD.0 + 8.) + 8., CARD.1 + 16.) };
        let at = rect((cx - w / 2.).clamp(8., (self.width - w - 8.).max(8.)).round(), STRIP - MARGIN - BAR - ICON * self.cfg.magnify - 8. - h, w, h);
        let cards = it.wins.iter().take(n).enumerate().map(|(k, w)| (rect(8. + k as f32 * (CARD.0 + 8.), 8., CARD.0, CARD.1), w.h, w.title.clone())).collect();
        let p = &mut self.stage.as_mut().unwrap().2;
        p.item = Some(i);
        p.at = at;
        p.cards = cards;
        p.glass.radius(if n == 0 { 12. } else { 18. })?;
        p.glass.place(&self.g, rect(at.x, at.y + 10., at.w, at.h), Go::Jump)?;
        p.glass.place(&self.g, at, Go::Spring)?;
        self.g.fade(&p.glass.root.cast()?, 1., 140, 0)?;
        self.paint_preview()?;
        if n > 0 { unsafe { SetTimer(Some(self.input), T_THUMB, 130, None); } }
        self.region()
    }
    fn paint_preview(&mut self) -> Result<()> {
        let (l, hot) = (self.look, self.hot);
        let p = &mut self.stage.as_mut().unwrap().2;
        let Some(i) = p.item else { return Ok(()) };
        let Some(it) = self.items.get(i) else { return Ok(()) };
        let mut hits = vec![];
        let cards = &p.cards;
        p.layer.paint(&self.g, p.at.w, p.at.h, |q| {
            if cards.is_empty() { return q.text(&it.pin.name, rect(0., 0., p.at.w, p.at.h), 13., true, l.fg, Align::Center) }
            for (r, h, title) in cards {
                let id = h.0 as isize;
                let x = rect(r.right() - 32., r.y + 2., 30., 28.);
                let pin = rect(x.x - 30., x.y, 28., 28.);
                let up = wins::is_top(*h);
                q.fill(*r, 12., if [Act::Pick(id), Act::Close(id), Act::Top(id)].map(Some).contains(&hot) { l.soft2 } else { l.soft });
                if let Some(b) = &it.bmp { q.image(b, rect(r.x + 9., r.y + 8., 16., 16.)) }
                q.text(title, rect(r.x + 32., r.y, r.w - 98., 32.), 12., true, l.fg, Align::Left);
                if hot == Some(Act::Top(id)) { q.fill(pin, 9., l.soft2) }
                q.icon(if up { '\u{E842}' } else { '\u{E718}' }, pin, 12., if up { l.accent } else { l.dim });
                if hot == Some(Act::Close(id)) { q.fill(x, 9., (208, 58, 64, 1.)) }
                q.icon('\u{E711}', x, 11., if hot == Some(Act::Close(id)) { (255, 255, 255, 1.) } else { l.fg });
                let t = shot(r);
                q.fill(t, 6., (0, 0, 0, 0.22));
                // If Windows has no picture of a minimised window, its icon stays to be seen.
                if unsafe { IsIconic(*h) }.as_bool() { if let Some(b) = &it.bmp { q.image(b, rect(t.x + t.w / 2. - 24., t.y + t.h / 2. - 24., 48., 48.)) } }
                hits.push((x, Act::Close(id)));
                hits.push((pin, Act::Top(id)));
                hits.push((*r, Act::Pick(id)));
            }
        })?;
        p.hits = hits;
        Ok(())
    }
    /// The live pictures, which the window manager draws on top of the glass.
    fn thumbs(&mut self) {
        let p = &self.stage.as_ref().unwrap().2;
        if p.item.is_none() || !p.thumbs.is_empty() { return }
        let t = p.cards.iter().filter_map(|(r, h, _)| { let b = shot(r); self.thumb(*h, rect(p.at.x + b.x, p.at.y + b.y, b.w, b.h)) }).collect();
        self.stage.as_mut().unwrap().2.thumbs = t;
    }
    /// A live picture of a window, as large as fits there. Of a minimised one Windows keeps the last.
    pub fn thumb(&self, h: HWND, b: Rect) -> Option<isize> {
        let (s, up) = (self.g.scale, self.lift);
        unsafe {
            let t = DwmRegisterThumbnail(self.draw, h).ok()?;
            let mut z = DwmQueryThumbnailSourceSize(t).unwrap_or_default();
            // Minimised it is as small as its title, so what counts is how large it will be again.
            if IsIconic(h).as_bool() { if let Some((w, h)) = wins::size_again(h) { (z.cx, z.cy) = (w, h) } }
            let k = (b.w / z.cx.max(1) as f32).min(b.h / z.cy.max(1) as f32);
            let (w, h) = (z.cx as f32 * k, z.cy as f32 * k);
            let (x, y) = (b.x + (b.w - w) / 2., b.y + (b.h - h) / 2.);
            let _ = DwmUpdateThumbnailProperties(t, &DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: (x * s) as i32, top: (y * s) as i32 + up, right: ((x + w) * s) as i32, bottom: ((y + h) * s) as i32 + up }, opacity: 255, fVisible: true.into(), ..Default::default() });
            Some(t)
        }
    }
    pub fn previewing(&self) -> bool { self.stage.as_ref().is_some_and(|s| s.2.item.is_some()) }
    pub fn close_preview(&mut self) {
        let Some((_, _, p, _)) = self.stage.as_mut() else { return };
        for t in p.thumbs.drain(..) { unsafe { let _ = DwmUnregisterThumbnail(t); } }
        unsafe { let _ = KillTimer(Some(self.input), T_THUMB); }
        if p.item.take().is_some() {
            if let Ok(v) = p.glass.root.cast::<Visual>() { let _ = self.g.fade(&v, 0., 110, 0); }
            let _ = self.region();
            if self.cfg.hide != Hide::Never || self.full { unsafe { SetTimer(Some(self.input), T_AWAY, 350, None); } }
        }
    }

    // ---------- input ----------

    fn hit(&self, x: f32, y: f32) -> Option<Act> {
        if let Some(w) = self.switch.as_ref().filter(|w| w.shown && w.at.has(x, y)) { return w.cards.iter().position(|c| c.has(x - w.at.x, y - w.at.y)).map(Act::Card) }
        if self.gone && !self.peek { return None }
        let (isl, _, p, _) = self.stage.as_ref()?;
        if p.item.is_some() { if let Some(h) = p.hits.iter().find(|h| h.0.has(x - p.at.x, y - p.at.y)) { return Some(h.1) } }
        for (i, s) in isl.iter().enumerate() {
            if self.gone && i != PILL { continue }
            let r = s.glass.at();
            let top = if i == APPS && self.px.is_some() { r.y - 18. } else { r.y };
            // The space between an island and the edge of the screen belongs to the island.
            if r.w == 0. || !rect(r.x, top, r.w, STRIP - top).has(x, y) { continue }
            if self.open == Some(i) { return s.hits.iter().find(|h| h.0.has(x - r.x, y - r.y)).map(|h| h.1) }
            return match i {
                START => Some(Act::Start), PILL => Some(Act::Pill), STATS => {
                    let (all, ai) = (self.on_bar(), self.ai_width());
                    let m = all.iter().rev().find(|m| x - r.x >= m.1 - 8.).or(all.first()).filter(|_| ai == 0. || x <= r.right() - ai - 4.);
                    Some(m.map_or(Act::Ai, |m| Act::Load(m.0)))
                } TRAY => Some(Act::Tray),
                _ => { let k = ((x - self.rest()[APPS].x - PAD + IGAP / 2.) / (ICON + IGAP)).floor(); (k >= 0. && (k as usize) < self.items.len()).then_some(Act::App(k as usize)) }
            };
        }
        None
    }
    fn over_apps(&self, x: f32, y: f32) -> bool {
        let r = self.stage.as_ref().unwrap().0[APPS].glass.at();
        let top = if self.px.is_some() { r.y - 18. } else { r.y };
        r.w > 0. && rect(r.x, top, r.w, STRIP - top).has(x, y)
    }
    fn set_hot(&mut self, h: Option<Act>) -> Result<()> {
        if h == self.hot { return Ok(()) }
        let was = std::mem::replace(&mut self.hot, h);
        if let Some(Act::Item(i)) = h { self.start.sel = i }
        if let Some(Act::Card(i)) = h { self.switch_hover(i)? }
        self.repaint(was)?;
        self.repaint(h)?;
        let shown = self.stage.as_ref().unwrap().2.item;
        unsafe {
            let _ = KillTimer(Some(self.input), T_SHOW);
            match h {
                Some(Act::App(i)) => {
                    // Once one preview is up, the next ones follow the pointer without the wait.
                    if shown != Some(i) { SetTimer(Some(self.input), T_SHOW, if shown.is_some() { 60 } else { 380 }, None); }
                    let _ = KillTimer(Some(self.input), T_HIDE);
                }
                Some(Act::Pick(_) | Act::Close(_) | Act::Top(_)) => { let _ = KillTimer(Some(self.input), T_HIDE); }
                _ => if shown.is_some() { SetTimer(Some(self.input), T_HIDE, 260, None); }
            }
        }
        Ok(())
    }
    fn slide(&mut self, a: Act, x: f32) -> Result<()> {
        let r = self.stage.as_ref().unwrap().0[TRAY].glass.at();
        let s = slider();
        if a != Act::Volume { return self.quick_slide(a, (x - r.x - s.x) / s.w) }
        if let Some(v) = &self.vol { v.set((x - r.x - s.x) / s.w) }
        self.panel(TRAY)
    }
    pub fn act(&mut self, a: Act) -> Result<()> {
        match a {
            Act::Start => self.toggle(START)?,
            Act::Item(i) => self.run(i, false)?,
            Act::Icon(i) => self.tell(i, &tray::LEFT[1..]),
            Act::Card(i) => { if let Some(w) = &mut self.switch { w.sel = i } self.switch_end(true)? }
            Act::Seek | Act::Bright | Act::Warm => {}
            Act::Ai => { let _ = self.ai_ask.try_send(()); self.side = Side::Ai; self.toggle(STATS)? }
            Act::Load(m) => self.look_at(m)?,
            Act::Hog(i) => self.hog(i)?,
            Act::Sense(i) => self.sense(i)?,
            Act::Plan(p) => self.plan(p)?,
            Act::Later(off, by) => self.later(off, by)?,
            Act::Tasks => { self.close_panel()?; shell(w!("open"), "taskmgr.exe") }
            Act::Month(n) => self.turn(n)?,
            Act::Today => { let n = -self.month; self.turn(n)? }
            Act::Cal => {}
            Act::Go(p) => self.page(p)?,
            Act::Row(i) => self.quick_row(i)?,
            Act::Join => self.quick_join()?,
            Act::Night => { let on = !self.cfg.night; self.night(on)? }
            Act::Dark => { self.quick.dark = !self.quick.dark; gear::set_dark(self.quick.dark); self.panel(TRAY)? }
            Act::Music => {
                // Installed as an app it has a window of its own; otherwise it opens in the browser.
                let app = self.start.apps.iter().find(|a| a.name.eq_ignore_ascii_case(&self.cfg.music_name)).map(|a| a.open());
                self.close_panel()?;
                shell(w!("open"), app.as_deref().unwrap_or(&self.cfg.music_url))
            }
            Act::Radio(k) => {
                let now = if k == Kind::Wifi { &mut self.radios.wifi } else { &mut self.radios.blue };
                if let Some(on) = now {
                    // Shown at once; Windows' answer corrects it if it turns out otherwise.
                    *on = !*on;
                    let _ = self.air.send(radio::Ask::Set(k, *on));
                    self.panel(TRAY)?
                }
            }
            Act::WinStart => self.windows_start()?,
            Act::Lock => self.lock()?,
            Act::Power => self.power()?,
            Act::App(i) => {
                self.close_panel()?;
                self.close_preview();
                self.g.hop(&self.items[i].pic.v.cast()?)?;
                let it = &self.items[i];
                match (self.active(i), it.wins.first()) {
                    (Some(h), _) => self.put_away(h),
                    (None, Some(w)) => { let h = w.h; self.bring(h) }
                    (None, None) => self.launch(i),
                }
            }
            // While it speaks of an agent, a click goes to that one.
            Act::Pill => self.follow_message()?,
            Act::Tray => self.toggle(TRAY)?,
            Act::Play => { let _ = self.media.send(Do::Toggle); }
            Act::Next => { let _ = self.media.send(Do::Next); }
            Act::Prev => { let _ = self.media.send(Do::Prev); }
            Act::Mute => { if let Some(v) = &self.vol { v.mute() } self.panel(TRAY)? }
            Act::Volume => {}
            Act::Page(p) => { self.close_panel()?; shell(w!("open"), p) }
            Act::Agent(i) => if let Some(id) = self.agents.all.get(i).map(|a| a.id.clone()) { self.jump(&id)? },
            Act::Weather => self.sky_type()?,
            Act::City(i) => self.sky_pick(i)?,
            Act::Here => { self.cfg.weather_here = true; config::save(&self.cfg); self.sky_anew()? }
            Act::Drop(id) => self.drop_note(Some(id))?,
            Act::Clear => self.drop_note(None)?,
            Act::Pick(h) => { self.close_preview(); self.bring(HWND(h as _)) }
            Act::Close(h) => { self.close_preview(); wins::close(HWND(h as _)) }
            Act::Top(h) => { let h = HWND(h as _); if wins::keep_top(h, !wins::is_top(h)) { self.paint_preview()? } else { self.say('\u{E783}', "Windows does not allow it for this one".into(), 4)? } }
            Act::Reveal => self.reveal()?,
            Act::Forget(i) => self.forget(i)?,
        }
        Ok(())
    }
    /// Opens the program of an icon once more. The one for folders opens our own file manager, unless somebody prefers that of Windows.
    fn launch(&self, i: usize) { let p = &self.items[i].pin; if self.cfg.own_files && wins::is_folders(p) { crate::files::start(None) } else { wins::launch(p) } }
    /// How far the copying is, as a ring around the folder. In its middle the icon is smaller for that time.
    pub fn copying(&mut self, part: Option<f32>) -> Result<()> {
        let Some(it) = self.items.iter_mut().find(|i| wins::is_folders(&i.pin)) else { return Ok(()) };
        let (g, l) = (&self.g, self.look);
        let Some(v) = part else { if let Some(r) = it.ring.take() { it.seat.Children()?.Remove(&r.v)?; g.v3(&it.pic.v.cast()?, "Scale", 1., 1., 1., Go::Spring)?; g.v3(&it.pic.v.cast()?, "Offset", 0., 0., 0., Go::Spring)? } return Ok(()) };
        if it.ring.is_none() {
            let r = Layer::new(g)?;
            r.v.SetAnchorPoint(Vector2 { X: 0.5, Y: 1. })?;
            r.v.SetOffset(Vector3 { X: 0., Y: 14., Z: 0. })?;
            it.seat.Children()?.InsertAtTop(&r.v)?;
            g.v3(&it.pic.v.cast()?, "Scale", 0.68, 0.68, 1., Go::Spring)?;
            g.v3(&it.pic.v.cast()?, "Offset", 0., -PIC * 0.16, 0., Go::Spring)?;
            it.ring = Some(r)
        }
        let d = PIC + 28.;
        it.ring.as_mut().unwrap().paint(g, d, d, |p| p.ring(d / 2., d / 2., d / 2. - 6., 8., v, l.soft2, l.accent))
    }
    /// The Windows key with a digit: the program at that place opens or comes to the front, and each of its windows in turn.
    fn number(&mut self, n: usize, new: bool) -> Result<()> {
        if n == keys::Digits::FOLDERS { crate::files::start(None); return Ok(()) }
        let Some(it) = self.items.get(n) else { return Ok(()) };
        if new { self.launch(n); return Ok(()) }
        let mut all: Vec<isize> = it.wins.iter().map(|w| w.h.0 as isize).collect();
        all.sort();
        match self.active(n) {
            Some(h) if all.len() > 1 => { let k = all.iter().position(|w| *w == h.0 as isize).unwrap_or(0); self.bring(HWND(all[(k + 1) % all.len()] as _)); Ok(()) }
            _ => self.act(Act::App(n)),
        }
    }
    fn menu(&mut self, a: Option<Act>) -> Result<()> {
        self.close_preview();
        self.close_panel()?;
        let item = match a { Some(Act::App(i)) => Some(i), _ => None };
        let id = unsafe {
            let m = CreatePopupMenu()?;
            let add = |id: usize, on: bool, t: &str| { let _ = AppendMenuW(m, if on { MF_CHECKED } else { MF_STRING }, id, &HSTRING::from(t)); };
            if let Some(i) = item {
                let it = &self.items[i];
                add(1, false, &format!("Open {}", it.pin.name.replace('&', "&&")));
                if self.cfg.own_files && wins::is_folders(&it.pin) { add(131, false, "Open Windows Explorer") }
                add(2, false, if it.pinned { "Unpin from the bar" } else { "Pin to the bar" });
                if !it.wins.is_empty() { add(3, false, &if it.wins.len() == 1 { "Close window".into() } else { format!("Close all {} windows", it.wins.len()) }) }
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            }
            add(4, self.replace, "Use instead of the Windows taskbar");
            add(13, boot::on(), "Start with Windows");
            add(5, self.cfg.show_stats, "Show processor and memory");
            add(23, self.cfg.show_net, "Show download and upload speed");
            add(24, self.cfg.show_senses, "Show when the microphone or camera is in use");
            add(17, self.cfg.show_ai, "Show AI usage");
            add(18, self.cfg.show_agents, "Show AI agents");
            add(19, self.cfg.show_weather, "Show the weather");
            add(21, self.cfg.music_moves, "Pill moves with the music");
            let tell = CreatePopupMenu()?;
            for (id, on, t) in [(26, self.cfg.tell_sound, "Headphones and speakers"), (27, self.cfg.tell_net, "Internet"), (28, self.cfg.tell_keys, "Caps Lock and Num Lock"), (29, self.cfg.tell_songs, "New songs")] {
                let _ = AppendMenuW(tell, if on { MF_CHECKED } else { MF_STRING }, id, &HSTRING::from(t));
            }
            let _ = AppendMenuW(m, MF_POPUP, tell.0 as usize, w!("Pill announces changes"));
            if self.replace { add(30, self.cfg.volume_keys, "Pill shows the volume keys") }
            add(31, self.cfg.own_files, "Folders open in glass");
            add(22, self.cfg.flow, "Windows flow into their icon");
            add(16, self.cfg.wallpaper_colours, "Colours from the wallpaper");
            add(6, self.cfg.calm, "Calm motion");
            let sub = CreatePopupMenu()?;
            for (k, (mode, t)) in [(Hide::Never, "Never"), (Hide::Reached, "When a window reaches it"), (Hide::Always, "Always")].into_iter().enumerate() {
                let _ = AppendMenuW(sub, if self.cfg.hide == mode { MF_CHECKED } else { MF_STRING }, 10 + k, &HSTRING::from(t));
            }
            let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, w!("Hide the bar"));
            add(15, self.cfg.over_full_screen, "Come up in full screen too");
            if self.replace { add(14, self.cfg.keep_space, "Keep windows above the bar") }
            add(25, self.cfg.restart, "Start again after a crash");
            add(7, false, "Open settings file");
            add(8, false, "Reload settings");
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            add(9, false, "Quit");
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = SetForegroundWindow(self.input);
            let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON, p.x, p.y, None, self.input, None).0;
            let _ = DestroyMenu(m);
            id
        };
        match (id, item) {
            (1, Some(i)) => self.launch(i),
            (131, Some(i)) if wins::is_folders(&self.items[i].pin) => wins::launch(&self.items[i].pin),
            (2, Some(i)) => {
                let p = self.items[i].pin.clone();
                if self.items[i].pinned { self.cfg.pins.retain(|q| *q != p) } else { self.cfg.pins.push(p) }
                config::save(&self.cfg);
                self.windows(false)?;
            }
            (3, Some(i)) => for w in &self.items[i].wins { wins::close(w.h) },
            _ => self.option(id)?,
        }
        Ok(())
    }
    /// One of the choices that stand in the menu and on the settings page.
    pub fn option(&mut self, id: i32) -> Result<()> {
        match id {
            4 => {
                let on = !self.replace;
                self.set_replace(on)?;
                self.build()?;
                if self.replace == on { self.keep(on)? } else { self.say('\u{E783}', "The Windows taskbar did not go away".into(), 6)? }
            }
            13 => {
                let on = !boot::on();
                let t = if !boot::set(on) { "Windows did not allow that" } else if on { "Starts with Windows" } else { "No longer starts by itself" };
                self.cfg.boot_along = false;
                config::save(&self.cfg);
                self.speak(tell::Msg::new(tell::Kind::Word, tell::Mark::Icon('\u{E7E8}'), tell::Hue::Accent, t, if self.replace && !boot::on() { "After a restart the Windows taskbar is back" } else { "" }, 5000))?
            }
            5 => { self.cfg.show_stats = !self.cfg.show_stats; config::save(&self.cfg); self.face(STATS)?; self.layout(Go::Spring)? }
            23 => { self.cfg.show_net = !self.cfg.show_net; config::save(&self.cfg); self.face(STATS)?; self.layout(Go::Spring)? }
            24 => { self.cfg.show_senses = !self.cfg.show_senses; config::save(&self.cfg); self.face(TRAY)? }
            25 => { self.cfg.restart = !self.cfg.restart; config::save(&self.cfg) }
            26 => { self.cfg.tell_sound = !self.cfg.tell_sound; config::save(&self.cfg) }
            27 => { self.cfg.tell_net = !self.cfg.tell_net; config::save(&self.cfg) }
            28 => { self.cfg.tell_keys = !self.cfg.tell_keys; config::save(&self.cfg); tell::KEYS.store(self.cfg.tell_keys, std::sync::atomic::Ordering::Relaxed) }
            29 => { self.cfg.tell_songs = !self.cfg.tell_songs; config::save(&self.cfg) }
            31 => { self.cfg.own_files = !self.cfg.own_files; config::save(&self.cfg); self.listen_keys() }
            30 => { self.cfg.volume_keys = !self.cfg.volume_keys; config::save(&self.cfg); self.listen_keys() }
            16 => { self.cfg.wallpaper_colours = !self.cfg.wallpaper_colours; config::save(&self.cfg); self.paper = None; self.wallpaper() }
            17 => { self.cfg.show_ai = !self.cfg.show_ai; config::save(&self.cfg); let _ = self.ai_ask.try_send(()); self.face(STATS)? }
            6 => { self.cfg.calm = !self.cfg.calm; config::save(&self.cfg); self.g.calm = self.calm(); self.build()? }
            19 => { self.cfg.show_weather = !self.cfg.show_weather; config::save(&self.cfg); self.sky.next = None; self.sky_tick(); self.pill()? }
            22 => { self.cfg.flow = !self.cfg.flow; config::save(&self.cfg); self.stand() }
            21 => { self.cfg.music_moves = !self.cfg.music_moves; config::save(&self.cfg); self.pill()? }
            18 => { self.cfg.show_agents = !self.cfg.show_agents; config::save(&self.cfg); self.agents.ask(); self.marks()?; self.face(STATS)? }
            k @ 10..=12 => { self.cfg.hide = [Hide::Never, Hide::Reached, Hide::Always][k as usize - 10]; config::save(&self.cfg); self.inside = false; self.reserve(); self.settle()? }
            15 => { self.cfg.over_full_screen = !self.cfg.over_full_screen; config::save(&self.cfg); self.cover()? }
            14 => { self.cfg.keep_space = !self.cfg.keep_space; config::save(&self.cfg); self.reserve() }
            7 if crate::STAGE => {}
            7 => unsafe { ShellExecuteW(None, w!("open"), w!("notepad.exe"), &HSTRING::from(config::file().as_os_str()), None, SW_SHOWNORMAL); },
            8 => { if let Some(c) = config::load() { self.cfg = c } tell::KEYS.store(self.cfg.tell_keys, std::sync::atomic::Ordering::Relaxed); self.g.calm = self.calm(); if self.cfg.replace != self.replace { self.set_replace(self.cfg.replace)? } self.reserve(); self.listen_keys(); self.build()?; self.settle()? }
            9 => unsafe { PostQuitMessage(0) },
            _ => {}
        }
        Ok(())
    }

    // ---------- what happens ----------

    pub fn on(&mut self, e: Ev) -> Result<()> {
        match e {
            Ev::Move(x, y) => {
                if let Some(a) = self.sliding { return self.slide(a, x) }
                if self.drag.is_some() { return self.drag_to(x) }
                // On a card in the middle of the screen the pointer is not at the bar.
                if self.gone && self.full && self.switch.is_none() { self.knock(); return Ok(()) }
                // The pill may come up right under a pointer that rests. That is no call for the rest of the bar.
                if self.peek && !self.inside { let (a, b) = *self.talk.from.get_or_insert((x, y)); if (x - a).abs() + (y - b).abs() < 6. { return Ok(()) } }
                if self.switch.is_none() && !self.inside { self.inside = true; self.settle()? }
                let px = (self.over_apps(x, y) && self.open.is_none() && !self.gone && self.switch.is_none()).then_some(x);
                if px != self.px {
                    let edge = px.is_none() || self.px.is_none();
                    self.px = px;
                    // A mouse can report a thousand times a second; more often than the screen draws is wasted.
                    if edge || self.moved.elapsed() >= Duration::from_millis(7) { self.moved = Instant::now(); self.layout(if edge { Go::Spring } else { Go::Follow })? }
                    else { unsafe { SetTimer(Some(self.input), T_LATE, 10, None); } }
                }
                let h = self.hit(x, y);
                self.set_hot(h)
            }
            Ev::Leave => {
                self.inside = false;
                unsafe { let _ = KillTimer(Some(self.input), T_PUSH); }
                if self.cfg.hide != Hide::Never || self.full { unsafe { SetTimer(Some(self.input), T_AWAY, 450, None); } }
                if self.px.take().is_some() { self.layout(Go::Spring)? }
                self.set_hot(None)
            }
            Ev::Down(x, y) => {
                if let Some(a @ (Act::Volume | Act::Bright | Act::Warm)) = self.hit(x, y) { self.sliding = Some(a); unsafe { SetCapture(self.input); } return self.slide(a, x) }
                if let Some(Act::App(i)) = self.hit(x, y) { self.drag_start(i, x) }
                if let Some(Act::Icon(i)) = self.hit(x, y) {
                    let twice = self.pressed.is_some_and(|(k, t)| k == i && t.elapsed().as_millis() < unsafe { GetDoubleClickTime() } as u128);
                    self.pressed = (!twice).then(|| (i, Instant::now()));
                    self.tell(i, if twice { &[WM_LBUTTONDBLCLK] } else { &tray::LEFT[..1] });
                }
                Ok(())
            }
            Ev::Up(x, y) => {
                if let Some(a) = self.sliding.take() { unsafe { let _ = ReleaseCapture(); } if a == Act::Warm { config::save(&self.cfg) } return Ok(()) }
                if self.drag_end()? { return self.on(Ev::Move(x, y)) }
                match self.hit(x, y) {
                    Some(Act::Seek) => {
                        let (r, s) = (self.stage.as_ref().unwrap().0[PILL].glass.at(), seek());
                        if let Some(t) = &mut self.track { if let Some((_, end)) = t.time() {
                            let to = ((x - r.x - s.x) / s.w).clamp(0., 1.) as f64 * end;
                            t.at = Some((to, end, Instant::now()));
                            let _ = self.media.send(Do::Seek(to));
                        } }
                        self.panel(PILL)
                    }
                    Some(a) => self.act(a),
                    None => Ok(()),
                }
            }
            Ev::Middle(x, y) => match self.hit(x, y) {
                Some(Act::App(i)) => { self.g.hop(&self.items[i].pic.v.cast()?)?; self.launch(i); Ok(()) }
                Some(Act::Pick(h)) => self.act(Act::Close(h)),
                _ => Ok(()),
            },
            Ev::Right(x, y) => match self.hit(x, y) {
                Some(Act::Item(i)) => self.item_menu(i),
                Some(Act::Icon(i)) => { self.tell(i, &tray::RIGHT); Ok(()) }
                h => self.menu(h),
            },
            Ev::Char(c) => self.typed(c),
            Ev::Key(k) => self.key(k),
            Ev::Inactive => match self.open { Some(START) => self.toggle(START), Some(TRAY) if self.quick.typing.is_some() => self.toggle(TRAY), Some(PILL) if self.sky.typing.is_some() => self.toggle(PILL), _ => Ok(()) },
            Ev::Win => if self.away { self.windows_start() } else { self.toggle(START) },
            Ev::Files(s) => self.files_say(s),
            Ev::Number(n, new) => self.number(n, new),
            Ev::Switch(s) => self.switch(s),
            Ev::Gear(n) => self.gear_news(n),
            Ev::Wallpaper => { self.wallpaper(); Ok(()) }
            Ev::Mood(m) => { if m == self.mood { return Ok(()) } self.mood = m; self.recolour() }
            Ev::Ai(u) => { self.ai = u; self.face(STATS)?; if self.open == Some(STATS) && self.side == Side::Ai { self.panel(STATS)?; self.layout(Go::Spring)? } Ok(()) }
            Ev::Agents(a) => self.agents_news(a),
            Ev::Bell(n) => self.bell_news(n),
            Ev::Beat(v) => self.heard(v),
            Ev::Hogs(h) => self.hogs_news(h),
            Ev::Senses(s) => self.senses_news(s),
            Ev::Tell(n) => self.tell_news(n),
            #[cfg(feature = "stage")]
            Ev::Pointer(x, y, how) => self.pointed(x, y, how),
            // To see what happens then: by a mistake that is noticed, and by one that is not.
            Ev::Fall(noticed) => if noticed { panic!("a test wants to see a fall") } else { unsafe { std::ptr::null_mut::<u32>().write_volatile(1) }; Ok(()) },
            Ev::Minimised(h) => {
                if let (true, Some(way)) = (self.flows(h), self.way(h, false)) { self.flow.send(flow::Ask::Go(way, false)); }
                Ok(())
            }
            Ev::Restored(h) => { self.flow.send(flow::Ask::Drop(h.0 as isize)); Ok(()) }
            Ev::Came(h) => { wins::focus(h); Ok(()) }
            Ev::Weather(n) => self.sky_news(n),
            Ev::Radio(r) => {
                if r.refused { self.say('\u{E783}', "Windows did not allow that".into(), 5)? }
                if r == self.radios { return Ok(()) }
                self.radios = r;
                // With the radio the list behind it comes and goes.
                let _ = self.gear.wifi.send(gear::Job::Nets);
                let _ = self.gear.blue.send(gear::Job::Blue);
                self.net = sys::network();
                self.face(TRAY)?;
                if self.open == Some(TRAY) { self.panel(TRAY) } else { Ok(()) }
            }
            Ev::News(n) => self.news(n),
            Ev::Tray(r, px) => if tray::apply(&mut self.icons, r, px) { self.icons_changed() } else { Ok(()) },
            Ev::Wheel(d) => {
                if self.open == Some(START) { return self.scroll(d) }
                if self.open == Some(PILL) && matches!(self.hot, Some(Act::Cal | Act::Month(_) | Act::Today)) { return self.turn(-d) }
                if self.open == Some(TRAY) && self.quick.page != Page::Main { return self.quick_scroll(d) }
                if matches!(self.hot, Some(Act::Tray | Act::Pill | Act::Volume | Act::Mute)) { if let (Some(v), Some((n, _))) = (&self.vol, self.vol.as_ref().and_then(|v| v.get())) { v.set((n as f32 + d as f32 * 2.) / 100.) } }
                Ok(())
            }
            Ev::Timer(T_TICK) => self.tick(),
            Ev::Timer(t) => {
                unsafe { let _ = KillTimer(Some(self.input), t); }
                match t {
                    T_WINS => self.windows(false),
                    T_SHOW => match self.hot { Some(Act::App(i)) => self.show_preview(i), _ => Ok(()) },
                    T_HIDE => { self.close_preview(); Ok(()) }
                    T_THUMB => { self.thumbs(); Ok(()) }
                    T_LATE => self.layout(Go::Follow),
                    T_PANEL => match self.open { Some(i) => self.panel(i), None => Ok(()) },
                    T_SWITCH => self.switch_later(),
                    T_AWAY => self.settle(),
                    T_PUSH => self.knocked(),
                    T_DARK => { self.present(); Ok(()) }
                    T_TALK => self.talk_tick(),
                    T_SONG => self.song_began(),
                    T_LEVEL => self.level_end(),
                    T_BACK => { self.give_back(); Ok(()) }
                    _ => Ok(()),
                }
            }
            Ev::Track(t) => {
                let new = t.as_ref().and_then(|t| t.art.clone());
                let same = match (&new, &self.art) { (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, &b.0), (None, None) => true, _ => false };
                if !same { self.art = new.and_then(|a| self.g.bitmap(&a.0, a.1, a.2).ok().map(|b| (a, b))); self.song.colour = self.art.as_ref().and_then(|a| wall::of_cover(&a.0, &self.look)) }
                if self.track.as_ref().map(|t| &t.title) != t.as_ref().map(|t| &t.title) { self.song.deaf = false }
                self.track = t;
                // Its picture often comes a moment later.
                if self.talk.tune.hear(self.track.as_ref()) { self.talk.drop(tell::Kind::Song); unsafe { SetTimer(Some(self.input), T_SONG, 500, None); } self.talk_tick()? }
                self.pill()
            }
            Ev::Volume => self.level_show(false, false),
            // Without a key it was Windows that wanted to show it.
            Ev::Level(way, light) => match way { Some(w) => self.level_key(w, light), None => self.level_show(false, true) },
            Ev::Flash(h) => {
                for i in 0..self.items.len() { if self.active(i).is_none() && self.items[i].wins.iter().any(|w| w.h == h) { self.items[i].alert = true; self.g.hop(&self.items[i].pic.v.cast()?)? } }
                self.dots()
            }
            Ev::Look => { self.look = Look::read(self.mood.as_ref()); self.g.calm = self.calm(); self.build() }
            Ev::Screen => {
                self.fit()?;
                self.reserve();
                self.build()
            }
            // Our own strip changes the work area too, so this must never lead to a new strip, or it would go on for ever.
            Ev::WorkArea => {
                if self.replace { return Ok(()) }
                let was = (self.origin, self.width, self.lift);
                self.fit()?;
                if was != (self.origin, self.width, self.lift) { self.build() } else { Ok(()) }
            }
            Ev::NewTaskbar => { if self.replace { taskbar::hide(); } self.on(Ev::Screen)?; if self.tray.is_some() { tray::stay_in_front(); tray::ask() } Ok(()) }
            Ev::Outside => self.close_panel(),
            Ev::Foreground => { self.shut(); self.close_preview(); self.cover() }
            Ev::Quit => { unsafe { PostQuitMessage(0) }; Ok(()) }
        }
    }

    // ---------- colours from the wallpaper ----------

    /// Has another picture come? Then its colours are looked up, and arrive as news.
    fn wallpaper(&mut self) {
        if !self.cfg.wallpaper_colours { if self.mood.take().is_some() { let _ = self.recolour(); } return }
        let p = wall::paper();
        if self.paper.as_ref() != Some(&p) { let _ = self.walls.send(p.clone()); self.paper = Some(p) }
    }
    /// The glass changes its colour where it stands, and everything on it is painted anew.
    fn recolour(&mut self) -> Result<()> {
        self.look = Look::read(self.mood.as_ref());
        let (l, open) = (self.look, self.open);
        let Some((isl, _, p, wave)) = &self.stage else { return Ok(()) };
        for (i, s) in isl.iter().enumerate() { s.glass.tint(&self.g, if open == Some(i) { l.open } else if i == PILL { self.pill_tint() } else { l.skin.tint }, true)? }
        p.glass.tint(&self.g, l.open, true)?;
        if let Some((s, _)) = &self.sheet { s.tint(&self.g, l.open, true)? }
        for v in wave.Children()? { self.g.dye(&v.cast()?, l.accent)? }
        self.song.shown = None;
        self.song.colour = self.art.as_ref().and_then(|a| wall::of_cover(&a.0, &self.look));
        if let Some(c) = &self.caret { self.g.dye(c, l.accent)? }
        for i in &mut self.items { i.drawn = (99, false) }
        self.dots()?;
        self.agents.drawn.clear();
        self.marks()?;
        for i in [START, PILL, STATS, TRAY] { self.face(i)? }
        self.paint_preview()?;
        if let Some(i) = open { self.panel(i)? }
        Ok(())
    }

    // ---------- windows that flow into their icon ----------

    /// Note where the windows stand.
    fn stand(&mut self) {
        let mine = self.items.iter().flat_map(|i| &i.wins);
        // A test only touches windows of its own.
        let only = std::env::var("GLASSBAR_TEST_FLOW").ok();
        let all: Vec<isize> = mine.filter(|w| if crate::testing() { only.as_ref().is_some_and(|t| w.title.starts_with(t.as_str())) } else { true }).map(|w| w.h.0 as isize).collect();
        self.spots.retain(|h, _| all.contains(h));
        for h in &all { if let Some(r) = wins::place(HWND(*h as _)) { self.spots.insert(*h, r); } }
        // Only where the icon is on the same screen.
        let s = self.screen;
        let mut here: Vec<(isize, RECT)> = if self.cfg.flow { self.spots.iter().filter(|(_, r)| { let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2); x >= s.left && x < s.right && y >= s.top && y < s.bottom }).map(|x| (*x.0, *x.1)).collect() } else { vec![] };
        here.sort_by_key(|x| x.0);
        if here != self.told { self.flow.send(flow::Ask::Spots(here.clone())); self.told = here }
    }
    fn flows(&self, h: HWND) -> bool { self.told.iter().any(|t| t.0 == h.0 as isize) }
    fn put_away(&mut self, h: HWND) {
        match self.way(h, false).filter(|_| self.flows(h)) { Some(w) => { self.flow.send(flow::Ask::Go(w, true)); } None => wins::minimize(h) }
    }
    /// From where to where, if both are known.
    fn way(&self, h: HWND, up: bool) -> Option<Way> {
        let k = self.items.iter().position(|i| i.wins.iter().any(|w| w.h == h))?;
        let (from, s) = (*self.spots.get(&(h.0 as isize))?, self.g.scale);
        let x = self.rest()[APPS].x + PAD + k as f32 * (ICON + IGAP) + ICON / 2.;
        let y = STRIP - if self.gone { 0. } else { MARGIN + BAR / 2. };
        Some(Way { h: h.0 as isize, from, to: (self.origin.0 as f32 + x * s, self.origin.1 as f32 + y * s, ICON * s), up })
    }
    /// Show a window. One that is minimised comes up out of its icon first.
    pub fn bring(&mut self, h: HWND) {
        if unsafe { IsIconic(h) }.as_bool() && self.flows(h) { if let Some(w) = self.way(h, true) { self.flow.send(flow::Ask::Go(w, false)); return } }
        wins::focus(h)
    }

    // ---------- the pill and the song ----------

    fn cal_top(&self) -> f32 { if self.cfg.show_weather { 206. } else { 118. } }
    /// The colours of the cover for the pill, or those of the bar when no song is on it.
    fn tone(&mut self) -> Result<()> {
        let said = self.message().filter(|m| m.mark != Mark::Cover && m.hue != Hue::Grey).map(|m| m.hue.colours(&self.look).0);
        let accent = said.or(self.song.colour.filter(|_| self.sings()).map(|c| c.0)).unwrap_or(self.look.accent);
        let now = (accent, self.pill_tint());
        if self.song.shown != Some(now) {
            self.song.shown = Some(now);
            let (isl, _, _, wave) = self.stage.as_ref().unwrap();
            for v in wave.Children()? { self.g.dye(&v.cast()?, accent)? }
            if self.open != Some(PILL) { isl[PILL].glass.tint(&self.g, now.1, true)? }
            self.song.glow = Some(isl[PILL].glass.glow(&self.g, 20., accent, self.song.glow.take())?);
        }
        self.listen()
    }
    /// Listen only while the song can be seen on the pill.
    pub fn listen(&mut self) -> Result<()> {
        let on = self.sings() && !self.song.deaf && (!self.gone || self.peek) && !self.away && self.open != Some(PILL);
        self.beat.listen(on);
        // While something is said the light belongs to that.
        if !on && self.message().is_none() { if let Some(g) = &self.song.glow { self.g.fade(&g.cast()?, 0., 200, 0)? } }
        Ok(())
    }
    fn heard(&mut self, v: u64) -> Result<()> {
        if v == beat::DEAF { self.song.deaf = true; return self.face(PILL) }
        if !self.sings() || self.open == Some(PILL) { return Ok(()) }
        self.g.beat(&self.stage.as_ref().unwrap().3, self.song.glow.as_ref(), &beat::unpack(v))
    }

    // ---------- weather ----------

    fn sky_words(&self) -> Option<String> { self.sky.now.as_ref().filter(|_| self.cfg.show_weather).map(|w| { let (sign, words) = weather::looks(w.code, w.day); format!("{sign} {}  {words}", weather::degrees(w.temp, self.cfg.fahrenheit)) }) }
    /// The place whose weather is shown.
    pub fn place(&self) -> Option<Place> { if self.cfg.weather_here { self.sky.here.map(|h| weather::named(h, &self.cfg.city)) } else { self.cfg.city.clone() } }
    fn sky_tick(&mut self) {
        self.sky.follow = self.cfg.weather_here;
        // The night light wants to know the place as well, but that much only once.
        let sun = self.cfg.night_plan == Plan::Sun && self.cfg.weather_here && self.sky.here.is_none();
        if !(self.cfg.show_weather || sun) || self.sky.next.is_some_and(|t| t > Instant::now()) { return }
        // If no answer comes, it is tried again in a while.
        // Right after signing in the internet is often not there yet.
        self.sky.next = Some(Instant::now() + Duration::from_secs(if self.ticks < 180 && self.sky.now.is_none() { 20 } else { 180 }));
        // A computer can be carried about, so where it is is asked each time.
        if self.cfg.weather_here { let _ = self.sky.ask.send(weather::Ask::Here); }
        else if let Some(p) = self.place() { let _ = self.sky.ask.send(weather::Ask::Now(p)); }
    }
    fn sky_news(&mut self, n: weather::News) -> Result<()> {
        match n {
            weather::News::Now(p, w) => {
                if self.place().as_ref() != Some(&p) { return Ok(()) }
                match w {
                    Some(w) => { self.sky.now = Some(w); self.sky.at = Some(Instant::now()); self.sky.next = Some(Instant::now() + Duration::from_secs(1200)) }
                    // What is hours old says nothing about now.
                    None => if self.sky.at.is_none_or(|t| t.elapsed() > Duration::from_secs(3 * 3600)) { self.sky.now = None }
                }
            }
            weather::News::Here(r) => {
                if !self.cfg.weather_here { return Ok(()) }
                self.sky.lost = r.err();
                // Not found this once: it is most likely still where it was.
                if let Ok(h) = r { self.sky.here = Some(h) }
                if let Some(p) = self.place().filter(|_| self.cfg.show_weather) { let _ = self.sky.ask.send(weather::Ask::Now(p)); }
            }
            weather::News::Found(q, r) => { if self.sky.typing.as_deref().map(str::trim) != Some(q.as_str()) { return Ok(()) } self.sky.found = Some(r) }
        }
        self.pill()
    }
    /// Choose a town: type its name where the calendar is.
    fn sky_type(&mut self) -> Result<()> {
        if self.sky.typing.is_some() { self.sky_stop(); return self.panel(PILL) }
        (self.sky.typing, self.sky.found) = (Some(String::new()), None);
        let front = unsafe { GetForegroundWindow() };
        self.start.prev = if front == self.input { 0 } else { front.0 as isize };
        self.grab(front);
        self.panel(PILL)
    }
    fn sky_stop(&mut self) { if self.sky.typing.take().is_some() { self.sky.found = None; self.start_closed() } }
    pub fn sky_typed(&mut self, c: char) -> Result<()> {
        let Some(t) = &mut self.sky.typing else { return Ok(()) };
        match c {
            '\r' => return self.sky_pick(0),
            '\u{8}' => { t.pop(); }
            '\u{7f}' => t.clear(),
            PASTE => { let room = 60usize.saturating_sub(t.chars().count()); t.extend(pasted().chars().take(room)) }
            c if c.is_control() => return Ok(()),
            c => if t.chars().count() < 60 { t.push(c) }
        }
        let q = t.trim().to_string();
        self.sky.found = None;
        if q.chars().count() > 1 { let _ = self.sky.ask.send(weather::Ask::Find(q)); }
        self.panel(PILL)
    }
    fn sky_pick(&mut self, i: usize) -> Result<()> {
        let Some(p) = self.sky.found.as_ref().and_then(|f| f.as_ref()).and_then(|f| f.get(i)).cloned() else { return Ok(()) };
        self.cfg.city = Some(p);
        self.cfg.weather_here = false;
        config::save(&self.cfg);
        self.sky_anew()
    }
    /// Another place: what was known of the old one is forgotten.
    fn sky_anew(&mut self) -> Result<()> {
        (self.sky.now, self.sky.at, self.sky.next) = (None, None, None);
        self.sky_stop();
        self.sky_tick();
        self.pill()
    }

    // ---------- AI plans ----------

    /// How much of the island belongs to AI: its use, and a mark for every agent that has something to say.
    fn ai_width(&self) -> f32 { let m = self.marks_width(); m + if self.cfg.show_ai && self.ai.any() { 78. } else if m > 0. { 6. } else { 0. } }
    fn ai_rest(&self) -> f32 { if self.cfg.show_ai && self.ai.any() { 46. + self.ai.limits.len() as f32 * 58. + if self.ai.tokens.is_some() { 104. } else { 0. } } else { 0. } }
    /// As many agents as there is room for on the strip.
    fn agent_rows(&self) -> usize { if !self.cfg.show_agents { return 0 } self.agents.all.len().min((((STRIP - MARGIN - 20. - 58. - 54. - self.ai_rest()) / AGENT) as usize).max(1)) }
    fn ai_height(&self) -> f32 { let n = self.agent_rows(); 8. + if n > 0 { 46. + n as f32 * AGENT + 4. } else { 0. } + self.ai_rest() + 58. }
    fn ai_panel(&mut self) -> Result<()> {
        let (l, hot, u) = (self.look, self.hot, &self.ai);
        let (w, h, n, rest) = (320., self.ai_height(), self.agent_rows(), self.ai_rest());
        let list: Vec<(Agent, bool)> = self.agents.all.iter().take(n).map(|a| (a.clone(), self.agents.done.contains(&a.id))).collect();
        let mut hits = vec![];
        let me = &mut self.stage.as_mut().unwrap().0[STATS];
        me.panel.paint(&self.g, w, h, |p| {
            let mut y = 8.;
            if n > 0 {
                p.text("AI agents", rect(22., y + 4., 200., 34.), 15., true, l.fg, Align::Left);
                y += 46.;
                for (i, (a, news)) in list.iter().enumerate() {
                    let r = rect(12., y, w - 24., AGENT - 4.);
                    let act = Act::Agent(i);
                    p.fill(r, 13., if hot == Some(act) { l.soft2 } else if a.state == State::Idle && !news { (0, 0, 0, 0.) } else { l.soft });
                    mark(p, &l, r.x + 20., r.y + r.h / 2., look_of(a, *news));
                    p.text(&a.name, rect(r.x + 42., r.y + 5., r.w - 74., 20.), 13., true, l.fg, Align::Left);
                    p.text(&format!("{}{}", if a.codex { "Codex. " } else { "" }, a.says(*news)), rect(r.x + 42., r.y + 24., r.w - 74., 17.), 11., false, if a.state == State::Waiting { l.amber } else { l.dim }, Align::Left);
                    p.icon('\u{E76C}', rect(r.right() - 30., r.y, 22., r.h), 10., l.dim);
                    hits.push((r, act));
                    y += AGENT;
                }
                y += 4.;
            }
            if rest > 0. {
                p.text("AI usage", rect(22., y + 4., 200., 34.), 15., true, l.fg, Align::Left);
                y += 46.;
                for i in &u.limits {
                    p.fill(rect(16., y, w - 32., 52.), 14., l.soft);
                    p.text(&i.name, rect(28., y + 6., 180., 18.), 13., true, l.fg, Align::Left);
                    p.text(&format!("{:.0}% used", i.used), rect(w - 128., y + 6., 100., 18.), 12., true, l.fg, Align::Right);
                    p.fill(rect(28., y + 28., w - 56., 4.), 2., l.soft2);
                    p.fill(rect(28., y + 28., (w - 56.) * i.used / 100., 4.), 2., if i.used >= 90. { l.amber } else { l.accent });
                    p.text(&ai::until(i.resets), rect(28., y + 33., 220., 17.), 11., false, l.dim, Align::Left);
                    y += 58.;
                }
                if let Some((five, day)) = u.tokens {
                    p.fill(rect(16., y, w - 32., 98.), 14., l.soft);
                    p.text("Claude Code, tokens", rect(28., y + 8., 220., 20.), 13., true, l.fg, Align::Left);
                    for (k, (name, n)) in [("Last 5 hours", five), ("Last 24 hours", day)].into_iter().enumerate() {
                        let y = y + 30. + k as f32 * 20.;
                        p.text(name, rect(28., y, 150., 20.), 12., false, l.dim, Align::Left);
                        p.text(&ai::short(n), rect(w - 128., y, 100., 20.), 13., true, l.fg, Align::Right);
                    }
                    p.text("The plan percentage is only shown in Claude", rect(28., y + 73., w - 56., 18.), 11., false, l.dim, Align::Left);
                }
            }
            let bw = (w - 40.) / 2.;
            for (k, (t, a)) in [("Claude limits", Act::Page("https://claude.ai/settings/usage")), ("Task Manager", Act::Tasks)].into_iter().enumerate() {
                let r = rect(16. + k as f32 * (bw + 8.), h - 50., bw, 38.);
                p.fill(r, 12., if hot == Some(a) { l.soft2 } else { l.soft });
                p.text(t, r, 13., true, l.fg, Align::Center);
                hits.push((r, a));
            }
        })?;
        me.hits = hits;
        Ok(())
    }

    // ---------- AI agents ----------

    /// What is worth a mark on the bar: who works, who waits, and who has finished without being looked at.
    fn marked(&self) -> Vec<Sign> { if !self.cfg.show_agents { return vec![] } self.agents.all.iter().map(|a| look_of(a, self.agents.done.contains(&a.id))).filter(|s| *s != Sign::Rest).take(MARKS).collect() }
    fn marks_width(&self) -> f32 { let n = self.marked().len(); if n > 0 { n as f32 * 22. + 8. } else { 0. } }
    /// Draw the marks and let them move, but only while somebody can see them.
    pub fn marks(&mut self) -> Result<()> {
        let (l, now) = (self.look, (self.marked(), self.gone || self.away));
        if self.agents.drawn == [now.clone()] { return Ok(()) }
        for (k, m) in self.agents.marks.iter_mut().enumerate() {
            let s = now.0.get(k).copied();
            m.v.SetIsVisible(s.is_some())?;
            let Some(s) = s else { self.g.stir(&m.v, Stir::Rest)?; continue };
            m.paint(&self.g, 16., 16., |p| mark(p, &l, 8., 8., s))?;
            self.g.stir(&m.v, match s { _ if now.1 => Stir::Rest, Sign::Busy => Stir::Turn, Sign::Waiting => Stir::Glow, _ => Stir::Rest })?;
        }
        self.agents.drawn = vec![now];
        Ok(())
    }
    fn agents_show(&mut self) -> Result<()> { self.marks()?; self.face(STATS)?; if self.open == Some(STATS) && self.side == Side::Ai { self.panel(STATS)?; self.layout(Go::Spring)? } Ok(()) }
    fn agents_news(&mut self, new: Vec<Agent>) -> Result<()> {
        let old = std::mem::replace(&mut self.agents.all, new);
        let me = &mut self.agents;
        me.done.retain(|d| me.all.iter().any(|a| a.id == *d && a.state == State::Idle));
        me.soon.retain(|(d, s, _)| me.all.iter().any(|a| a.id == *d && a.state == *s));
        for a in &me.all {
            let Some(o) = old.iter().find(|o| o.id == a.id) else { if a.state == State::Waiting { me.soon.push((a.id.clone(), a.state, Instant::now())) } continue };
            if a.state != o.state && a.state != State::Busy { me.soon.push((a.id.clone(), a.state, Instant::now())) }
        }
        self.agents_show()
    }
    /// A turn often ends only for the next one to begin, so what is said is what still holds a moment later.
    fn agents_tick(&mut self) -> Result<()> {
        let due: Vec<_> = self.agents.soon.iter().filter(|s| s.2.elapsed() >= Duration::from_millis(1800)).map(|s| (s.0.clone(), s.1)).collect();
        self.agents.soon.retain(|s| s.2.elapsed() < Duration::from_millis(1800));
        for (id, s) in due {
            let Some(a) = self.agents.all.iter().find(|a| a.id == id && a.state == s).cloned() else { continue };
            if self.looked_at(&a) { continue }
            if s == State::Idle { self.agents.done.push(id.clone()) }
            let (c, hue, t) = if s == State::Idle { ('\u{E73E}', Hue::Green, "Done") } else { ('\u{E9CE}', Hue::Amber, "Needs you") };
            self.speak(Msg::new(tell::Kind::Agent, Mark::Icon(c), hue, a.name, t, 12_000).to(To::Agent(id)))?;
            self.agents_show()?;
        }
        // Whoever looks at it needs no reminder any more.
        let seen: Vec<String> = self.agents.all.iter().filter(|a| self.agents.done.contains(&a.id) && self.looked_at(a)).map(|a| a.id.clone()).collect();
        if !seen.is_empty() { self.agents.done.retain(|d| !seen.contains(d)); self.agents_show()? }
        else if self.open == Some(STATS) && self.side == Side::Ai { self.panel(STATS)? }
        Ok(())
    }
    /// The window that an agent runs in, as far as that can be told from outside.
    fn window_of(&self, a: &Agent) -> Option<HWND> {
        let wins = || self.items.iter().flat_map(|i| &i.wins);
        if a.codex { return wins().find(|w| w.title.contains(&a.name) || format!("{}{}", w.exe, w.app_id).to_ascii_lowercase().contains("codex")).map(|w| w.h) }
        let line = agents::line_of(a.pid);
        line.iter().find_map(|p| wins().find(|w| { let mut q = 0; unsafe { GetWindowThreadProcessId(w.h, Some(&mut q)); } q == *p })).map(|w| w.h)
    }
    fn looked_at(&self, a: &Agent) -> bool {
        let h = unsafe { GetForegroundWindow() };
        // The desktop app names its window after the session that is open in it.
        if !a.host.is_empty() { let mut b = [0u16; 512]; let n = unsafe { GetWindowTextW(h, &mut b) } as usize; return String::from_utf16_lossy(&b[..n]).starts_with(&a.name) }
        self.window_of(a) == Some(h)
    }
    pub fn jump(&mut self, id: &str) -> Result<()> {
        self.close_panel()?;
        let Some(a) = self.agents.all.iter().find(|a| a.id == id).cloned() else { return Ok(()) };
        self.agents.done.retain(|d| d != id);
        self.talk.drop(tell::Kind::Agent);
        self.talk_tick()?;
        let win = self.window_of(&a);
        // The desktop app has a link for each of its sessions; anything else is found by its window.
        if a.host.starts_with("local_") && a.host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            if let Some(h) = win { wins::focus(h) }
            if !self.looked_at(&a) { shell(w!("open"), &format!("claude://code/continue?session={}", a.host)) }
        } else if let Some(h) = win { wins::focus(h) } else { self.say('\u{E783}', "Its window was not found".into(), 5)? }
        self.agents_show()
    }

    // ---------- icons of programs in the background ----------

    fn shown_icons(&self) -> Vec<usize> { self.icons.iter().enumerate().filter(|(_, i)| !i.hidden).map(|(k, _)| k).take(TRAY_COLS * 4).collect() }
    fn tray_height(&self) -> f32 {
        if self.quick.page != Page::Main { return self.quick.height() }
        let (n, u) = (self.shown_icons().len(), self.senses().len());
        TRAY_OPEN.1 + if n > 0 { n.div_ceil(TRAY_COLS) as f32 * 44. + 20. } else { 0. } + u as f32 * 44.
    }
    fn icons_changed(&mut self) -> Result<()> { if self.open == Some(TRAY) { self.panel(TRAY)?; self.layout(Go::Spring)? } Ok(()) }
    fn tell(&self, i: usize, events: &[u32]) {
        let Some(k) = self.shown_icons().iter().position(|x| *x == i) else { return };
        let (r, q, s) = (self.stage.as_ref().unwrap().0[TRAY].glass.at(), icon_at(k), self.g.scale);
        tray::tell(&self.icons[i], events, self.origin.0 + ((r.x + q.x + 20.) * s) as i32, self.origin.1 + ((r.y + q.y + 20.) * s) as i32)
    }
    pub fn pill(&mut self) -> Result<()> { self.face(PILL)?; if self.open == Some(PILL) { self.panel(PILL)? } Ok(()) }
    fn tick(&mut self) -> Result<()> {
        self.ticks += 1;
        self.shut();
        if self.replace { self.tray_when_ready() }
        if self.ticks < 120 && self.ticks % 10 == 5 { self.late_icons()? }
        self.cover()?;
        self.switch_check()?;
        self.talk_tick()?;
        if self.cfg.show_agents { self.agents.ask(); self.agents_tick()? }
        if self.open == Some(TRAY) && self.quick.page == Page::Bell && self.ticks % 3 == 0 { let _ = self.bell.send(bell::Ask::Look); }
        if self.away { return Ok(()) }
        if self.open == Some(PILL) && self.track.as_ref().is_some_and(|t| t.playing && t.at.is_some()) { self.panel(PILL)? }
        let (mut new, looks) = (self.speed_tick(), self.counted());
        if (self.ticks % 2 == 0 && self.cfg.show_stats) || looks {
            let _ = self.gpu_ask.try_send(());
            let now = (self.load.read(), gpu::now());
            new |= now != (self.usage, self.gpu);
            (self.usage, self.gpu) = now;
        }
        // The panel is painted when the next count arrives.
        if new && !looks { self.face(STATS)? }
        // Pictures that take turns do not always announce themselves.
        if self.ticks % 4 == 0 { self.wallpaper() }
        if self.ticks % 5 == 0 { self.g.tidy() }
        if self.ticks % 30 == 0 && self.cfg.show_ai { let _ = self.ai_ask.try_send(()); }
        self.sky_tick();
        self.stand();
        let mut tray = false;
        self.night_tick()?;
        if self.ticks % 5 == 0 {
            let n = sys::network();
            if self.tray.is_some() {
                tray::stay_in_front();
                let was = self.icons.len();
                self.icons.retain(|i| unsafe { IsWindow(Some(HWND(i.hwnd as _))) }.as_bool());
                if was != self.icons.len() { self.icons_changed()? }
            }
            tray = n != self.net;
            self.net = n;
            tray |= self.vol.as_mut().is_some_and(|v| v.follow());
            self.loud();
        }
        let c = time_text();
        if c != self.clock { self.clock = c; tray = true; self.pill()? }
        if tray { self.face(TRAY)? }
        Ok(())
    }
    pub fn scale(&self) -> f32 { self.g.scale }
    pub fn lift(&self) -> i32 { self.lift }
    pub fn close(&mut self) {
        self.quick.night.set(None);
        self.close_preview();
        if let Some(h) = self.hook.take() { unsafe { let _ = UnhookWindowsHookEx(h); } }
        self.strip = None;
        self.tray = None;
        self.keys = None;
        if self.replace { self.replace = false; taskbar::restore(); }
    }
}

/// How the pill goes with the song that plays.
#[derive(Default)]
pub struct Song { /// From the cover: accent and glass.
    colour: Option<(Rgba, Rgba)>, shown: Option<(Rgba, Rgba)>, pub glow: Option<SpriteVisual>, swings: Option<(bool, bool)>, /// This output cannot be listened to.
    deaf: bool }
pub struct Sky { pub now: Option<Weather>, at: Option<Instant>, pub next: Option<Instant>, pub typing: Option<String>, /// Where this computer is, and why that is not known.
    here: Option<(f64, f64)>, pub lost: Option<weather::Lost>, pub follow: bool, /// The outer `None`: no answer yet; the inner one: no connection.
    pub found: Option<Option<Vec<Place>>>, ask: Sender<weather::Ask> }
impl Sky { fn new(input: HWND) -> Sky { Sky { now: None, at: None, next: None, typing: None, here: None, lost: None, follow: true, found: None, ask: weather::start(input, crate::WM_WEATHER) } } }

/// What is known of the agents, and what of it was already said.
pub struct Agents { pub all: Vec<Agent>, /// Finished, and not looked at since.
    done: Vec<String>, soon: Vec<(String, State, Instant)>, marks: Vec<Layer>, drawn: Vec<(Vec<Sign>, bool)>, tx: std::sync::mpsc::SyncSender<()> }
impl Agents {
    fn new(input: HWND) -> Agents { Agents { all: vec![], done: vec![], soon: vec![], marks: vec![], drawn: vec![], tx: agents::start(input, crate::WM_AGENTS) } }
    fn ask(&self) { let _ = self.tx.try_send(()); }
}
const MARKS: usize = 4;
const AGENT: f32 = 50.;
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sign { Waiting, Busy, Done, Rest }
fn look_of(a: &Agent, news: bool) -> Sign { match a.state { State::Waiting => Sign::Waiting, State::Busy => Sign::Busy, _ if news => Sign::Done, _ => Sign::Rest } }
fn mark(p: &Paint, l: &Look, x: f32, y: f32, s: Sign) {
    let r = rect(x - 8., y - 8., 16., 16.);
    match s {
        Sign::Busy => p.ring(x, y, 6., 2.5, 0.3, l.soft2, l.accent),
        Sign::Waiting => { p.fill(r, 8., l.amber); p.text("!", r, 12., true, if l.amber.0 > 200 { (16, 19, 28, 1.) } else { (255, 255, 255, 1.) }, Align::Center) }
        // Green whatever the wallpaper is, or it could look like the one that waits.
        Sign::Done => { p.fill(r, 8., if l.fg.0 > 128 { (92, 208, 138, 1.) } else { (22, 130, 70, 1.) }); p.icon('\u{E73E}', r, 9., if l.fg.0 > 128 { (16, 19, 28, 1.) } else { (255, 255, 255, 1.) }) }
        Sign::Rest => p.fill(rect(x - 4., y - 4., 8., 8.), 4., l.soft2),
    }
}

/// Where the live picture of a window goes on its card.
pub fn shot(r: &Rect) -> Rect { rect(r.x + 6., r.y + 34., r.w - 12., r.h - 40.) }
/// The line that shows how far a song has come, with some room around it to hit it.
fn seek() -> Rect { rect(96., 76., PILL_OPEN.0 - 96. - 28. - 44., 18.) }
pub fn slider() -> Rect { rect(70., 0., TRAY_OPEN.0 - 70. - 72., 0.) }

#[cfg(test)]
mod tests {
    use super::*;
    /// Whatever the pointer is on at rest is what lies under it once everything has grown.
    #[test]
    fn the_spot_under_the_pointer_stays() {
        for n in [1, 5, 12] {
            for step in 0..(n * 48 * 2) {
                let px = 100. + step as f32 / 2.;
                let (grow, left, _) = swell(px, 100., n, 0.5);
                let k = ((px - 100. + IGAP / 2.) / (ICON + IGAP)).floor() as usize;
                if k >= n { continue }
                let x = 100. - left + grow[..k].iter().sum::<f32>() + k as f32 * (ICON + IGAP);
                assert!(px >= x - IGAP / 2. - 0.01 && px <= x + ICON + grow[k] + IGAP / 2. + 0.01, "n {n} px {px} icon {k} at {x}");
            }
        }
    }
    #[test]
    fn far_away_nothing_grows() {
        let (g, l, r) = swell(1000., 100., 5, 0.5);
        assert!(g.iter().all(|e| *e < 0.001) && l < 0.001 && r < 0.001);
    }
    #[test]
    fn long_songs_show_hours() { assert_eq!((mmss(65), mmss(3661)), ("1:05".into(), "1:01:01".into())) }
}
