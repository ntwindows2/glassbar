//! One line of text that is being written: a name, an address or what is looked for.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line { t: Vec<char>, pub at: usize, from: usize }
impl Line {
    /// `end`: everything up to there is selected, so that typing takes its place.
    pub fn new(s: &str, end: usize) -> Line { let t: Vec<char> = s.chars().collect(); let at = end.min(t.len()); Line { t, at, from: 0 } }
    pub fn text(&self) -> String { self.t.iter().collect() }
    pub fn upto(&self, i: usize) -> String { self.t[..i.min(self.t.len())].iter().collect() }
    pub fn len(&self) -> usize { self.t.len() }
    pub fn part(&self) -> (usize, usize) { (self.at.min(self.from), self.at.max(self.from)) }
    pub fn chosen(&self) -> String { let (a, b) = self.part(); self.t[a..b].iter().collect() }
    pub fn put(&mut self, s: &str) {
        let (a, b) = self.part();
        let n: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
        self.at = a + n.len();
        self.t.splice(a..b, n);
        self.from = self.at;
    }
    pub fn go(&mut self, i: usize, keep: bool) { self.at = i.min(self.t.len()); if !keep { self.from = self.at } }
    pub fn all(&mut self) { (self.from, self.at) = (0, self.t.len()) }
    fn word(&self, mut i: usize, back: bool) -> usize {
        let w = |c: char| c.is_alphanumeric();
        if back { while i > 0 && !w(self.t[i - 1]) { i -= 1 } while i > 0 && w(self.t[i - 1]) { i -= 1 } }
        else { while i < self.t.len() && w(self.t[i]) { i += 1 } while i < self.t.len() && !w(self.t[i]) { i += 1 } }
        i
    }
    /// `false`: the key is not for the text.
    pub fn key(&mut self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        let (a, b) = self.part();
        match k {
            VK_LEFT => { let i = if ctrl { self.word(self.at, true) } else if a != b && !shift { a } else { self.at.saturating_sub(1) }; self.go(i, shift) }
            VK_RIGHT => { let i = if ctrl { self.word(self.at, false) } else if a != b && !shift { b } else { self.at + 1 }; self.go(i, shift) }
            VK_HOME => self.go(0, shift),
            VK_END => self.go(self.t.len(), shift),
            VK_BACK | VK_DELETE => { if a == b { let i = match (k == VK_BACK, ctrl) { (true, true) => self.word(self.at, true), (true, false) => self.at.saturating_sub(1), (false, true) => self.word(self.at, false), _ => self.at + 1 }; self.go(i, true) } self.put("") }
            _ if ctrl && k.0 == b'A' as u16 => self.all(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writing() {
        let mut l = Line::new("photo one.jpg", 9);
        assert_eq!(l.chosen(), "photo one");
        l.put("x\n"); assert_eq!((l.text().as_str(), l.at), ("x.jpg", 1));
        l.key(VK_END, false, false); l.key(VK_BACK, false, false); assert_eq!(l.text(), "x.jp");
        l.key(VK_HOME, false, true); assert_eq!(l.chosen(), "x.jp");
        l.key(VK_DELETE, false, false); assert_eq!((l.text().as_str(), l.part()), ("", (0, 0)));
        l.key(VK_BACK, false, false); l.key(VK_DELETE, true, false); l.key(VK_LEFT, true, false); l.key(VK_RIGHT, false, false); assert_eq!(l.part(), (0, 0));
        l.put("ä 😀 last word"); l.key(VK_BACK, true, false); assert_eq!(l.text(), "ä 😀 last ");
        l.key(VK_LEFT, true, false); assert_eq!(l.at, 4);
        l.key(VK_RIGHT, false, true); l.key(VK_LEFT, false, false); assert_eq!(l.part(), (4, 4));
        assert!(!l.key(VK_RETURN, false, false) && l.key(VIRTUAL_KEY(b'A' as u16), true, false));
    }
}
