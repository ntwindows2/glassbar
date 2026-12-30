//! What the window knows and what it does. How it looks is in `draw`.

use super::disk::{self, Drive, Entry, Key, Needed};
use super::draw::Layers;
use super::edit::Line;
use super::hand::{self, Done, Hand, Job, Undo};
use super::pics::Pics;
use super::sizes::{Part, Tree, Watch};
use crate::apps::Pixels;
use crate::bar::Look;
use crate::gfx::*;
use crate::wall::{self, Mood, Paper};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keys { pub ctrl: bool, pub shift: bool, pub alt: bool }
pub enum Ev { Move(f32, f32), Leave, Down(f32, f32, Keys, bool), Up(f32, f32), Lost, Right(f32, f32), Middle(f32, f32), Hop(bool), Wheel(f32), Char(char), Key(VIRTUAL_KEY, Keys), Size(i32, i32, f32), Timer(usize), Focus(bool), News(News), Look, Drives, Undo,
    Over(Vec<PathBuf>, f32, f32, Keys, bool), OverLeft, Dragged, Verb(String) }
pub enum News { Listed(u64, std::result::Result<Vec<Entry>, String>), Inside(PathBuf, Vec<Entry>), Found(u64, Vec<Entry>, bool), Pic(String, Option<Pixels>), Changed(u64), Drives(Vec<Drive>, u64), Hand(hand::Say), Mood(Option<Mood>), Page(PathBuf, String) }
/// Something can only be deleted for good. `sel`: the safe answer is 0.
pub struct Question { pub line: String, pub small: String, pub v: Vec<Entry>, pub sel: usize }
pub enum After { Drag(Vec<PathBuf>), Menu(Vec<PathBuf>), Properties(Vec<PathBuf>), With(Vec<PathBuf>), Min, Max, Close }

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, Default)]
pub enum View { #[default] Grid, List, Size }
#[derive(Clone, PartialEq, Debug)]
pub enum Place { Home, Dir(PathBuf), Bin }
impl Place {
    /// The folder on the disk, if it is one.
    pub fn dir(&self) -> Option<PathBuf> { match self { Place::Home => Some(disk::home()), Place::Dir(p) => Some(p.clone()), Place::Bin => None } }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act { Tab(usize), Shut(usize), Plus, Min, Max, Close, Back, Forth, Up, Go(Place), Address, Find, Clear, Folder, View(View), Sort(Key), Flat(bool), Undo, Stop, Empty, Restore, Thumb }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd { Open, With, Tab, Cut, Copy, Path, Paste, Rename, Delete, Nuke, Folder, Terminal, Sizes, Properties, More, Restore, Empty, Hidden, Again }
pub enum Row { Line, Word(String), Do(char, String, &'static str, Cmd) }
pub struct Menu { pub at: Rect, pub rows: Vec<(f32, f32, Row)>, pub sel: Option<usize> }

#[derive(Clone, PartialEq, Debug)]
pub enum What { Address, Find, Name(PathBuf) }
pub struct Edit { pub what: What, pub line: Line, pub at: Rect, pub small: bool, /// How far a long text has moved to the left.
    pub off: f32, drag: bool }

pub enum State { Loading, Ready, Wrong(String) }
struct Stop { at: Place, scroll: f32, on: Option<PathBuf> }
pub struct Tab {
    pub at: Place, past: Vec<Stop>, next: Vec<Stop>, pub items: Vec<Entry>, pub state: State, pub sel: BTreeSet<usize>, pub focus: usize, anchor: usize, pub scroll: f32, pub q: String, pub finding: bool, ticket: u64,
    watch: Option<Watcher>, hunt: Option<Hunt>, pub tree: Option<Watch>, pub open: HashSet<PathBuf>, inside: HashMap<PathBuf, Vec<Entry>>, hues: HashMap<String, u8>, pub flat: bool, /// To be selected as soon as it is there.
    want: Vec<PathBuf>, still: Option<f32>,
}
impl Tab {
    fn new(at: Place) -> Tab { Tab { at, past: vec![], next: vec![], items: vec![], state: State::Loading, sel: Default::default(), focus: 0, anchor: 0, scroll: 0., q: String::new(), finding: false, ticket: 0, watch: None, hunt: None, tree: None, open: Default::default(), inside: Default::default(), hues: Default::default(), flat: false, want: vec![], still: None } }
    pub fn can(&self) -> (bool, bool) { (!self.past.is_empty(), !self.next.is_empty()) }
}

/// What is remembered for the next window.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Kept { pub at: Option<(i32, i32, i32, i32)>, pub max: bool, pub view: View, pub hidden: bool, pub key: String, pub down: bool }
impl Kept {
    fn file() -> PathBuf { crate::config::dir().join("files.json") }
    pub fn load() -> Kept { std::fs::read_to_string(Kept::file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() }
    fn save(&self) { if let Ok(t) = serde_json::to_string(self) { let _ = std::fs::write(Kept::file(), t); } }
}

/// Says when something in a folder has changed.
struct Watcher(isize);
impl Watcher {
    fn new(dir: PathBuf, tell: impl Fn() + Send + 'static) -> Option<Watcher> {
        unsafe {
            let stop = CreateEventW(None, true, false, None).ok()?;
            let s = stop.0 as isize;
            std::thread::spawn(move || {
                let stop = HANDLE(s as _);
                if let Ok(c) = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE) {
                    while WaitForMultipleObjects(&[stop, c], false, INFINITE) == WAIT_EVENT(1) {
                        // Changes come in crowds; one look afterwards is enough.
                        if WaitForSingleObject(stop, 220) == WAIT_OBJECT_0 { break }
                        tell();
                        if FindNextChangeNotification(c).is_err() { break }
                    }
                    let _ = FindCloseChangeNotification(c);
                } else { WaitForSingleObject(stop, INFINITE); }
                let _ = CloseHandle(stop);
            });
            Some(Watcher(s))
        }
    }
}
impl Drop for Watcher { fn drop(&mut self) { unsafe { let _ = SetEvent(HANDLE(self.0 as _)); } } }
/// Looks for names, until it is dropped.
struct Hunt(Arc<AtomicBool>);
impl Drop for Hunt { fn drop(&mut self) { self.0.store(true, Relaxed) } }
const FOUND: usize = 3000;
fn hunt(root: PathBuf, q: &str, hidden: bool, stop: Arc<AtomicBool>, tell: impl Fn(Vec<Entry>, bool)) {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let (mut todo, mut out, mut n, mut t) = (VecDeque::from([root]), vec![], 0, Instant::now());
    while let Some(d) = todo.pop_front() {
        if stop.load(Relaxed) { return }
        for e in disk::list(&d, hidden).unwrap_or_default() {
            let name = e.name.to_lowercase();
            // Links would lead around in circles.
            if e.dir && e.attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 { todo.push_back(e.path.clone()) }
            if words.iter().all(|w| name.contains(w)) { n += 1; out.push(e) }
        }
        if n >= FOUND { break }
        if !out.is_empty() && t.elapsed() > Duration::from_millis(150) { tell(std::mem::take(&mut out), false); t = Instant::now() }
    }
    tell(out, true)
}

pub const T_NOTE: usize = 1;
const T_TREE: usize = 2;
const T_FIND: usize = 3;
const T_LOADING: usize = 4;

pub struct App {
    pub g: Gfx, pub h: HWND, pub look: Look, mood: Option<Mood>, paper: Paper, ask_mood: Sender<Paper>, pub w: f32, pub high: f32, pub s: f32,
    pub tabs: Vec<Tab>, pub cur: usize, pub kept: Kept, pub key: Key, pub pics: Pics, pub needed: Needed, hand: Hand,
    pub places: Vec<(char, &'static str, PathBuf)>, pub drives: Vec<Drive>, pub binned: u64,
    pub l: Option<Layers>, pub dirty: u32, pub hits: [Vec<(Rect, Act)>; 4], pub hot: Option<Act>, pub hover: Option<usize>, pub over_text: bool,
    pub edit: Option<Edit>, pub menu: Option<Menu>, pub peek: bool, pub page: Option<(PathBuf, String)>, pub cut: Vec<PathBuf>, undo: Vec<(Undo, Vec<Part>)>,
    pub note: Option<(String, bool)>, pub work: Option<(String, f32)>, busy: usize, pub focused: bool, leaving: bool,
    press: Option<(f32, f32, Option<usize>, bool)>, pub band: Option<Rect>, before: BTreeSet<usize>, grab: Option<f32>, typed: (String, Option<Instant>), pub drop: Option<Rect>,
    pub question: Option<Question>, pub after: VecDeque<After>, tickets: u64, title: String, pub ground: Option<super::draw::Ground>, /// Where the address is, and where the search.
    pub bars: (Rect, Rect), /// The folder has kept us waiting.
    pub slow: bool,
}

pub const TOP: u32 = 1;
pub const SIDE: u32 = 2;
pub const HEAD: u32 = 4;
pub const MAIN: u32 = 8;
pub const FOOT: u32 = 16;
pub const EDIT: u32 = 32;
pub const MENU: u32 = 64;
pub const PEEK: u32 = 128;
/// Everything about the folder that is shown.
const HERE: u32 = TOP | SIDE | HEAD | MAIN | FOOT;
pub const ALL: u32 = 255;

impl App {
    fn tell(&self) -> impl Fn(News) + Send + Sync + Clone + 'static { let h = self.h.0 as isize; tell(h) }
    pub fn new(h: HWND, kept: Kept, first: Option<String>) -> Result<App> {
        let g = Gfx::fast()?;
        let say = tell(h.0 as isize);
        let (a, b) = (say.clone(), say.clone());
        let paper = wall::paper();
        let ask_mood = wall::start(h, super::WM_MOOD);
        if crate::config::load().unwrap_or_default().wallpaper_colours { let _ = ask_mood.send(paper.clone()); }
        let key = match kept.key.as_str() { "when" => Key::When, "size" => Key::Size, "kind" => Key::Kind, _ => Key::Name };
        let mut app = App { g, h, look: Look::read(None), mood: None, paper, ask_mood, w: 100., high: 100., s: 1., tabs: vec![], cur: 0, kept, key, pics: Pics::new(move |k, p| a(News::Pic(k, p))), needed: Needed::new(), hand: Hand::new(h, Arc::new(move |s| b(News::Hand(s)))),
            places: disk::places(), drives: vec![], binned: 0, l: None, dirty: ALL, hits: Default::default(), hot: None, hover: None, over_text: false, edit: None, menu: None, peek: false, page: None, cut: vec![], undo: vec![], note: None, work: None, busy: 0, focused: true, leaving: false,
            press: None, band: None, before: Default::default(), grab: None, typed: Default::default(), drop: None, question: None, after: VecDeque::new(), tickets: 0, title: String::new(), ground: None, bars: Default::default(), slow: false };
        app.look_again();
        app.ask_drives();
        let (at, want) = match first.as_deref().map(address) { Some(Some((p, on))) => (p, on), _ => (Place::Home, None) };
        app.tabs.push(Tab::new(at));
        app.t().want.extend(want);
        app.load();
        Ok(app)
    }
    pub fn t(&mut self) -> &mut Tab { let c = self.cur; &mut self.tabs[c] }
    pub fn tab(&self) -> &Tab { &self.tabs[self.cur] }
    pub fn view(&self) -> View { self.kept.view }
    /// A search shows what it has found and not what takes the space.
    pub fn sizing(&self) -> bool { self.kept.view == View::Size && self.tab().q.is_empty() && self.tab().at != Place::Bin }
    fn look_again(&mut self) { self.look = Look::read(self.mood.as_ref()); let t = &mut self.look.skin.tint; if t.3 < 1. { t.3 = 0.74 } }
    fn ask_drives(&self) { let say = self.tell(); std::thread::spawn(move || say(News::Drives(disk::drives(), hand::binned()))); }
    pub fn name_of(&self, p: &Place) -> String {
        match p {
            Place::Home => "Home".into(), Place::Bin => "Recycle Bin".into(),
            Place::Dir(d) => self.drives.iter().find(|x| disk::same(&x.path, d)).map(|x| x.name.clone()).unwrap_or_else(|| d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.to_string_lossy().trim_end_matches('\\').into())),
        }
    }
    pub fn sign_of(&self, p: &Place) -> char { match p { Place::Home => '\u{E80F}', Place::Bin => '\u{E74D}', Place::Dir(d) => self.places.iter().find(|x| disk::same(&x.2, d)).map(|x| x.0).unwrap_or(if d.parent().is_none() { '\u{EDA2}' } else { '\u{E8B7}' }) } }

    pub fn set_title(&mut self, t: &str) -> bool { if self.title == t { return false } self.title = t.into(); true }
    /// The files right in a folder of the tree.
    pub fn loose<'a>(&'a self, d: &Path) -> impl Iterator<Item = (String, u64)> + 'a { self.tab().inside.get(d).into_iter().flatten().map(|e| (e.name.clone(), e.size)) }
    pub fn hue_of(&self, name: &str) -> u8 { self.tab().hues.get(name).copied().unwrap_or(59) }

    // ---------- where it is ----------

    fn load(&mut self) {
        self.tickets += 1;
        let (n, hidden, say) = (self.tickets, self.kept.hidden, self.tell());
        let sizing = self.sizing();
        let places = self.places.clone();
        let t = self.t();
        t.ticket = n;
        t.watch = t.at.dir().filter(|_| t.at != Place::Home).and_then(|d| { let say = say.clone(); Watcher::new(d, move || say(News::Changed(n))) });
        if !t.q.is_empty() { return self.search() }
        if sizing { return self.measure() }
        match t.at.clone() {
            Place::Home => { let v = places.iter().filter_map(|p| disk::one(&p.2).map(|e| Entry { name: p.1.into(), ..e })).collect(); say(News::Listed(n, Ok(v))) }
            Place::Dir(d) => { std::thread::spawn(move || say(News::Listed(n, disk::list(&d, hidden)))); }
            Place::Bin => { std::thread::spawn(move || { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); } say(News::Listed(n, hand::bin())) }); }
        }
        // Only what takes long says that it does.
        self.slow = false;
        self.timer(T_LOADING, 350);
    }
    fn timer(&self, id: usize, ms: u32) { unsafe { if ms == 0 { let _ = KillTimer(Some(self.h), id); } else { SetTimer(Some(self.h), id, ms, None); } } }
    pub fn go(&mut self, to: Place) {
        if self.tab().at == to && self.tab().q.is_empty() { return }
        let s = self.here();
        let t = self.t();
        t.past.push(s);
        t.next.clear();
        self.arrive(to, 0., None);
    }
    fn here(&self) -> Stop { let t = self.tab(); Stop { at: t.at.clone(), scroll: t.scroll, on: t.sel.iter().next().and_then(|i| t.items.get(*i)).map(|e| e.path.clone()) } }
    fn arrive(&mut self, to: Place, scroll: f32, on: Option<PathBuf>) {
        self.stop_edit(false);
        self.shut();
        let t = self.t();
        (t.at, t.q, t.still, t.hunt, t.state) = (to, String::new(), Some(scroll), None, State::Loading);
        (t.items, t.sel, t.focus, t.anchor, t.scroll) = (vec![], Default::default(), 0, 0, 0.);
        t.want = on.into_iter().collect();
        t.open.clear();
        self.hover = None;
        if let Some(l) = &mut self.l { l.fresh = true }
        self.dirty |= HERE;
        self.load();
    }
    fn hop(&mut self, back: bool) {
        let s = self.here();
        let t = self.t();
        let Some(to) = (if back { t.past.pop() } else { t.next.pop() }) else { return };
        if back { t.next.push(s) } else { t.past.push(s) }
        self.arrive(to.at, to.scroll, to.on)
    }
    pub fn above(&self) -> Option<Place> { match &self.tab().at { Place::Dir(d) => Some(if disk::same(d, &disk::home()) { Place::Dir(d.parent()?.into()) } else { d.parent().map_or(Place::Home, |p| Place::Dir(p.into())) }), _ => None } }
    fn up(&mut self) { if let Some(p) = self.above() { let was = self.tab().at.dir(); self.go(p); self.t().want.extend(was) } }

