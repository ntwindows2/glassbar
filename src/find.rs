//! Search: which programs and settings fit what was typed, and sums. Knows nothing of Windows.

pub const PAGES: [(&str, &str, &str); 58] = [
    ("Wi-Fi", "network internet wireless", "ms-settings:network-wifi"), ("Bluetooth & devices", "pair headphones mouse", "ms-settings:bluetooth"),
    ("Display", "screen resolution scale brightness monitor", "ms-settings:display"), ("Night light", "blue warm", "ms-settings:nightlight"),
    ("Sound", "volume speaker microphone audio", "ms-settings:sound"), ("Notifications", "do not disturb focus", "ms-settings:notifications"),
    ("Power & battery", "sleep energy", "ms-settings:powersleep"), ("Storage", "disk space cleanup", "ms-settings:storagesense"),
    ("Background", "wallpaper desktop picture", "ms-settings:personalization-background"), ("Colours", "colors dark light theme accent", "ms-settings:personalization-colors"),
    ("Themes", "personalisation look", "ms-settings:themes"), ("Lock screen", "screensaver", "ms-settings:lockscreen"),
    ("Installed apps", "uninstall remove programs", "ms-settings:appsfeatures"), ("Default apps", "browser open with", "ms-settings:defaultapps"),
    ("Startup apps", "autostart boot", "ms-settings:startupapps"), ("Windows Update", "upgrade patch", "ms-settings:windowsupdate"),
    ("Date & time", "clock timezone", "ms-settings:dateandtime"), ("Language & region", "keyboard locale", "ms-settings:regionlanguage"),
    ("Mouse", "pointer speed scroll", "ms-settings:mousetouchpad"), ("Accessibility", "contrast magnifier narrator", "ms-settings:easeofaccess"),
    ("Privacy", "permissions camera location", "ms-settings:privacy"), ("VPN", "network private", "ms-settings:network-vpn"),
    ("Printers & scanners", "print", "ms-settings:printers"), ("About this PC", "system version name specs", "ms-settings:about"),
    ("Volume mixer", "apps sound output", "ms-settings:apps-volume"), ("Camera permissions", "webcam privacy", "ms-settings:privacy-webcam"), ("Microphone permissions", "privacy", "ms-settings:privacy-microphone"),
    ("Location permissions", "gps privacy place", "ms-settings:privacy-location"), ("Proxy", "network", "ms-settings:network-proxy"), ("Ethernet", "network cable lan dns", "ms-settings:network-ethernet"),
    ("Mobile hotspot", "share internet tethering", "ms-settings:network-mobilehotspot"), ("Flight mode", "airplane", "ms-settings:network-airplanemode"), ("Advanced network settings", "adapters dns", "ms-settings:network-advancedsettings"),
    ("Clipboard", "history copy paste", "ms-settings:clipboard"), ("Multitasking", "snap desktops windows", "ms-settings:multitasking"), ("Projecting to this PC", "cast screen wireless", "ms-settings:project"),
    ("Remote desktop settings", "rdp", "ms-settings:remotedesktop"), ("Activation", "licence license product key", "ms-settings:activation"), ("Reset and recovery", "restore reinstall", "ms-settings:recovery"),
    ("Troubleshoot", "problems fix", "ms-settings:troubleshoot"), ("Windows Security page", "antivirus defender virus firewall", "ms-settings:windowsdefender"), ("For developers", "developer mode terminal sudo", "ms-settings:developers"),
    ("Typing", "keyboard autocorrect", "ms-settings:typing"), ("Sign-in options", "password pin fingerprint hello", "ms-settings:signinoptions"), ("Your info", "account picture profile", "ms-settings:yourinfo"),
    ("Other users", "account add family", "ms-settings:otherusers"), ("Email & accounts", "mail", "ms-settings:emailandaccounts"), ("Taskbar", "", "ms-settings:taskbar"),
    ("Start menu settings", "", "ms-settings:personalization-start"), ("Font settings", "typeface", "ms-settings:fonts"), ("Game Mode", "gaming", "ms-settings:gaming-gamemode"), ("Graphics settings", "gpu", "ms-settings:display-advancedgraphics"),
    ("Focus", "do not disturb quiet", "ms-settings:quiethours"), ("USB", "", "ms-settings:usb"), ("Touchpad", "gestures", "ms-settings:devices-touchpad"), ("Optional features", "add windows features", "ms-settings:optionalfeatures"),
    ("Find my device", "lost", "ms-settings:findmydevice"), ("Searching Windows", "index search", "ms-settings:cortana-windowssearch"),
];

