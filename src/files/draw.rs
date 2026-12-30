//! How the file manager looks. The compositor moves and scrolls; here are only the pictures that it moves.

use super::disk::{self, Key};
use super::view::*;
use crate::gfx::*;
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{ContainerVisual, SpriteVisual, Visual};
use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;
use windows_numerics::{Vector2, Vector3};

pub const TABS: f32 = 40.;
const NAV: f32 = 48.;
const FOOTER: f32 = 30.;
const GAP: f32 = 4.;
const LINE: Rgba = (255, 255, 255, 0.1);
/// The parts of the size view, the largest first.
const HUES: [Rgba; 8] = [(242, 119, 93, 1.), (251, 183, 64, 1.), (69, 201, 176, 1.), (90, 163, 255, 1.), (169, 139, 255, 1.), (240, 120, 182, 1.), (160, 205, 90, 1.), (150, 165, 190, 1.)];
fn hue(i: u8) -> Rgba { HUES[(i as usize).min(HUES.len() - 1)] }

pub struct Layers {
    top: Layer, side: Layer, head: Layer, foot: Layer, pub drop: Layer, view: ContainerVisual, roll: ContainerVisual, wrap: ContainerVisual, leaf: Layer, lift: Layer, thumb: Layer, edit: Layer, caret: SpriteVisual, menu: Layer, peek: Layer,
    /// Which part of the list is painted, and from where to where it is being scrolled.
    painted: (f32, f32), way: (f32, f32), lifted: (f32, f32), blinking: bool, /// Another folder has been opened, and that may be seen.
    pub fresh: bool,
}
pub type Ground = (DesktopWindowTarget, ContainerVisual);

fn put(v: &impl Interface, x: f32, y: f32) -> Result<()> { v.cast::<Visual>()?.SetOffset(Vector3 { X: x, Y: y, Z: 0. }) }
fn soft(c: Rgba, a: f32) -> Rgba { (c.0, c.1, c.2, a) }

impl App {
    // ---------- where everything is ----------

    /// The side, the line above the list, the list, and the line at the bottom.
    pub fn lay(&self) -> (Rect, Rect, Rect, Rect) {
        let (y, w) = (TABS + NAV, if self.w >= 720. { 196. } else { 54. });
        let h = (self.high - y - FOOTER).max(10.);
        let top = if self.tab().at == Place::Bin && self.tab().q.is_empty() { 46. } else { 0. } + match self.shape() { View::Grid => 0., View::List => 34., View::Size => 106. };
        let m = (self.w - w).max(10.);
        (rect(0., y, w, h), rect(w, y, m, top), rect(w, y + top, m, (h - top).max(10.)), rect(0., self.high - FOOTER, self.w, FOOTER))
    }
    /// What is found, and what was deleted, has no sizes to compare.
    pub fn shape(&self) -> View { if self.view() == View::Size && !self.sizing() { View::List } else { self.view() } }
    pub fn cols(&self) -> usize { (((self.lay().2.w - 28. + GAP) / (112. + GAP)) as usize).max(1) }
    pub fn cell(&self, i: usize) -> Rect {
        let w = self.lay().2.w;
        match self.shape() {
            View::Grid => { let c = self.cols(); let cw = (w - 28. - GAP * (c - 1) as f32) / c as f32; rect(14. + (i % c) as f32 * (cw + GAP), 12. + (i / c) as f32 * (126. + GAP), cw, 126.) }
            View::List => rect(10., 4. + i as f32 * 34., w - 20., 34.),
            View::Size => rect(14., 4. + i as f32 * 32., w - 28., 32.),
        }
    }
    pub fn height(&self) -> f32 { let n = self.tab().items.len(); if n == 0 { 0. } else { self.cell(n - 1).bottom() + 12. } }
    pub fn aim(&self) -> f32 { self.tab().scroll }
    fn thumb_at(&self) -> Option<Rect> {
        let (m, all) = (self.lay().2, self.height());
        if all <= m.h + 1. { return None }
        let h = (m.h * m.h / all).max(30.);
        Some(rect(m.right() - 11., m.y + 2. + (m.h - 4. - h) * self.tab().scroll / (all - m.h), 11., h))
    }
    pub fn thumb(&self, x: f32, y: f32) -> bool { self.thumb_at().is_some_and(|r| r.has(x, y)) }
    pub fn scroll(&mut self, y: f32, how: Go) {
        let (m, all) = (self.lay().2, self.height());
        let y = (y.clamp(0., (all - m.h).max(0.)) * self.s).round() / self.s;
        let was = self.t().scroll;
        self.t().scroll = y;
        let thumb = self.thumb_at();
        let Some(l) = &mut self.l else { return };
        let how = if (y - was).abs() > m.h * 2.5 { Go::Jump } else { how };
        // While it is on its way, everything between has to be there.
        l.way = if how == Go::Jump { (y, y) } else { (l.way.0.min(was).min(y).max(y - m.h * 2.5), l.way.1.max(was).max(y).min(y + m.h * 2.5)) };
        if l.way.0 < l.painted.0 && l.painted.0 > 0. || l.way.1 + m.h > l.painted.1 && l.painted.1 < all { self.dirty |= MAIN }
        let _ = self.g.v3(&l.roll.cast().unwrap(), "Offset", 0., -y, 0., how);
        let _ = l.thumb.v.SetIsVisible(thumb.is_some());
        if let Some(t) = thumb { let _ = self.g.v3(&l.thumb.v.cast().unwrap(), "Offset", t.x, t.y, 0., how); }
        if y != was && self.hover.take().is_some() { self.lift() }
    }
    /// The light under the pointer.
    pub fn lift(&mut self) {
        let r = self.hover.map(|i| self.cell(i));
        let (g, c, Some(l)) = (&self.g, self.look.soft, &mut self.l) else { return };
        let _ = (|| -> Result<()> {
            l.lift.v.SetIsVisible(r.is_some())?;
            let Some(r) = r else { return Ok(()) };
            if l.lifted != (r.w, r.h) { l.lifted = (r.w, r.h); l.lift.paint(g, r.w, r.h, |p| p.fill(rect(0., 0., r.w, r.h), 9., c))? }
            put(&l.lift.v, r.x, r.y)
        })();
    }
    /// The frame around what would take in the things that are carried.
    pub fn mark(&mut self) -> Result<()> {
        let (r, g, a, Some(l)) = (self.drop, &self.g, self.look.accent, &mut self.l) else { return Ok(()) };
        l.drop.v.SetIsVisible(r.is_some())?;
        let Some(r) = r else { return Ok(()) };
        l.drop.paint(g, r.w, r.h, |p| { p.fill(rect(1., 1., r.w - 2., r.h - 2.), 9., soft(a, 0.3)); p.outline(rect(1., 1., r.w - 2., r.h - 2.), 9., 1.5, a) })?;
        put(&l.drop.v, r.x, r.y)
    }