    fn listed(&mut self, n: u64, r: std::result::Result<Vec<Entry>, String>) {
        let (key, down, sizing) = (self.key, self.kept.down, self.sizing());
        let Some(i) = self.tabs.iter().position(|t| t.ticket == n) else { return };
        if !self.tabs[i].q.is_empty() || sizing && i == self.cur { return }
        let t = &mut self.tabs[i];
        match r {
            Ok(mut v) => { if t.at == Place::Bin { if key != Key::Name { disk::sort(&mut v, key, down) } } else if t.at != Place::Home { disk::sort(&mut v, key, down) } t.state = State::Ready; set(t, v) }
            Err(e) => { t.state = State::Wrong(e); t.items.clear(); t.sel.clear() }
        }
        self.shown(i)
    }
    /// Another list is there. It begins where it was left, or where the thing is that was asked for.
    fn shown(&mut self, i: usize) {
        if i != self.cur { return }
        self.dirty |= HERE;
        self.hover = None;
        if self.peek && self.tab().sel.is_empty() { self.peek = false; self.dirty |= PEEK }
        if let Some(y) = self.t().still.take() { self.scroll(y, Go::Jump); if self.tab().sel.len() == 1 { self.reveal(false) } } else { let y = self.tab().scroll; self.scroll(y, Go::Jump) }
    }
    pub fn again(&mut self) { let c = self.cur; for i in 0..self.tabs.len() { self.cur = i; self.load() } self.cur = c }

    // ---------- what takes the space ----------

