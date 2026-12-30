//! The pictures of files: thumbnails, and icons where there are none. Windows makes them, on threads, and those asked for last come first.

use super::disk::{self, Entry};
use crate::apps::Pixels;
use crate::gfx::Gfx;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::*;

struct Want { key: String, path: PathBuf, px: i32, icon: bool }
type Queue = Arc<(Mutex<Vec<Want>>, Condvar)>;
pub struct Pics { have: HashMap<String, (Option<ID2D1Bitmap>, u64)>, asked: HashSet<String>, queue: Queue, clock: u64 }
/// So many are kept, and so many wait. What has scrolled past long ago is not worth it.
const KEEP: usize = 700;
const WAIT: usize = 240;

/// Files that look like what is in them.
fn seen(ext: &str) -> bool { matches!(ext, "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "avif" | "tif" | "tiff" | "svg" | "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "pdf" | "mp3" | "flac" | "m4a" | "docx" | "pptx" | "xlsx" | "psd") }
/// Files with an icon of their own.
fn own(ext: &str) -> bool { matches!(ext, "exe" | "lnk" | "url" | "ico" | "cur" | "msi" | "scr") }

fn get(w: &Want) -> Option<Pixels> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(w.path.as_os_str()), None).ok()?;
        let z = SIZE { cx: w.px, cy: w.px };
        let b = if w.icon { None } else { f.GetImage(z, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).ok() };
        crate::wins::read(b.or_else(|| f.GetImage(z, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok())?)
    }
}

impl Pics {
    pub fn new(tell: impl Fn(String, Option<Pixels>) + Send + Clone + 'static) -> Pics {
        let queue: Queue = Default::default();
        for _ in 0..3 {
            let (q, tell) = (queue.clone(), tell.clone());
            std::thread::spawn(move || {
                unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
                loop {
                    let w = { let mut v = q.0.lock().unwrap(); loop { if let Some(w) = v.pop() { break w } v = q.1.wait(v).unwrap() } };
                    let p = get(&w);
                    tell(w.key, p)
                }
            });
        }
        Pics { have: HashMap::new(), asked: HashSet::new(), queue, clock: 0 }
    }
    pub fn come(&mut self, g: &Gfx, key: String, p: Option<Pixels>) {
        self.asked.remove(&key);
        self.have.insert(key, (p.and_then(|p| g.bitmap(&p.0, p.1, p.2).ok()), self.clock));
        if self.have.len() > KEEP { let mut t: Vec<u64> = self.have.values().map(|v| v.1).collect(); t.sort_unstable(); let old = t[KEEP / 3]; self.have.retain(|_, v| v.1 > old) }
    }
    /// Another scale, or another screen: all of them anew.
    pub fn clear(&mut self) { self.have.clear() }
    /// A painting begins. What is used in it stays longest.
    pub fn count(&self) -> usize { self.have.values().filter(|v| v.0.is_some()).count() }
    pub fn tick(&mut self) { self.clock += 1 }
    fn ask(&mut self, key: String, path: PathBuf, px: i32, icon: bool) -> Option<ID2D1Bitmap> {
        if let Some(v) = self.have.get_mut(&key) { v.1 = self.clock; return v.0.clone() }
        if self.asked.insert(key.clone()) {
            let mut q = self.queue.0.lock().unwrap();
            q.push(Want { key, path, px, icon });
            if q.len() > WAIT { let w = q.remove(0); self.asked.remove(&w.key); }
            self.queue.1.notify_one()
        }
        None
    }
    /// The picture, and whether it shows what is in the file.
    pub fn of(&mut self, e: &Entry, scale: f32) -> Option<(ID2D1Bitmap, bool)> {
        let ext = e.ext();
        let p = e.path.display();
        let (big, small) = ((112. * scale) as i32, (64. * scale) as i32);
        // Most folders look the same. Those that do not are marked by Windows as read-only or as part of the system.
        if e.dir { return self.ask(if e.attr & 5 != 0 { format!("{p}") } else { "/folder".into() }, e.path.clone(), small, true).map(|b| (b, false)) }
        if seen(&ext) && !disk::away(e.attr) { return self.ask(format!("{p}|{}|{}", e.when, e.size), e.path.clone(), big, false).map(|b| { let z = unsafe { b.GetSize() }; (b, z.width != z.height || !matches!(ext.as_str(), "pdf" | "docx" | "pptx" | "xlsx")) }) }
        self.ask(if own(&ext) { format!("{p}|{}", e.when) } else { format!("/.{ext}") }, e.path.clone(), small, true).map(|b| (b, false))
    }
    /// As large as it can be shown.
    pub fn large(&mut self, e: &Entry, px: i32) -> Option<ID2D1Bitmap> { let icon = e.dir || !seen(&e.ext()); self.ask(format!("large|{}|{}", e.path.display(), e.when), e.path.clone(), if icon { 256 } else { px }, icon) }
}
