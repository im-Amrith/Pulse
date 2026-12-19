//! Now playing + volume. Windows reads the System Media Transport Controls and Core Audio directly
//! (in-process: no helper program or PowerShell). macOS asks Spotify and Music through JavaScript for
//! Automation. Elsewhere it stays silent.
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct Media {
    pub state: Mutex<Value>,
    pub volume: Mutex<Value>,
    commands: Mutex<Option<Sender<String>>>,
}

/// toggle | next | prev | seek <seconds> | vol <0-100> | mute <0|1>
pub fn valid_command(cmd: &str) -> bool {
    regex::Regex::new(r"^(toggle|next|prev|seek \d+(\.\d+)?|vol \d{1,3}|mute [01])$").unwrap().is_match(cmd)
}

impl Media {
    pub fn new() -> Arc<Self> {
        Arc::new(Media { state: Mutex::new(json!({ "active": false })), volume: Mutex::new(json!({ "level": null, "muted": false })), commands: Mutex::new(None) })
    }

    pub fn command(&self, cmd: &str) {
        if !valid_command(cmd) {
            return;
        }
        if let Some(tx) = self.commands.lock().unwrap().as_ref() {
            let _ = tx.send(cmd.to_string());
        }
    }

    /// Sets the state; returns true when it changed.
    fn set(&self, state: Option<Value>, volume: Option<Value>) -> bool {
        let mut changed = false;
        if let Some(s) = state {
            let mut cur = self.state.lock().unwrap();
            if *cur != s { *cur = s; changed = true; }
        }
        if let Some(v) = volume {
            let mut cur = self.volume.lock().unwrap();
            if *cur != v { *cur = v; changed = true; }
        }
        changed
    }

    pub fn start(self: &Arc<Self>, notify: Notify) {
        let (tx, rx) = channel();
        *self.commands.lock().unwrap() = Some(tx);
        let me = self.clone();
        std::thread::spawn(move || run(me, rx, notify));
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn run(_me: Arc<Media>, rx: Receiver<String>, _notify: Notify) {
    while rx.recv().is_ok() {}
}

// ---------------- Windows ----------------
#[cfg(windows)]
fn run(me: Arc<Media>, rx: Receiver<String>, notify: Notify) {
    use std::time::Duration;
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let manager = match Manager::RequestAsync().and_then(|op| op.join()) {
        Ok(m) => m,
        Err(_) => {
            me.set(Some(json!({ "type": "media", "active": false, "error": "media controls unavailable" })), None);
            notify();
            while rx.recv().is_ok() {}
            return;
        }
    };

    // whatever is playing wins; otherwise the current session; otherwise the first one
    let session = || -> Option<Session> {
        let all = manager.GetSessions().ok()?;
        for s in &all {
            if s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).map(|st| st == Status::Playing).unwrap_or(false) {
                return Some(s);
            }
        }
        manager.GetCurrentSession().ok().or_else(|| all.GetAt(0).ok())
    };

    let art_of = |props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties| -> String {
        (|| -> windows::core::Result<String> {
            use base64::Engine;
            use windows::Storage::Streams::DataReader;
            let stream = props.Thumbnail()?.OpenReadAsync()?.join()?;
            let size = stream.Size()?;
            if size == 0 || size > 400_000 {
                return Ok(String::new());
            }
            let mime = stream.ContentType().map(|m| m.to_string()).unwrap_or_default();
            let reader = DataReader::CreateDataReader(&stream)?;
            reader.LoadAsync(size as u32)?.join()?;
            let mut buf = vec![0u8; size as usize];
            reader.ReadBytes(&mut buf)?;
            let mime = if mime.starts_with("image/") { mime } else { "image/png".into() };
            Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
        })().unwrap_or_default()
    };

    let (mut last_key, mut last_art_key, mut art) = (String::new(), String::new(), String::new());
    loop {
        let mut changed = false;
        if let Some((level, muted)) = win_volume::read() {
            changed |= me.set(None, Some(json!({ "level": level, "muted": muted })));
        }
        match session() {
            None => {
                if last_key != "none" {
                    changed |= me.set(Some(json!({ "type": "media", "active": false })), None);
                    last_key = "none".into();
                }
            }
            Some(s) => {
                let mut read = || -> windows::core::Result<Value> {
                    let props = s.TryGetMediaPropertiesAsync()?.join().ok();
                    let title = props.as_ref().and_then(|p| p.Title().ok()).map(|t| t.to_string()).unwrap_or_default();
                    let artist = props.as_ref().and_then(|p| p.Artist().ok()).map(|t| t.to_string()).unwrap_or_default();
                    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
                    let tl = s.GetTimelineProperties()?;
                    let art_key = format!("{title}|{artist}");
                    if art_key != last_art_key {
                        if let Some(p) = &props { art = art_of(p); }
                        last_art_key = art_key.clone();
                    }
                    let updated = tl.LastUpdatedTime()?.UniversalTime;
                    // The player bumps LastUpdatedTime on seeks and track changes; the island extrapolates in between.
                    let key = format!("{art_key}|{playing}|{updated}");
                    if key == last_key {
                        return Ok(Value::Null);
                    }
                    last_key = key;
                    let secs = |ticks: i64| (ticks as f64 / 10_000_000.0).round() as i64;
                    Ok(json!({ "type": "media", "active": true, "app": s.SourceAppUserModelId()?.to_string(), "title": title, "artist": artist,
                        "playing": playing, "position": secs(tl.Position()?.Duration), "duration": secs(tl.EndTime()?.Duration), "art": art,
                        "updatedAt": (updated - 116_444_736_000_000_000) / 10_000 }))
                };
                if let Ok(v) = read() {
                    if !v.is_null() {
                        changed |= me.set(Some(v), None);
                    }
                }
            }
        }
        if changed {
            notify();
        }
        // wait for the next poll, or act on a command right away
        if let Ok(cmd) = rx.recv_timeout(Duration::from_millis(700)) {
            let (verb, arg) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
            match verb {
                "vol" => { let _ = win_volume::set(arg.parse::<f32>().unwrap_or(0.0).clamp(0.0, 100.0) / 100.0); }
                "mute" => { let _ = win_volume::mute(arg == "1"); }
                _ => if let Some(s) = session() {
                    let _ = match verb {
                        "toggle" => s.TryTogglePlayPauseAsync().map(|_| ()),
                        "next" => s.TrySkipNextAsync().map(|_| ()),
                        "prev" => s.TrySkipPreviousAsync().map(|_| ()),
                        "seek" => s.TryChangePlaybackPositionAsync((arg.parse::<f64>().unwrap_or(0.0) * 10_000_000.0) as i64).map(|_| ()),
                        _ => Ok(()),
                    };
                },
            }
            last_key.clear(); // a command just ran: report state even if nothing seems to have changed
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}

#[cfg(windows)]
mod win_volume {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            en.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)
        }
    }
    pub fn read() -> Option<(i64, bool)> {
        let ep = endpoint().ok()?;
        unsafe {
            let v = ep.GetMasterVolumeLevelScalar().ok()?;
            let m = ep.GetMute().ok()?.as_bool();
            Some(((v * 100.0).round() as i64, m))
        }
    }
    pub fn set(v: f32) -> windows::core::Result<()> {
        unsafe { endpoint()?.SetMasterVolumeLevelScalar(v, std::ptr::null()) }
    }
    pub fn mute(m: bool) -> windows::core::Result<()> {
        unsafe { endpoint()?.SetMute(m, std::ptr::null()) }
    }
}

