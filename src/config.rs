//! Settings: one small JSON file that can be edited by hand.

use crate::dusk::Plan;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct Pin { pub name: String, pub open: String, #[serde(default)] pub exe: String, #[serde(default)] pub app_id: String }

/// When the bar gets out of the way.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Hide { Never, Reached, Always }

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config { pub pins: Vec<Pin>, /// Instead of the Windows taskbar, also the next time.
    pub replace: bool, /// Starting with Windows came along with that, and goes along with it.
    pub boot_along: bool, pub magnify: f32, pub calm: bool, pub show_stats: bool, pub show_ai: bool, pub show_agents: bool, /// How fast it comes down and goes up.
    pub show_net: bool, /// Who uses the microphone or the camera.
    pub show_senses: bool, /// Start once more after a fall.
    pub restart: bool, /// What the pill says by itself when it changes.
    pub tell_sound: bool, pub tell_net: bool, pub tell_keys: bool, pub tell_songs: bool, pub music_moves: bool, pub flow: bool, pub show_weather: bool, pub city: Option<crate::weather::Place>, /// The weather follows this computer; otherwise it is that of `city`.
    pub weather_here: bool, pub fahrenheit: bool, pub wallpaper_colours: bool, pub win_key: bool, pub alt_tab: bool, /// The pill shows what the volume keys do, and with Ctrl they change the brightness.
    pub volume_keys: bool, pub hide: Hide, pub keep_space: bool, pub over_full_screen: bool, pub night: bool, pub warmth: u32, /// When the night light comes on by itself: "off", "sun" or "hours".
    pub night_plan: Plan, pub night_from: String, pub night_to: String, /// When it was last switched, in seconds since 1970.
    pub night_set: i64, pub search_url: String, /// Who is asked from the launcher, and how.
    pub ask_name: String, pub ask_url: String, /// The player that is offered while nothing plays.
    pub music_name: String, pub order: Vec<String>, pub music_url: String, /// The folder icon and Win+E open the file manager of glass, and not the one of Windows.
    pub own_files: bool }
impl Default for Config { fn default() -> Self { Config { pins: vec![], replace: false, boot_along: false, magnify: 0.5, calm: false, show_stats: true, show_ai: true, show_agents: true, show_net: true, show_senses: true, restart: true, tell_sound: true, tell_net: true, tell_keys: true, tell_songs: true, own_files: true, music_moves: true, flow: true, show_weather: true, city: None, weather_here: true, fahrenheit: false, wallpaper_colours: true, win_key: true, alt_tab: true, volume_keys: true, hide: Hide::Reached, keep_space: false, over_full_screen: true, night: false, warmth: 60, night_plan: Plan::Off, night_from: "20:00".into(), night_to: "07:00".into(), night_set: 0, search_url: "https://www.google.com/search?q={}".into(), ask_name: "Claude".into(), ask_url: "claude://claude.ai/new?q={}".into(), music_name: "YouTube Music".into(), order: vec![], music_url: "https://music.youtube.com/".into() } } }

pub fn dir() -> PathBuf {
    let d = std::env::var_os("GLASSBAR_DATA").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("glassbar"));
    let _ = std::fs::create_dir_all(&d);
    d
}
pub fn file() -> PathBuf { dir().join("config.json") }

/// Reads settings that may have been edited by hand: a value that makes no sense is left out, and the others still count.
/// The second part says whether something was left out; `None` is for a text that is not JSON at all.
fn read(t: &str) -> Option<(Config, bool)> {
    let t = t.trim_start_matches('\u{FEFF}');
    if let Ok(c) = serde_json::from_str(t) { return Some((c, false)) }
    let all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(t).ok()?;
    let good = all.into_iter().filter(|(k, v)| serde_json::from_value::<Config>(serde_json::json!({ k: v })).is_ok()).collect();
    serde_json::from_value(serde_json::Value::Object(good)).ok().map(|c| (c, true))
}

/// `None` when there is no file yet, or nothing in it can be used. What could not be read is kept in a file beside it.
pub fn load() -> Option<Config> {
    let t = std::fs::read_to_string(file()).ok()?;
    let r = read(&t);
    if r.as_ref().is_none_or(|r| r.1) { let _ = std::fs::copy(file(), dir().join("config.broken.json")); }
    r.map(|r| r.0)
}
pub fn save(c: &Config) { if let Ok(t) = serde_json::to_string_pretty(c) { let _ = std::fs::write(file(), t); } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_wrong_value_does_not_cost_the_others() {
        let (c, left_out) = read(r#"{ "magnify": 0.8, "hide": null, "calm": "yes", "unknown": 1, "pins": [{ "name": "A", "open": "a" }] }"#).unwrap();
        assert!(left_out && c.magnify == 0.8 && c.hide == Hide::Reached && !c.calm && c.pins.len() == 1);
        let (c, left_out) = read("\u{FEFF}{ \"hide\": \"always\" }").unwrap();
        assert!(!left_out && c.hide == Hide::Always && c.show_stats);
        assert!(read("{ oops").is_none());
    }
    #[test]
    fn what_is_saved_can_be_read() { assert!(!read(&serde_json::to_string_pretty(&Config::default()).unwrap()).unwrap().1) }
}
