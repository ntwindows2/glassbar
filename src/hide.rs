//! Out of the way: the bar leaves the screen, and comes back when the pointer touches the edge.

use crate::bar::*;
use crate::config::Hide;
use crate::gfx::*;
use crate::{taskbar, wins};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Is the bar to be seen? `reached`: a window is where the bar is; `called`: the pointer or something on the bar needs it.
pub fn seen(mode: Hide, reached: bool, called: bool) -> bool { called || match mode { Hide::Never => true, Hide::Reached => !reached, Hide::Always => false } }

pub fn meet(a: &RECT, b: &RECT) -> bool { a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom }

impl Bar {
    /// The part of the screen that belongs to the bar.
    fn ground(&self, more: f32) -> RECT {
        let (r, s) = (self.rest(), self.g.scale);
        let (a, b) = (r[START].x - more, r[TRAY].right() + more);
        RECT { left: self.origin.0 + (a * s) as i32, right: self.origin.0 + (b * s) as i32, top: self.origin.1 + ((STRIP - MARGIN - BAR - more) * s) as i32, bottom: self.origin.1 + (STRIP * s) as i32 }
    }
    /// Come or go, whatever is right at this moment.
    pub fn settle(&mut self) -> Result<()> {
        // What fills the whole screen has it to itself until the bar is called.
        let mode = if self.full { Hide::Always } else { self.cfg.hide };
        if mode == Hide::Never && !self.gone { return Ok(()) }
        let mut busy = self.inside || self.open.is_some() || self.drag.is_some() || self.previewing();
        if !busy && !self.gone && !crate::testing() {
            // Between two islands the pointer is on neither, but it has not left.
            let (mut p, r) = (POINT::default(), self.ground(24.));
            unsafe { let _ = GetCursorPos(&mut p); }
            busy = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
            if busy { unsafe { SetTimer(Some(self.input), T_AWAY, 350, None); } }
        }
        let g = self.ground(4.);
        let reached = mode == Hide::Reached && !busy && self.items.iter().flat_map(|i| &i.wins).any(|w| wins::place(w.h).is_some_and(|r| meet(&r, &g)));
        let on = seen(mode, reached, busy);
        // To say something the pill comes alone, and the rest of the bar stays where it is.
        let peek = !on && self.saying();
        if (on, peek) == (!self.gone, self.peek) { return Ok(()) }
        if peek && !self.peek { self.talk.from = None }
        let (away, alone) = (self.gone, self.peek);
        (self.gone, self.peek) = (!on, peek);
        if on || peek { self.present(); self.rise() }
        else if self.full { unsafe { SetTimer(Some(self.input), T_DARK, 320, None); } }
        if self.gone { self.px = None }
        // Alone it stands in the middle. Out of sight it is there at once; otherwise one sees it go.
        if peek && !self.middle { self.middle = true; self.layout(if away { Go::Jump } else { Go::Spring })? }
        else if on && self.middle { self.middle = false; self.layout(if alone { Go::Spring } else { Go::Jump })? }
        else if self.gone { self.layout(Go::Follow)? }
        self.deck_move(Go::Spring)?;
        self.marks()?;
        self.listen()?;
        self.region()
    }
    /// Which of the two windows are there at all. Without the one that draws, a video has a straight way to the screen.
    pub fn present(&self) {
        let list = self.switch.as_ref().is_some_and(|w| w.shown);
        for (h, on) in [(self.draw, list || !(self.away || self.full && self.gone && !self.peek)), (self.input, list || !self.away)] {
            unsafe { if IsWindowVisible(h).as_bool() != on { let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }); } }
        }
    }
    /// The pointer touches the edge of a full-screen window. It has to rest there: in a video or a game it often just passes by.
    pub fn knock(&self) { unsafe { SetTimer(Some(self.input), T_PUSH, 250, None); } }
    pub fn knocked(&mut self) -> Result<()> {
        let mut p = POINT::default();
        unsafe { let _ = GetCursorPos(&mut p); }
        if !self.gone || !(crate::testing() || p.y >= self.origin.1 + (STRIP * self.g.scale) as i32 - 3) { return Ok(()) }
        self.inside = true;
        self.settle()
    }
    /// Step aside for a video or a game that fills the screen.
    pub fn cover(&mut self) -> Result<()> {
        let full = wins::fullscreen(&self.screen);
        let away = full && (!self.cfg.over_full_screen || wins::exclusive());
        if (full, away) == (self.full, self.away) { return Ok(()) }
        (self.full, self.away) = (full, away);
        if full { self.inside = false }
        self.listen()?;
        if full && !away && self.gone { unsafe { SetTimer(Some(self.input), T_DARK, 320, None); } } else { self.present() }
        self.settle()
    }

    /// In front of everything, also of other windows that want to be on top, and of the Windows taskbar.
    pub fn rise(&self) {
        self.shut();
        for h in [self.draw, self.input] { unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); } }
    }
    /// The Windows taskbar has to stay away for as long as the bar stands in for it.
    pub fn shut(&self) { if self.replace && taskbar::is_showing() { taskbar::hide_again() } }
    pub fn deck_move(&self, go: Go) -> Result<()> {
        let Some((deck, perch)) = &self.deck else { return Ok(()) };
        for (d, gone) in [(deck, self.gone), (perch, self.gone && !self.peek)] {
            // Down it goes quickly; up it arrives with a little spring.
            let go = if gone && go == Go::Spring { Go::Leave } else { go };
            self.g.v3(&d.cast()?, "Offset", 0., if gone { BAR + MARGIN + 34. } else { 0. }, 0., go)?;
            self.g.fade(&d.cast()?, if gone { 0. } else { 1. }, if go == Go::Jump { 1 } else { 170 }, 0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn when_it_shows() {
        assert!(seen(Hide::Never, true, false));
        assert!(!seen(Hide::Reached, true, false) && seen(Hide::Reached, false, false) && seen(Hide::Reached, true, true));
        assert!(!seen(Hide::Always, false, false) && seen(Hide::Always, true, true));
    }
    #[test]
    fn touching_is_not_overlapping() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        assert!(!meet(&r(0, 0, 10, 10), &r(0, 10, 10, 20)) && meet(&r(0, 0, 10, 11), &r(0, 10, 10, 20)));
    }
}
