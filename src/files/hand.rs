//! Everything that changes files. Windows itself does the work, so its questions (replace? as administrator?) come as always.
//!
//! Nothing is deleted for good unless somebody asks for exactly that: it goes to the Recycle Bin, and from there it can come back.

use super::disk::{self, Entry, Needed};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use windows::core::{implement, w, Error, Interface, Ref, Result, HRESULT, HSTRING, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub enum Job { Copy(Vec<PathBuf>, PathBuf), Move(Vec<PathBuf>, PathBuf), Delete(Vec<PathBuf>), /// For good. Windows asks before.
    Nuke(Vec<Entry>), /// The same after a clear yes to our own question.
    Sure(Vec<Entry>), Rename(PathBuf, String), Folder(PathBuf, String), Restore(Vec<Entry>), Empty, Undo(Undo) }

/// What it takes to make something undone.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo { /// What went to the Recycle Bin: its name there, and where it was.
    Delete(Vec<(Vec<u8>, PathBuf)>), Copy(Vec<PathBuf>), /// Where it is, and where it was.
    Move(Vec<(PathBuf, PathBuf)>), Folder(PathBuf) }

#[derive(Clone, Debug, Default)]
pub struct Done { /// What there is now that was not there before.
    pub new: Vec<PathBuf>, /// What is no longer where it was.
    pub gone: Vec<PathBuf>, /// What the Recycle Bin does not take. It is still there, and somebody has to decide.
    pub lost: Vec<PathBuf>, /// So many older things Windows has removed from the bin to make room.
    pub pushed: u64, pub undo: Option<Undo>, pub wrong: Option<String>, /// It was an undo, so there is nothing to offer.
    pub undone: bool }

pub enum Say { Begun(String), Part(f32), Done(Job, Done) }
pub type Tell = Arc<dyn Fn(Say) + Send + Sync>;

pub struct Hand { jobs: Sender<Job>, stop: Arc<AtomicBool> }
impl Hand {
    /// One thing after the other, in the order in which it was asked for.
    pub fn new(owner: HWND, tell: Tell) -> Hand {
        let (jobs, rx) = channel::<Job>();
        let stop = Arc::new(AtomicBool::new(false));
        let (owner, halt) = (owner.0 as isize, stop.clone());
        std::thread::spawn(move || {
            unsafe { let _ = OleInitialize(None); }
            let needed = Needed::new();
            while let Ok(j) = rx.recv() {
                halt.store(false, Relaxed);
                tell(Say::Begun(doing(&j)));
                let d = work(&j, HWND(owner as _), &needed, &tell, &halt).unwrap_or_else(|e| Done { wrong: Some(why(&e)), ..Default::default() });
                tell(Say::Done(j, d));
            }
        });
        Hand { jobs, stop }
    }
    pub fn ask(&self, j: Job) { let _ = self.jobs.send(j); }
    pub fn stop(&self) { self.stop.store(true, Relaxed) }
}

fn things(v: usize) -> String { if v == 1 { "1 item".into() } else { format!("{} items", disk::count(v as u64)) } }
fn doing(j: &Job) -> String {
    match j {
        Job::Copy(v, _) => format!("Copying {}", things(v.len())), Job::Move(v, _) => format!("Moving {}", things(v.len())),
        Job::Delete(v) => format!("Deleting {}", things(v.len())), Job::Nuke(v) | Job::Sure(v) => format!("Deleting {}", things(v.len())),
        Job::Rename(..) => "Renaming".into(), Job::Folder(..) => "New folder".into(), Job::Restore(v) => format!("Bringing back {}", things(v.len())), Job::Empty => "Emptying the Recycle Bin".into(), Job::Undo(_) => "Undoing".into(),
    }
}
fn why(e: &Error) -> String {
    let c = e.code();
    // Somebody has said no to Windows; there is nothing to explain.
    if c == HRESULT::from_win32(ERROR_CANCELLED.0) || c == E_ABORT || c.0 as u32 == 0x8027_0000 { return String::new() }
    if c == E_ACCESSDENIED { return "Windows does not allow this here.".into() }
    if c == HRESULT::from_win32(ERROR_SHARING_VIOLATION.0) { return "A program is still using this file.".into() }
    format!("That did not work. {}", e.message())
}

// ---------- the work ----------

pub fn item(p: &Path) -> Result<IShellItem> { unsafe { SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None) } }
fn path_of(i: &IShellItem) -> Option<PathBuf> { unsafe { i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| take(p).into()) } }
pub fn take(p: PWSTR) -> String { unsafe { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s } }
/// How Windows calls something, wherever it is. Only that finds it again in the Recycle Bin.
fn id_of(i: &IShellItem) -> Vec<u8> {
    unsafe {
        let Ok(p) = SHGetIDListFromObject(i) else { return vec![] };
        let v = std::slice::from_raw_parts(p as *const u8, ILGetSize(Some(p)) as usize).to_vec();
        CoTaskMemFree(Some(p as _));
        v
    }
}
fn by_id(id: &[u8]) -> Result<IShellItem> { if id.len() < 2 { return Err(E_INVALIDARG.into()) } unsafe { SHCreateItemFromIDList(id.as_ptr() as *const ITEMIDLIST) } }