    fn measure(&mut self) {
        let Some(root) = self.tab().at.dir() else { return };
        let t = self.t();
        if t.tree.as_ref().is_none_or(|w| w.0.of(&root).is_none() && w.0.done() || !disk::inside(&root, &w.0.root)) {
            let n = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 6);
            t.tree = Some(Watch(Tree::count(root.clone(), n)));
            t.hues.clear();
        }
        t.inside.retain(|p, _| disk::inside(p, &root));
        let all: Vec<PathBuf> = t.inside.keys().cloned().chain([root]).collect();
        for d in all { self.look_inside(d) }
        self.timer(T_TREE, 60);
    }
    fn look_inside(&self, d: PathBuf) { let say = self.tell(); std::thread::spawn(move || { let v = disk::list(&d, true).unwrap_or_default().into_iter().filter(|e| !e.dir).map(|e| if disk::away(e.attr) { Entry { size: 0, ..e } } else { e }).collect(); say(News::Inside(d, v)) }); }
    /// The rows of the tree, from what has been counted so far.
    fn rows(&mut self) {
        let Some(root) = self.tab().at.dir() else { return };
        let mut ask = vec![];
        let t = self.t();
        let Some(tree) = t.tree.as_ref().map(|w| w.0.clone()) else { return };
        let done = tree.done();
        let mut top: Vec<(String, u64)> = tree.folders(&root).into_iter().map(|f| (f.0, f.1)).chain(t.inside.get(&root).into_iter().flatten().map(|e| (e.name.clone(), e.size))).collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        // While it counts the order changes all the time, and the colours should not. In the end the largest has the first.
        if done { t.hues.clear() }
        for (n, _) in top.iter().take(60) { let k = t.hues.len() as u8; t.hues.entry(n.clone()).or_insert(k); }
        let mut v = vec![];
        if t.flat {
            for (p, n) in tree.biggest().into_iter().filter(|b| disk::inside(&b.0, &root)) {
                let first = p.strip_prefix(&root).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
                v.push(Entry { name: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), size: n, files: 1, hue: t.hues.get(&first).copied().unwrap_or(59), path: p, ..Default::default() })
            }
        } else { branch(&tree, t, &root, 0, 0, &mut v, &mut ask) }
        t.state = if tree.of(&root).is_none() && done { State::Wrong("This folder is no longer there.".into()) } else { State::Ready };
        t.finding = !done;
        set(t, v);
        for d in ask { self.t().inside.insert(d.clone(), vec![]); self.look_inside(d) }
        self.timer(T_TREE, if done { 0 } else { 250 });
        let c = self.cur;
        self.shown(c)
    }
    fn twist(&mut self, i: usize, on: Option<bool>) {
        let Some(e) = self.tab().items.get(i).filter(|e| e.dir).cloned() else { return };
        let t = self.t();
        let open = t.open.contains(&e.path);
        if on == Some(open) { return }
        if open { t.open.remove(&e.path); } else { t.open.insert(e.path); }
        self.rows()
    }

    // ---------- looking for something ----------

    fn search(&mut self) {
        let (hidden, say) = (self.kept.hidden, self.tell());
        let t = self.t();
        let (n, q, Some(root)) = (t.ticket, t.q.clone(), t.at.dir()) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        t.hunt = Some(Hunt(stop.clone()));
        (t.items, t.sel, t.state, t.finding, t.still) = (vec![], Default::default(), State::Ready, true, Some(0.));
        std::thread::spawn(move || hunt(root, &q, hidden, stop, |v, end| say(News::Found(n, v, end))));
        self.dirty |= HERE;
    }
    fn found(&mut self, n: u64, v: Vec<Entry>, end: bool) {
        let (key, down) = (self.key, self.kept.down);
        let Some(i) = self.tabs.iter().position(|t| t.ticket == n && !t.q.is_empty()) else { return };
        let t = &mut self.tabs[i];
        if end { t.finding = false }
        let mut all = std::mem::take(&mut t.items);
        let on: Vec<PathBuf> = t.sel.iter().filter_map(|i| all.get(*i)).map(|e| e.path.clone()).collect();
        all.extend(v);
        disk::sort(&mut all, key, down);
        t.want.extend(on);
        set(t, all);
        self.shown(i)
    }

    // ---------- what is selected ----------

    pub fn chosen(&self) -> Vec<Entry> { let t = self.tab(); t.sel.iter().filter_map(|i| t.items.get(*i)).cloned().collect() }
    fn paths(&self) -> Vec<PathBuf> { self.chosen().into_iter().map(|e| e.path).collect() }
    fn select(&mut self, i: Option<usize>, k: Keys) {
        let t = self.t();
        match i {
            None => if !k.ctrl && !k.shift { t.sel.clear() },
            Some(i) if k.shift => { let (a, b) = (t.anchor.min(i), t.anchor.max(i)); if !k.ctrl { t.sel.clear() } t.sel.extend(a..=b); t.focus = i }
            Some(i) if k.ctrl => { if !t.sel.remove(&i) { t.sel.insert(i); } (t.focus, t.anchor) = (i, i) }
            Some(i) => { t.sel = [i].into(); (t.focus, t.anchor) = (i, i) }
        }
        self.dirty |= MAIN | FOOT | if self.peek { PEEK } else { 0 };
        if self.peek { self.read_page() }
    }
    fn step(&mut self, k: VIRTUAL_KEY, keys: Keys) {
        let (n, grid) = (self.tab().items.len(), self.shape() == View::Grid);
        if n == 0 { return }
        let cols = if grid { self.cols() } else { 1 };
        let page = ((self.lay().2.h / if grid { 130. } else { 34. }) as usize).max(1) * cols;
        let f = self.tab().focus.min(n - 1);
        // The first press only shows where it is.
        let to = if self.tab().sel.is_empty() && !keys.ctrl && !matches!(k, VK_END | VK_HOME) { f } else {
            match k { VK_LEFT => f.saturating_sub(1), VK_RIGHT => f + 1, VK_UP => if f >= cols { f - cols } else { f }, VK_DOWN => if f + cols < n { f + cols } else if f / cols < (n - 1) / cols { n - 1 } else { f }, VK_HOME => 0, VK_END => n - 1, VK_PRIOR => f.saturating_sub(page), _ => f + page }.min(n - 1)
        };
        if keys.ctrl && !keys.shift { self.t().focus = to; self.dirty |= MAIN } else { self.select(Some(to), Keys { ctrl: false, ..keys }) }
        self.reveal(true)
    }
    /// Scrolls just far enough.
    fn reveal(&mut self, smooth: bool) {
        let r = self.cell(self.tab().focus);
        let (y, h) = (self.tab().scroll, self.lay().2.h);
        let to = if r.y - 10. < y { r.y - 10. } else if r.bottom() + 10. > y + h { r.bottom() + 10. - h } else { return };
        self.scroll(to, if smooth { Go::Follow } else { Go::Jump })
    }

    // ---------- doing something ----------

    fn open(&mut self, new_tab: bool) {
        let v = self.chosen();
        if self.tab().at == Place::Bin { return }
        if v.len() > 12 { return self.say("These are too many to open at once.") }
        let mut dirs = v.iter().filter_map(|e| if e.dir { Some(e.path.clone()) } else if e.ext() == "lnk" { Some(PathBuf::from(crate::wins::target(&e.path.to_string_lossy()))).filter(|p| p.is_dir()) } else { None });
        let first = dirs.next();
        let more: Vec<PathBuf> = dirs.collect();
        for e in v.iter().filter(|e| !e.dir) {
            if e.ext() == "lnk" && first.as_ref().is_some_and(|_| Path::new(&crate::wins::target(&e.path.to_string_lossy())).is_dir()) { continue }
            if crate::testing() { self.note = Some((format!("opened {}", e.name), false)); continue }
            crate::open::open_in(&e.path.to_string_lossy(), e.path.parent());
        }
        for p in more { self.new_tab(Place::Dir(p), false) }
        if let Some(p) = first { if new_tab || v.len() > 1 { self.new_tab(Place::Dir(p), true) } else { let p = Place::Dir(p); self.go(if p.dir() == Some(disk::home()) { Place::Home } else { p }) } }
    }
    fn new_tab(&mut self, at: Place, front: bool) {
        self.stop_edit(true);
        let c = self.cur;
        self.tabs.insert(c + 1, Tab::new(at));
        self.cur = c + 1;
        self.load();
        if !front { self.cur = c }
        self.dirty |= HERE;
        if let Some(l) = &mut self.l { l.fresh = front }
    }
    fn to_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.cur { return }
        self.stop_edit(true);
        self.cur = i;
        self.hover = None;
        self.dirty |= HERE;
        // Another view may have been chosen meanwhile.
        self.load();
        let y = self.tab().scroll;
        self.scroll(y, Go::Jump)
    }
    fn shut_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 { self.after.push_back(After::Close); return }
        self.stop_edit(false);
        self.tabs.remove(i);
        if self.cur > i || self.cur == self.tabs.len() { self.cur -= 1 }
        self.dirty |= HERE;
        self.load();
        let y = self.tab().scroll;
        self.scroll(y, Go::Jump)
    }
    pub fn say(&mut self, s: &str) { self.note = Some((s.into(), false)); self.timer(T_NOTE, 7000); self.dirty |= FOOT }
    fn ask(&mut self, j: Job) { self.busy += 1; self.hand.ask(j) }
    fn delete(&mut self, for_good: bool) {
        let v = self.chosen();
        if v.is_empty() { return }
        if self.tab().at == Place::Bin || for_good { return self.ask(Job::Nuke(v)) }
        if let Some(w) = self.stays(&v) { return self.say(&w) }
        self.ask(Job::Delete(v.into_iter().map(|e| e.path).collect()))
    }
    /// Why nothing of this can be moved, renamed or deleted, if that is so.
    fn stays(&self, v: &[Entry]) -> Option<String> { let w: Vec<_> = v.iter().map(|e| self.needed.why(&e.path)).collect(); if w.iter().all(|w| w.is_some()) { w.first().copied().flatten().map(|w| format!("This is {w}, so it stays as it is.")) } else { None } }
    fn take_back(&mut self) { if let Some((u, _)) = self.undo.last() { let u = u.clone(); self.ask(Job::Undo(u)) } else { self.say("There is nothing to undo.") } }
    fn paste(&mut self) {
        let Some(to) = self.tab().at.dir().filter(|_| self.tab().at != Place::Home) else { return };
        let Some((v, cut)) = hand::taken() else { return };
        if v.iter().any(|p| disk::inside(&to, p) && !disk::same(&to, p)) || v.iter().any(|p| disk::same(p, &to)) { return self.say("A folder cannot be put into itself.") }
        if cut { hand::let_go(); self.cut.clear(); if v.iter().all(|p| p.parent().is_some_and(|d| disk::same(d, &to))) { self.dirty |= MAIN; return } self.ask(Job::Move(v, to)) } else { self.ask(Job::Copy(v, to)) }
    }
    fn copy(&mut self, cut: bool) {
        if self.tab().at == Place::Bin { return }
        let v: Vec<PathBuf> = self.paths().into_iter().filter(|p| !cut || !self.needed.has(p)).collect();
        if v.is_empty() { return }
        match hand::put(&v, cut) { Ok(()) => { self.say(&format!("{} {}", if cut { "Cut" } else { "Copied" }, if v.len() == 1 { "1 item".into() } else { format!("{} items", v.len()) })); self.cut = if cut { v } else { vec![] }; self.dirty |= MAIN } Err(_) => self.say("The clipboard is in use by another program.") }
    }
    fn new_folder(&mut self) {
        let Some(d) = self.tab().at.dir().filter(|_| self.tab().at != Place::Home) else { return };
        let n = disk::free(&d, "New folder");
        self.ask(Job::Folder(d, n))
    }
    fn hand_news(&mut self, s: hand::Say) {
        match s {
            hand::Say::Begun(t) => { self.work = Some((t, 0.)); self.dirty |= FOOT; self.to_bar() }
            hand::Say::Part(p) => { if let Some(w) = &mut self.work { w.1 = p } self.dirty |= FOOT; self.to_bar() }
            hand::Say::Done(j, d) => { self.work = None; self.busy = self.busy.saturating_sub(1); self.dirty |= FOOT; self.done(j, d); if self.leaving && self.busy == 0 { self.after.push_back(After::Close) } }
        }
    }
    fn done(&mut self, j: Job, d: Done) {
        // The numbers of every tree that has seen it.
        let mut parts = vec![];
        let known: HashMap<PathBuf, u64> = self.tabs.iter().flat_map(|t| &t.items).filter(|e| !e.dir).map(|e| (e.path.clone(), e.size)).collect();
        for w in self.tabs.iter().filter_map(|t| t.tree.as_ref()) {
            for p in &d.gone { if let Some(x) = w.0.take(p, known.get(p).copied().unwrap_or(0)) { if !parts.contains(&x) { parts.push(x) } } }
        }
        // Without a tree only the sizes of files are known, and a sum that leaves out a folder would be wrong.
        let freed: u64 = if !parts.is_empty() { parts.iter().map(|p| p.size).sum() } else { d.gone.iter().map(|p| known.get(p).copied()).sum::<Option<u64>>().unwrap_or(0) };
        if let Job::Undo(_) = j { if d.wrong.is_none() { if let Some((_, parts)) = self.undo.pop() { for w in self.tabs.iter().filter_map(|t| t.tree.as_ref()) { for p in &parts { w.0.give(p) } } } } }
        let many = |v: &[PathBuf]| if v.len() == 1 { v[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { format!("{} items", disk::count(v.len() as u64)) };
        let said = match (&j, &d.wrong) {
            (_, Some(w)) => Some((w.clone(), false)),
            (Job::Delete(_) | Job::Nuke(_) | Job::Sure(_), _) if !d.gone.is_empty() => {
                // Only what really lies there is said to be there.
                let there = if let Some(Undo::Delete(b)) = &d.undo { b.len() } else { 0 };
                let how = if there == d.gone.len() { "in the Recycle Bin".to_string() } else if there == 0 { "deleted for good".into() } else { format!("{there} in the Recycle Bin, the rest deleted for good") };
                let size = if freed > 0 { format!("{} · ", disk::size(freed)) } else { String::new() };
                let room = if d.pushed > 0 { format!(" · {} left the bin to make room", disk::many(d.pushed, "older thing", "older things")) } else { String::new() };
                Some((format!("{} · {size}{how}{room}", many(&d.gone)), d.undo.is_some()))
            }
            (Job::Copy(..), _) if !d.new.is_empty() => Some((format!("{} copied", many(&d.new)), d.undo.is_some())),
            (Job::Move(..), _) if !d.new.is_empty() => Some((format!("{} moved", many(&d.new)), d.undo.is_some())),
            (Job::Restore(_), _) if !d.new.is_empty() => Some((format!("{} · back where it was", many(&d.new)), false)),
            (Job::Undo(_), _) => Some(("Undone".into(), false)),
            _ => None,
        };
        if let Some(u) = d.undo { self.undo.push((u, parts)); if self.undo.len() > 50 { self.undo.remove(0); } }
        if let Some(s) = said { self.note = Some(s); self.timer(T_NOTE, 9000) }
        self.to_bar();
        if !d.lost.is_empty() {
            let v: Vec<Entry> = d.lost.iter().filter_map(|p| disk::one(p)).collect();
            let size: Option<u64> = v.iter().map(|e| if e.dir { self.tabs.iter().filter_map(|t| t.tree.as_ref()).find_map(|w| w.0.of(&e.path)).map(|s| s.0) } else { Some(e.size) }).sum();
            let (it, is) = if v.len() == 1 { ("it", "is") } else { ("they", "are") };
            self.shut();
            self.question = Some(Question { line: format!("{} {} not fit into the Recycle Bin", if v.len() == 1 { format!("“{}”", v[0].name) } else { many(&d.lost) }, if v.len() == 1 { "does" } else { "do" }), small: format!("{}If you delete {} now, {it} {is} gone for good. Nothing can bring {} back.", size.map(|s| format!("{}. ", disk::size(s))).unwrap_or_default(), if v.len() == 1 { "it" } else { "them" }, if v.len() == 1 { "it" } else { "them" }), v, sel: 0 });
            self.dirty |= PEEK
        }
        let here = self.tab().at.dir();
        let new: Vec<PathBuf> = d.new.iter().filter(|p| self.sizing() || p.parent().is_some_and(|q| here.as_ref().is_some_and(|h| disk::same(h, q)))).cloned().collect();
        if !new.is_empty() { let t = self.t(); t.sel.clear(); t.want = new.clone(); t.still = Some(t.scroll) }
        if let (Job::Folder(..), Some(p)) = (&j, new.first()) { self.name_next(p.clone()) }
        self.again();
        self.ask_drives()
    }
    /// The bar shows how far it is, and what was done.
    fn to_bar(&self) { super::tell_bar(self.h, self.work.as_ref(), self.note.as_ref().filter(|_| self.work.is_none())) }
    /// Returns whether there is still something to finish.
    pub fn leave(&mut self) -> bool {
        self.keep();
        self.leaving = self.busy > 0;
        self.leaving
    }
    fn keep(&mut self) {
        if crate::testing() { return self.kept.save() }
        unsafe {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(self.h, &mut p).is_ok() { let r = p.rcNormalPosition; self.kept.at = Some((r.left, r.top, r.right - r.left, r.bottom - r.top)); self.kept.max = p.showCmd == SW_SHOWMAXIMIZED.0 as u32 }
        }
        self.kept.save()
    }

    // ---------- writing ----------

    fn name_next(&mut self, p: PathBuf) { self.page = None; self.edit = Some(Edit { line: Line::new(&p.file_name().unwrap_or_default().to_string_lossy(), usize::MAX), what: What::Name(p), at: Rect::default(), small: false, off: 0., drag: false }) }
    fn rename(&mut self) {
        let Some(e) = self.tab().items.get(self.tab().focus).filter(|_| self.tab().sel.len() == 1).cloned() else { return };
        if self.tab().at == Place::Bin { return }
        if let Some(w) = self.stays(&[e.clone()]) { return self.say(&w) }
        self.reveal(false);
        // The ending stays, unless somebody really wants to change it.
        let real = e.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let n = if e.dir { usize::MAX } else { Path::new(&real).file_stem().map_or(usize::MAX, |s| s.to_string_lossy().chars().count()) };
        self.edit = Some(Edit { what: What::Name(e.path), line: Line::new(&real, n), at: Rect::default(), small: false, off: 0., drag: false });
        self.dirty |= EDIT | MAIN
    }
    fn write(&mut self, what: What) {
        self.stop_edit(true);
        let s = match &what { What::Address => match &self.tab().at { Place::Dir(d) => d.to_string_lossy().into_owned(), Place::Home => disk::home().to_string_lossy().into_owned(), Place::Bin => String::new() }, _ => self.tab().q.clone() };
        self.edit = Some(Edit { what, line: Line::new(&s, usize::MAX), at: Rect::default(), small: false, off: 0., drag: false });
        self.dirty |= EDIT | TOP
    }
    /// `yes`: what was written counts.
    pub fn stop_edit(&mut self, yes: bool) {
        let Some(e) = self.edit.take() else { return };
        self.over_text = false;
        self.dirty |= EDIT | TOP | MAIN;
        if let (What::Name(p), true) = (&e.what, yes) {
            let n = e.line.text().trim().to_string();
            if !n.is_empty() && p.file_name().is_some_and(|o| o.to_string_lossy() != n) { if let Some(w) = disk::wrong(&n) { self.say(w) } else { self.ask(Job::Rename(p.clone(), n)) } }
        }
    }
    fn wrote(&mut self) {
        self.dirty |= EDIT;
        if self.edit.as_ref().is_some_and(|e| e.what == What::Find) { self.timer(T_FIND, 220) }
    }
    fn enter(&mut self) {
        let Some(e) = &self.edit else { return };
        match e.what {
            What::Name(_) => self.stop_edit(true),
            What::Find => { self.look_for(); self.stop_edit(false); if !self.tab().items.is_empty() { self.select(Some(0), Keys::default()) } }
            What::Address => {
                let s = e.line.text();
                match address(&s) {
                    Some((p, on)) => { self.stop_edit(false); self.go(p); self.t().want.extend(on) }
                    None => self.say("There is no folder with this address."),
                }
            }
        }
    }
    fn look_for(&mut self) {
        self.timer(T_FIND, 0);
        let Some(q) = self.edit.as_ref().filter(|e| e.what == What::Find).map(|e| e.line.text().trim().to_string()) else { return };
        if q == self.tab().q { return }
        let t = self.t();
        (t.q, t.hunt, t.still) = (q, None, Some(0.));
        self.load();
        self.dirty |= HERE
    }

    // ---------- menus ----------

    fn shut(&mut self) { if self.menu.take().is_some() { self.dirty |= MENU } if self.peek { self.peek = false; self.dirty |= PEEK } }
    fn menu_at(&mut self, x: f32, y: f32, i: Option<usize>) {
        let v = self.chosen();
        let mut rows: Vec<Row> = vec![];
        let d = |c, s: &str, k, x| Row::Do(c, s.into(), k, x);
        let bin = self.tab().at == Place::Bin;
        if bin {
            if i.is_some() { rows.extend([d('\u{E845}', "Put back where it was", "", Cmd::Restore), d('\u{E74D}', "Delete for good", "Del", Cmd::Nuke)]) } else { rows.push(d('\u{E74D}', "Empty the Recycle Bin", "", Cmd::Empty)) }
        } else if i.is_some() && !v.is_empty() {
            let (one, needed) = (v.len() == 1, v.iter().all(|e| self.needed.has(&e.path)));
            rows.push(d('\u{E8E5}', "Open", "Enter", Cmd::Open));
            if one && v[0].dir { rows.extend([d('\u{E8F4}', "Open in a new tab", "", Cmd::Tab), d('\u{E9D2}', "What takes the space here", "", Cmd::Sizes)]) }
            if one && !v[0].dir { rows.push(d('\u{E7AC}', "Open with…", "", Cmd::With)) }
            rows.push(Row::Line);
            if !needed { rows.push(d('\u{E8C6}', "Cut", "Ctrl+X", Cmd::Cut)) }
            rows.extend([d('\u{E8C8}', "Copy", "Ctrl+C", Cmd::Copy), d('\u{E71B}', "Copy the address", "", Cmd::Path)]);
            rows.push(Row::Line);
            if needed { rows.push(Row::Word(if v.iter().any(|e| self.needed.why(&e.path) == Some("needed by Windows")) { "Needed by Windows, so it stays" } else { "A main folder, so it stays" }.into())) } else { if one { rows.push(d('\u{E8AC}', "Rename", "F2", Cmd::Rename)) } rows.push(d('\u{E74D}', "Delete", "Del", Cmd::Delete)) }
            rows.extend([Row::Line, d('\u{E712}', "More from Windows", "", Cmd::More), d('\u{E946}', "Properties", "Alt+Enter", Cmd::Properties)]);
        } else {
            let dir = matches!(self.tab().at, Place::Dir(_));
            if dir { if hand::taken().is_some() { rows.push(d('\u{E77F}', "Paste", "Ctrl+V", Cmd::Paste)) } rows.extend([d('\u{E8F4}', "New folder", "Ctrl+Shift+N", Cmd::Folder), Row::Line]) }
            if !self.sizing() { rows.push(d('\u{E9D2}', "What takes the space here", "", Cmd::Sizes)) }
            rows.extend([d('\u{E756}', "Open in the terminal", "", Cmd::Terminal), d(if self.kept.hidden { '\u{E73E}' } else { '\u{E7B3}' }, "Show hidden files", "Ctrl+H", Cmd::Hidden), d('\u{E72C}', "Read again", "F5", Cmd::Again)]);
            if dir { rows.extend([Row::Line, d('\u{E946}', "Properties", "Alt+Enter", Cmd::Properties)]) }
        }
        let mut at = 6.;
        let rows: Vec<_> = rows.into_iter().map(|r| { let h = if matches!(r, Row::Line) { 9. } else { 32. }; at += h; (at - h, h, r) }).collect();
        let (w, h) = (272., at + 6.);
        self.menu = Some(Menu { at: rect(x.min(self.w - w - 8.).max(8.), if y + h > self.high - 8. { (y - h).max(8.) } else { y }, w, h), rows, sel: None });
        self.dirty |= MENU
    }
    fn command(&mut self, c: Cmd) {
        let v = self.paths();
        let here = self.tab().at.dir();
        match c {
            Cmd::Open => self.open(false), Cmd::Tab => self.open(true), Cmd::With => self.after.push_back(After::With(v)),
            Cmd::Cut => self.copy(true), Cmd::Copy => self.copy(false), Cmd::Paste => self.paste(),
            Cmd::Path => { let t: Vec<String> = v.iter().map(|p| p.to_string_lossy().into_owned()).collect(); if !crate::testing() { crate::start::clip(&t.join("\r\n")) } self.say("Address copied") }
            Cmd::Rename => self.rename(), Cmd::Delete => self.delete(false), Cmd::Nuke => self.delete(true), Cmd::Folder => self.new_folder(),
            Cmd::Terminal => if let Some(d) = here { if !crate::testing() { let mut p = std::process::Command::new("wt.exe"); if p.args(["-d", &d.to_string_lossy()]).spawn().is_err() { let _ = std::process::Command::new("cmd.exe").args(["/c", "start", "powershell.exe"]).current_dir(&d).spawn(); } } },
            Cmd::Sizes => { if let Some(e) = self.chosen().first().filter(|e| e.dir) { let p = Place::Dir(e.path.clone()); self.change_view(View::Size); self.go(p) } else { self.change_view(View::Size) } }
            Cmd::Properties => { let v = if v.is_empty() { here.into_iter().collect() } else { v }; self.after.push_back(After::Properties(v)) }
            Cmd::More => self.after.push_back(After::Menu(v)),
            Cmd::Restore => { let v = self.chosen(); if !v.is_empty() { self.ask(Job::Restore(v)) } }
            Cmd::Empty => self.ask(Job::Empty),
            Cmd::Hidden => { self.kept.hidden ^= true; self.kept.save(); self.again(); let on = self.kept.hidden; self.say(if on { "Hidden files are shown" } else { "Hidden files are not shown" }) }
            Cmd::Again => { let t = self.t(); t.tree = None; t.inside.clear(); self.again(); self.ask_drives() }
        }
    }
    fn change_view(&mut self, v: View) {
        if self.kept.view == v { return }
        self.stop_edit(true);
        let on = self.paths();
        self.kept.view = v;
        self.kept.save();
        let t = self.t();
        t.items.clear();
        t.sel.clear();
        (t.want, t.still, t.state) = (on, Some(0.), State::Loading);
        // Nobody waits for the rest of it any more.
        for t in &mut self.tabs { t.finding = false; if v != View::Size && t.tree.as_ref().is_some_and(|w| !w.0.done()) { t.tree = None } }
        self.hover = None;
        if let Some(l) = &mut self.l { l.fresh = true }
        self.dirty |= HERE;
        self.load()
    }
    fn sort_by(&mut self, k: Key) {
        // Large and new things are what somebody looks for with these.
        self.kept.down = if self.key == k { !self.kept.down } else { matches!(k, Key::Size | Key::When) };
        self.key = k;
        self.kept.key = match k { Key::When => "when", Key::Size => "size", Key::Kind => "kind", _ => "name" }.into();
        self.kept.save();
        let down = self.kept.down;
        let t = self.t();
        let mut v = std::mem::take(&mut t.items);
        t.want = t.sel.iter().filter_map(|i| v.get(*i)).map(|e| e.path.clone()).collect();
        disk::sort(&mut v, k, down);
        set(t, v);
        self.dirty |= HEAD | MAIN
    }
    fn act(&mut self, a: Act) {
        match a {
            Act::Tab(i) => self.to_tab(i), Act::Shut(i) => self.shut_tab(i), Act::Plus => self.new_tab(Place::Home, true),
            Act::Min => self.after.push_back(After::Min), Act::Max => self.after.push_back(After::Max), Act::Close => self.after.push_back(After::Close),
            Act::Back => self.hop(true), Act::Forth => self.hop(false), Act::Up => self.up(), Act::Go(p) => self.go(p),
            Act::Address => self.write(What::Address), Act::Find => self.write(What::Find),
            Act::Clear => { self.stop_edit(false); let t = self.t(); if !t.q.is_empty() { (t.q, t.hunt, t.still, t.finding) = (String::new(), None, Some(0.), false); self.load() } self.dirty |= HERE }
            Act::Folder => self.new_folder(), Act::View(v) => self.change_view(v), Act::Sort(k) => self.sort_by(k),
            Act::Flat(f) => { let t = self.t(); (t.flat, t.still) = (f, Some(0.)); t.sel.clear(); self.rows() }
            Act::Undo => self.take_back(), Act::Stop => self.hand.stop(), Act::Empty => self.ask(Job::Empty),
            Act::Restore => { let v = self.chosen(); let v = if v.is_empty() { self.tab().items.clone() } else { v }; if !v.is_empty() { self.ask(Job::Restore(v)) } }
            Act::Thumb => {}
        }
    }

    fn answer(&mut self, yes: bool) {
        let Some(q) = self.question.take() else { return };
        self.dirty |= PEEK;
        if yes { self.ask(Job::Sure(q.v)) } else { self.say("Nothing was deleted.") }
    }

    // ---------- the quick look ----------

    fn peek_at(&mut self, on: bool) {
        let on = on && self.tab().sel.len() == 1;
        if self.peek != on { self.peek = on; self.dirty |= PEEK }
        if on { self.t().focus = *self.tab().sel.iter().next().unwrap(); self.read_page() }
    }
    fn read_page(&mut self) {
        let Some(e) = self.tab().items.get(self.tab().focus).cloned() else { return };
        self.dirty |= PEEK;
        if e.dir || self.page.as_ref().is_some_and(|p| p.0 == e.path) || disk::away(e.attr) || !matches!(e.ext().as_str(), "txt" | "md" | "log" | "json" | "xml" | "html" | "css" | "js" | "ts" | "rs" | "py" | "toml" | "yaml" | "yml" | "ini" | "csv" | "bat" | "ps1" | "sh" | "c" | "h" | "cpp" | "cs" | "java" | "go" | "sql" | "cfg" | "gitignore") { return }
        let say = self.tell();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = vec![];
            if let Ok(f) = std::fs::File::open(&e.path) { let _ = f.take(12_000).read_to_end(&mut b); }
            let t = if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).trim_start_matches('\u{FEFF}').into() };
            say(News::Page(e.path, t.lines().take(60).map(|l| l.chars().take(180).collect::<String>().replace('\t', "    ")).collect::<Vec<_>>().join("\n")))
        });
    }

    // ---------- what comes in ----------

    pub fn on(&mut self, e: Ev) -> Result<()> {
        match e {
            Ev::Size(w, h, s) => { if s != self.s || self.l.is_none() { self.s = s; self.g.scale = s; self.l = None; self.pics.clear() } (self.w, self.high) = (w as f32 / s, h as f32 / s); self.shut(); self.dirty = ALL; if self.l.is_some() { let y = self.tab().scroll; self.scroll(y, Go::Jump) } }
            Ev::Move(x, y) => self.moved(x, y),
            Ev::Leave => { if self.press.is_none() { self.point(None, None) } }
            Ev::Down(x, y, k, twice) => self.down(x, y, k, twice),
            Ev::Up(x, y) => self.let_up(x, y),
            Ev::Lost => { self.grab = None; if self.band.take().is_some() { self.dirty |= MAIN } self.press = None; if let Some(e) = &mut self.edit { e.drag = false } }
            Ev::Right(..) | Ev::Middle(..) | Ev::Wheel(_) | Ev::Hop(_) if self.question.is_some() => {}
            Ev::Right(x, y) => {
                self.stop_edit(true);
                self.shut();
                if !self.over_main(x, y) {
                    // The places at the side, as if they had been selected somewhere.
                    return Ok(())
                }
                let i = self.at(x, y);
                if i.is_none_or(|i| !self.tab().sel.contains(&i)) { self.select(i, Keys::default()) }
                self.menu_at(x, y, i)
            }
            Ev::Middle(x, y) => {
                if let Some(Act::Tab(i) | Act::Shut(i)) = self.hit(x, y) { self.shut_tab(i) }
                else if let Some(Act::Go(p)) = self.hit(x, y) { self.new_tab(p, false) }
                else if let Some(i) = self.at(x, y).filter(|_| self.over_main(x, y)) { if self.tab().items[i].dir { let p = Place::Dir(self.tab().items[i].path.clone()); self.new_tab(p, false) } }
            }
            Ev::Hop(back) => self.hop(back),
            Ev::Wheel(d) => { if self.peek || self.menu.is_some() { self.shut() } if self.edit.as_ref().is_some_and(|e| matches!(e.what, What::Name(_))) { self.stop_edit(true) } let y = self.aim() - d * 102.; self.scroll(y, if d.fract() == 0. { Go::Leave } else { Go::Jump }) }
            Ev::Char(c) => self.typed(c),
            Ev::Key(k, keys) => self.pressed(k, keys),
            Ev::Timer(T_NOTE) => { self.timer(T_NOTE, 0); self.note = None; self.dirty |= FOOT; self.to_bar() }
            Ev::Timer(T_TREE) => { self.timer(T_TREE, 0); if self.sizing() { self.rows() } }
            Ev::Timer(T_FIND) => self.look_for(),
            Ev::Timer(T_LOADING) => { self.timer(T_LOADING, 0); self.slow = true; if matches!(self.tab().state, State::Loading) { self.dirty |= MAIN } }
            Ev::Timer(_) => {}
            Ev::Focus(on) => { self.focused = on; if on { self.see_paper() } else { self.shut(); if self.edit.as_ref().is_some_and(|e| matches!(e.what, What::Name(_))) { self.stop_edit(true) } } self.dirty |= EDIT }
            Ev::Look => { self.see_paper(); self.look_again(); self.l = None; self.dirty = ALL }
            Ev::Drives => self.ask_drives(),
            Ev::Undo => self.take_back(),
            Ev::Verb(v) => match v.as_str() { "rename" => self.rename(), "delete" => self.delete(false), "cut" => self.copy(true), _ => self.copy(false) },
            Ev::Dragged => { self.press = None; self.again() }
            Ev::OverLeft => { self.drop = None; if let Some(l) = &self.l { l.drop.v.SetIsVisible(false)? } }
            Ev::Over(v, x, y, k, now) => self.over(v, x, y, k, now)?,
            Ev::News(n) => match n {
                News::Listed(n, r) => self.listed(n, r),
                News::Inside(d, v) => { let sizing = self.sizing(); for t in &mut self.tabs { if t.tree.as_ref().is_some_and(|w| disk::inside(&d, &w.0.root)) { t.inside.insert(d.clone(), v.clone()); } } if sizing { self.timer(T_TREE, 30) } }
                News::Found(n, v, end) => self.found(n, v, end),
                News::Pic(k, p) => { let large = k.starts_with("large|"); self.pics.come(&self.g, k, p); self.dirty |= if large { PEEK } else { MAIN } }
                News::Changed(n) => if let Some(i) = self.tabs.iter().position(|t| t.ticket == n) { let c = self.cur; if i == c || self.tabs[i].q.is_empty() { if self.tabs[i].q.is_empty() { self.cur = i; self.load(); self.cur = c } } },
                News::Drives(d, b) => { (self.drives, self.binned) = (d, b); self.dirty |= SIDE | TOP | FOOT }
                News::Hand(s) => self.hand_news(s),
                News::Mood(m) => { self.mood = m; self.look_again(); self.l = None; self.dirty = ALL }
                News::Page(p, t) => { self.page = Some((p, t)); if self.peek { self.dirty |= PEEK } }
            },
        }
        Ok(())
    }
    fn see_paper(&mut self) { let p = wall::paper(); if p != self.paper { self.paper = p; if crate::config::load().unwrap_or_default().wallpaper_colours { let _ = self.ask_mood.send(self.paper.clone()); } } }

    fn over_main(&self, x: f32, y: f32) -> bool { self.lay().2.has(x, y) }
    pub fn hit(&self, x: f32, y: f32) -> Option<Act> { if self.thumb(x, y) { return Some(Act::Thumb) } self.hits.iter().flatten().rev().find(|h| h.0.has(x, y)).map(|h| h.1.clone()) }
    /// Which thing is under the pointer.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        let m = self.lay().2;
        if !m.has(x, y) { return None }
        let (x, y, n) = (x - m.x, y - m.y + self.tab().scroll, self.tab().items.len());
        let i = if self.shape() == View::Grid { let c = self.cols(); let r = self.cell(0); if x < r.x || y < r.y { return None } let col = ((x - r.x) / (r.w + 4.)) as usize; if col >= c { return None } ((y - r.y) / (r.h + 4.)) as usize * c + col } else { let r = self.cell(0); if y < r.y { return None } ((y - r.y) / r.h) as usize };
        (i < n && self.cell(i).has(x, y)).then_some(i)
    }
    fn point(&mut self, hot: Option<Act>, item: Option<usize>) {
        if hot != self.hot {
            for a in [&hot, &self.hot].into_iter().flatten() { for (i, bit) in [TOP, SIDE, HEAD, FOOT].into_iter().enumerate() { if self.hits[i].iter().any(|h| h.1 == *a) { self.dirty |= bit } } }
            self.hot = hot
        }
        if item != self.hover { self.hover = item; self.lift() }
    }
    fn moved(&mut self, x: f32, y: f32) {
        if let Some(from) = self.grab { let (m, all) = (self.lay().2, self.height()); let y = (y - from - m.y) / m.h * all; return self.scroll(y, Go::Jump) }
        if self.edit.as_ref().is_some_and(|e| e.drag) { return self.write_at(x, true) }
        if self.question.is_some() { let r = self.answers(); if let (Some(i), Some(q)) = (r.iter().position(|r| r.has(x, y)), &mut self.question) { if q.sel != i { q.sel = i; self.dirty |= PEEK } } return }
        if let Some(m) = &mut self.menu {
            let s = m.rows.iter().position(|r| matches!(r.2, Row::Do(..)) && rect(m.at.x + 4., m.at.y + r.0, m.at.w - 8., r.1).has(x, y));
            if s != m.sel { m.sel = s; self.dirty |= MENU }
            return
        }
        if self.peek { return }
        if let Some((px, py, i, _)) = self.press {
            let far = (x - px).abs() + (y - py).abs() > 6.;
            match i {
                Some(_) if far && self.band.is_none() => { self.press = None; if self.tab().at != Place::Bin { self.after.push_back(After::Drag(self.paths())) } return }
                None if far || self.band.is_some() => return self.stretch(px, py, x, y),
                _ => return,
            }
        }
        self.over_text = self.edit.as_ref().is_some_and(|e| e.at.has(x, y));
        let hit = self.hit(x, y);
        let i = if hit.is_none() { self.at(x, y) } else { None };
        self.point(hit, i)
    }
    /// A frame that is drawn around things.
    fn stretch(&mut self, px: f32, py: f32, x: f32, y: f32) {
        let m = self.lay().2;
        // `py` counts from the top of the list, so that it stays when the list moves.
        let (y, by) = (y - m.y + self.tab().scroll, py - m.y);
        let (x, px) = ((x - m.x).clamp(0., m.w), px - m.x);
        let b = rect(x.min(px), y.min(by), (x - px).abs(), (y - by).abs());
        self.band = Some(b);
        let hit = |r: Rect| r.x < b.right() && r.right() > b.x && r.y < b.bottom() && r.bottom() > b.y;
        let sel: BTreeSet<usize> = (0..self.tab().items.len()).filter(|i| hit(self.cell(*i))).chain(self.before.iter().copied()).collect();
        if sel != self.tab().sel { self.t().sel = sel; self.dirty |= FOOT }
        self.dirty |= MAIN;
        let s = self.tab().scroll;
        if y < s { self.scroll(s - 24., Go::Jump) } else if y > s + m.h { self.scroll(s + 24., Go::Jump) }
    }
    fn write_at(&mut self, x: f32, keep: bool) {
        let Some(e) = &self.edit else { return };
        let (to, size) = (x - e.at.x - 6. + e.off, if e.small { 12.5 } else { 14. });
        let (mut lo, mut hi) = (0, e.line.len());
        while lo < hi { let m = (lo + hi) / 2; if (self.g.measure(&e.line.upto(m), size, false) + self.g.measure(&e.line.upto(m + 1), size, false)) / 2. < to { lo = m + 1 } else { hi = m } }
        if let Some(e) = &mut self.edit { e.line.go(lo, keep); e.drag = true }
        self.dirty |= EDIT
    }
    fn down(&mut self, x: f32, y: f32, k: Keys, twice: bool) {
        if self.question.is_some() { if let Some(i) = self.answers().iter().position(|r| r.has(x, y)) { self.answer(i == 1) } return }
        if let Some(m) = &self.menu {
            let c = m.sel.and_then(|i| if let Row::Do(.., c) = &m.rows[i].2 { Some(*c) } else { None }).filter(|_| m.at.has(x, y));
            if m.at.has(x, y) && c.is_none() { return }
            let inside = c.is_some();
            self.shut();
            if let Some(c) = c { self.command(c) }
            if inside { return }
        }
        if self.peek { return self.shut() }
        if self.edit.as_ref().is_some_and(|e| e.at.has(x, y)) { if twice { if let Some(e) = &mut self.edit { e.line.all() } self.dirty |= EDIT } else { self.write_at(x, k.shift) } return }
        let find = self.edit.as_ref().is_some_and(|e| e.what == What::Find);
        if self.edit.is_some() { if find { self.look_for() } self.stop_edit(true) }
        if let Some(a) = self.hit(x, y) {
            if a == Act::Thumb { let (m, all) = (self.lay().2, self.height()); self.grab = Some(y - m.y - self.tab().scroll / all * m.h); return }
            return self.act(a)
        }
        if !self.over_main(x, y) { return }
        let i = self.at(x, y);
        if let Some(i) = i {
            let e = &self.tab().items[i];
            if self.sizing() && !self.tab().flat && e.dir { let c = self.cell(i); let left = self.lay().2.x + c.x + 6. + e.deep as f32 * 24.; if x >= left - 4. && x < left + 24. { return self.twist(i, None) } }
        }
        if twice && i.is_some() && !k.ctrl && !k.shift { self.select(i, k); return self.open(false) }
        let was = i.is_some_and(|i| self.tab().sel.contains(&i));
        // Many may be about to be carried away together, so they stay selected until the button comes up.
        if !(was && !k.ctrl && !k.shift) { self.select(i, k) }
        self.before = if i.is_none() && k.ctrl { self.tab().sel.clone() } else { Default::default() };
        let y = if i.is_none() { y + self.tab().scroll } else { y };
        self.press = Some((x, y, i, was && !k.ctrl && !k.shift))
    }
    fn let_up(&mut self, _: f32, _: f32) {
        self.grab = None;
        if let Some(e) = &mut self.edit { e.drag = false }
        if self.band.take().is_some() { self.dirty |= MAIN; if let Some(i) = self.tab().sel.iter().next().copied() { let t = self.t(); (t.focus, t.anchor) = (i, i) } }
        if let Some((_, _, Some(i), true)) = self.press.take() { self.select(Some(i), Keys::default()) }
    }
    fn typed(&mut self, c: char) {
        if let Some(e) = &mut self.edit { if !c.is_control() { e.line.put(&c.to_string()); self.wrote() } return }
        if c.is_control() || self.question.is_some() || self.menu.is_some() || self.peek || c == ' ' && self.typed.0.is_empty() { return }
        // Letters lead to the next name that begins with them.
        if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_millis(900)) { self.typed.0.clear() }
        self.typed.0.extend(c.to_lowercase());
        self.typed.1 = Some(Instant::now());
        let (q, n, f) = (self.typed.0.clone(), self.tab().items.len(), self.tab().focus);
        let one = q.chars().all(|c| q.starts_with(c));
        let q: String = if one { q.chars().take(1).collect() } else { q };
        if n == 0 { return }
        let from = if one && !self.tab().sel.is_empty() { f + 1 } else { f };
        if let Some(i) = (0..n).map(|i| (from + i) % n).find(|i| self.tab().items[*i].name.to_lowercase().starts_with(&q)) { self.select(Some(i), Keys::default()); self.reveal(true) }
    }
    fn pressed(&mut self, k: VIRTUAL_KEY, keys: Keys) {
        let l = |c: char| k.0 == c as u16;
        if let Some(q) = &mut self.question {
            match k { VK_LEFT | VK_RIGHT | VK_TAB => { q.sel = 1 - q.sel; self.dirty |= PEEK } VK_RETURN => { let y = q.sel == 1; self.answer(y) } VK_ESCAPE => self.answer(false), _ => {} }
            return
        }
        if let Some(m) = &mut self.menu {
            let can: Vec<usize> = (0..m.rows.len()).filter(|i| matches!(m.rows[*i].2, Row::Do(..))).collect();
            let at = m.sel.and_then(|s| can.iter().position(|c| *c == s));
            self.dirty |= MENU;
            match k {
                VK_DOWN => m.sel = Some(can[at.map_or(0, |a| (a + 1) % can.len())]),
                VK_UP => m.sel = Some(can[at.map_or(can.len() - 1, |a| (a + can.len() - 1) % can.len())]),
                VK_RETURN => { let c = m.sel.and_then(|i| if let Row::Do(.., c) = &m.rows[i].2 { Some(*c) } else { None }); self.shut(); if let Some(c) = c { self.command(c) } }
                VK_ESCAPE => self.shut(),
                _ => {}
            }
            return
        }
        if let Some(e) = &mut self.edit {
            if keys.alt { return }
            match k {
                VK_RETURN => return self.enter(),
                VK_ESCAPE => { let find = e.what == What::Find; self.stop_edit(false); if find { self.act(Act::Clear) } return }
                VK_TAB => return self.stop_edit(true),
                VK_DOWN if e.what == What::Find => { self.look_for(); self.stop_edit(false); return self.step(VK_HOME, Keys::default()) }
                _ if keys.ctrl && (l('C') || l('X')) => { let t = e.line.chosen(); if !t.is_empty() { if !crate::testing() { crate::start::clip(&t) } if l('X') { e.line.put(""); self.wrote() } } return }
                _ if keys.ctrl && l('V') => { let t = crate::start::pasted(); e.line.put(&t); return self.wrote() }
                _ => if e.line.key(k, keys.ctrl, keys.shift) { let changed = matches!(k, VK_BACK | VK_DELETE); self.dirty |= EDIT; if changed { self.wrote() } return }
            }
            if !keys.ctrl { return }
        }
        if self.peek { match k { VK_SPACE | VK_ESCAPE => return self.peek_at(false), VK_RETURN => { self.peek_at(false); return self.open(false) } VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {} _ => {} } }
        match k {
            VK_LEFT if keys.alt => self.hop(true), VK_RIGHT if keys.alt => self.hop(false), VK_UP if keys.alt => self.up(),
            VK_RETURN if keys.alt => self.command(Cmd::Properties),
            VK_LEFT if self.sizing() && !self.tab().flat => {
                let (i, t) = (self.tab().focus, self.tab());
                let Some(e) = t.items.get(i) else { return };
                if t.open.contains(&e.path) { self.twist(i, Some(false)) } else if let Some(up) = (0..i).rev().find(|j| t.items[*j].deep < e.deep) { self.select(Some(up), Keys::default()); self.reveal(true) }
            }
            VK_RIGHT if self.sizing() && !self.tab().flat => { let i = self.tab().focus; self.twist(i, Some(true)) }
            VK_LEFT | VK_RIGHT if self.shape() != View::Grid => {}
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => self.step(k, keys),
            VK_RETURN => self.open(keys.ctrl),
            VK_BACK => self.hop(true),
            VK_DELETE => self.delete(keys.shift),
            VK_SPACE if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_millis(900)) => { self.typed.0.clear(); if keys.ctrl { let f = self.tab().focus; self.select(Some(f), keys) } else { self.peek_at(true) } }
            VK_F2 => self.rename(), VK_F5 => self.command(Cmd::Again), VK_F3 => self.write(What::Find), VK_F4 => self.write(What::Address), VK_F6 => self.write(What::Address),
            VK_ESCAPE => { if !self.tab().q.is_empty() { self.act(Act::Clear) } else if !self.cut.is_empty() { self.cut.clear(); hand::let_go(); self.dirty |= MAIN } else { self.select(None, Keys::default()) } }
            VK_TAB if keys.ctrl => { let n = self.tabs.len(); let i = (self.cur + if keys.shift { n - 1 } else { 1 }) % n; self.to_tab(i) }
            VK_APPS => { let i = self.tab().focus; let (r, m, s) = (self.cell(i), self.lay().2, self.tab().scroll); let on = !self.tab().sel.is_empty(); self.menu_at(m.x + r.x + 40., m.y + r.y - s + 30., on.then_some(i)) }
            _ if keys.alt && l('D') => self.write(What::Address),
            _ if keys.ctrl && keys.shift && l('N') => self.new_folder(),
            _ if keys.ctrl && !keys.alt => match k.0 as u8 {
                b'A' => { let n = self.tab().items.len(); self.t().sel = (0..n).collect(); self.dirty |= MAIN | FOOT }
                b'C' => self.copy(false), b'X' => self.copy(true), b'V' => self.paste(), b'Z' => self.take_back(),
                b'F' | b'E' => self.write(What::Find), b'L' => self.write(What::Address), b'T' => self.act(Act::Plus), b'W' => { let c = self.cur; self.shut_tab(c) }
                b'H' => self.command(Cmd::Hidden), b'R' => self.command(Cmd::Again),
                b'N' => { let at = self.tab().at.dir(); if !crate::testing() { super::start(at.map(|p| p.to_string_lossy().into_owned()).as_deref()) } }
                b'1' => self.change_view(View::Grid), b'2' => self.change_view(View::List), b'3' => self.change_view(View::Size),
                _ => {}
            },
            _ => {}
        }
    }
    fn over(&mut self, v: Vec<PathBuf>, x: f32, y: f32, k: Keys, now: bool) -> Result<()> {
        let m = self.lay().2;
        let bin = |p: &Place| *p == Place::Bin;
        // A folder in the list, a place at the side, a tab, or what is open.
        let (to, mark) = match (self.hits.iter().flatten().rev().find(|h| h.0.has(x, y)).cloned(), self.at(x, y)) {
            (Some((r, Act::Go(p))), _) => (Some(p), Some(r)),
            (Some((r, Act::Tab(i))), _) => (Some(self.tabs[i].at.clone()), Some(r)),
            (_, Some(i)) if self.tab().items[i].dir && self.tab().at != Place::Bin => { let r = self.cell(i); (Some(Place::Dir(self.tab().items[i].path.clone())), Some(rect(m.x + r.x, m.y + r.y - self.tab().scroll, r.w, r.h))) }
            _ if m.has(x, y) => (Some(self.tab().at.clone()), None),
            _ => (None, None),
        };
        let land = match &to {
            Some(p) if bin(p) => v.iter().any(|p| !self.needed.has(p)).then_some(false),
            Some(Place::Dir(d)) => hand::landing(&v, d, k.ctrl, k.shift).map(|copy| copy || v.iter().all(|p| self.needed.has(p))),
            _ => None,
        };
        super::LAND.set(land);
        self.drop = mark.filter(|_| land.is_some());
        self.mark()?;
        if now { if let (Some(copy), Some(to)) = (land, to) { match to { Place::Bin => self.ask(Job::Delete(v)), Place::Dir(d) => self.ask(if copy { Job::Copy(v, d) } else { Job::Move(v, d) }), _ => {} } } self.drop = None; self.mark()? }
        Ok(())
    }

    /// For tests: everything that can be seen, in words.
    pub fn state(&self) -> String {
        let t = self.tab();
        let r = |r: &Rect| [r.x, r.y, r.w, r.h];
        serde_json::json!({
            "place": format!("{:?}", t.at), "view": format!("{:?}", self.kept.view), "ready": matches!(t.state, State::Ready), "wrong": if let State::Wrong(w) = &t.state { w.as_str() } else { "" }, "busy": self.busy, "finding": t.finding, "q": t.q, "tabs": self.tabs.iter().map(|t| self.name_of(&t.at)).collect::<Vec<_>>(), "tab": self.cur,
            "items": t.items.iter().take(500).map(|e| e.name.clone()).collect::<Vec<_>>(), "sizes": t.items.iter().take(500).map(|e| e.size).collect::<Vec<_>>(), "deep": t.items.iter().take(500).map(|e| e.deep).collect::<Vec<_>>(), "count": t.items.len(),
            "sel": t.sel.iter().collect::<Vec<_>>(), "focus": t.focus, "scroll": t.scroll, "height": self.height(), "note": self.note, "work": self.work, "peek": self.peek, "question": self.question.as_ref().map(|q| (q.line.clone(), q.small.clone(), q.sel)), "answers": self.question.as_ref().map(|_| self.answers().iter().map(r).collect::<Vec<_>>()), "hover": self.hover, "drop": self.drop.map(|d| r(&d)),
            "edit": self.edit.as_ref().map(|e| (format!("{:?}", e.what), e.line.text(), e.line.chosen(), r(&e.at))),
            "menu": self.menu.as_ref().map(|m| m.rows.iter().filter_map(|x| match &x.2 { Row::Do(_, s, ..) => Some((s.clone(), [m.at.x + 40., m.at.y + x.0 + x.1 / 2.])), Row::Word(s) => Some((s.clone(), [0., 0.])), _ => None }).collect::<Vec<_>>()),
            "hits": self.hits.iter().flatten().map(|h| (format!("{:?}", h.1), r(&h.0))).collect::<Vec<_>>(), "main": r(&self.lay().2), "cells": (0..t.items.len().min(60)).map(|i| r(&self.cell(i))).collect::<Vec<_>>(),
            "tree": t.tree.as_ref().map(|w| (w.0.done(), w.0.total())), "drives": self.drives.len(), "binned": self.binned, "pics": self.pics.count(),
        }).to_string()
    }
}