// ---------------- macOS ----------------

/// Spotify and Apple Music (other players can't be read by third-party apps on recent macOS).
/// Apps are looked up by bundle id inside try/catch, so a missing app never triggers a "Where is …?" dialog,
/// and running() is checked first, so Pulse never launches a player by itself.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PLAYERS: [(&str, &str, bool); 2] = [("Spotify", "com.spotify.client", true), ("Music", "com.apple.Music", false)];

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_read_script() -> String {
    let players = serde_json::to_string(&PLAYERS.iter().map(|p| json!([p.0, p.1, p.2])).collect::<Vec<_>>()).unwrap();
    format!(r#"function run() {{
  const out = [];
  for (const [name, id, ms] of {players}) {{
    try {{
      const app = Application(id);
      if (!app.running()) continue;
      const st = app.playerState();
      if (st !== 'playing' && st !== 'paused') continue;
      const t = app.currentTrack;
      const dur = Number(t.duration()) || 0;
      let art = '';
      if (name === 'Spotify') {{ try {{ art = t.artworkUrl() || ''; }} catch (e) {{}} }}
      out.push([name, st, t.name(), t.artist(), ms ? dur / 1000 : dur, Number(app.playerPosition()) || 0, art].join('\t'));
    }} catch (e) {{}}
  }}
  try {{
    const me = Application.currentApplication(); me.includeStandardAdditions = true;
    const v = me.getVolumeSettings();
    out.push(['VOL', v.outputVolume, v.outputMuted].join('\t'));
  }} catch (e) {{}}
  return out.join('\n');
}}"#)
}

/// Parses the poll output into the same shapes the Windows side produces: (state, volume).
pub fn parse_mac_media(stdout: &str, now: u64) -> (Value, Option<Value>) {
    let mut volume = None;
    let mut players: Vec<Value> = vec![];
    for line in stdout.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] == "VOL" {
            let level = f.get(1).and_then(|x| x.trim().parse::<i64>().ok());
            volume = Some(json!({ "level": level, "muted": f.get(2) == Some(&"true") }));
            continue;
        }
        if f.len() < 6 {
            continue;
        }
        let num = |s: &str| s.trim().parse::<f64>().unwrap_or(0.0).round() as i64;
        players.push(json!({ "type": "media", "active": true, "app": f[0], "playing": f[1] == "playing", "title": f[2], "artist": f[3],
            "duration": num(f[4]), "position": num(f[5]), "updatedAt": now, "artUrl": f.get(6).copied().unwrap_or("") }));
    }
    // whatever is actually playing wins; otherwise the first paused player
    let state = players.iter().find(|p| p["playing"] == true).or(players.first()).cloned().unwrap_or(json!({ "type": "media", "active": false }));
    (state, volume)
}