#[derive(Default)]
struct Log { lost: Vec<PathBuf>, made: Vec<(PathBuf, PathBuf)>, binned: Vec<(PathBuf, Vec<u8>)>, gone: Vec<PathBuf>, wrong: Option<HRESULT> }
#[implement(IFileOperationProgressSink)]
struct Sink { /// Nothing may be deleted for good.
    guard: bool, log: Arc<Mutex<Log>>, tell: Tell, stop: Arc<AtomicBool>, last: AtomicPart }
type AtomicPart = std::sync::atomic::AtomicU32;
impl Sink_Impl {
    fn go(&self) -> Result<()> { if self.stop.load(Relaxed) { Err(HRESULT::from_win32(ERROR_CANCELLED.0).into()) } else { Ok(()) } }
    fn note(&self, from: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) {
        let mut l = self.log.lock().unwrap();
        if hr.is_err() { l.wrong.get_or_insert(hr); return }
        if let (Some(f), Some(n)) = (from.as_ref().and_then(path_of), new.as_ref().and_then(path_of)) { l.made.push((f, n)) }
    }
}
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { self.note(i, hr, n); Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { self.go() }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { self.note(i, hr, n); Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { self.go() }
    fn PostCopyItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> { self.note(i, hr, n); Ok(()) }
    fn PreDeleteItem(&self, how: u32, i: Ref<IShellItem>) -> Result<()> {
        self.go()?;
        // Windows says beforehand whether it goes to the Recycle Bin. If not, it stays, and we ask.
        if self.guard && how & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 { if let Some(p) = i.as_ref().and_then(path_of) { self.log.lock().unwrap().lost.push(p) } return Err(E_ABORT.into()) }
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, hr: HRESULT, bin: Ref<IShellItem>) -> Result<()> {
        let mut l = self.log.lock().unwrap();
        if hr.is_err() { l.wrong.get_or_insert(hr); return Ok(()) }
        let Some(p) = i.as_ref().and_then(path_of) else { return Ok(()) };
        if let Some(b) = bin.as_ref() { l.binned.push((p.clone(), id_of(b))) }
        l.gone.push(p);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, hr: HRESULT, n: Ref<IShellItem>) -> Result<()> {
        let mut l = self.log.lock().unwrap();
        if hr.is_err() { l.wrong.get_or_insert(hr); }
        if let Some(p) = n.as_ref().and_then(path_of) { l.made.push((p.clone(), p)) }
        Ok(())
    }
    fn UpdateProgress(&self, all: u32, sofar: u32) -> Result<()> {
        self.go()?;
        // A hundred steps are enough to look smooth.
        let p = if all == 0 { 0 } else { (sofar as u64 * 100 / all as u64) as u32 };
        if self.last.swap(p, Relaxed) != p { (self.tell)(Say::Part(p as f32 / 100.)) }
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

/// `false`: somebody has stopped it, or said no.
fn run(owner: HWND, flags: FILEOPERATION_FLAGS, tell: &Tell, stop: &Arc<AtomicBool>, add: impl FnOnce(&IFileOperation) -> Result<()>) -> Result<Log> {
    let log = Arc::new(Mutex::new(Log::default()));
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // Nobody sits in front of a test who could answer.
        let quiet = if crate::testing() && std::env::var_os("GLASSBAR_TEST_ASK").is_none() { FOF_NOERRORUI | FOF_NOCONFIRMATION } else { FILEOPERATION_FLAGS(0) };
        op.SetOperationFlags(FOF_SILENT | FOF_NOCONFIRMMKDIR | flags | quiet)?;
        if !owner.is_invalid() { op.SetOwnerWindow(owner)? }
        let sink: IFileOperationProgressSink = Sink { guard: flags.contains(FOFX_RECYCLEONDELETE), log: log.clone(), tell: tell.clone(), stop: stop.clone(), last: AtomicPart::new(1000) }.into();
        let c = op.Advise(&sink)?;
        add(&op)?;
        let r = op.PerformOperations();
        let _ = op.Unadvise(c);
        let l = std::mem::take(&mut *log.lock().unwrap());
        // What was done before it stopped is done, and can be undone.
        if let (Err(e), true) = (r, l.made.is_empty() && l.gone.is_empty() && l.lost.is_empty()) { return Err(l.wrong.map(Error::from).unwrap_or(e)) }
        Ok(l)
    }
}
const UNDO: FILEOPERATION_FLAGS = FOF_ALLOWUNDO;
const BIN: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOFX_RECYCLEONDELETE.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0);

fn work(j: &Job, owner: HWND, needed: &Needed, tell: &Tell, stop: &Arc<AtomicBool>) -> Result<Done> {
    let free = |v: &[PathBuf]| -> Vec<PathBuf> { v.iter().filter(|p| !needed.has(p)).cloned().collect() };
    let stays = || Done { wrong: Some("This is needed, so it stays where it is.".into()), ..Default::default() };
    // Only what was asked for, not everything inside it.
    let top = |l: &Log, v: &[PathBuf]| -> Vec<(PathBuf, PathBuf)> { l.made.iter().filter(|m| v.iter().any(|p| disk::same(p, &m.0))).cloned().collect() };
    let wrong = |l: &Log| l.wrong.map(|h| why(&h.into())).filter(|w| !w.is_empty());
    unsafe {
        match j {
            Job::Copy(v, to) | Job::Move(v, to) => {
                let copy = matches!(j, Job::Copy(..));
                let v = if copy { v.clone() } else { free(v) };
                if v.is_empty() { return Ok(stays()) }
                let dir = item(to)?;
                // What is put together with something that was there already cannot be told apart again.
                let there: Vec<PathBuf> = v.iter().filter_map(|p| p.file_name().map(|n| to.join(n))).filter(|p| p.exists()).collect();
                let here = v.iter().all(|p| p.parent().is_some_and(|d| disk::same(d, to)));
                let l = run(owner, UNDO | if copy && here { FOF_RENAMEONCOLLISION } else { FILEOPERATION_FLAGS(0) }, tell, stop, |op| {
                    for p in &v { let i = item(p)?; if copy { op.CopyItem(&i, &dir, None, None)? } else { op.MoveItem(&i, &dir, None, None)? } }
                    Ok(())
                })?;
                let made = top(&l, &v);
                let clean: Vec<_> = made.iter().filter(|m| !there.iter().any(|t| disk::same(t, &m.1))).cloned().collect();
                Ok(Done { new: made.iter().map(|m| m.1.clone()).collect(), gone: if copy { vec![] } else { made.iter().map(|m| m.0.clone()).collect() }, wrong: wrong(&l),
                    undo: (!clean.is_empty()).then(|| if copy { Undo::Copy(clean.into_iter().map(|m| m.1).collect()) } else { Undo::Move(clean.into_iter().map(|m| (m.1, m.0)).collect()) }), ..Default::default() })
            }
            Job::Delete(v) => {
                let v = free(v);
                if v.is_empty() { return Ok(stays()) }
                let before = binned();
                let mut l = Log::default();
                // What is too large Windows would delete for good, after a question that is easily overlooked. So that is found out before.
                let (big, mut left): (Vec<PathBuf>, Vec<PathBuf>) = v.iter().cloned().partition(|p| room(p).is_some_and(|r| weight(p, r) > r));
                l.lost = big;
                // One that has no bin on its drive stops all of them, so the others get another turn without it.
                while !left.is_empty() {
                    let n = run(owner, BIN, tell, stop, |op| { for p in &left { op.DeleteItem(&item(p)?, None)? } Ok(()) })?;
                    let again = !n.lost.is_empty();
                    l.gone.extend(n.gone); l.binned.extend(n.binned); l.lost.extend(n.lost);
                    if !again { l.wrong = n.wrong; break }
                    left.retain(|p| p.exists() && !l.lost.iter().any(|x| disk::inside(x, p)));
                }
                let lost: Vec<PathBuf> = v.iter().filter(|p| p.exists() && l.lost.iter().any(|x| disk::inside(x, p))).cloned().collect();
                let gone: Vec<PathBuf> = l.gone.iter().filter(|g| v.iter().any(|p| disk::same(p, g))).cloned().collect();
                let back: Vec<_> = l.binned.iter().filter(|b| v.iter().any(|p| disk::same(p, &b.0)) && !b.1.is_empty()).map(|b| (b.1.clone(), b.0.clone())).collect();
                let pushed = (before + back.len() as u64).saturating_sub(binned());
                Ok(Done { gone, lost, pushed, undo: (!back.is_empty()).then_some(Undo::Delete(back)), wrong: wrong(&l), ..Default::default() })
            }
            Job::Nuke(v) | Job::Sure(v) => {
                let ask = if matches!(j, Job::Sure(_)) { FOF_NOCONFIRMATION } else { FILEOPERATION_FLAGS(0) };
                let v: Vec<&Entry> = v.iter().filter(|e| !e.id.is_empty() || !needed.has(&e.path)).collect();
                if v.is_empty() { return Ok(stays()) }
                let l = run(owner, ask, tell, stop, |op| { for e in &v { op.DeleteItem(&if e.id.is_empty() { item(&e.path)? } else { by_id(&e.id)? }, None)? } Ok(()) })?;
                Ok(Done { gone: if l.gone.is_empty() { vec![] } else { v.iter().map(|e| e.path.clone()).filter(|p| !p.exists()).collect() }, wrong: wrong(&l), ..Default::default() })
            }
            Job::Rename(p, name) => {
                if needed.has(p) { return Ok(stays()) }
                if let Some(w) = disk::wrong(name) { return Ok(Done { wrong: Some(w.into()), ..Default::default() }) }
                let to = p.with_file_name(name);
                if to.exists() && !disk::same(&to, p) { return Ok(Done { wrong: Some("There is already something with this name.".into()), ..Default::default() }) }
                let l = run(owner, UNDO, tell, stop, |op| op.RenameItem(&item(p)?, &HSTRING::from(name.as_str()), None))?;
                let now = l.made.first().map(|m| m.1.clone());
                Ok(Done { new: now.iter().cloned().collect(), gone: now.iter().map(|_| p.clone()).collect(), undo: now.map(|n| Undo::Move(vec![(n, p.clone())])), wrong: wrong(&l), ..Default::default() })
            }
            Job::Folder(dir, name) => {
                let l = run(owner, UNDO, tell, stop, |op| op.NewItem(&item(dir)?, windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0, &HSTRING::from(name.as_str()), PCWSTR::null(), None))?;
                let new = l.made.first().map(|m| m.1.clone());
                Ok(Done { new: new.iter().cloned().collect(), undo: new.map(Undo::Folder), wrong: wrong(&l), ..Default::default() })
            }
            Job::Restore(v) => back(&v.iter().filter(|e| !e.from.is_empty()).map(|e| (e.id.clone(), Path::new(&e.from).join(&e.name))).collect::<Vec<_>>(), owner, tell, stop),
            // Windows asks, and says how much it is.
            Job::Empty if crate::testing() => Ok(Done { wrong: Some("A test does not empty it.".into()), ..Default::default() }),
            Job::Empty => { SHEmptyRecycleBinW(Some(owner), None, 0)?; Ok(Done::default()) }
            Job::Undo(u) => {
                let mut d = match u {
                    Undo::Delete(v) => back(v, owner, tell, stop)?,
                    // Copies may have been changed since, so they are not gone for good either.
                    Undo::Copy(v) => work(&Job::Delete(v.clone()), owner, needed, tell, stop)?,
                    Undo::Folder(p) => work(&Job::Delete(vec![p.clone()]), owner, needed, tell, stop)?,
                    Undo::Move(v) => {
                        let l = run(owner, UNDO, tell, stop, |op| { for (now, was) in v { let (i, d) = (item(now)?, was.parent().ok_or(E_INVALIDARG)?); let n = HSTRING::from(was.file_name().unwrap_or_default());
                            if now.parent().is_some_and(|p| disk::same(p, d)) { op.RenameItem(&i, &n, None)? } else { op.MoveItem(&i, &item(d)?, &n, None)? } } Ok(()) })?;
                        let m = top(&l, &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>());
                        Done { new: m.iter().map(|m| m.1.clone()).collect(), gone: m.iter().map(|m| m.0.clone()).collect(), wrong: wrong(&l), ..Default::default() }
                    }
                };
                (d.undo, d.undone) = (None, true);
                Ok(d)
            }
        }
    }
}
/// Out of the Recycle Bin, to where it was.
fn back(v: &[(Vec<u8>, PathBuf)], owner: HWND, tell: &Tell, stop: &Arc<AtomicBool>) -> Result<Done> {
    let l = run(owner, FILEOPERATION_FLAGS(0), tell, stop, |op| unsafe {
        for (id, was) in v {
            let dir = was.parent().ok_or(E_INVALIDARG)?;
            let _ = std::fs::create_dir_all(dir);
            // Windows removes the oldest when the bin is full, and somebody may have emptied it.
            if !by_id(id).ok().and_then(|i| path_of(&i)).is_some_and(|p| p.exists()) { return Err(Error::new(E_FAIL, "It is no longer in the Recycle Bin.")) }
            op.MoveItem(&by_id(id)?, &item(dir)?, &HSTRING::from(was.file_name().unwrap_or_default()), None)?;
        }
        Ok(())
    })?;
    Ok(Done { new: v.iter().map(|x| x.1.clone()).filter(|p| p.exists()).collect(), wrong: l.wrong.map(|h| why(&h.into())).filter(|w| !w.is_empty()), ..Default::default() })
}

// ---------- the Recycle Bin ----------

/// How much the bin takes on the drive where this lies. `None`: Windows does not say.
fn room(p: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    unsafe {
        let (mut root, mut name) = ([0u16; 512], [0u16; 64]);
        GetVolumePathNameW(&HSTRING::from(p.as_os_str()), &mut root).ok()?;
        GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name).ok()?;
        let name = PWSTR(name.as_mut_ptr()).to_string().ok()?;
        let key = HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{}", &name[name.find('{')?..=name.find('}')?]));
        let read = |what: PCWSTR| { let (mut v, mut n) = (0u32, 4u32); RegGetValueW(HKEY_CURRENT_USER, &key, what, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).is_ok().then_some(v) };
        // Somebody has set that everything is deleted at once.
        if read(w!("NukeOnDelete")) == Some(1) { return Some(0) }
        read(w!("MaxCapacity")).map(|mb| (mb as u64) << 20)
    }
}
/// How large it is, with everything in it. Beyond `enough` nobody needs to know exactly.
fn weight(p: &Path, enough: u64) -> u64 {
    let Some(e) = disk::one(p) else { return 0 };
    if !e.dir { return e.size.max((enough == 0) as u64) }
    if enough == 0 { return 1 }
    // A link is only a link, whatever it leads to.
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) { return 0 }
    let w = super::sizes::Watch(super::sizes::Tree::count(p.into(), 4));
    loop { let (n, ..) = w.0.total(); if n > enough || w.0.done() { return n } std::thread::sleep(std::time::Duration::from_millis(4)) }
}