    // ---------- painting ----------

    fn build(&mut self) -> Result<()> {
        if self.ground.is_none() { let (t, root) = self.g.attach(self.h)?; root.SetRelativeSizeAdjustment(Vector2 { X: 1., Y: 1. })?; self.ground = Some((t, root)) }
        let g = &self.g;
        let root = &self.ground.as_ref().unwrap().1;
        root.Children()?.RemoveAll()?;
        root.Children()?.InsertAtTop(&g.pane(&self.look.skin)?)?;
        let ui = g.c.CreateContainerVisual()?;
        ui.SetScale(Vector3 { X: self.s, Y: self.s, Z: 1. })?;
        root.Children()?.InsertAtTop(&ui)?;
        let n = || Layer::new(g);
        let new = || g.c.CreateContainerVisual();
        let l = Layers { top: n()?, side: n()?, head: n()?, foot: n()?, drop: n()?, view: new()?, roll: new()?, wrap: new()?, leaf: n()?, lift: n()?, thumb: n()?, edit: n()?, caret: g.caret(self.look.accent)?, menu: n()?, peek: n()?, painted: (0., 0.), way: (0., 0.), lifted: (0., 0.), blinking: false, fresh: false };
        l.view.SetClip(&g.c.CreateInsetClip()?)?;
        l.view.Children()?.InsertAtTop(&l.roll)?;
        l.roll.Children()?.InsertAtTop(&l.lift.v)?;
        l.roll.Children()?.InsertAtTop(&l.wrap)?;
        l.wrap.Children()?.InsertAtTop(&l.leaf.v)?;
        l.edit.v.Children()?.InsertAtTop(&l.caret)?;
        for v in [l.view.cast::<Visual>()?, l.thumb.v.cast()?, l.side.v.cast()?, l.head.v.cast()?, l.foot.v.cast()?, l.top.v.cast()?, l.edit.v.cast()?, l.drop.v.cast()?, l.menu.v.cast()?, l.peek.v.cast()?] { ui.Children()?.InsertAtTop(&v)? }
        for v in [&l.lift, &l.edit, &l.drop, &l.menu, &l.peek] { v.v.SetIsVisible(false)? }
        self.l = Some(l);
        let y = self.tab().scroll;
        self.scroll(y, Go::Jump);
        Ok(())
    }
    /// Paints what has changed since the last time.
    pub fn flush(&mut self) -> Result<()> {
        if self.dirty == 0 { return Ok(()) }
        if self.l.is_none() { self.build()?; self.dirty = ALL }
        let d = std::mem::take(&mut self.dirty);
        if d & TOP != 0 { self.paint_top()? }
        if d & SIDE != 0 { self.paint_side()? }
        if d & HEAD != 0 { self.paint_head()? }
        if d & MAIN != 0 { self.paint_main()?; self.lift() }
        if d & FOOT != 0 { self.paint_foot()? }
        if d & (EDIT | TOP | MAIN) != 0 { self.paint_edit()? }
        if d & MENU != 0 { self.paint_menu()? }
        if d & PEEK != 0 { self.paint_peek()? }
        Ok(())
    }
    /// Darker, or in a light window lighter: where something can be written, and the edges.
    fn well(&self, a: f32) -> Rgba { if self.look.fg.0 > 128 { (0, 0, 0, a) } else { (255, 255, 255, (a * 1.9).min(0.9)) } }

