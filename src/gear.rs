//! What the quick panel controls: networks, Bluetooth devices, sound outputs, brightness, night light and dark mode.
//! Much of it takes a moment, so it happens on threads that answer with news.

use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use windows::core::{interface, w, IUnknown, IUnknown_Vtbl, Interface, Result, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Foundation::IReference;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, PROPERTYKEY, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER};
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::ColorSystem::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Net { pub name: String, pub ssid: Vec<u8>, pub signal: u32, pub locked: bool, pub here: bool, pub known: Option<String>, pub auth: i32 }
#[derive(Clone, PartialEq, Debug)]
pub struct Dev { pub name: String, pub on: bool, /// Can be connected from here: only sound devices can.
    pub sound: bool, pub id: u128 }
#[derive(Clone, PartialEq, Debug)]
pub struct Out { pub name: String, pub id: String, pub now: bool }

pub enum Job { Nets, Scan, Join(Net, Option<String>), Leave, Forget(Net), Blue, Link(u128, bool), Outs, Use(String), Bright, SetBright(u32) }
pub enum News { Nets(std::result::Result<Vec<Net>, String>), Joined(std::result::Result<(), String>), Blue(Vec<Dev>), Linked(bool), Outs(Vec<Out>), Bright(Option<u32>) }

pub struct Gear { pub wifi: Sender<Job>, pub blue: Sender<Job>, pub rest: Sender<Job> }

fn post(hwnd: isize, msg: u32, n: News) {
    let b = Box::into_raw(Box::new(n));
    if unsafe { PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(b as isize)) }.is_err() { drop(unsafe { Box::from_raw(b) }) }
}

pub fn start(hwnd: HWND, msg: u32) -> Gear {
    let h = hwnd.0 as isize;
    let (wifi, rx) = channel();
    let back = wifi.clone();
    std::thread::spawn(move || {
        let mut air = None;
        while let Ok(j) = rx.recv() {
            #[cfg(feature = "stage")]
            { post(h, msg, News::Nets(Ok(crate::stage::nets()))); continue }
            // Opened with the first question, so a computer without Wi-Fi is not bothered.
            if air.is_none() { air = Wlan::open(back.clone()) }
            let Some(a) = &air else { post(h, msg, News::Nets(Err("There is no Wi-Fi on this PC".into()))); continue };
            match j {
                Job::Scan => { a.scan(); post(h, msg, News::Nets(a.list())) }
                Job::Join(n, key) => { let r = a.join(&n, key.as_deref()); post(h, msg, News::Joined(r)); post(h, msg, News::Nets(a.list())) }
                Job::Forget(n) => {
                    // Those that an administrator has set up stay.
                    let gone = n.known.as_deref().is_some_and(|k| a.forget(k));
                    post(h, msg, News::Joined(if gone { Ok(()) } else { Err("Windows does not let this one be forgotten".into()) }));
                    if n.here { std::thread::sleep(Duration::from_millis(400)) }
                    post(h, msg, News::Nets(a.list()))
                }
                Job::Leave => { a.leave(); std::thread::sleep(Duration::from_millis(400)); post(h, msg, News::Nets(a.list())) }
                _ => post(h, msg, News::Nets(a.list())),
            }
        }
    });
    let (blue, rx) = channel();
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        while let Ok(j) = rx.recv() {
            #[cfg(feature = "stage")]
            { post(h, msg, News::Blue(crate::stage::devs())); continue }
            if let Job::Link(id, on) = j {
                let asked = link(id, on);
                // It takes some seconds until the device answers, if it is there at all.
                let done = asked && (0..16).any(|_| { std::thread::sleep(Duration::from_millis(500)); devices().unwrap_or_default().iter().any(|d| d.id == id && d.on == on) });
                post(h, msg, News::Linked(done));
            }
            post(h, msg, News::Blue(devices().unwrap_or_default()));
        }
    });
    let (rest, rx) = channel::<Job>();
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        while let Ok(mut j) = rx.recv() {
            #[cfg(feature = "stage")]
            { post(h, msg, match j { Job::Outs | Job::Use(_) => News::Outs(crate::stage::outs()), _ => News::Bright(Some(72)) }); continue }
            // A slider sends more than a monitor can follow; only the last value counts.
            while let Job::SetBright(_) = j { match rx.try_recv() { Ok(n) => { if !matches!(n, Job::SetBright(_)) { if let Job::SetBright(v) = j { set_bright(v); } } j = n } Err(_) => break } }
            match j {
                Job::Outs => post(h, msg, News::Outs(outs().unwrap_or_default())),
                Job::Use(id) => { let _ = use_out(&id); post(h, msg, News::Outs(outs().unwrap_or_default())) }
                Job::SetBright(v) => { set_bright(v); }
                _ => post(h, msg, News::Bright(bright())),
            }
        }
    });
    Gear { wifi, blue, rest }
}