pub fn bin() -> std::result::Result<Vec<Entry>, String> {
    (|| -> Result<Vec<Entry>> {
        unsafe {
            let b: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
            let all: IEnumShellItems = b.BindToHandler(None, &BHID_EnumItems)?;
            let key = |n: PCWSTR| { let mut k = PROPERTYKEY::default(); PSGetPropertyKeyFromName(n, &mut k).map(|_| k) };
            let (from, when, size) = (key(w!("System.Recycle.DeletedFrom"))?, key(w!("System.Recycle.DateDeleted"))?, key(w!("System.Size"))?);
            let mut out = vec![];
            loop {
                let mut one = [None];
                let mut n = 0;
                if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 { break }
                let Some(i) = one[0].take() else { break };
                let Ok(p) = i.cast::<IShellItem2>() else { continue };
                let path = path_of(&i).unwrap_or_default();
                let was = p.GetString(&from).map(|s| take(s)).unwrap_or_default();
                let t = p.GetFileTime(&when).map(|t| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64).unwrap_or(0);
                // The name that is shown may lack its ending, but there it lies under that ending.
                let mut name = i.GetDisplayName(SIGDN_NORMALDISPLAY).map(|s| take(s)).unwrap_or_default();
                // And sometimes all of its old place stands before it.
                if let Some(n) = name.rsplit('\\').next().filter(|n| !n.is_empty()) { name = n.to_string() }
                let dir = path.is_dir();
                if let (false, Some(e)) = (dir, path.extension().map(|e| e.to_string_lossy().into_owned())) { if !name.to_lowercase().ends_with(&format!(".{}", e.to_lowercase())) { name = format!("{name}.{e}") } }
                out.push(Entry { name, dir, size: p.GetUInt64(&size).unwrap_or(0), when: t, from: was, id: id_of(&i), path, ..Default::default() });
            }
            out.sort_by(|a, b| b.when.cmp(&a.when));
            Ok(out)
        }
    })().map_err(|e| format!("The Recycle Bin cannot be read. {}", e.message()))
}
/// How many things are in it.
pub fn binned() -> u64 { let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() }; unsafe { SHQueryRecycleBinW(None, &mut i) }.map(|_| i.i64NumItems as u64).unwrap_or(0) }

