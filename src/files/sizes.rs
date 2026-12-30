//! What takes the space: walks through everything below a folder, on several threads, and adds up the sizes.
//!
//! Only folders are remembered, and the largest files. A whole drive has far more files than anybody looks at, and those of one
//! folder are read again in no time when it is opened.

use super::disk;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

struct Dir { name: Box<str>, up: u32, /// Those inside it are next to each other.
    kids: (u32, u32), size: u64, files: u64, gone: bool }
/// So many of the largest files are kept.
const MOST: usize = 500;

#[derive(Default)]
struct State { dirs: Vec<Dir>, big: BinaryHeap<Reverse<(u64, u32, Box<str>)>>, unread: u64, done: bool }
pub struct Tree { pub root: PathBuf, state: Mutex<State>, stop: AtomicBool }
/// What is taken out of the numbers, so that it can be put back.
#[derive(Clone, Debug, PartialEq)]
pub struct Part { pub path: PathBuf, pub size: u64, pub files: u64, pub dir: bool }

impl Tree {
    /// Begins to count. The threads end by themselves, also when nobody wants to know any more.
    pub fn count(root: PathBuf, threads: usize) -> Arc<Tree> {
        let first = Dir { name: "".into(), up: 0, kids: (0, 0), size: 0, files: 0, gone: false };
        let t = Arc::new(Tree { state: Mutex::new(State { dirs: vec![first], ..Default::default() }), stop: AtomicBool::new(false), root: root.clone() });
        let todo = Arc::new((Mutex::new(vec![(0u32, root)]), Condvar::new()));
        let left = Arc::new(AtomicUsize::new(1));
        for _ in 0..threads.max(1) {
            let (t, todo, left) = (t.clone(), todo.clone(), left.clone());
            std::thread::spawn(move || {
                unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
                loop {
                    let next = {
                        let mut q = todo.0.lock().unwrap();
                        loop {
                            if t.stop.load(Relaxed) || left.load(Relaxed) == 0 { break None }
                            if let Some(d) = q.pop() { break Some(d) }
                            q = todo.1.wait_timeout(q, Duration::from_millis(50)).unwrap().0;
                        }
                    };
                    let Some((i, path)) = next else { break };
                    let sub = t.read(i, &path);
                    left.fetch_add(sub.len(), Relaxed);
                    if !sub.is_empty() { todo.0.lock().unwrap().extend(sub); todo.1.notify_all() }
                    if left.fetch_sub(1, Relaxed) == 1 { t.state.lock().unwrap().done = true; todo.1.notify_all() }
                }
            });
        }
        t
    }
    fn read(&self, i: u32, path: &Path) -> Vec<(u32, PathBuf)> {
        let (mut size, mut files, mut sub, mut big) = (0, 0, vec![], vec![]);
        let least = { let s = self.state.lock().unwrap(); if s.big.len() < MOST { 0 } else { s.big.peek().map_or(0, |b| b.0.0) } };
        let all = std::fs::read_dir(path);
        let unread = all.is_err();
        for e in all.into_iter().flatten().flatten() {
            let Ok(k) = e.file_type() else { continue };
            // A link leads somewhere else, and what is there counts there.
            if k.is_symlink() { continue }
            if k.is_dir() { sub.push(e.file_name()); continue }
            let Ok(m) = e.metadata() else { continue };
            let n = if disk::away(m.file_attributes()) { 0 } else { m.file_size() };
            files += 1;
            size += n;
            if n > least { big.push((n, e.file_name())) }
        }
        let mut s = self.state.lock().unwrap();
        if unread { s.unread += 1 }
        let from = s.dirs.len() as u32;
        s.dirs[i as usize].kids = (from, sub.len() as u32);
        s.dirs.extend(sub.iter().map(|n| Dir { name: n.to_string_lossy().into(), up: i, kids: (0, 0), size: 0, files: 0, gone: false }));
        for (n, name) in big { s.big.push(Reverse((n, i, name.to_string_lossy().into()))); if s.big.len() > MOST { s.big.pop(); } }
        s.add(i, size as i64, files as i64);
        drop(s);
        sub.into_iter().enumerate().map(|(k, n)| (from + k as u32, path.join(n))).collect()
    }
    pub fn done(&self) -> bool { self.state.lock().unwrap().done }
    /// How much, how many files, and how many folders could not be looked into.
    pub fn total(&self) -> (u64, u64, u64) { let s = self.state.lock().unwrap(); (s.dirs[0].size, s.dirs[0].files, s.unread) }
    /// The folders in a folder: name, size and number of files.
    pub fn folders(&self, dir: &Path) -> Vec<(String, u64, u64)> {
        let s = self.state.lock().unwrap();
        let Some(i) = s.find(&self.root, dir) else { return vec![] };
        s.kids(i).filter(|d| !d.gone).map(|d| (d.name.to_string(), d.size, d.files)).collect()
    }
    pub fn of(&self, dir: &Path) -> Option<(u64, u64)> { let s = self.state.lock().unwrap(); s.find(&self.root, dir).map(|i| (s.dirs[i as usize].size, s.dirs[i as usize].files)) }
    pub fn biggest(&self) -> Vec<(PathBuf, u64)> {
        let s = self.state.lock().unwrap();
        let mut v: Vec<_> = s.big.iter().map(|b| &b.0).filter(|b| b.0 > 0 && !s.lost(b.1)).map(|b| (s.path(&self.root, b.1).join(&*b.2), b.0)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }
    /// Something is no longer there. `size` is only asked for a file; a folder is known.
    pub fn take(&self, path: &Path, size: u64) -> Option<Part> {
        let mut s = self.state.lock().unwrap();
        if let Some(i) = s.find(&self.root, path) {
            if i == 0 { return None }
            let (size, files) = (s.dirs[i as usize].size, s.dirs[i as usize].files);
            let up = s.dirs[i as usize].up;
            s.dirs[i as usize].gone = true;
            s.add(up, -(size as i64), -(files as i64));
            return Some(Part { path: path.into(), size, files, dir: true });
        }
        let i = s.find(&self.root, path.parent()?)?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        s.big.retain(|b| !(b.0.1 == i && *b.0.2 == *name));
        s.add(i, -(size as i64), -1);
        Some(Part { path: path.into(), size, files: 1, dir: false })
    }
    /// It is back.
    pub fn give(&self, p: &Part) {
        let mut s = self.state.lock().unwrap();
        let Some(i) = p.path.parent().and_then(|d| s.find(&self.root, d)) else { return };
        let name = p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if p.dir {
            let (from, n) = s.dirs[i as usize].kids;
            let Some(k) = (from..from + n).find(|k| s.dirs[*k as usize].name.eq_ignore_ascii_case(&name)) else { return };
            s.dirs[k as usize].gone = false;
        } else { s.big.push(Reverse((p.size, i, name.into()))) }
        s.add(i, p.size as i64, p.files as i64);
    }
}
impl State {
    fn add(&mut self, mut i: u32, size: i64, files: i64) {
        loop {
            let d = &mut self.dirs[i as usize];
            (d.size, d.files) = (d.size.saturating_add_signed(size), d.files.saturating_add_signed(files));
            if i == 0 { return }
            i = d.up;
        }
    }
    fn kids(&self, i: u32) -> impl Iterator<Item = &Dir> { let (from, n) = self.dirs[i as usize].kids; self.dirs[from as usize..(from + n) as usize].iter() }
    fn find(&self, root: &Path, p: &Path) -> Option<u32> {
        let mut i = 0;
        for c in p.strip_prefix(root).ok()?.components() {
            let Component::Normal(n) = c else { continue };
            let n = n.to_string_lossy();
            let (from, _) = self.dirs[i as usize].kids;
            i = from + self.kids(i).position(|d| *d.name == *n)? as u32;
        }
        Some(i)
    }
    fn lost(&self, mut i: u32) -> bool { while i != 0 { if self.dirs[i as usize].gone { return true } i = self.dirs[i as usize].up } false }
    fn path(&self, root: &Path, mut i: u32) -> PathBuf {
        let mut n = vec![];
        while i != 0 { n.push(&*self.dirs[i as usize].name); i = self.dirs[i as usize].up }
        n.iter().rev().fold(root.to_path_buf(), |p, n| p.join(n))
    }
}
/// When nobody looks any more, the threads have nothing to do either. They hold on to the tree themselves, so this must be said.
pub struct Watch(pub Arc<Tree>);
impl Drop for Watch { fn drop(&mut self) { self.0.stop.store(true, Relaxed) } }

#[cfg(test)]
mod tests {
    use super::*;
    fn made(name: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("glassbar-sizes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        for (p, n) in [("a/one.bin", 5000), ("a/deep/two.bin", 70000), ("a/deep/er/three.bin", 3), ("b/four.bin", 900), ("five.bin", 10), ("empty/none", 0)] {
            let p = r.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, vec![1u8; n]).unwrap();
        }
        r
    }
    fn wait(t: &Tree) { for _ in 0..1000 { if t.done() { return } std::thread::sleep(Duration::from_millis(5)) } panic!("it never ended") }
    #[test]
    fn everything_is_added_up() {
        let r = made("sum");
        for n in [1, 6] {
            let t = Tree::count(r.clone(), n);
            wait(&t);
            assert_eq!(t.total(), (75913, 6, 0));
            let mut f = t.folders(&r); f.sort();
            assert_eq!(f, [("a".into(), 75003, 3), ("b".into(), 900, 1), ("empty".into(), 0, 1)]);
            assert_eq!(t.of(&r.join("a/deep")), Some((70003, 2)));
            assert_eq!(t.of(&r.join("a/none")), None);
            assert_eq!(t.biggest().iter().map(|b| b.1).collect::<Vec<_>>(), [70000, 5000, 900, 10, 3]);
            assert_eq!(t.biggest()[0].0, r.join("a").join("deep").join("two.bin"));
        }
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn what_is_deleted_goes_and_comes_back() {
        let r = made("take");
        let t = Tree::count(r.clone(), 3);
        wait(&t);
        let f = t.take(&r.join("a").join("one.bin"), 5000).unwrap();
        let d = t.take(&r.join("a").join("deep"), 0).unwrap();
        assert_eq!((d.size, d.files), (70003, 2));
        assert_eq!(t.total(), (910, 3, 0));
        assert_eq!(t.biggest().len(), 2);
        assert!(t.folders(&r.join("a")).is_empty());
        t.give(&d); t.give(&f);
        assert_eq!(t.total(), (75913, 6, 0));
        assert_eq!(t.biggest().len(), 5);
        assert!(t.take(&r, 0).is_none() && t.take(Path::new("C:\\elsewhere"), 5).is_none());
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn a_folder_that_is_not_there() { let t = Tree::count("C:\\no-such-folder-here".into(), 2); wait(&t); assert_eq!(t.total(), (0, 0, 1)); }
}
