//! Alt+Tab: every open window as a live picture in the middle of the screen.

use crate::bar::*;
use crate::gfx::*;
use crate::keys::Say;
use crate::wins;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::*;

const EDGE: f32 = 14.;
const GAP: f32 = 10.;
const HEAD: f32 = 34.;

pub struct Switch { list: Vec<(HWND, String, Option<ID2D1Bitmap>)>, pub sel: usize, pub shown: bool, pub at: Rect, pub cards: Vec<Rect>, thumbs: Vec<isize>, mouse: POINT }

/// Columns, and the size of a card, so that `n` windows fit on a screen: the largest that do.
pub fn plan(n: usize, w: f32, h: f32) -> (usize, f32, f32) {
    let mut last = (1, 0., 0.);
    for cw in [270., 240., 210., 180., 150., 120., 96.] {
        let ch = (cw * 0.6 + HEAD).round();
        // A row that spans a wide screen makes the eyes travel; rows below each other do not.
        let most = (((w - 120.).min(1480.) - EDGE * 2. + GAP) / (cw + GAP)).max(1.) as usize;
        let rows = n.div_ceil(most).max(1);
        // Full rows look better than one that is nearly empty.
        last = (n.div_ceil(rows).max(1), cw, ch);
        if rows as f32 * (ch + GAP) - GAP + EDGE * 2. <= h - 160. { break }
    }
    last
}
/// Where an arrow leads in a grid of `n`.
pub fn walk(sel: usize, n: usize, cols: usize, s: Say) -> usize {
    match s {
        Say::Next | Say::Right => (sel + 1) % n,
        Say::Prev | Say::Left => (sel + n - 1) % n,
        Say::Down => if sel + cols < n { sel + cols } else if sel / cols < (n - 1) / cols { n - 1 } else { sel % cols },
        Say::Up => sel.checked_sub(cols).unwrap_or_else(|| { let last = (n - 1) / cols * cols + sel; if last < n { last } else { last - cols.min(last) } }),
        _ => sel,
    }
}