// ---------- what can be taken elsewhere ----------

fn array(v: &[PathBuf]) -> Result<IShellItemArray> {
    unsafe {
        let mut ids: Vec<*const ITEMIDLIST> = vec![];
        for p in v { let mut id = std::ptr::null_mut(); if SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut id, 0, None).is_ok() { ids.push(id) } }
        let a = SHCreateShellItemArrayFromIDLists(&ids);
        for i in ids { CoTaskMemFree(Some(i as _)) }
        a
    }
}
pub fn data(v: &[PathBuf]) -> Result<IDataObject> { unsafe { array(v)?.BindToHandler(None, &BHID_DataObject) } }
fn format(c: u16) -> FORMATETC { FORMATETC { cfFormat: c, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 } }
fn effect() -> u16 { unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16 } }
/// Files, together with what is meant to happen to them.
fn carried(v: &[PathBuf], cut: bool) -> Result<IDataObject> {
    unsafe {
        let d = data(v)?;
        let m = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        let p = GlobalLock(m) as *mut u32;
        if !p.is_null() { *p = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0 }; let _ = GlobalUnlock(m); }
        d.SetData(&format(effect()), &STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: m }, pUnkForRelease: std::mem::ManuallyDrop::new(None) }, true)?;
        Ok(d)
    }
}
/// A test has a clipboard of its own. The real one belongs to whoever sits here.
static TRIAL: Mutex<Option<(Vec<PathBuf>, bool)>> = Mutex::new(None);
pub fn put(v: &[PathBuf], cut: bool) -> Result<()> {
    if crate::testing() { *TRIAL.lock().unwrap() = Some((v.to_vec(), cut)); return Ok(()) }
    unsafe {
        OleSetClipboard(&carried(v, cut)?)?;
        // So that it can still be put down after this window is closed.
        let _ = OleFlushClipboard();
        Ok(())
    }
}
pub fn files(d: &IDataObject) -> Vec<PathBuf> {
    unsafe {
        let Ok(a) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(d) else { return vec![] };
        (0..a.GetCount().unwrap_or(0)).filter_map(|i| a.GetItemAt(i).ok()).filter_map(|i| path_of(&i)).collect()
    }
}
/// The files that were copied or cut, here or in any other program.
pub fn taken() -> Option<(Vec<PathBuf>, bool)> { if crate::testing() { return TRIAL.lock().unwrap().clone() } unpacked(&unsafe { OleGetClipboard() }.ok()?) }
fn unpacked(d: &IDataObject) -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        let v = files(d);
        if v.is_empty() { return None }
        let mut cut = false;
        if let Ok(mut m) = d.GetData(&format(effect())) { let p = GlobalLock(m.u.hGlobal) as *const u32; if !p.is_null() { cut = *p & DROPEFFECT_MOVE.0 != 0 && *p & DROPEFFECT_COPY.0 == 0; let _ = GlobalUnlock(m.u.hGlobal); } ReleaseStgMedium(&mut m) }
        Some((v, cut))
    }
}
pub fn let_go() { if crate::testing() { *TRIAL.lock().unwrap() = None; return } unsafe { let _ = OleSetClipboard(None); } }