fn capture() -> Result<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> { unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)?.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None) } }
/// Can the microphone be heard? `None` without one.
pub fn mic() -> Option<bool> { unsafe { capture().ok()?.GetMute() }.ok().map(|m| !m.as_bool()) }
pub fn set_mic(on: bool) { if crate::STAGE { return } if let Ok(v) = capture() { unsafe { let _ = v.SetMute(!on, std::ptr::null()); } } }

// ---------- Wi-Fi ----------

struct Wlan { h: HANDLE, id: GUID }
const RSNA_PSK: i32 = 7;
const WPA3_SAE: i32 = 9;
#[cfg(test)]
const OPEN: i32 = 1;

unsafe extern "system" fn heard(d: *mut L2_NOTIFICATION_DATA, ctx: *mut core::ffi::c_void) {
    // The end of a search, and connections that come and go.
    if !d.is_null() && matches!((*d).NotificationCode, 7 | 10 | 11 | 21) { let _ = (*(ctx as *const Sender<Job>)).send(Job::Nets); }
}
fn words(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

/// Can this network be joined with nothing but a password, or without one?
pub fn simple(n: &Net) -> bool { n.known.is_some() || !n.locked || matches!(n.auth, RSNA_PSK | WPA3_SAE) }
/// Is that what a password of such a network can look like?
pub fn fits(key: &str) -> bool { let n = key.len(); key.is_ascii() && ((8..=63).contains(&n) || n == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())) }

