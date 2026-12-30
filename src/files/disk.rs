//! What a file manager has to know about folders: what is in them, in which order, and what must stay where it is.

use std::cmp::Ordering;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::core::{GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Shell::*;

/// The file is only in the cloud: it takes no space here, and looking into it would fetch it.
pub fn away(attr: u32) -> bool { attr & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_OFFLINE.0) != 0 }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String, pub path: PathBuf, pub dir: bool, pub size: u64, /// In steps of 100 nanoseconds since 1601.
    pub when: u64, pub attr: u32, /// Where it was before it went to the Recycle Bin.
    pub from: String, /// How Windows itself calls what lies in the Recycle Bin.
    pub id: Vec<u8>, /// For the view of sizes: how deep in the tree, which colour, and how many files are inside.
    pub deep: u8, pub hue: u8, pub files: u64,
}
impl Entry {
    /// Shortcuts are called what they lead to, as everywhere in Windows.
    pub fn shown(&self) -> &str { if !self.dir && self.name.len() > 4 && self.name.is_char_boundary(self.name.len() - 4) && self.name[self.name.len() - 4..].eq_ignore_ascii_case(".lnk") { &self.name[..self.name.len() - 4] } else { &self.name } }
    pub fn ext(&self) -> String { if self.dir { String::new() } else { Path::new(&self.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() } }
    pub fn kind(&self) -> String {
        if self.dir { return "Folder".into() }
        match self.ext().as_str() {
            "" => "File".into(),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" | "avif" | "tif" | "tiff" => "Picture".into(),
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" => "Video".into(),
            "mp3" | "flac" | "wav" | "m4a" | "ogg" | "opus" | "aac" | "wma" => "Music".into(),
            "zip" | "7z" | "rar" | "gz" | "tar" | "xz" => "Archive".into(),
            "exe" | "msi" | "msix" => "Program".into(),
            "lnk" | "url" => "Shortcut".into(),
            "txt" | "md" | "log" => "Text".into(),
            e => format!("{} file", e.to_uppercase()),
        }
    }
}

fn bare(p: &Path) -> String { let s = p.to_string_lossy().replace('/', "\\").to_lowercase(); let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(); if s.len() > 3 { s.trim_end_matches('\\').to_string() } else { s } }
/// Are these the same place?
pub fn same(a: &Path, b: &Path) -> bool { bare(a) == bare(b) }
/// Is `p` this folder, or anywhere inside it?
pub fn inside(p: &Path, dir: &Path) -> bool { let (p, d) = (bare(p), bare(dir)); p == d || p.starts_with(&d) && (d.ends_with('\\') || p.as_bytes().get(d.len()) == Some(&b'\\')) }

/// What is in a folder, without any order.
pub fn list(dir: &Path, hidden: bool) -> Result<Vec<Entry>, String> {
    let all = std::fs::read_dir(dir).map_err(|e| said(&e))?;
    Ok(all.flatten().filter_map(|e| {
        let m = e.metadata().ok()?;
        let attr = m.file_attributes();
        if !hidden && attr & FILE_ATTRIBUTE_HIDDEN.0 != 0 { return None }
        Some(entry(e.path(), &m))
    }).collect())
}
fn entry(path: PathBuf, m: &std::fs::Metadata) -> Entry {
    let attr = m.file_attributes();
    let dir = attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    Entry { name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned()), dir, size: if dir { 0 } else { m.file_size() }, when: m.last_write_time(), attr, path, ..Default::default() }
}
pub fn one(p: &Path) -> Option<Entry> { std::fs::symlink_metadata(p).ok().map(|m| entry(p.into(), &m)) }
fn said(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(5) => "Windows does not let you look into this folder.".into(),
        Some(2 | 3) => "This folder is no longer there.".into(),
        Some(21) => "There is nothing in this drive.".into(),
        Some(53 | 67 | 1231) => "This computer cannot be reached right now.".into(),
        _ => format!("This folder cannot be read. {e}"),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key { Name, When, Size, Kind }
/// As people count: 2 comes before 10.
pub fn by_name(a: &str, b: &str) -> Ordering { unsafe { StrCmpLogicalW(&HSTRING::from(a), &HSTRING::from(b)) }.cmp(&0).then_with(|| a.cmp(b)) }
/// Folders first, whatever the order is.
pub fn sort(all: &mut [Entry], key: Key, down: bool) {
    all.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| {
        let o = match key { Key::Name => Ordering::Equal, Key::When => a.when.cmp(&b.when), Key::Size => a.size.cmp(&b.size), Key::Kind => a.kind().cmp(&b.kind()) }.then_with(|| by_name(&a.name, &b.name));
        if down { o.reverse() } else { o }
    }))
}