/// What putting these down there would do, or nothing if that makes no sense.
pub fn landing(v: &[PathBuf], to: &Path, ctrl: bool, shift: bool) -> Option<bool> {
    if v.is_empty() || v.iter().any(|p| disk::inside(to, p)) { return None }
    let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_ascii_lowercase());
    let copy = if ctrl { true } else if shift { false } else { v.iter().any(|p| drive(p) != drive(to)) };
    if !copy && v.iter().all(|p| p.parent().is_some_and(|d| disk::same(d, to))) { return None }
    Some(copy)
}
/// Where the pointer is with something in hand. The answer: copy it there, move it there, or neither.
pub trait Ground { fn over(&self, v: &[PathBuf], at: POINT, ctrl: bool, shift: bool, drop: bool) -> Option<bool>; fn left(&self); }
#[implement(IDropTarget)]
pub struct Target { pub ground: Box<dyn Ground>, pub held: Mutex<Vec<PathBuf>> }
impl Target_Impl {
    fn say(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, out: *mut DROPEFFECT, drop: bool) {
        let v = self.held.lock().unwrap().clone();
        let r = self.ground.over(&v, POINT { x: pt.x, y: pt.y }, k.contains(MK_CONTROL), k.contains(MK_SHIFT), drop);
        // Who gave it away must not delete it as well after a move, so that answer is no.
        unsafe { *out = match r { Some(true) => DROPEFFECT_COPY, Some(false) if !drop => DROPEFFECT_MOVE, _ => DROPEFFECT_NONE } & *out }
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> { *self.held.lock().unwrap() = d.as_ref().map(files).unwrap_or_default(); self.say(k, pt, e, false); Ok(()) }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.say(k, pt, e, false); Ok(()) }
    fn DragLeave(&self) -> Result<()> { self.held.lock().unwrap().clear(); self.ground.left(); Ok(()) }
    fn Drop(&self, _: Ref<IDataObject>, k: MODIFIERKEYS_FLAGS, pt: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.say(k, pt, e, true); self.held.lock().unwrap().clear(); self.ground.left(); Ok(()) }
}
/// Takes them along with the pointer. It lasts until they are put down somewhere.
pub fn drag(h: HWND, v: &[PathBuf]) { unsafe { if let Ok(d) = data(v) { let _ = SHDoDragDrop(Some(h), &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK); } } }