    fn paint_top(&mut self) -> Result<()> {
        let name = self.name_of(&self.tab().at);
        if self.set_title(&name) { unsafe { let _ = SetWindowTextW(self.h, &HSTRING::from(name.as_str())); } }
        let (l, w, n) = (self.look, self.w, self.tabs.len());
        let mut hits: Vec<(Rect, Act)> = vec![];
        let hot = |a: &Act| self.hot.as_ref() == Some(a);
        // The buttons of the window.
        let knobs = [(Act::Min, '\u{E921}'), (Act::Max, if unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(self.h) }.as_bool() { '\u{E923}' } else { '\u{E922}' }), (Act::Close, '\u{E8BB}')].into_iter().enumerate().map(|(i, (a, c))| (rect(w - 138. + i as f32 * 46., 0., 46., 36.), a, c)).collect::<Vec<_>>();
        let tw = ((w - 138. - 60.) / n as f32 - 4.).clamp(46., 190.);
        let tabs: Vec<_> = self.tabs.iter().enumerate().map(|(i, t)| (rect(8. + i as f32 * (tw + 4.), 7., tw, 33.), self.sign_of(&t.at), if t.q.is_empty() { self.name_of(&t.at) } else { format!("“{}”", t.q) })).collect();
        let plus = rect(8. + n as f32 * (tw + 4.), 8., 30., 28.);
        let (y, back) = (TABS + 8., self.tab().can());
        let nav = [(Act::Back, '\u{E72B}', back.0), (Act::Forth, '\u{E72A}', back.1), (Act::Up, '\u{E74A}', self.above().is_some())];
        let v = self.view();
        let tools = [(Act::Folder, '\u{E8F4}', false, matches!(self.tab().at, Place::Dir(_))), (Act::View(View::Grid), '\u{F0E2}', v == View::Grid, true), (Act::View(View::List), '\u{E8FD}', v == View::List, true), (Act::View(View::Size), '\u{E9D2}', v == View::Size, true)];
        let tx = w - 10. - 4. * 36.;
        let fw = if w >= 900. { 210. } else { 150. };
        let find = rect(tx - 8. - fw, y, fw, 32.);
        let crumbs = rect(10. + 3. * 36. + 4., y, find.x - 10. - (10. + 3. * 36. + 4.), 32.);
        // Every folder on the way here. If they are too many, the first ones make room.
        let mut way: Vec<(String, Place)> = vec![];
        match &self.tab().at {
            Place::Dir(d) => {
                let home = disk::home();
                let mut p = Some(d.as_path());
                while let Some(x) = p { if disk::same(x, &home) { break } if !x.as_os_str().is_empty() { way.push((self.name_of(&Place::Dir(x.into())), Place::Dir(x.into()))) } p = x.parent() }
                if p.is_some() { way.push(("Home".into(), Place::Home)) }
                way.reverse()
            }
            p => way.push((name.clone(), p.clone())),
        }
        let mut wide: Vec<f32> = way.iter().enumerate().map(|(i, c)| (self.g.measure(&c.0, 14., i + 1 == way.len()) + 16.).min(260.)).collect();
        let mut cut = false;
        while way.len() > 1 && wide.iter().sum::<f32>() + 14. * way.len() as f32 + if cut { 22. } else { 0. } > crumbs.w - 40. { way.remove(0); wide.remove(0); cut = true }
        let address = self.edit.as_ref().is_some_and(|e| e.what == What::Address);
        let finding = self.edit.as_ref().is_some_and(|e| e.what == What::Find);
        let q = self.tab().q.clone();
        let (well, dark, focused) = (self.well(0.22), self.well(0.18), self.focused);
        for (r, a, _) in &knobs { hits.push((*r, a.clone())) }
        for (i, t) in tabs.iter().enumerate() { hits.push((t.0, Act::Tab(i))); if tw > 80. { hits.push((rect(t.0.right() - 28., t.0.y + 5., 24., 24.), Act::Shut(i))) } }
        hits.push((plus, Act::Plus));
        for (i, (a, _, can)) in nav.iter().enumerate() { if *can { hits.push((rect(10. + i as f32 * 36., y, 32., 32.), a.clone())) } }
        for (i, (a, _, _, can)) in tools.iter().enumerate() { if *can { hits.push((rect(tx + i as f32 * 36., y, 32., 32.), a.clone())) } }
        hits.push((crumbs, Act::Address));
        let mut x = crumbs.x + 6. + if cut { 22. } else { 0. };
        let mut spots = vec![];
        for (c, cw) in way.iter().zip(&wide) { let r = rect(x, y + 3., *cw, 26.); spots.push((r, c.0.clone(), c.1.clone())); hits.push((r, Act::Go(c.1.clone()))); x += cw + 14. }
        hits.push((find, Act::Find));
        if !q.is_empty() { hits.push((rect(find.right() - 28., y + 4., 24., 24.), Act::Clear)) }
        let cur = self.cur;
        let g = &self.g;
        self.l.as_mut().unwrap().top.paint(g, w, TABS + NAV, |p| {
            p.fill(rect(0., 0., w, TABS), 0., dark);
            for (r, a, c) in &knobs { if hot(a) { p.fill(*r, 0., if *a == Act::Close { (229, 72, 77, 1.) } else { l.soft2 }) } p.icon(*c, *r, 10., if *a == Act::Close && hot(a) { (255, 255, 255, 1.) } else if focused { l.fg } else { l.dim }) }
            p.fill(rect(0., TABS, w, NAV), 0., l.soft);
            for (i, (r, c, t)) in tabs.iter().enumerate() {
                let on = i == cur;
                if on { p.clip(rect(r.x, r.y, r.w, r.h)); p.fill(rect(r.x, r.y, r.w, r.h + 12.), 9., l.soft); p.free() } else if hot(&Act::Tab(i)) || hot(&Act::Shut(i)) { p.fill(rect(r.x, r.y, r.w, r.h - 4.), 8., l.soft) }
                let ink = if on { l.fg } else { l.dim };
                p.icon(*c, rect(r.x + 9., r.y, 20., r.h), 15., ink);
                p.text(t, rect(r.x + 36., r.y - 1., r.w - if tw > 80. { 66. } else { 40. }, r.h), 14., false, ink, Align::Left);
                if tw > 80. { let k = rect(r.right() - 28., r.y + 5., 24., 24.); if hot(&Act::Shut(i)) { p.fill(k, 6., l.soft2) } if on || hot(&Act::Tab(i)) || hot(&Act::Shut(i)) { p.icon('\u{E711}', k, 9., ink) } }
            }
            if hot(&Act::Plus) { p.fill(plus, 7., l.soft2) }
            p.icon('\u{E710}', plus, 12., l.dim);
            for (i, (a, c, can)) in nav.iter().enumerate() { let r = rect(10. + i as f32 * 36., y, 32., 32.); if *can && hot(a) { p.fill(r, 8., l.soft2) } p.icon(*c, r, 14., if *can { l.fg } else { soft(l.fg, 0.28) }) }
            for (i, (a, c, on, can)) in tools.iter().enumerate() { let r = rect(tx + i as f32 * 36., y, 32., 32.); if *on || *can && hot(a) { p.fill(r, 8., if *on { l.soft2 } else { l.soft }) } if *a == Act::View(View::Size) { for (k, w) in [15., 11., 6.].into_iter().enumerate() { p.fill(rect(r.x + 8.5, r.y + 10. + k as f32 * 5., w, 2.), 1., l.fg) } } else { p.icon(*c, r, 16., if *can { l.fg } else { soft(l.fg, 0.28) }) } }
            p.fill(crumbs, 9., well);
            if !address {
                if cut { p.text("…", rect(crumbs.x + 6., y, 22., 31.), 14., false, l.dim, Align::Center) }
                for (i, (r, t, a)) in spots.iter().enumerate() {
                    let last = i + 1 == spots.len();
                    if hot(&Act::Go(a.clone())) { p.fill(*r, 6., l.soft2) }
                    p.text(t, rect(r.x + 8., r.y - 1., r.w - 14., r.h), 14., last, l.fg, Align::Left);
                    if !last { p.icon('\u{E76C}', rect(r.right(), y, 14., 32.), 8., l.dim) }
                }
            }
            p.fill(find, 9., well);
            p.icon('\u{E721}', rect(find.x + 6., y, 24., 32.), 13., l.dim);
            if !finding { p.text(if q.is_empty() { "Search here" } else { &q }, rect(find.x + 34., y - 1., find.w - 64., 32.), 14., false, if q.is_empty() { l.dim } else { l.fg }, Align::Left) }
            if !q.is_empty() { let k = rect(find.right() - 28., y + 4., 24., 24.); if hot(&Act::Clear) { p.fill(k, 6., l.soft2) } p.icon('\u{E711}', k, 9., l.fg) }
            p.fill(rect(0., TABS + NAV - 1., w, 1.), 0., LINE);
        })?;
        super::TOP.with(|t| *t.borrow_mut() = (self.s, hits.iter().filter(|h| h.0.y < TABS).map(|h| h.0).collect(), knobs[1].0));
        (self.bars.0, self.bars.1) = (crumbs, find);
        self.hits[0] = hits;
        Ok(())
    }

    fn paint_side(&mut self) -> Result<()> {
        let (r, l) = (self.lay().0, self.look);
        let wide = r.w > 100.;
        let mut rows: Vec<(char, String, Place, f32, Option<f32>, String)> = vec![];
        let mut y = 10.;
        rows.push(('\u{E80F}', "Home".into(), Place::Home, y, None, String::new()));
        for (c, n, p) in &self.places { y += 34.; rows.push((*c, n.to_string(), Place::Dir(p.clone()), y, None, String::new())) }
        y += 34.;
        let label = y + 6.;
        if wide { y += 28. } else { y += 10. }
        for d in &self.drives { rows.push(('\u{EDA2}', d.name.clone(), Place::Dir(d.path.clone()), y, (d.all > 0).then(|| 1. - d.free as f32 / d.all as f32), String::new())); y += if wide { 42. } else { 34. } }
        y += 8.;
        rows.push(('\u{E74D}', "Recycle Bin".into(), Place::Bin, y, None, if self.binned > 0 { disk::count(self.binned) } else { String::new() }));
        // Where it is, or the nearest place above that.
        let here = self.tab().at.clone();
        let on = rows.iter().position(|x| x.2 == here).or_else(|| if let Place::Dir(h) = &here { rows.iter().enumerate().filter_map(|(i, x)| if let Place::Dir(d) = &x.2 { disk::inside(h, d).then(|| (d.as_os_str().len(), i)) } else { None }).max().map(|x| x.1) } else { None });
        self.hits[1] = rows.iter().map(|x| (rect(8., r.y + x.3, r.w - 16., 32.), Act::Go(x.2.clone()))).collect();
        let (dark, g, hot) = (self.well(0.1), &self.g, self.hot.clone());
        self.l.as_mut().unwrap().side.paint(g, r.w, r.h, |p| {
            p.fill(rect(0., 0., r.w, r.h), 0., dark);
            p.fill(rect(r.w - 1., 0., 1., r.h), 0., LINE);
            if wide { p.text("This PC", rect(18., label, 120., 20.), 11.5, true, l.dim, Align::Left) }
            for (i, (c, n, a, y, full, more)) in rows.iter().enumerate() {
                let b = rect(8., *y, r.w - 16., 32.);
                if on == Some(i) { p.fill(b, 8., soft(l.accent, 0.26)) } else if hot == Some(Act::Go(a.clone())) { p.fill(b, 8., l.soft) }
                p.icon(*c, rect(if wide { 18. } else { 17. }, *y, 20., 32.), 16., if on == Some(i) { l.accent } else { l.fg });
                if !wide { continue }
                p.text(n, rect(48., *y - 1., b.right() - 56. - if more.is_empty() { 0. } else { 34. }, 32.), 14., false, l.fg, Align::Left);
                if !more.is_empty() { p.text(more, rect(b.right() - 70., *y, 62., 31.), 12., false, l.dim, Align::Right) }
                if let Some(v) = full { let t = rect(48., *y + 32., b.right() - 58., 4.); p.fill(t, 2., l.soft2); p.fill(rect(t.x, t.y, (t.w * v).max(4.), 4.), 2., if *v > 0.92 { l.amber } else { l.accent }) }
            }
        })?;
        put(&self.l.as_ref().unwrap().side.v, 0., r.y)
    }

    fn paint_head(&mut self) -> Result<()> {
        let (r, l, shape) = (self.lay().1, self.look, self.shape());
        let mut hits: Vec<(Rect, Act)> = vec![];
        let y0 = if self.tab().at == Place::Bin && self.tab().q.is_empty() { 46. } else { 0. };
        let some = !self.tab().items.is_empty();
        let bins = [("Put all back", Act::Restore, 10., 124.), ("Empty the Recycle Bin", Act::Empty, 142., 176.)];
        let picked = !self.tab().sel.is_empty();
        if y0 > 0. && some { for b in &bins { hits.push((rect(r.x + b.2, r.y + 8., b.3, 30.), b.1.clone())) } }
        let list = self.columns(r.w);
        let bin = self.tab().at == Place::Bin;
        let names = [("Name", Key::Name), (if bin { "Deleted" } else { "Changed" }, Key::When), ("Size", Key::Size), (if bin { "It was in" } else if !self.tab().q.is_empty() { "Folder" } else { "Kind" }, Key::Kind)];
        if shape == View::List { for ((x, w), n) in list.iter().zip(&names) { if *w > 0. { hits.push((rect(r.x + x - 6., r.y + y0, *w, 33.), Act::Sort(n.1))) } } }
        let flats = [("Folders", false, rect(r.w - 210., 12., 84., 28.)), ("Biggest files", true, rect(r.w - 124., 12., 108., 28.))];
        let (mut title, mut line, mut parts) = (String::new(), String::new(), vec![]);
        if shape == View::Size {
            for f in &flats { hits.push((rect(r.x + f.2.x, r.y + f.2.y, f.2.w, f.2.h), Act::Flat(f.1))) }
            title = self.name_of(&self.tab().at);
            if let (Some(w), Some(d)) = (&self.tab().tree, self.tab().at.dir()) {
                let (n, files) = w.0.of(&d).unwrap_or_default();
                let missing = w.0.total().2;
                line = format!("{} in {}{}", disk::size(n), disk::many(files, "file", "files"), if !w.0.done() { " · still counting".into() } else if missing > 0 { format!(" · {} could not be read", disk::many(missing, "folder", "folders")) } else { String::new() });
                let mut v: Vec<(String, u64)> = w.0.folders(&d).into_iter().map(|f| (f.0, f.1)).chain(self.loose(&d)).collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                let rest: u64 = v.iter().skip(7).map(|x| x.1).sum();
                parts = v.into_iter().take(7).filter(|x| x.1 > 0 && x.1 * 400 > n).map(|(name, s)| (self.hue_of(&name), name, s, s as f32 / n.max(1) as f32)).collect();
                if rest * 400 > n { parts.push((7, "Everything else".into(), rest, rest as f32 / n.max(1) as f32)) }
            }
        }
        let (flat, key, down) = (self.tab().flat, self.key, self.kept.down);
        let (g, hot, well) = (&self.g, self.hot.clone(), self.well(0.25));
        let hot = |a: &Act| hot.as_ref() == Some(a);
        self.l.as_mut().unwrap().head.paint(g, r.w, r.h.max(1.), |p| {
            if y0 > 0. && some { for (t, a, x, w) in &bins { let b = rect(*x, 8., *w, 30.); p.fill(b, 8., if hot(a) { l.soft2 } else { l.soft }); p.text(if picked && *a == Act::Restore { "Put back" } else { t }, rect(b.x, b.y - 1., b.w, b.h), 13., true, l.fg, Align::Center) } }
            match shape {
                View::List => {
                    for ((x, w), (t, k)) in list.iter().zip(&names) {
                        if *w <= 0. { continue }
                        if hot(&Act::Sort(*k)) { p.fill(rect(x - 6., y0 + 3., *w, 27.), 6., l.soft) }
                        p.text(t, rect(*x, y0, w - 22., 32.), 12.5, key == *k, if key == *k { l.fg } else { l.dim }, if *k == Key::Size { Align::Right } else { Align::Left });
                        if key == *k { let tw = p.width(t, 12.5, true); p.icon(if down { '\u{E70D}' } else { '\u{E70E}' }, rect(if *k == Key::Size { x + w - 20. } else { (x + tw + 4.).min(x + w - 22.) }, y0, 14., 33.), 8., l.dim) }
                    }
                    p.fill(rect(10., y0 + 33., r.w - 20., 1.), 0., LINE);
                }
                View::Size => {
                    let tw = p.width(&title, 19., true).min(r.w * 0.4);
                    p.text(&title, rect(18., 10., tw, 30.), 19., true, l.fg, Align::Left);
                    p.text(&line, rect(18. + tw + 12., 13., (r.w - 230. - tw - 30.).max(0.), 28.), 13., false, l.dim, Align::Left);
                    p.fill(rect(flats[0].2.x - 3., 9., r.w - 16. - flats[0].2.x + 6., 34.), 11., well);
                    for (t, f, b) in &flats { let on = flat == *f; if on { p.fill(*b, 9., l.fg) } else if hot(&Act::Flat(*f)) { p.fill(*b, 9., l.soft) } p.text(t, rect(b.x, b.y - 1., b.w, b.h), 13., on, if on { (22, 18, 30, 1.) } else { l.fg }, Align::Center) }
                    let bar = rect(18., 54., r.w - 36., 16.);
                    p.fill(bar, 8., l.soft);
                    let mut x = bar.x;
                    p.clip(bar);
                    let n = parts.len();
                    for (i, (h, _, _, part)) in parts.iter().enumerate() {
                        let w = (bar.w * part).max(3.);
                        // Only the outer ends are round.
                        let (a, b) = (if i == 0 { 0. } else { 8. }, if i + 1 == n && x + w > bar.right() - 3. { 0. } else { 8. });
                        p.clip(rect(x, bar.y, (w - 2.).max(1.), 16.));
                        p.fill(rect(x - a, bar.y, w - 2. + a + b, 16.), 8., hue(*h));
                        p.free();
                        x += w
                    }
                    p.free();
                    let mut x = 18.;
                    for (h, t, s, _) in &parts { let t = format!("{t} · {}", disk::size(*s)); let w = p.width(&t, 12.5, false); if x + w + 16. > r.w - 18. { break } p.fill(rect(x, 84., 9., 9.), 3., hue(*h)); p.text(&t, rect(x + 15., 78., w + 4., 20.), 12.5, false, l.dim, Align::Left); x += w + 34. }
                }
                _ => {}
            }
        })?;
        self.hits[2] = hits;
        put(&self.l.as_ref().unwrap().head.v, r.x, r.y)
    }
    /// Name, date, size and kind: where each begins, and how wide it is.
    fn columns(&self, w: f32) -> [(f32, f32); 4] {
        let wide = self.tab().at == Place::Bin || !self.tab().q.is_empty();
        let (kind, date) = (if w < 520. { 0. } else if wide { (w * 0.3).min(280.) } else { 120. }, if w < 420. { 0. } else { 124. });
        let size = 104.;
        let k = w - 14. - kind;
        [(56., k - size - date - 60.), (k - size - date, date), (k - size, size), (k + 6., kind)]
    }

    fn paint_main(&mut self) -> Result<()> {
        let (r, l, shape, all) = (self.lay().2, self.look, self.shape(), self.height());
        let way = self.l.as_ref().unwrap().way;
        let (a, b) = ((way.0 - r.h * 0.6).max(0.), (way.1 + r.h * 1.6).min(all.max(r.h)).max(r.h));
        // Whole pixels, or every letter would be blurred.
        let a = (a * self.s).floor() / self.s;
        let n = self.tab().items.len();
        let per = if shape == View::Grid { self.cols() } else { 1 };
        let step = match shape { View::Grid => 130., View::List => 34., View::Size => 32. };
        let from = (((a - 12.) / step).max(0.) as usize * per).min(n);
        let to = (((b / step) as usize + 1) * per).min(n);
        self.pics.tick();
        let mut cells = vec![];
        // What can be seen now is asked for last, so that it comes first.
        for i in (from..to).rev() { let e = &self.tabs[self.cur].items[i]; let p = self.pics.of(e, self.s); cells.push((i, p)) }
        let now: Vec<usize> = (from..to).filter(|i| { let c = self.cell(*i); c.bottom() > way.1 && c.y < way.1 + r.h }).collect();
        for i in now { let e = &self.tabs[self.cur].items[i]; let _ = self.pics.of(e, self.s); }
        let cells: Vec<_> = cells.into_iter().map(|(i, p)| (i, self.cell(i), p)).collect();
        let t = &self.tabs[self.cur];
        let cols = self.columns(r.w);
        let bin = t.at == Place::Bin;
        let total = t.at.dir().and_then(|d| t.tree.as_ref().and_then(|w| w.0.of(&d))).map_or(0, |x| x.0);
        let words = match &t.state {
            State::Wrong(w) => Some(('\u{E783}', w.clone())),
            State::Loading if n == 0 => Some(('\u{E823}', "One moment…".into())),
            _ if n > 0 => None,
            _ if t.finding => Some(('\u{E721}', if t.q.is_empty() { "Counting…".into() } else { "Looking…".into() })),
            _ => Some(if !t.q.is_empty() { ('\u{E721}', format!("Nothing here is called “{}”.", t.q)) } else if bin { ('\u{E74D}', "The Recycle Bin is empty.".into()) } else { ('\u{E8B7}', "This folder is empty.".into()) }),
        };
        // A question that is answered at once is not worth words.
        let words = words.filter(|w| w.0 != '\u{E823}' || self.slow);
        let naming = self.edit.as_ref().and_then(|e| if let What::Name(p) = &e.what { Some(p.clone()) } else { None });
        let (cut, sel, focus, focused, band, sizes) = (&self.cut, &t.sel, t.focus, self.focused, self.band, t.tree.as_ref().map(|w| w.0.clone()));
        let (flat, open, found, g) = (t.flat, &t.open, !t.q.is_empty(), &self.g);
        let items = &t.items;
        let root = t.at.dir();
        let lay = self.l.as_mut().unwrap();
        lay.leaf.paint(g, r.w, b - a, |p| {
            if let Some((c, w)) = &words { p.icon(*c, rect(0., r.h * 0.3 - a, r.w, 40.), 30., l.dim); p.para(w, rect(30., r.h * 0.3 + 52. - a, r.w - 60., 60.), 14., l.dim) }
            for (i, c, pic) in &cells {
                let e = &items[*i];
                let c = rect(c.x, c.y - a, c.w, c.h);
                let on = sel.contains(i);
                if on { p.fill(rect(c.x + 0.5, c.y + 0.5, c.w - 1., c.h - 1.), 9., soft(l.accent, if focused { 0.26 } else { 0.16 })); p.outline(rect(c.x + 0.5, c.y + 0.5, c.w - 1., c.h - 1.), 9., 1., soft(l.accent, if focused { 0.55 } else { 0.25 })) }
                else if *i == focus && focused && sel.is_empty() && focus > 0 { p.outline(rect(c.x + 0.5, c.y + 0.5, c.w - 1., c.h - 1.), 9., 1., l.soft2) }
                let faint = cut.contains(&e.path) || e.attr & 2 != 0;
                let (fg, dim) = if faint { (soft(l.fg, 0.55), soft(l.dim, 0.5)) } else { (l.fg, l.dim) };
                let art = |at: Rect, round: f32| if let Some((b, seen)) = pic { p.fade(if faint { 0.5 } else { 1. }, || { p.whole(b, at, if *seen { round } else { 0. }, false); }) };
                let named = naming.as_ref() == Some(&e.path);
                match shape {
                    View::Grid => {
                        art(rect(c.x + (c.w - 96.) / 2., c.y + 9., 96., 66.), 6.);
                        if !named { p.lines(e.shown(), rect(c.x + 5., c.y + 83., c.w - 10., 36.), 12.5, 2, fg) }
                        if disk::away(e.attr) { p.icon('\u{E753}', rect(c.right() - 24., c.y + 6., 18., 18.), 11., dim) }
                    }
                    View::List => {
                        art(rect(c.x + 10., c.y + 5., 28., 24.), 3.);
                        let x = |k: usize| (cols[k].0, cols[k].1 - 14.);
                        if !named { p.text(e.shown(), rect(x(0).0, c.y - 1., x(0).1, c.h), 14., false, fg, Align::Left) }
                        if cols[1].1 > 0. { p.text(&disk::when(e.when), rect(x(1).0, c.y - 1., x(1).1, c.h), 12.5, false, dim, Align::Left) }
                        let s = if e.dir && !bin { sizes.as_ref().and_then(|t| t.of(&e.path)).map(|s| disk::size(s.0)) } else { Some(disk::size(e.size)) };
                        if let Some(s) = s { p.text(&s, rect(x(2).0, c.y - 1., cols[2].1 - 22., c.h), 12.5, false, dim, Align::Right) }
                        if cols[3].1 > 0. { let k = if bin { e.from.clone() } else if found { e.path.parent().map(|d| root.as_ref().and_then(|r| d.strip_prefix(r).ok()).map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()).unwrap_or_default() } else { e.kind() }; p.text(&k, rect(x(3).0, c.y - 1., x(3).1, c.h), 12.5, false, dim, Align::Left) }
                    }
                    View::Size => {
                        let x = c.x + 8. + e.deep as f32 * 24.;
                        if e.dir && !flat { p.icon(if open.contains(&e.path) { '\u{E70D}' } else { '\u{E76C}' }, rect(x, c.y, 18., c.h), 9., dim) }
                        let left = if flat { c.x + 8. } else { x + 22. };
                        art(rect(left, c.y + 5., 26., 22.), 3.);
                        let bar = (c.w * 0.3).clamp(60., 300.);
                        let mx = c.right() - 10. - 48. - 84. - bar;
                        let room = mx - left - 48.;
                        let more = if self.needed.why(&e.path) == Some("needed by Windows") { "needed by Windows".to_string() } else if flat { e.path.parent().and_then(|d| d.file_name()).map(|n| format!("in {}", n.to_string_lossy())).unwrap_or_default() } else { String::new() };
                        let nw = p.width(e.shown(), 14., false).min(room);
                        if !named { p.text(e.shown(), rect(left + 34., c.y - 1., nw + 2., c.h), 14., false, fg, Align::Left); if !more.is_empty() && room - nw > 60. { p.text(&more, rect(left + 34. + nw + 9., c.y, room - nw - 9., c.h), 11.5, false, dim, Align::Left) } }
                        let part = e.size as f32 / total.max(1) as f32;
                        p.fill(rect(mx, c.y + 12., bar, 8.), 4., l.soft2);
                        if e.size > 0 { p.fill(rect(mx, c.y + 12., (bar * part.min(1.)).max(3.), 8.), 4., hue(e.hue)) }
                        p.text(&disk::size(e.size), rect(mx + bar, c.y - 1., 84., c.h), 12.5, false, fg, Align::Right);
                        let v = part * 100.;
                        p.text(&if v >= 9.95 { format!("{v:.0} %") } else { format!("{v:.1} %") }, rect(mx + bar + 84., c.y - 1., 48., c.h), 12.5, false, dim, Align::Right);
                    }
                }
            }
            if let Some(b) = band { let b = rect(b.x + 0.5, b.y - a + 0.5, b.w, b.h); p.fill(b, 4., soft(l.accent, 0.16)); p.outline(b, 4., 1., l.accent) }
        })?;
        lay.painted = (a, b);
        put(&lay.leaf.v, 0., a)?;
        put(&lay.view, r.x, r.y)?;
        lay.view.SetSize(Vector2 { X: r.w, Y: r.h })?;
        // When it comes to rest, only that place counts.
        let y = self.tabs[self.cur].scroll;
        lay.way = (y, y);
        if std::mem::take(&mut lay.fresh) { self.g.arrive(&lay.wrap.cast()?)? }
        let t = self.thumb_at();
        let lay = self.l.as_mut().unwrap();
        lay.thumb.v.SetIsVisible(t.is_some())?;
        if let Some(t) = t { lay.thumb.paint(&self.g, 11., t.h, |p| p.fill(rect(2., 0., 6., t.h), 3., soft(l.fg, 0.3)))?; self.g.v3(&lay.thumb.v.cast()?, "Offset", t.x, t.y, 0., Go::Jump)? }
        Ok(())
    }

    fn paint_foot(&mut self) -> Result<()> {
        let (r, l) = (self.lay().3, self.look);
        let t = self.tab();
        let mut left = if t.q.is_empty() { disk::many(t.items.len() as u64, "item", "items") } else { format!("{} found{}", disk::count(t.items.len() as u64), if t.finding { " so far" } else { "" }) };
        if self.sizing() { left = t.at.dir().and_then(|d| t.tree.as_ref().and_then(|w| w.0.of(&d))).map(|x| format!("{} in here", disk::size(x.0))).unwrap_or_default() }
        if matches!(t.state, State::Wrong(_)) { left.clear() }
        let v: Vec<_> = t.sel.iter().filter_map(|i| t.items.get(*i)).collect();
        if !v.is_empty() {
            // A folder has a size only after it was counted.
            let s: Option<u64> = v.iter().map(|e| if e.dir && !self.sizing() && t.at != Place::Bin { t.tree.as_ref().and_then(|w| w.0.of(&e.path)).map(|x| x.0) } else { Some(e.size) }).sum();
            left += &format!("   ·   {} selected{}", disk::count(v.len() as u64), s.map(|s| format!(" · {}", disk::size(s))).unwrap_or_default());
        }
        let free = t.at.dir().and_then(|d| self.drives.iter().find(|x| disk::inside(&d, &x.path)).filter(|x| x.all > 0).map(|x| format!("{} free of {}", disk::size(x.free), disk::size(x.all)))).unwrap_or_default();
        let (work, note, g, hot) = (self.work.clone(), self.note.clone(), &self.g, self.hot.clone());
        let (dark, hot) = (self.well(0.16), |a: &Act| hot.as_ref() == Some(a));
        let lw = g.measure(&left, 12.5, false);
        let mut hits = vec![];
        let undo = rect(r.w - 74., 3., 62., 24.);
        let stop = rect(r.w - 36., 3., 24., 24.);
        if work.is_some() { hits.push((rect(stop.x, r.y + stop.y, stop.w, stop.h), Act::Stop)) } else if note.as_ref().is_some_and(|n| n.1) { hits.push((rect(undo.x, r.y + undo.y, undo.w, undo.h), Act::Undo)) }
        self.l.as_mut().unwrap().foot.paint(g, r.w, r.h, |p| {
            p.fill(rect(0., 0., r.w, r.h), 0., dark);
            p.fill(rect(0., 0., r.w, 1.), 0., LINE);
            p.text(&left, rect(14., -1., lw + 4., r.h), 12.5, false, l.dim, Align::Left);
            let from = lw + 40.;
            if let Some((t, v)) = &work {
                let b = rect(stop.x - 166., 13., 156., 5.);
                p.text(&format!("{t} · {:.0} %", v * 100.), rect(from, -1., (b.x - 14. - from).max(0.), r.h), 12.5, false, l.fg, Align::Right);
                p.fill(b, 2.5, l.soft2);
                p.fill(rect(b.x, b.y, (b.w * v).max(5.), b.h), 2.5, l.accent);
                if hot(&Act::Stop) { p.fill(stop, 6., l.soft2) }
                p.icon('\u{E711}', stop, 9., l.fg)
            } else if let Some((t, can)) = &note {
                p.text(t, rect(from, -1., (r.w - from - if *can { 88. } else { 14. }).max(0.), r.h), 12.5, false, l.fg, Align::Right);
                if *can { p.fill(undo, 7., if hot(&Act::Undo) { l.accent } else { l.soft2 }); p.text("Undo", rect(undo.x, undo.y - 1., undo.w, undo.h), 12.5, true, if hot(&Act::Undo) { l.on_accent } else { l.fg }, Align::Center) }
            } else { p.text(&free, rect(from, -1., (r.w - from - 14.).max(0.), r.h), 12.5, false, l.dim, Align::Right) }
        })?;
        self.hits[3] = hits;
        put(&self.l.as_ref().unwrap().foot.v, 0., r.y)
    }

    fn paint_edit(&mut self) -> Result<()> {
        let (m, s) = (self.lay().2, self.tab().scroll);
        let at = match self.edit.as_ref().map(|e| &e.what) {
            None => None,
            Some(What::Address) => Some((rect(self.bars.0.x + 2., self.bars.0.y + 2., self.bars.0.w - 4., 28.), false)),
            Some(What::Find) => Some((rect(self.bars.1.x + 30., self.bars.1.y + 2., self.bars.1.w - 60., 28.), false)),
            Some(What::Name(p)) => self.tab().items.iter().position(|e| e.path == *p).map(|i| {
                let c = self.cell(i);
                let r = match self.shape() { View::Grid => rect(c.x + 2., c.y + 80., c.w - 4., 24.), View::List => rect(50., c.y + 3., self.columns(m.w)[0].1 - 4., 28.), View::Size => { let x = c.x + 58. + self.tab().items[i].deep as f32 * 24.; rect(x, c.y + 3., (c.w * 0.45 - x).max(150.), 26.) } };
                (rect(m.x + r.x, m.y + r.y - s, r.w, r.h), self.shape() == View::Grid)
            }).filter(|r| r.0.y >= m.y - 4. && r.0.bottom() <= m.bottom() + 4.),
        };
        let (l, g, focused) = (self.look, &self.g, self.focused);
        let Some(lay) = &mut self.l else { return Ok(()) };
        lay.edit.v.SetIsVisible(at.is_some())?;
        let (Some((r, small)), Some(e)) = (at, &mut self.edit) else { if lay.blinking { lay.blinking = false; g.blink(&lay.caret, false)? } return Ok(()) };
        (e.at, e.small) = (r, small);
        let size = if small { 12.5 } else { 14. };
        let x = |i: usize| if i == 0 { 0. } else { g.measure(&e.line.upto(i), size, false) - 1. };
        let (at, (a, b)) = (x(e.line.at), e.line.part());
        let (sa, sb, room) = (x(a), x(b), r.w - 14.);
        // The place where writing goes on can always be seen.
        e.off = e.off.min(at).max(at - room).min((x(e.line.len()) - room).max(0.)).max(0.);
        let (off, text, back) = (e.off, e.line.text(), l.open);
        let name = matches!(e.what, What::Name(_));
        lay.edit.paint(g, r.w, r.h, |p| {
            if name { p.fill(rect(0., 0., r.w, r.h), 6., (back.0, back.1, back.2, 1.)); p.outline(rect(0.75, 0.75, r.w - 1.5, r.h - 1.5), 6., 1.5, l.accent) }
            p.clip(rect(5., 0., r.w - 8., r.h));
            if a != b { p.fill(rect(6. + sa - off, 3., sb - sa, r.h - 6.), 3., soft(l.accent, 0.45)) }
            p.text(&text, rect(6. - off, -1., 40000., r.h), size, false, l.fg, Align::Left);
            p.free()
        })?;
        put(&lay.edit.v, r.x, r.y)?;
        put(&lay.caret, 6. + at - off, 4.)?;
        lay.caret.SetSize(Vector2 { X: 1.5, Y: r.h - 8. })?;
        lay.caret.SetIsVisible(focused)?;
        lay.blinking = true;
        g.blink(&lay.caret, focused)
    }

    fn paint_menu(&mut self) -> Result<()> {
        let (l, g) = (self.look, &self.g);
        let lay = self.l.as_mut().unwrap();
        let Some(m) = &self.menu else { return g.fade(&lay.menu.v.cast()?, 0., 90, 0) };
        let was = lay.menu.v.IsVisible()?;
        lay.menu.paint(g, m.at.w + 24., m.at.h + 24., |p| {
            for i in 0..6 { let d = i as f32 * 2.; p.fill(rect(d, d + 3., m.at.w + 24. - d * 2., m.at.h + 22. - d * 2.), 20. - d, (0, 0, 0, 0.045)) }
            let b = rect(12., 10., m.at.w, m.at.h);
            p.fill(b, 11., (l.open.0, l.open.1, l.open.2, 0.98));
            p.fill(b, 11., l.soft);
            p.outline(rect(b.x + 0.5, b.y + 0.5, b.w - 1., b.h - 1.), 11., 1., l.soft2);
            for (i, (y, h, r)) in m.rows.iter().enumerate() {
                let r_ = rect(b.x + 5., b.y + y, b.w - 10., *h);
                match r {
                    Row::Line => p.fill(rect(r_.x + 6., r_.y + 4., r_.w - 12., 1.), 0., l.soft2),
                    Row::Word(t) => p.text(t, rect(r_.x + 40., r_.y - 1., r_.w - 48., r_.h), 13., false, l.dim, Align::Left),
                    Row::Do(c, t, k, _) => {
                        if m.sel == Some(i) { p.fill(r_, 7., l.soft2) }
                        p.icon(*c, rect(r_.x + 8., r_.y, 22., r_.h), 14., l.fg);
                        p.text(t, rect(r_.x + 40., r_.y - 1., r_.w - 48., r_.h), 14., false, l.fg, Align::Left);
                        if !k.is_empty() { p.text(k, rect(r_.right() - 100., r_.y - 1., 90., r_.h), 12., false, l.dim, Align::Right) }
                    }
                }
            }
        })?;
        put(&lay.menu.v, m.at.x - 12., m.at.y - 10.)?;
        lay.menu.v.SetIsVisible(true)?;
        if !was || lay.menu.v.Opacity()? < 1. { g.fade(&lay.menu.v.cast()?, 1., 90, 0)? }
        Ok(())
    }

    fn asked_at(&self) -> Rect { let w = (self.w - 40.).min(480.); rect(((self.w - w) / 2.).round(), ((self.high - 212.) / 2.).round(), w, 212.) }
    /// Keep it, and delete it for good.
    pub fn answers(&self) -> [Rect; 2] { let b = self.asked_at(); let w = (b.w - 58.) / 2.; [rect(b.x + 24., b.bottom() - 58., w, 36.), rect(b.x + 34. + w, b.bottom() - 58., w, 36.)] }
    fn paint_question(&mut self) -> Result<()> {
        let (b, [no, yes], l, g, w, h) = (self.asked_at(), self.answers(), self.look, &self.g, self.w, self.high);
        let (Some(q), Some(lay)) = (&self.question, &mut self.l) else { return Ok(()) };
        lay.peek.paint(g, w, h, |p| {
            p.fill(rect(0., 0., w, h), 8., if l.fg.0 > 128 { (8, 5, 14, 0.62) } else { (225, 228, 238, 0.7) });
            p.fill(b, 18., (l.open.0, l.open.1, l.open.2, 1.));
            p.fill(b, 18., l.soft);
            p.outline(rect(b.x + 0.5, b.y + 0.5, b.w - 1., b.h - 1.), 18., 1., l.soft2);
            p.icon('\u{E7BA}', rect(b.x, b.y + 16., b.w, 30.), 24., l.amber);
            p.text(&q.line, rect(b.x + 24., b.y + 50., b.w - 48., 28.), 16., true, l.fg, Align::Center);
            p.para(&q.small, rect(b.x + 34., b.y + 84., b.w - 68., 48.), 14., l.dim);
            for (i, (r, t)) in [(no, "Keep it"), (yes, "Delete for good")].into_iter().enumerate() {
                p.fill(r, 10., if i == 1 { (214, 62, 68, if q.sel == 1 { 1. } else { 0.55 }) } else if q.sel == 0 { l.accent } else { l.soft2 });
                if q.sel == i { p.outline(rect(r.x - 2.5, r.y - 2.5, r.w + 5., r.h + 5.), 12., 1.5, l.fg) }
                p.text(t, rect(r.x, r.y - 1., r.w, r.h), 14., true, if i == 1 { (255, 255, 255, 1.) } else if q.sel == 0 { l.on_accent } else { l.fg }, Align::Center)
            }
        })?;
        lay.peek.v.SetIsVisible(true)
    }

    fn paint_peek(&mut self) -> Result<()> {
        if self.question.is_some() { return self.paint_question() }
        let e = if self.peek { self.tab().items.get(self.tab().focus).cloned() } else { None };
        let Some(e) = e else { let l = self.l.as_mut().unwrap(); l.peek.v.SetIsVisible(false)?; return Ok(()) };
        let pic = self.pics.large(&e, (1400. * self.s.min(1.5)) as i32);
        let small = self.pics.of(&e, self.s).map(|x| x.0);
        let page = self.page.as_ref().filter(|p| p.0 == e.path && !p.1.is_empty()).map(|p| p.1.clone());
        let size = if e.dir { self.tab().tree.as_ref().and_then(|w| w.0.of(&e.path)).map(|s| disk::size(s.0)) } else { Some(disk::size(e.size)) };
        let about = [Some(e.kind()), size, Some(disk::when(e.when)).filter(|w| !w.is_empty())].into_iter().flatten().collect::<Vec<_>>().join("   ·   ");
        let (l, g, w, h) = (self.look, &self.g, self.w, self.high);
        let lay = self.l.as_mut().unwrap();
        lay.peek.paint(g, w, h, |p| {
            p.fill(rect(0., 0., w, h), 8., if l.fg.0 > 128 { (8, 5, 14, 0.72) } else { (225, 228, 238, 0.8) });
            let b = rect((w - (w * 0.82).min(940.)) / 2., h * 0.06, (w * 0.82).min(940.), h * 0.88);
            p.fill(b, 18., (l.open.0, l.open.1, l.open.2, 0.97));
            p.outline(rect(b.x + 0.5, b.y + 0.5, b.w - 1., b.h - 1.), 18., 1., l.soft2);
            let room = rect(b.x + 16., b.y + 16., b.w - 32., b.h - 84.);
            if let Some(t) = &page { p.fill(room, 10., l.soft); p.clip(room); p.page(t, rect(room.x + 16., room.y + 14., room.w - 24., room.h - 16.), 13., l.fg); p.free() }
            else if let Some(b) = pic.as_ref() { p.whole(b, room, if e.dir { 0. } else { 8. }, false); }
            else if let Some(b) = small.as_ref() { p.whole(b, room, 0., false); }
            p.text(e.shown(), rect(b.x + 24., b.bottom() - 62., b.w - 48., 26.), 17., true, l.fg, Align::Center);
            p.text(&about, rect(b.x + 24., b.bottom() - 36., b.w - 48., 22.), 13., false, l.dim, Align::Center);
        })?;
        if !lay.peek.v.IsVisible()? { lay.peek.v.SetIsVisible(true)?; g.arrive(&lay.peek.v.cast()?)? }
        Ok(())
    }
}