impl Bar {
    pub fn switch(&mut self, s: Say) -> Result<()> {
        match s {
            Say::Take => return self.switch_end(true),
            Say::Cancel => return self.switch_end(false),
            Say::Close => {
                let Some(w) = &mut self.switch else { return Ok(()) };
                wins::close(w.list.remove(w.sel).0);
                if w.list.is_empty() { return self.switch_end(false) }
                w.sel = w.sel.min(w.list.len() - 1);
                return if w.shown { self.switch_show() } else { Ok(()) };
            }
            _ => {}
        }
        if let Some(w) = &mut self.switch {
            let cols = plan(w.list.len(), self.width, self.height()).0;
            let w = self.switch.as_mut().unwrap();
            w.sel = walk(w.sel, w.list.len(), cols, s);
            return if self.switch.as_ref().unwrap().shown { self.switch_paint() } else { Ok(()) };
        }
        if !matches!(s, Say::Next | Say::Prev) { return Ok(()) }
        self.close_panel()?;
        self.close_preview();
        let front = unsafe { GetForegroundWindow() };
        let list: Vec<_> = wins::list(&mut self.own).into_iter().map(|w| {
            let bmp = self.items.iter().find(|i| i.wins.iter().any(|x| x.h == w.h)).and_then(|i| i.bmp.clone());
            (w.h, w.title, bmp)
        }).collect();
        if list.is_empty() { return Ok(()) }
        // From a window one goes to the one before it; from the desktop, to the last one used.
        let sel = if s == Say::Prev { list.len() - 1 } else if list[0].0 == front && list.len() > 1 { 1 } else { 0 };
        self.switch = Some(Switch { list, sel, shown: false, at: Rect::default(), cards: vec![], thumbs: vec![], mouse: POINT::default() });
        // A quick tap only switches; the pictures are for who keeps Alt down.
        unsafe { SetTimer(Some(self.input), T_SWITCH, 110, None); }
        Ok(())
    }
    /// The timer: first the glass, then the live pictures on it.
    pub fn switch_later(&mut self) -> Result<()> {
        match &self.switch {
            Some(w) if !w.shown => self.switch_show(),
            Some(w) if w.thumbs.is_empty() => { self.switch_thumbs(); Ok(()) }
            _ => Ok(()),
        }
    }
    fn switch_show(&mut self) -> Result<()> {
        let (sw, sh) = (self.width, self.height());
        let Some(w) = &mut self.switch else { return Ok(()) };
        for t in w.thumbs.drain(..) { unsafe { let _ = DwmUnregisterThumbnail(t); } }
        let n = w.list.len();
        let (cols, cw, ch) = plan(n, sw, sh);
        let rows = n.div_ceil(cols);
        let (pw, ph) = (cols as f32 * (cw + GAP) - GAP + EDGE * 2., rows as f32 * (ch + GAP) - GAP + EDGE * 2.);
        // The bar counts from the top of its strip, which is further down than the top of the screen.
        w.at = rect(((sw - pw) / 2.).round(), (STRIP - sh + (sh - ph) / 2.).round(), pw, ph);
        w.cards = (0..n).map(|i| {
            let short = if i / cols == rows - 1 { (cols * rows - n) as f32 * (cw + GAP) / 2. } else { 0. };
            rect((EDGE + short + (i % cols) as f32 * (cw + GAP)).round(), EDGE + (i / cols) as f32 * (ch + GAP), cw, ch)
        }).collect();
        w.shown = true;
        self.present();
        let w = self.switch.as_mut().unwrap();
        unsafe { let _ = GetCursorPos(&mut w.mouse); }
        let at = w.at;
        let Some((glass, _)) = &mut self.sheet else { return Ok(()) };
        glass.place(&self.g, at, Go::Jump)?;
        self.g.fade(&glass.root.cast()?, 1., 90, 0)?;
        self.switch_paint()?;
        unsafe { SetTimer(Some(self.input), T_SWITCH, 70, None); }
        self.region()
    }
    pub fn switch_paint(&mut self) -> Result<()> {
        let (Some(w), Some((_, layer))) = (&self.switch, &mut self.sheet) else { return Ok(()) };
        let l = self.look;
        layer.paint(&self.g, w.at.w, w.at.h, |p| {
            for (i, (r, (h, title, bmp))) in w.cards.iter().zip(&w.list).enumerate() {
                let on = i == w.sel;
                p.fill(*r, 13., if on { l.soft2 } else { l.soft });
                if on { p.outline(rect(r.x + 1., r.y + 1., r.w - 2., r.h - 2.), 12., 2., l.accent) }
                if let Some(b) = bmp { p.image(b, rect(r.x + 10., r.y + 9., 16., 16.)) }
                let x = if bmp.is_some() { 32. } else { 12. };
                p.text(title, rect(r.x + x, r.y + 1., r.w - x - 10., HEAD - 1.), 12., on, l.fg, Align::Left);
                let t = shot(r);
                p.fill(t, 7., (0, 0, 0, 0.22));
                if unsafe { IsIconic(*h) }.as_bool() { if let Some(b) = bmp { let s = (t.h * 0.5).min(56.); p.image(b, rect(t.x + (t.w - s) / 2., t.y + (t.h - s) / 2., s, s)) } }
            }
        })
    }
    fn switch_thumbs(&mut self) {
        let Some(w) = &self.switch else { return };
        let t = w.list.iter().zip(&w.cards).filter_map(|((h, _, _), r)| { let s = shot(r); self.thumb(*h, rect(w.at.x + s.x, w.at.y + s.y, s.w, s.h)) }).collect();
        self.switch.as_mut().unwrap().thumbs = t;
    }
    pub fn switch_end(&mut self, go: bool) -> Result<()> {
        let Some(w) = self.switch.take() else { return Ok(()) };
        for t in w.thumbs { unsafe { let _ = DwmUnregisterThumbnail(t); } }
        unsafe { let _ = KillTimer(Some(self.input), T_SWITCH); }
        if w.shown { if let Some((glass, _)) = &self.sheet { self.g.fade(&glass.root.cast()?, 0., 80, 0)? } self.region()?; self.present() }
        if go { if let Some(x) = w.list.get(w.sel) { wins::focus(x.0) } }
        Ok(())
    }
    /// The pointer picks a card, but only once it really moves: it may just happen to be there.
    pub fn switch_hover(&mut self, i: usize) -> Result<()> {
        let mut p = POINT::default();
        unsafe { let _ = GetCursorPos(&mut p); }
        match &mut self.switch { Some(w) if w.sel != i && (p != w.mouse || crate::testing()) => { w.sel = i; self.switch_paint() } _ => Ok(()) }
    }
    /// The release of Alt gets lost behind the lock screen or an administrator prompt.
    pub fn switch_check(&mut self) -> Result<()> {
        if self.switch.is_some() && !crate::testing() && unsafe { GetAsyncKeyState(VK_MENU.0 as i32) } >= 0 { self.switch_end(false) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn any_number_of_windows_fits() {
        for (w, h) in [(1280., 720.), (1536., 864.), (2560., 1440.)] {
            for n in 1..=40 {
                let (cols, cw, ch) = plan(n, w, h);
                let rows = n.div_ceil(cols) as f32;
                assert!(cols as f32 * (cw + GAP) + EDGE * 2. <= w && rows * (ch + GAP) + EDGE * 2. <= h - 100., "{n} on {w}x{h}: {cols} of {cw}x{ch}");
            }
        }
    }
    #[test]
    fn arrows_stay_inside() {
        for n in 1..=13 { for cols in 1..=5 { for s in 0..n { for a in [Say::Next, Say::Prev, Say::Left, Say::Right, Say::Up, Say::Down] { assert!(walk(s, n, cols, a) < n) } } } }
        assert_eq!((walk(0, 5, 3, Say::Prev), walk(4, 5, 3, Say::Next), walk(0, 5, 3, Say::Down), walk(2, 5, 3, Say::Down)), (4, 0, 3, 4));
    }
}