#[cfg(target_os = "macos")]
fn run(me: Arc<Media>, rx: Receiver<String>, notify: Notify) {
    use crate::util::{command, now_ms, run_output};
    use std::collections::HashMap;
    use std::time::Duration;
    let jxa = |script: &str| {
        let mut c = command("osascript");
        c.args(["-l", "JavaScript", "-e", script]);
        run_output(c, 5000)
    };
    let read = mac_read_script();
    let mut art_cache: HashMap<String, String> = HashMap::new();
    let mut last_key = String::new();
    loop {
        if let Some(out) = jxa(&read) {
            let (mut state, volume) = parse_mac_media(&out, now_ms());
            let art_url = state["artUrl"].as_str().unwrap_or("").to_string();
            if art_url.starts_with("https://") && !art_cache.contains_key(&art_url) {
                // Artwork comes as an https URL; turn it into a data URL so the page's strict content policy still applies.
                let data = crate::net::get_data_url(&art_url, 800_000).unwrap_or_default();
                art_cache.insert(art_url.clone(), data);
                if art_cache.len() > 50 { art_cache.clear(); }
            }
            if !art_url.is_empty() {
                state["art"] = json!(art_cache.get(&art_url).cloned().unwrap_or_default());
            }
            // only report changes: track, play state, a seek (position jump), or volume
            let prev = me.state.lock().unwrap().clone();
            let p_pos = prev["position"].as_f64().unwrap_or(0.0);
            let expected = if prev["active"] == true && prev["playing"] == true {
                p_pos + (now_ms().saturating_sub(prev["updatedAt"].as_u64().unwrap_or(0))) as f64 / 1000.0
            } else { p_pos };
            let jumped = state["active"] == true && (state["position"].as_f64().unwrap_or(0.0) - expected).abs() > 2.5;
            let key = json!([state["app"], state["title"], state["artist"], state["playing"], state["art"]]).to_string();
            let mut changed = false;
            if key != last_key || jumped {
                last_key = key;
                changed |= me.set(Some(state), None);
            }
            if volume.is_some() {
                changed |= me.set(None, volume);
            }
            if changed { notify(); }
        }
        if let Ok(cmd) = rx.recv_timeout(Duration::from_millis(1000)) {
            let (verb, arg) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
            let body = match verb {
                "vol" => format!("const me = Application.currentApplication(); me.includeStandardAdditions = true; me.setVolume(null, {{ outputVolume: {} }});", arg.parse::<u32>().unwrap_or(0).min(100)),
                "mute" => format!("const me = Application.currentApplication(); me.includeStandardAdditions = true; me.setVolume(null, {{ outputMuted: {} }});", arg == "1"),
                _ => {
                    let app = me.state.lock().unwrap()["app"].as_str().unwrap_or("").to_string();
                    let Some(player) = PLAYERS.iter().find(|p| p.0 == app) else { continue };
                    let action = match verb {
                        "toggle" => "app.playpause();".to_string(),
                        "next" => "app.nextTrack();".to_string(),
                        "prev" => "app.previousTrack();".to_string(),
                        _ => format!("app.playerPosition = {};", arg.parse::<f64>().unwrap_or(0.0)),
                    };
                    format!("const app = Application({}); if (app.running()) {{ {action} }}", json!(player.1))
                }
            };
            jxa(&format!("function run() {{ try {{ {body} }} catch (e) {{}} return ''; }}"));
            last_key.clear();
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_are_checked() {
        for ok in ["toggle", "next", "prev", "seek 12", "seek 1.5", "vol 100", "mute 0"] { assert!(valid_command(ok), "{ok}"); }
        for bad in ["", "vol 1000", "seek -1", "rm -rf", "toggle; x"] { assert!(!valid_command(bad), "{bad}"); }
    }

    #[test]
    fn mac_now_playing_and_volume() {
        let out = "Music\tpaused\tOld Song\tSomeone\t200\t10\t\nSpotify\tplaying\tPaper Lanterns\tThe Quiet Hours\t215.4\t61.6\thttps://i.example/a.jpg\nVOL\t40\tfalse";
        let (state, volume) = parse_mac_media(out, 5);
        assert_eq!(state["app"], "Spotify");
        assert_eq!(state["title"], "Paper Lanterns");
        assert_eq!(state["duration"], 215);
        assert_eq!(state["position"], 62);
        assert_eq!(state["artUrl"], "https://i.example/a.jpg");
        assert_eq!(volume, Some(json!({ "level": 40, "muted": false })));
        let (none, _) = parse_mac_media("VOL\tmissing value\ttrue", 5);
        assert_eq!(none["active"], false);
        assert!(mac_read_script().contains("com.spotify.client"));
    }
}