// ---------- the menu of Windows ----------

thread_local! { static MENU: std::cell::RefCell<Option<IContextMenu3>> = const { std::cell::RefCell::new(None) }; }
/// Its smaller menus are filled when they open, by whoever has put them there.
pub fn menu_message(m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) { return None }
    let c = MENU.with(|c| c.borrow().clone())?;
    let mut r = LRESULT(0);
    unsafe { c.HandleMenuMsg2(m, wp, lp, Some(&mut r)) }.ok().map(|_| r)
}
/// Everything that other programs have added. Returns what this program does itself: "rename", "delete", "cut" or "copy".
pub fn windows_menu(h: HWND, v: &[PathBuf], at: POINT) -> Result<Option<String>> {
    unsafe {
        let c: IContextMenu = array(v)?.BindToHandler(None, &BHID_SFUIObject)?;
        let m = CreatePopupMenu()?;
        let r = (|| -> Result<Option<String>> {
            c.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL | CMF_CANRENAME).ok()?;
            MENU.with(|x| *x.borrow_mut() = c.cast().ok());
            let id = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, h, None).0;
            MENU.with(|x| *x.borrow_mut() = None);
            if id <= 0 { return Ok(None) }
            let mut b = [0u8; 128];
            let _ = c.GetCommandString(id as usize - 1, GCS_VERBA, None, windows::core::PSTR(b.as_mut_ptr()), b.len() as u32);
            let verb = String::from_utf8_lossy(&b[..b.iter().position(|x| *x == 0).unwrap_or(0)]).to_lowercase();
            if matches!(verb.as_str(), "rename" | "delete" | "cut" | "copy") { return Ok(Some(verb)) }
            c.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: PCSTR((id - 1) as usize as _), nShow: SW_SHOWNORMAL.0, ..Default::default() })?;
            Ok(None)
        })();
        let _ = DestroyMenu(m);
        r
    }
}
/// One thing out of that menu: "properties" or "openas".
pub fn verb(h: HWND, v: &[PathBuf], verb: PCSTR) -> Result<()> {
    unsafe {
        let c: IContextMenu = array(v)?.BindToHandler(None, &BHID_SFUIObject)?;
        let m = CreatePopupMenu()?;
        let r = c.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL).ok().and_then(|_| c.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd: h, lpVerb: verb, nShow: SW_SHOWNORMAL.0, ..Default::default() }));
        let _ = DestroyMenu(m);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;
    use std::time::Duration;
    /// All of this happens in a folder of its own, and what goes to the Recycle Bin is taken out of it again.
    fn made(name: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("glassbar-hand-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        for p in ["a/one.txt", "a/in/two.txt", "b/one.txt", "three.txt"] { let p = r.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(&p, p.file_name().unwrap().to_string_lossy().as_bytes()).unwrap() }
        r
    }
    fn hand() -> (Hand, Receiver<Say>) { crate::TESTING.store(true, Relaxed); let (tx, rx) = channel(); let tx = Mutex::new(tx); (Hand::new(HWND::default(), Arc::new(move |s| { let _ = tx.lock().unwrap().send(s); })), rx) }
    fn end(rx: &Receiver<Say>) -> Done { loop { if let Say::Done(_, d) = rx.recv_timeout(Duration::from_secs(20)).expect("it never ended") { return d } } }
    #[test]
    fn deleted_and_brought_back() {
        let r = made("del");
        let (h, rx) = hand();
        h.ask(Job::Delete(vec![r.join("three.txt"), r.join("a")]));
        let d = end(&rx);
        assert!(d.wrong.is_none() && d.gone.len() == 2 && !r.join("three.txt").exists() && !r.join("a").exists(), "{d:?}");
        // They lie in the Recycle Bin, with the place where they were.
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let b: Vec<Entry> = bin().unwrap().into_iter().filter(|e| disk::same(Path::new(&e.from), &r)).collect();
        assert_eq!(b.len(), 2, "{b:?}");
        assert!(b.iter().any(|e| e.name == "three.txt" && !e.dir && e.size == 9) && b.iter().any(|e| e.name == "a" && e.dir), "{b:?}");
        h.ask(Job::Undo(d.undo.unwrap()));
        let d = end(&rx);
        assert!(d.undone && d.new.len() == 2 && d.wrong.is_none(), "{d:?}");
        assert_eq!(std::fs::read_to_string(r.join("a/in/two.txt")).unwrap(), "two.txt");
        assert!(!bin().unwrap().iter().any(|e| disk::same(Path::new(&e.from), &r)), "nothing of it is left in the Recycle Bin");
        // The same by way of the Recycle Bin itself.
        h.ask(Job::Delete(vec![r.join("three.txt")])); end(&rx);
        let b: Vec<Entry> = bin().unwrap().into_iter().filter(|e| disk::same(Path::new(&e.from), &r)).collect();
        h.ask(Job::Restore(b)); let d = end(&rx);
        assert!(r.join("three.txt").exists() && d.wrong.is_none(), "{d:?}");
        std::fs::remove_dir_all(r).unwrap();
    }
    /// An empty file of 60 GB that takes no space. No Recycle Bin that Windows sets up for a drive like these is as large.
    #[test]
    fn what_does_not_fit_stays_until_somebody_decides() {
        let r = made("huge");
        let big = r.join("huge.bin");
        std::fs::write(&big, "").unwrap();
        if !std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&big).output().is_ok_and(|o| o.status.success()) { return }
        std::fs::OpenOptions::new().write(true).open(&big).unwrap().set_len(60 << 30).unwrap();
        let (h, rx) = hand();
        // A folder with it inside is as large, and stays as well.
        assert!(room(&big).is_some_and(|m| m > 0 && m < 60 << 30) && weight(&r, room(&big).unwrap()) >= 60 << 30);
        h.ask(Job::Delete(vec![r.clone()]));
        let d = end(&rx);
        assert!(d.lost == [r.clone()] && d.gone.is_empty() && big.exists() && r.join("a/in/two.txt").exists(), "{d:?}");
        h.ask(Job::Delete(vec![big.clone(), r.join("three.txt")]));
        let d = end(&rx);
        // The small one is in the bin, the large one where it was.
        assert!(d.lost == [big.clone()] && big.exists() && d.gone == [r.join("three.txt")] && d.undo.is_some() && d.wrong.is_none(), "{d:?}");
        h.ask(Job::Undo(d.undo.unwrap())); end(&rx);
        assert!(r.join("three.txt").exists());
        h.ask(Job::Sure(vec![Entry { path: big.clone(), ..Default::default() }]));
        let d = end(&rx);
        assert!(!big.exists() && d.gone == [big] && d.undo.is_none(), "{d:?}");
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn copied_moved_renamed_and_all_of_it_undone() {
        let r = made("move");
        let (h, rx) = hand();
        h.ask(Job::Copy(vec![r.join("a")], r.join("b"))); let d = end(&rx);
        assert!(r.join("b/a/in/two.txt").exists() && d.new == [r.join("b").join("a")], "{d:?}");
        h.ask(Job::Undo(d.undo.unwrap())); let d = end(&rx);
        assert!(!r.join("b/a").exists() && r.join("a/in/two.txt").exists() && d.undo.is_none());
        // Into the same folder it gets a name of its own.
        h.ask(Job::Copy(vec![r.join("three.txt")], r.clone())); let d = end(&rx);
        assert!(d.new.len() == 1 && d.new[0] != r.join("three.txt") && d.new[0].exists(), "{d:?}");
        std::fs::remove_file(&d.new[0]).unwrap();
        h.ask(Job::Move(vec![r.join("a")], r.join("b"))); let d = end(&rx);
        assert!(!r.join("a").exists() && r.join("b/a/in/two.txt").exists());
        h.ask(Job::Undo(d.undo.unwrap())); end(&rx);
        assert!(r.join("a/in/two.txt").exists() && !r.join("b/a").exists());
        h.ask(Job::Rename(r.join("three.txt"), "drei.txt".into())); let d = end(&rx);
        assert!(r.join("drei.txt").exists() && !r.join("three.txt").exists(), "{d:?}");
        h.ask(Job::Undo(d.undo.unwrap())); end(&rx);
        assert!(r.join("three.txt").exists());
        h.ask(Job::Rename(r.join("three.txt"), "a".into())); assert!(end(&rx).wrong.is_some() && r.join("three.txt").exists());
        h.ask(Job::Folder(r.clone(), "New folder".into())); let d = end(&rx);
        assert!(r.join("New folder").is_dir());
        h.ask(Job::Undo(d.undo.unwrap())); end(&rx);
        assert!(!r.join("New folder").exists());
        // What was undone went to the Recycle Bin. A test leaves nothing behind there.
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let b: Vec<Entry> = bin().unwrap().into_iter().filter(|e| disk::inside(Path::new(&e.from), &r)).collect();
        assert_eq!(b.len(), 2, "{b:?}");
        h.ask(Job::Nuke(b)); end(&rx);
        assert!(!bin().unwrap().iter().any(|e| disk::inside(Path::new(&e.from), &r)));
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn a_copy_into_what_was_there_offers_no_undo() {
        let r = made("merge");
        let (h, rx) = hand();
        h.ask(Job::Copy(vec![r.join("a/one.txt")], r.join("b"))); let d = end(&rx);
        // Undoing this would delete what was there before.
        assert!(d.undo.is_none(), "{d:?}");
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn what_windows_needs_is_left_alone() {
        let (h, rx) = hand();
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        // It is refused before Windows is even asked, and a file that does not exist makes sure that nothing could happen.
        let p = sys.join("glassbar-no-such-file.txt");
        for j in [Job::Delete(vec![p.clone()]), Job::Move(vec![p.clone()], std::env::temp_dir()), Job::Rename(p.clone(), "x".into()), Job::Nuke(vec![Entry { path: p.clone(), ..Default::default() }])] { h.ask(j); assert_eq!(end(&rx).wrong.as_deref(), Some("This is needed, so it stays where it is.")) }
    }
    #[test]
    fn what_is_carried_arrives() {
        unsafe { let _ = OleInitialize(None); }
        let r = made("carry");
        let v = vec![r.join("three.txt"), r.join("a")];
        for cut in [false, true] { assert_eq!(unpacked(&carried(&v, cut).unwrap()), Some((v.clone(), cut))) }
        std::fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn where_things_land() {
        let v = vec![PathBuf::from(r"C:\x\a")];
        let l = |to: &str, c, s| landing(&v, Path::new(to), c, s);
        assert_eq!((l(r"C:\y", false, false), l(r"D:\y", false, false), l(r"C:\y", true, false), l(r"D:\y", false, true)), (Some(false), Some(true), Some(true), Some(false)));
        assert_eq!((l(r"C:\x", false, false), l(r"C:\x", true, false), l(r"C:\x\a", false, false), l(r"c:\X\a\b", true, false)), (None, Some(true), None, None));
    }
}