/// What Windows wants to know about a network that it has not met before.
pub fn profile(n: &Net, key: Option<&str>) -> String {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;");
    let hex: String = n.ssid.iter().map(|b| format!("{b:02X}")).collect();
    let (auth, enc) = match (key, n.auth) { (None, _) => ("open", "none"), (_, WPA3_SAE) => ("WPA3SAE", "AES"), _ => ("WPA2PSK", "AES") };
    let secret = key.map(|k| format!("<sharedKey><keyType>{}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", if k.len() == 64 { "networkKey" } else { "passPhrase" }, safe(k))).unwrap_or_default();
    format!(r#"<?xml version="1.0"?><WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1"><name>{0}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{0}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>{secret}</security></MSM></WLANProfile>"#, safe(&n.name))
}

impl Wlan {
    fn open(back: Sender<Job>) -> Option<Wlan> {
        unsafe {
            let (mut v, mut h) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut v, &mut h) != 0 { return None }
            let mut l = std::ptr::null_mut();
            if WlanEnumInterfaces(h, None, &mut l) != 0 || l.is_null() { return None }
            let id = ((*l).dwNumberOfItems > 0).then(|| (*l).InterfaceInfo[0].InterfaceGuid);
            WlanFreeMemory(l as _);
            let ctx = Box::into_raw(Box::new(back)); // lives as long as the program
            WlanRegisterNotification(h, WLAN_NOTIFICATION_SOURCE_ACM, true, Some(heard), Some(ctx as _), None, None);
            id.map(|id| Wlan { h, id })
        }
    }
    fn scan(&self) { unsafe { WlanScan(self.h, &self.id, None, None, None); } }
    fn leave(&self) { unsafe { WlanDisconnect(self.h, &self.id, None); } }
    fn list(&self) -> std::result::Result<Vec<Net>, String> {
        unsafe {
            let mut l = std::ptr::null_mut();
            let e = WlanGetAvailableNetworkList(self.h, &self.id, 0, None, &mut l);
            if e == 5 { return Err("Allow location for desktop apps in Windows to see networks".into()) }
            if e != 0 || l.is_null() { return Err("Wi-Fi is off".into()) }
            let all = std::slice::from_raw_parts((*l).Network.as_ptr(), (*l).dwNumberOfItems as usize);
            let nets = all.iter().filter(|n| n.dot11Ssid.uSSIDLength > 0).map(|n| {
                let ssid = n.dot11Ssid.ucSSID[..(n.dot11Ssid.uSSIDLength as usize).min(32)].to_vec();
                Net { name: String::from_utf8_lossy(&ssid).into_owned(), ssid, signal: n.wlanSignalQuality, locked: n.bSecurityEnabled.as_bool(), here: n.dwFlags & 1 != 0,
                    known: (n.dwFlags & 2 != 0).then(|| words(&n.strProfileName)), auth: n.dot11DefaultAuthAlgorithm.0 }
            }).collect();
            WlanFreeMemory(l as _);
            Ok(tidy(nets))
        }
    }
    fn save(&self, xml: &str) -> bool { let mut why = 0; unsafe { WlanSetProfile(self.h, &self.id, 2, &HSTRING::from(xml), PCWSTR::null(), true, None, &mut why) == 0 } }
    fn forget(&self, name: &str) -> bool { unsafe { WlanDeleteProfile(self.h, &self.id, &HSTRING::from(name), None) == 0 } }
    fn join(&self, n: &Net, key: Option<&str>) -> std::result::Result<(), String> {
        let new = n.known.is_none();
        let name = n.known.clone().unwrap_or_else(|| n.name.clone());
        if new && !self.save(&profile(n, key)) { return Err("Windows did not accept that password".into()) }
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(wide.as_ptr()), dot11BssType: dot11_BSS_type_any, ..Default::default() };
        let ok = unsafe { WlanConnect(self.h, &self.id, &p, None) } == 0
            && (0..30).any(|_| { std::thread::sleep(Duration::from_millis(500)); self.list().is_ok_and(|l| l.iter().any(|x| x.here && x.ssid == n.ssid)) });
        if ok { return Ok(()) }
        // A password that does not work must not stay behind as a saved network.
        if new { self.forget(&name); }
        Err(if new && key.is_some() { "Could not connect. Check the password".into() } else { "Could not connect".into() })
    }
}
/// One line for each name: a network with several stations, or one with and without a profile, comes more than once.
fn tidy(all: Vec<Net>) -> Vec<Net> {
    let mut out: Vec<Net> = vec![];
    for n in all {
        match out.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) => { let s = o.signal.max(n.signal); if (n.here, n.known.is_some()) > (o.here, o.known.is_some()) { *o = n } o.signal = s }
            None => out.push(n),
        }
    }
    out.sort_by_key(|n| (!n.here, std::cmp::Reverse(n.signal)));
    out
}

// ---------- Bluetooth ----------

const CONTAINER: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c), pid: 2 };
const NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

fn sounds(state: DEVICE_STATE) -> Result<Vec<IMMDevice>> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let c = e.EnumAudioEndpoints(eAll, state)?;
        (0..c.GetCount()?).map(|i| c.Item(i)).collect()
    }
}
fn container(d: &IMMDevice) -> Option<u128> { unsafe { PropVariantToGUID(&d.OpenPropertyStore(STGM_READ).ok()?.GetValue(&CONTAINER).ok()?).ok().map(|g| g.to_u128()) } }