/// In the units that Windows uses, so that the numbers agree with those elsewhere.
pub fn size(n: u64) -> String {
    let mut v = n as f64;
    if n < 1024 { return if n == 1 { "1 byte".into() } else { format!("{n} bytes") } }
    for u in ["KB", "MB", "GB", "TB"] {
        v /= 1024.;
        if v < 999.5 || u == "TB" { return if v < 9.95 && u != "KB" { format!("{v:.1} {u}") } else if v < 99.95 && u == "GB" { format!("{v:.1} {u}") } else { format!("{v:.0} {u}") } }
    }
    unreachable!()
}
/// 1234567 as "1,234,567".
pub fn count(n: u64) -> String { let s = n.to_string(); s.bytes().enumerate().flat_map(|(i, b)| { let k = s.len() - i; (i > 0 && k % 3 == 0).then_some(',').into_iter().chain([b as char]) }).collect() }
pub fn many(n: u64, one: &str, more: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{} {more}", count(n)) } }

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
fn local(t: u64) -> Option<SYSTEMTIME> {
    unsafe {
        let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        FileTimeToSystemTime(&FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 }, &mut u).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &u, &mut l).ok()?;
        Some(l)
    }
}
pub fn when(t: u64) -> String {
    let (Some(d), n) = (local(t), unsafe { GetLocalTime() }) else { return String::new() };
    if t == 0 { return String::new() }
    if (d.wYear, d.wMonth, d.wDay) == (n.wYear, n.wMonth, n.wDay) { format!("Today {:02}:{:02}", d.wHour, d.wMinute) } else { format!("{} {} {}", d.wDay, MONTHS[(d.wMonth as usize).clamp(1, 12) - 1], d.wYear) }
}

/// What is wrong with a name, if anything is.
pub fn wrong(name: &str) -> Option<&'static str> {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    if name.trim().is_empty() { Some("A name needs at least one letter.") }
    else if name.chars().any(|c| "\\/:*?\"<>|".contains(c) || c.is_control()) { Some("These cannot be in a name: \\ / : * ? \" < > |") }
    else if name.ends_with(['.', ' ']) { Some("A name cannot end with a dot or a space.") }
    else if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() { Some("Windows keeps this name for itself.") }
    else if name.encode_utf16().count() > 255 { Some("This name is too long.") }
    else { None }
}
/// A name that is not taken yet.
pub fn free(dir: &Path, name: &str) -> String { (1..).map(|i| if i == 1 { name.to_string() } else { format!("{name} ({i})") }).find(|n| !dir.join(n).exists()).unwrap() }