pub fn tell(h: isize) -> impl Fn(News) + Send + Sync + Clone + 'static {
    move |n| { let b = Box::into_raw(Box::new(n)); if unsafe { PostMessageW(Some(HWND(h as _)), super::WM_NEWS, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) } }
}
/// Puts another list in the place of the one before. What was selected stays so, wherever it is now.
fn set(t: &mut Tab, v: Vec<Entry>) {
    let mut on: HashSet<PathBuf> = std::mem::take(&mut t.want).into_iter().collect();
    if on.is_empty() { on = t.sel.iter().filter_map(|i| t.items.get(*i)).map(|e| e.path.clone()).collect() }
    let first = t.sel.iter().next().copied();
    t.items = v;
    t.sel = if on.is_empty() { Default::default() } else { t.items.iter().enumerate().filter(|(_, e)| on.contains(&e.path)).map(|x| x.0).collect() };
    let last = t.items.len().saturating_sub(1);
    t.focus = t.sel.iter().next().copied().or(first).unwrap_or(t.focus).min(last);
    t.anchor = t.focus;
}
/// So many rows of one folder are shown.
const ROWS: usize = 400;
fn branch(tree: &Tree, t: &Tab, dir: &Path, deep: u8, hue: u8, out: &mut Vec<Entry>, ask: &mut Vec<PathBuf>) {
    let mut v: Vec<Entry> = tree.folders(dir).into_iter().map(|(name, size, files)| Entry { path: dir.join(&name), name, dir: true, size, files, ..Default::default() }).collect();
    match t.inside.get(dir) { Some(f) => v.extend(f.iter().map(|e| Entry { files: 1, ..e.clone() })), None => ask.push(dir.into()) }
    v.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    v.truncate(ROWS);
    for e in v {
        let hue = if deep == 0 { t.hues.get(&e.name).copied().unwrap_or(59) } else { hue };
        let open = e.dir && t.open.contains(&e.path);
        let p = e.path.clone();
        out.push(Entry { deep, hue, ..e });
        if open && deep < 60 { branch(tree, t, &p, deep + 1, hue, out, ask) }
    }
}
/// Where an address leads, and what is to be selected there.
fn address(s: &str) -> Option<(Place, Option<PathBuf>)> {
    let s = s.trim().trim_matches('"').trim();
    let mut out = String::new();
    // %APPDATA% and the like.
    for (i, p) in s.split('%').enumerate() { if i % 2 == 1 && !p.is_empty() { out += &std::env::var(p).unwrap_or(format!("%{p}%")) } else { out += p } }
    let l = out.to_lowercase();
    if l.is_empty() || l == "home" || l == "~" { return Some((Place::Home, None)) }
    if l == "recycle bin" || l.contains("645ff040-5081-101b-9f08-00aa002f954e") { return Some((Place::Bin, None)) }
    let out = if out.len() == 2 && out.ends_with(':') { out + "\\" } else { out };
    let p = PathBuf::from(out.replace('/', "\\"));
    if !p.is_absolute() { return None }
    let p = p.components().collect::<PathBuf>();
    if p.is_dir() { return Some((if disk::same(&p, &disk::home()) { Place::Home } else { Place::Dir(p) }, None)) }
    if p.exists() { return Some((Place::Dir(p.parent()?.into()), Some(p))) }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        let sys = PathBuf::from(std::env::var("SystemRoot").unwrap());
        assert_eq!(address("%SystemRoot%"), Some((Place::Dir(sys.clone()), None)));
        assert_eq!(address(&format!(" \"{}\\explorer.exe\" ", sys.display())), Some((Place::Dir(sys.clone()), Some(sys.join("explorer.exe")))));
        assert_eq!((address("c:"), address("~"), address("nowhere"), address("C:\\no-such-folder-here")), (Some((Place::Dir("c:\\".into()), None)), Some((Place::Home, None)), None, None));
    }
    #[test]
    fn a_search_goes_through_everything_and_can_be_stopped() {
        let r = std::env::temp_dir().join(format!("glassbar-hunt-{}", std::process::id()));
        for p in ["Holiday 2026/beach one.jpg", "Holiday 2026/deep/Beach two.JPG", "other/one.txt"] { let p = r.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, "x").unwrap() }
        let go = |q: &str, stop: bool| { let v = std::cell::RefCell::new((vec![], 0)); hunt(r.clone(), q, false, Arc::new(AtomicBool::new(stop)), |e, end| { let mut v = v.borrow_mut(); v.0.extend(e.into_iter().map(|e| e.name)); v.1 += end as u32 }); let mut v = v.into_inner(); v.0.sort(); v };
        assert_eq!(go("beach", false), (vec!["Beach two.JPG".into(), "beach one.jpg".to_string()], 1));
        assert_eq!(go("one beach", false).0, ["beach one.jpg"]);
        assert_eq!(go("holi", false).0, ["Holiday 2026"]);
        assert_eq!(go("beach", true), (vec![], 0));
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn what_was_selected_stays_selected() {
        let e = |n: &str| Entry { name: n.into(), path: n.into(), ..Default::default() };
        let mut t = Tab::new(Place::Home);
        set(&mut t, vec![e("a"), e("b"), e("c")]);
        t.sel = [1].into();
        set(&mut t, vec![e("0"), e("a"), e("b"), e("c")]);
        assert_eq!((t.sel.iter().copied().collect::<Vec<_>>(), t.focus), (vec![2], 2));
        // It is deleted: nothing is selected, and the keys go on from there.
        set(&mut t, vec![e("0"), e("a"), e("c")]);
        assert_eq!((t.sel.len(), t.focus), (0, 2));
        set(&mut t, vec![]);
        assert_eq!(t.focus, 0);
    }
}