fn devices() -> Result<Vec<Dev>> {
    let (on, id) = (HSTRING::from("System.Devices.Aep.IsConnected"), HSTRING::from("System.Devices.Aep.ContainerId"));
    let more = windows_collections::IIterable::<HSTRING>::from(vec![on.clone(), id.clone()]);
    let sound: Vec<u128> = sounds(DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0))?.iter().filter_map(container).collect();
    let mut out: Vec<Dev> = vec![];
    // Windows' own words for "paired": others make it search the air for new devices first, for half a minute.
    let mut all = vec![];
    for ask in [BluetoothDevice::GetDeviceSelectorFromPairingState(true), BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)].into_iter().flatten() {
        if let Ok(l) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&ask, &more, DeviceInformationKind::AssociationEndpoint).and_then(|a| a.join()) { all.extend(l) }
    }
    for d in all {
        let p = d.Properties()?;
        let on = p.Lookup(&on).and_then(|v| v.cast::<IReference<bool>>()?.Value()).unwrap_or(false);
        let id = p.Lookup(&id).and_then(|v| v.cast::<IReference<GUID>>()?.Value()).map(|g| g.to_u128()).unwrap_or(0);
        let name = d.Name()?.to_string();
        if name.is_empty() { continue }
        // Many devices are there twice, for the old and for the new kind of Bluetooth.
        match out.iter_mut().find(|o| o.id == id && id != 0 || o.name == name) { Some(o) => o.on |= on, None => out.push(Dev { name, on, sound: sound.contains(&id), id }) }
    }
    out.sort_by_key(|d| (!d.on, !d.sound, d.name.to_lowercase()));
    Ok(out)
}
/// Asks the driver of a Bluetooth sound device to connect it or let it go. Returns whether any driver took the request.
fn link(id: u128, on: bool) -> bool {
    let one = |d: &IMMDevice| -> Result<()> {
        unsafe {
            let t: IDeviceTopology = d.Activate(CLSCTX_ALL, None)?;
            let to = t.GetConnector(0)?.GetDeviceIdConnectedTo()?;
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let k: Result<IKsControl> = e.GetDevice(to).and_then(|d| d.Activate(CLSCTX_ALL, None));
            CoTaskMemFree(Some(to.0 as _));
            let mut p = KSIDENTIFIER::default();
            // KSPROPSETID_BtAudio: 0 connects, 1 disconnects; both are asked for by reading them.
            p.Anonymous.Anonymous.Set = GUID::from_u128(0x7fa06c40_b8f6_4c7e_8556_e8c33a12e54d);
            p.Anonymous.Anonymous.Id = !on as u32;
            p.Anonymous.Anonymous.Flags = 1;
            let mut n = 0;
            k?.KsProperty(&p, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut n)
        }
    };
    sounds(DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0)).unwrap_or_default().iter().filter(|d| container(d) == Some(id)).fold(false, |ok, d| one(d).is_ok() || ok)
}

// ---------- sound ----------

pub fn text(p: PWSTR) -> String { unsafe { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s } }
fn outs() -> Result<Vec<Out>> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let now = e.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|d| d.GetId()).map(text).unwrap_or_default();
        let c = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..c.GetCount()?).map(|i| { let d = c.Item(i)?; let id = text(d.GetId()?); Ok(Out { name: d.OpenPropertyStore(STGM_READ)?.GetValue(&NAME)?.to_string(), now: id == now, id }) }).collect()
    }
}
/// Microsoft does not document this one, but every program that switches outputs uses it, and has since Windows 7.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn a(&self) -> HRESULT; fn b(&self) -> HRESULT; fn c(&self) -> HRESULT; fn d(&self) -> HRESULT; fn e(&self) -> HRESULT;
    fn f(&self) -> HRESULT; fn g(&self) -> HRESULT; fn h(&self) -> HRESULT; fn i(&self) -> HRESULT; fn j(&self) -> HRESULT;
    fn set_default(&self, id: PCWSTR, role: i32) -> HRESULT;
}
fn use_out(id: &str) -> Result<()> {
    unsafe {
        let p: IPolicyConfig = CoCreateInstance(&GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9), None, CLSCTX_ALL)?;
        let id = HSTRING::from(id);
        for role in 0..3 { p.set_default(PCWSTR(id.as_ptr()), role).ok()? }
        Ok(())
    }
}

// ---------- screen ----------