pub fn known(id: &GUID) -> Option<PathBuf> { unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(|p| unsafe { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); PathBuf::from(s) }).filter(|p| !p.as_os_str().is_empty()) }
pub fn home() -> PathBuf { if let Some(h) = std::env::var_os("GLASSBAR_TEST_HOME") { return h.into() } known(&FOLDERID_Profile).unwrap_or_else(|| PathBuf::from(r"C:\")) }
/// The folders at the side, with their pictures.
pub fn places() -> Vec<(char, &'static str, PathBuf)> {
    let test = std::env::var_os("GLASSBAR_TEST_HOME").map(PathBuf::from);
    [('\u{E8FC}', "Desktop", &FOLDERID_Desktop), ('\u{E8A5}', "Documents", &FOLDERID_Documents), ('\u{E896}', "Downloads", &FOLDERID_Downloads), ('\u{E8D6}', "Music", &FOLDERID_Music), ('\u{E91B}', "Pictures", &FOLDERID_Pictures), ('\u{E714}', "Videos", &FOLDERID_Videos)]
        .into_iter().filter_map(|(c, n, id)| Some((c, n, match &test { Some(t) => t.join(n), None => known(id)? }))).filter(|p| p.2.is_dir()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive { pub name: String, pub path: PathBuf, pub free: u64, pub all: u64 }
/// A drive that sleeps or is far away can take its time.
pub fn drives() -> Vec<Drive> {
    // The pictures in the README show no real computer.
    #[cfg(feature = "stage")]
    return [("Windows (C:)", "C:\\", 188, 476), ("Data (D:)", "D:\\", 512, 931)].map(|d| Drive { name: d.0.into(), path: d.1.into(), free: d.2 << 30, all: d.3 << 30 }).to_vec();
    #[cfg(not(feature = "stage"))]
    real_drives()
}
#[cfg_attr(feature = "stage", allow(unused))]
fn real_drives() -> Vec<Drive> {
    let bits = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| bits >> i & 1 == 1).filter_map(|i| unsafe {
        let letter = (b'A' + i) as char;
        let root = HSTRING::from(format!("{letter}:\\"));
        let kind = GetDriveTypeW(&root);
        let (mut free, mut all) = (0, 0);
        let there = GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut all), None).is_ok();
        if !there && kind != 4 { return None }
        let mut b = [0u16; 64];
        let _ = GetVolumeInformationW(&root, Some(&mut b), None, None, None, None);
        let label = PWSTR(b.as_mut_ptr()).to_string().unwrap_or_default();
        let label = if label.is_empty() { match kind { 2 => "USB drive", 4 => "Network", 5 => "Disc", _ if std::env::var("SystemDrive").is_ok_and(|s| s.starts_with(letter)) => "Windows", _ => "Drive" }.into() } else { label };
        Some(Drive { name: format!("{label} ({letter}:)"), path: PathBuf::from(format!("{letter}:\\")), free, all })
    }).collect()
}

/// Places that Windows or this person's account needs. They can be opened, but nothing here moves, renames or deletes them.
pub struct Needed { whole: Vec<PathBuf>, only: Vec<PathBuf>, own: Vec<PathBuf> }
impl Needed {
    pub fn new() -> Needed {
        let v = |n: &str| std::env::var_os(n).map(PathBuf::from);
        let mut only: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "PUBLIC", "USERPROFILE", "APPDATA", "LOCALAPPDATA"].iter().filter_map(|n| v(n)).collect();
        only.extend(only.clone().iter().filter(|p| p.ends_with("Program Files") || p.ends_with("Program Files (x86)")).map(|p| p.join("Common Files")));
        only.extend(v("ProgramData").map(|p| p.join("Microsoft")));
        for n in ["APPDATA", "LOCALAPPDATA"] { only.extend(v(n).map(|p| p.join("Microsoft"))) }
        let own = [home()].into_iter().chain(places().into_iter().map(|p| p.2)).collect();
        let mut whole: Vec<PathBuf> = v("SystemRoot").into_iter().collect();
        whole.extend(["ProgramFiles", "ProgramW6432"].iter().filter_map(|n| v(n)).map(|p| p.join("WindowsApps")));
        Needed { whole, only, own }
    }
    /// Is it needed, or is something inside it?
    pub fn has(&self, p: &Path) -> bool { self.why(p).is_some() }
    pub fn why(&self, p: &Path) -> Option<&'static str> {
        const WINDOWS: Option<&str> = Some("needed by Windows");
        let b = bare(p);
        // A whole drive, or a whole share.
        if b.len() <= 3 || p.parent().is_none() { return Some("a whole drive") }
        if self.whole.iter().any(|w| inside(p, w)) || self.whole.iter().any(|w| inside(w, p)) { return WINDOWS }
        if self.own.iter().any(|w| same(w, p)) { return Some("one of your main folders") }
        if self.only.iter().chain(&self.own).any(|w| inside(w, p)) { return WINDOWS }
        // What Windows keeps at the top of a drive.
        if b.as_bytes().get(1) == Some(&b':') {
            let first = b[3..].split('\\').next().unwrap_or_default();
            return (matches!(first, "$recycle.bin" | "system volume information" | "recovery" | "boot" | "efi" | "$winreagent" | "config.msi")
                || matches!(&b[3..], "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "bootmgr" | "bootnxt" | "dumpstack.log" | "dumpstack.log.tmp")).then_some("needed by Windows");
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(name: &str, dir: bool, size: u64, when: u64) -> Entry { Entry { name: name.into(), dir, size, when, ..Default::default() } }
    fn names(v: &[Entry]) -> String { v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(" ") }
    #[test]
    fn folders_first_and_numbers_as_people_count() {
        let mut v = vec![e("b10.txt", false, 5, 1), e("b2.txt", false, 9, 3), e("Z", true, 0, 2), e("a", true, 0, 9)];
        sort(&mut v, Key::Name, false); assert_eq!(names(&v), "a Z b2.txt b10.txt");
        sort(&mut v, Key::Size, true); assert_eq!(names(&v), "Z a b2.txt b10.txt");
        sort(&mut v, Key::When, false); assert_eq!(names(&v), "Z a b10.txt b2.txt");
    }
    #[test]
    fn sizes_and_counts() {
        assert_eq!([0, 1, 1023, 1024, 1500 * 1024, 25 * 1024 * 1024, 1023 << 20, 5 << 30, 353 << 30, 2 << 40].map(size), ["0 bytes", "1 byte", "1023 bytes", "1 KB", "1.5 MB", "25 MB", "1.0 GB", "5.0 GB", "353 GB", "2.0 TB"]);
        assert_eq!([0, 12, 1234, 1234567].map(count), ["0", "12", "1,234", "1,234,567"]);
    }
    #[test]
    fn names_that_windows_takes() {
        for n in ["a", "New folder", ".git", "com", "COM10", "ä€😀.txt", "a.b.c"] { assert_eq!(wrong(n), None, "{n}") }
        for n in ["", "  ", "a/b", "a?b", "a.", "a ", "con", "NUL.txt", "com1", "lpt9.log", "a\u{7}", &"x".repeat(256)] { assert!(wrong(n).is_some(), "{n}") }
    }
    #[test]
    fn what_is_needed_stays() {
        let n = Needed::new();
        let sys = std::env::var("SystemRoot").unwrap();
        let me = std::env::var("USERPROFILE").unwrap();
        for p in [r"C:\", "D:\\", "C:", &sys, &format!("{sys}\\System32\\kernel32.dll"), &sys.to_uppercase(), r"\\?\C:\Windows\explorer.exe", r"C:\Users", r"C:\Program Files", r"C:\Program Files (x86)", r"C:\Program Files\Common Files", r"C:\Program Files\WindowsApps\x", r"C:\ProgramData", r"C:\pagefile.sys", r"C:\hiberfil.sys", r"D:\$RECYCLE.BIN\x", r"D:\System Volume Information", &me, &format!("{me}\\AppData"), &format!("{me}\\AppData\\Local"), &format!("{me}/AppData/Local/")] { assert!(n.has(Path::new(p)), "{p}") }
        for (_, _, p) in places() { assert!(n.has(&p), "{p:?}") }
        for p in [r"C:\Windows.old", r"C:\WindowsX\a", r"C:\Program Files\Game", r"D:\pagefile.sys.txt", r"D:\Films", r"D:\x\pagefile.sys", &format!("{me}\\Downloads\\a.iso"), &format!("{me}\\AppData\\Local\\Temp\\x"), &format!("{me}2\\x")] { assert!(!n.has(Path::new(p)), "{p}") }
    }
    #[test]
    fn inside_of_a_folder() {
        assert!(inside(Path::new(r"C:\a\b"), Path::new(r"c:\A")) && inside(Path::new(r"C:\a"), Path::new(r"C:\")) && inside(Path::new(r"C:\a"), Path::new(r"C:\a\")));
        assert!(!inside(Path::new(r"C:\ab"), Path::new(r"C:\a")) && !inside(Path::new(r"C:\"), Path::new(r"C:\a")));
    }
}