/// How well a name fits, higher is better; 0 when it does not.
pub fn score(q: &str, name: &str) -> u32 {
    let (q, n) = (q.trim().to_lowercase(), name.to_lowercase());
    if q.is_empty() { return 0 }
    if n == q { return 120 }
    if n.starts_with(&q) { return 100 }
    let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| w.starts_with(&q)) { return 80 }
    if q.chars().count() > 1 && words.iter().filter_map(|w| w.chars().next()).collect::<String>().starts_with(&q) { return 65 }
    if n.contains(&q) { return 50 }
    // Every word typed starts a word of the name: "vis code" finds "Visual Studio Code".
    if q.contains(' ') && q.split_whitespace().all(|p| words.iter().any(|w| w.starts_with(p))) { return 45 }
    // Without the signs in between: "7zip" finds "7-Zip".
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (b, m) = (bare(&q), bare(&n));
    if b.is_empty() { return 0 }
    if m.starts_with(&b) { return 90 }
    if b.chars().count() > 2 && m.contains(&b) { return 48 }
    // First letters and then a word: "vscode" finds "Visual Studio Code".
    let mut rest = b.as_str();
    for (i, w) in words.iter().enumerate() {
        if i > 1 && !rest.is_empty() && w.starts_with(rest) { return 60 }
        match w.chars().next().and_then(|c| rest.strip_prefix(c)) { Some(r) => rest = r, None => break }
    }
    // One slip of the finger: "crome" finds "Chrome".
    if b.chars().count() > 3 && words.iter().any(|w| slip(&b, w)) { return 25 }
    0
}
/// Does `q` begin the word, but for one letter that is wrong, missing, too many, or in the place of its neighbour?
fn slip(q: &str, word: &str) -> bool {
    let (q, w): (Vec<char>, Vec<char>) = (q.chars().collect(), word.chars().collect());
    // The first letter is hardly ever wrong, and without it too much would fit.
    if q.first() != w.first() { return false }
    let i = q.iter().zip(&w).take_while(|(a, b)| a == b).count();
    let fits = |a: &[char], b: &[char]| b.starts_with(a);
    i == q.len() || fits(&q[i + 1..], w.get(i + 1..).unwrap_or(&[])) && w.len() > i || fits(&q[i..], w.get(i + 1..).unwrap_or(&[])) || fits(&q[i + 1..], &w[i..])
        || q.len() > i + 1 && w.len() > i + 1 && q[i] == w[i + 1] && q[i + 1] == w[i] && fits(&q[i + 2..], &w[i + 2..])
}
/// Names by which people call programs of Windows that go by another one in the Start menu.
const CALLED: [(&str, &str); 25] = [("cmd", "Command Prompt"), ("dos", "Command Prompt"), ("regedit", "Registry Editor"), ("taskmgr", "Task Manager"), ("mstsc", "Remote Desktop Connection"), ("rdp", "Remote Desktop Connection"),
    ("msinfo32", "System Information"), ("cleanmgr", "Disk Cleanup"), ("dfrgui", "Defragment and Optimize Drives"), ("eventvwr", "Event Viewer"), ("compmgmt", "Computer Management"), ("perfmon", "Performance Monitor"), ("resmon", "Resource Monitor"),
    ("charmap", "Character Map"), ("osk", "On-Screen Keyboard"), ("explorer", "File Explorer"), ("mspaint", "Paint"), ("wt", "Terminal"), ("wt", "Windows Terminal"), ("msconfig", "System Configuration"), ("control", "Control Panel"),
    ("services", "Services"), ("wf", "Windows Defender Firewall with Advanced Security"), ("taskschd", "Task Scheduler"), ("snip", "Snipping Tool")];
/// How well a program fits, also by the name it is called.
pub fn app_score(q: &str, name: &str) -> u32 {
    let k = q.trim().to_lowercase();
    let k = k.strip_suffix(".exe").or(k.strip_suffix(".msc")).unwrap_or(&k);
    let called = CALLED.iter().filter(|c| c.1.eq_ignore_ascii_case(name)).map(|c| if c.0 == k { 115 } else if k.len() > 2 && c.0.starts_with(k) { 78 } else { 0 }).max();
    let best = score(q, name).max(called.unwrap_or(0));
    if best > 0 { return best }
    // "windows credential manager" means the one of Windows.
    ["windows ", "microsoft "].iter().find_map(|w| k.strip_prefix(w)).map_or(0, |r| app_score(r, name).saturating_sub(5))
}
pub fn page_score(q: &str, name: &str, more: &str) -> u32 { score(q, name).max(if q.trim().chars().count() > 2 && score(q, more) >= 80 { 40 } else { 0 }) }