/// Runs something with the main monitor, as far as it lets itself be controlled.
fn monitor<T>(f: impl Fn(HANDLE) -> Option<T>) -> Option<T> {
    unsafe {
        let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
        let mut all = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut all).ok()?;
        let r = all.iter().find_map(|p| { let h = p.hPhysicalMonitor; f(h) });
        let _ = DestroyPhysicalMonitors(&all);
        r
    }
}
fn range(h: HANDLE) -> Option<(u32, u32, u32)> { let (mut a, mut n, mut b) = (0, 0, 0); (unsafe { GetMonitorBrightness(h, &mut a, &mut n, &mut b) } != 0 && b > a).then_some((a, n, b)) }
/// The screen of a test.
static LAMP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(40);
fn bright() -> Option<u32> { if crate::sys::knob() { return Some(LAMP.load(std::sync::atomic::Ordering::Relaxed)) } monitor(|h| range(h).map(|(a, n, b)| (n.clamp(a, b) - a) * 100 / (b - a))) }
fn set_bright(v: u32) -> bool { if crate::sys::knob() { LAMP.store(v, std::sync::atomic::Ordering::Relaxed); return true } monitor(|h| range(h).and_then(|(a, _, b)| (unsafe { SetMonitorBrightness(h, a + v.min(100) * (b - a) / 100) } != 0).then_some(()))).is_some() }

type Ramp = [[u16; 256]; 3];
fn straight() -> Ramp { let one = std::array::from_fn(|i| (i * 257) as u16); [one; 3] }
/// Less blue and a little less green, by a warmth of 0 to 100. Windows refuses curves that go much below half.
pub fn warm(from: &Ramp, warmth: u32) -> Ramp {
    let k = warmth.min(100) as f32 / 100.;
    let part = [1., 1. - 0.2 * k, 1. - 0.48 * k];
    std::array::from_fn(|c| std::array::from_fn(|i| (from[c][i] as f32 * part[c]) as u16))
}
fn put(r: &Ramp) -> bool { if crate::STAGE { return true } unsafe { let dc = GetDC(None); let ok = SetDeviceGammaRamp(dc, r.as_ptr() as _).as_bool(); ReleaseDC(None, dc); ok } }

/// A night light of our own, since Windows does not let programs switch its own.
#[derive(Default)]
pub struct Night { was: Option<Box<Ramp>> }
fn mark() -> std::path::PathBuf { crate::config::dir().join("night.note") }
impl Night {
    pub fn on(&self) -> bool { self.was.is_some() }
    pub fn set(&mut self, warmth: Option<u32>) -> bool {
        match warmth {
            Some(w) => {
                if self.was.is_none() {
                    let mut r = Box::new(straight());
                    unsafe { let dc = GetDC(None); if !mark().exists() { let _ = GetDeviceGammaRamp(dc, r.as_mut_ptr() as _); } ReleaseDC(None, dc); }
                    let _ = std::fs::write(mark(), "");
                    self.was = Some(r);
                }
                let ok = put(&warm(self.was.as_ref().unwrap(), w));
                if !ok { self.set(None); }
                ok
            }
            None => { let r = self.was.take().is_none_or(|r| put(&r)); let _ = std::fs::remove_file(mark()); r }
        }
    }
}
/// After a crash the colours would stay warm for ever.
pub fn night_left() { if mark().exists() { put(&straight()); let _ = std::fs::remove_file(mark()); } }

