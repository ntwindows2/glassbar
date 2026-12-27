//! Icons in the order one likes: drag one along the bar, and the others make room.

use crate::bar::*;
use crate::config;
use crate::gfx::*;
use windows::core::Result;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// An icon that is held. It only counts as dragged once the pointer has really moved.
#[derive(Clone, Copy)]
pub struct Drag { pub i: usize, from: f32, pub x: f32, pub on: bool }

/// The place in a row of `n` that a point is nearest to.
pub fn slot(x: f32, first: f32, n: usize) -> usize { (((x - first - ICON / 2.) / (ICON + IGAP)).round().max(0.) as usize).min(n.saturating_sub(1)) }

/// Sorts by a remembered order. What is not in it comes last, as it came.
pub fn arrange<T>(list: &mut [T], order: &[String], key: impl Fn(&T) -> &str) { list.sort_by_key(|t| order.iter().position(|o| o.eq_ignore_ascii_case(key(t))).unwrap_or(usize::MAX)) }

/// The order to remember from now on. Programs that are not open just now keep their place behind the one before them.
pub fn remember(old: &[String], now: &[String]) -> Vec<String> {
    let has = |l: &[String], k: &String| l.iter().any(|x| x.eq_ignore_ascii_case(k));
    let mut out = now.to_vec();
    for (i, k) in old.iter().enumerate().filter(|(_, k)| !has(now, k)) {
        let at = old[..i].iter().rev().find_map(|b| out.iter().position(|x| x.eq_ignore_ascii_case(b))).map_or(0, |p| p + 1);
        out.insert(at, k.clone());
    }
    out.truncate(200);
    out
}

impl Bar {
    pub fn drag_start(&mut self, i: usize, x: f32) { self.drag = Some(Drag { i, from: x, x, on: false }); unsafe { SetCapture(self.input); } }
    pub fn drag_to(&mut self, x: f32) -> Result<()> {
        let Some(mut d) = self.drag else { return Ok(()) };
        // The button can be let go where nobody tells us.
        if !crate::testing() && unsafe { GetKeyState(VK_LBUTTON.0 as i32) } >= 0 { self.drag_end()?; return Ok(()) }
        if !d.on {
            if (x - d.from).abs() < 7. { return Ok(()) }
            d.on = true;
            self.close_preview();
            self.close_panel()?;
            self.px = None;
            self.hot = None;
            // Above the others, over which it is going to pass.
            let row = self.stage.as_ref().unwrap().1.Children()?;
            row.Remove(&self.items[d.i].seat)?;
            row.InsertAtTop(&self.items[d.i].seat)?;
        }
        let r = self.rest()[APPS];
        d.x = x.clamp(r.x + PAD, r.right() - PAD);
        let to = slot(d.x, r.x + PAD, self.items.len());
        let moved = to != d.i;
        if moved { let it = self.items.remove(d.i); self.items.insert(to, it); d.i = to }
        self.drag = Some(d);
        self.layout(Go::Follow)
    }
    /// Returns whether something was dragged, so that letting go is not a click.
    pub fn drag_end(&mut self) -> Result<bool> {
        let Some(d) = self.drag.take() else { return Ok(false) };
        unsafe { let _ = ReleaseCapture(); }
        if !d.on { return Ok(false) }
        let now: Vec<String> = self.items.iter().map(|i| i.pin.open.clone()).collect();
        self.cfg.order = remember(&self.cfg.order, &now);
        config::save(&self.cfg);
        self.layout(Go::Spring)?;
        // Windows that came or went in the meantime have been waiting.
        self.windows(false)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &str) -> Vec<String> { s.split(' ').filter(|x| !x.is_empty()).map(String::from).collect() }
    #[test]
    fn nearest_place() {
        let at = |x| slot(x, 100., 4);
        assert_eq!((at(0.), at(117.), at(138.), at(140.), at(161.), at(900.)), (0, 0, 0, 1, 1, 3));
        assert_eq!(slot(50., 100., 0), 0);
    }
    #[test]
    fn remembered_ones_first() {
        let mut l = v("chrome paint files code");
        arrange(&mut l, &v("CODE files"), |s| s);
        assert_eq!(l, v("code files chrome paint"));
    }
    #[test]
    fn closed_programs_keep_their_place() {
        assert_eq!(remember(&v("a b c d"), &v("c a")), v("c d a b"));
        assert_eq!(remember(&v("x a"), &v("a b")), v("x a b"));
        assert_eq!(remember(&[], &v("a b")), v("a b"));
    }
}