/// The result of a sum, or `None` if it is not one. A number alone is not a sum.
pub fn sum(s: &str) -> Option<f64> {
    struct P<'a> { s: &'a [u8], i: usize, ops: u32, deep: u32 }
    impl P<'_> {
        fn peek(&mut self) -> u8 { while self.s.get(self.i) == Some(&b' ') { self.i += 1 } self.s.get(self.i).copied().unwrap_or(0) }
        fn add(&mut self) -> Option<f64> {
            let mut a = self.mul()?;
            loop { match self.peek() { b'+' => { self.i += 1; self.ops += 1; a += self.mul()? } b'-' => { self.i += 1; self.ops += 1; a -= self.mul()? } _ => return Some(a) } }
        }
        fn mul(&mut self) -> Option<f64> {
            let mut a = self.sign()?;
            loop { match self.peek() { b'*' | b'x' => { self.i += 1; self.ops += 1; a *= self.sign()? } b'/' => { self.i += 1; self.ops += 1; a /= self.sign()? } b'%' => { self.i += 1; self.ops += 1; a %= self.sign()? } _ => return Some(a) } }
        }
        fn sign(&mut self) -> Option<f64> {
            self.deep += 1;
            if self.deep > 60 { return None }
            let r = if self.peek() == b'-' { self.i += 1; self.sign().map(|v| -v) } else { self.pow() };
            self.deep -= 1;
            r
        }
        fn pow(&mut self) -> Option<f64> { let a = self.atom()?; if self.peek() == b'^' { self.i += 1; self.ops += 1; Some(a.powf(self.sign()?)) } else { Some(a) } }
        fn atom(&mut self) -> Option<f64> {
            if self.peek() == b'(' { self.i += 1; let v = self.add()?; return (self.peek() == b')').then(|| { self.i += 1; v }) }
            let from = self.i;
            while matches!(self.s.get(self.i), Some(b'0'..=b'9' | b'.' | b',')) { self.i += 1 }
            std::str::from_utf8(&self.s[from..self.i]).ok()?.replace(',', ".").parse().ok()
        }
    }
    let mut p = P { s: s.as_bytes(), i: 0, ops: 0, deep: 0 };
    let v = p.add()?;
    (p.peek() == 0 && p.i >= s.len() && p.ops > 0 && v.is_finite()).then_some(v)
}
pub fn number(v: f64) -> String { let r = (v * 1e9).round() / 1e9; if r.abs() < 1e15 { format!("{r}") } else { format!("{v:e}") } }

/// Text as part of a web address.
pub fn escape(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn better_fits_come_first() {
        assert!(score("note", "Notepad") > score("note", "OneNote"));
        assert!(score("code", "Visual Studio Code") > score("code", "Barcoder"));
        assert!(score("vsc", "Visual Studio Code") > 0 && score("vis code", "Visual Studio Code") > 0);
        assert_eq!((score("xyz", "Notepad"), score("", "Notepad")), (0, 0));
        for (q, n) in [("7zip", "7-Zip File Manager"), ("vscode", "Visual Studio Code"), ("crome", "Google Chrome"), ("chorme", "Google Chrome"), ("notpad", "Notepad++"), ("notepad++", "Notepad++"), ("spotfy", "Spotify"), ("wordd", "Word"), ("dnspy", "dnSpy")] { assert!(score(q, n) > 0, "{q}") }
        for (q, n) in [("paint", "Parts"), ("code", "Coffee"), ("chrome", "Calendar"), ("-", "Notepad"), ("vscode", "Visual Studio Installer")] { assert_eq!(score(q, n), 0, "{q} {n}") }
        assert!(score("note", "Notepad") > score("notw", "Notepad"));
        assert!(app_score("cmd", "Command Prompt") > app_score("cmd", "Git CMD") && app_score("CMD.exe", "Command Prompt") == 115 && app_score("regedi", "Registry Editor") > 0 && app_score("cmd", "Paint") == 0);
        assert!(app_score("windows credential manager", "Credential Manager") > 100 && app_score("windows cred", "Credential Manager") > 0 && app_score("windows cmd", "Command Prompt") > 100 && app_score("windows ", "Paint") == 0);
        assert!(page_score("wallpaper", "Background", "wallpaper desktop picture") > 0);
    }
    #[test]
    fn sums() {
        for (s, v) in [("12*4", 48.), ("2+3*4", 14.), ("(2+3)*4", 20.), ("-3 - -2", -1.), ("2^3^2", 512.), ("10/4", 2.5), ("1,5+1", 2.5), ("7 % 4", 3.)] { assert_eq!(sum(s), Some(v), "{s}") }
        for s in ["", "12", "1/0", "2+", "(1+2", "7zip", "1 + a", "1.2.3+1", "-5", "é+1"] { assert_eq!(sum(s), None, "{s}") }
        assert_eq!(sum(&"(".repeat(5000)), None);
        assert_eq!(number(0.1 + 0.2), "0.3");
    }
    #[test]
    fn addresses() { assert_eq!(escape("a b&c/é"), "a%20b%26c%2F%C3%A9") }
}