const LOOK: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
pub fn dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, LOOK, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)).is_ok() && v == 0 }
}
pub fn set_dark(on: bool) {
    if crate::STAGE { return }
    let v = !on as u32;
    for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] { unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, LOOK, name, REG_DWORD.0, Some(&v as *const _ as _), 4); } }
    // Every window is told, and a slow one must not hold up the bar.
    std::thread::spawn(|| unsafe { let t = HSTRING::from("ImmersiveColorSet"); SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(t.as_ptr() as isize), SMTO_ABORTIFHUNG, 400, None); });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn net(name: &str, signal: u32, here: bool, known: bool) -> Net { Net { name: name.into(), ssid: name.as_bytes().to_vec(), signal, locked: true, here, known: known.then(|| name.into()), auth: RSNA_PSK } }
    /// Only sets what is already so.
    #[test]
    fn microphone_stays_as_it_is() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let was = mic();
        println!("microphone {was:?}");
        if let Some(on) = was { set_mic(on); assert_eq!(mic(), was) }
    }
    #[test]
    fn each_network_once_and_the_connected_one_first() {
        let l = tidy(vec![net("a", 90, false, false), net("b", 20, false, true), net("b", 50, true, true), net("c", 95, false, false)]);
        assert_eq!(l.iter().map(|n| (n.name.as_str(), n.signal, n.here)).collect::<Vec<_>>(), [("b", 50, true), ("c", 95, false), ("a", 90, false)]);
    }
    #[test]
    fn passwords() { assert!(fits("12345678") && fits(&"aF".repeat(32)) && !fits("1234567") && !fits(&"x".repeat(64)) && !fits("pässwörter")); }
    /// Windows checks what is written, for a network that does not exist; nothing is connected, and it is taken away again.
    #[test]
    fn windows_understands_our_profiles() {
        let Some(w) = Wlan::open(channel().0) else { return };
        for (auth, key) in [(RSNA_PSK, Some("a<b>&\"c' 12")), (WPA3_SAE, Some("password")), (OPEN, None)] {
            let n = Net { auth, locked: key.is_some(), ..net("Glassbar test & <nothing>", 0, false, false) };
            // It must not try to connect by itself, even for a moment.
            let ok = w.save(&profile(&n, key).replace(">auto<", ">manual<"));
            w.forget(&n.name);
            assert!(ok, "auth {auth}");
        }
    }
    #[test]
    fn everything_can_be_read() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        if let Some(w) = Wlan::open(channel().0) { println!("networks {:?}", w.list().map(|l| l.iter().map(|n| (n.signal, n.known.is_some(), n.auth)).collect::<Vec<_>>())) }
        let t = std::time::Instant::now();
        let _ = devices();
        println!("bluetooth took {:?}; asked with {}", t.elapsed(), BluetoothDevice::GetDeviceSelectorFromPairingState(true).unwrap());
        assert!(t.elapsed().as_secs() < 5);
        println!("bluetooth {:?}", devices().unwrap().iter().map(|d| (&d.name, d.on, d.sound)).collect::<Vec<_>>());
        println!("outputs {:?}", outs().unwrap().iter().map(|o| (&o.name, o.now)).collect::<Vec<_>>());
        println!("brightness {:?} dark {}", bright(), dark());
    }
    /// Sets what is set already, so that nothing changes for whoever sits in front of the screen.
    #[test]
    fn output_and_brightness_can_be_set() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        if let Some(o) = outs().unwrap().into_iter().find(|o| o.now) { use_out(&o.id).unwrap(); assert!(outs().unwrap().iter().any(|x| x.now && x.id == o.id)) }
        if let Some(b) = bright() { assert!(set_bright(b)); std::thread::sleep(Duration::from_millis(200)); assert!(bright().unwrap().abs_diff(b) <= 1) }
    }
    #[test]
    fn warmth_takes_blue_away() {
        let r = warm(&straight(), 100);
        assert!(r[0][255] == 65535 && r[1][255] > r[2][255] && r[2][255] > 32768);
        assert_eq!(warm(&straight(), 0), straight());
    }
    /// Saves a network that does not exist, and forgets it again.
    #[test]
    #[ignore]
    fn a_network_can_be_forgotten() {
        let Some(w) = Wlan::open(channel().0) else { return println!("no Wi-Fi here") };
        let n = Net { name: "Glassbar test 4711".into(), ssid: b"Glassbar test 4711".to_vec(), signal: 0, locked: true, here: false, known: None, auth: RSNA_PSK };
        assert!(w.save(&profile(&n, Some("not a real password"))));
        assert!(w.forget(&n.name) && !w.forget(&n.name));
    }
}
