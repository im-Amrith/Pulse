//! Wires everything together: the island window, tray, shortcut, and the calls the page makes.
use crate::claude_config::ClaudeConfig;
use crate::hub::{Hub, HubEvent, PORT};
use crate::media::Media;
use crate::net::{Lyrics, Updates};
use crate::phone::PhoneBridge;
use crate::store::{load_token, History, JsonFile};
use crate::system::SystemStatus;
use crate::watchers::{watch_downloads, Ask, ClipboardHistory};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

pub const APP_ID: &str = "com.amrithesh.pulse";
const IS_MAC: bool = cfg!(target_os = "macos");
// The window is a fixed transparent canvas hanging from the top edge; the island inside grows and shrinks.
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 560.0;
// Bump when TERMS.txt changes in a way people should agree to again.
const TERMS_VERSION: &str = "2026-11-04.2";
const TERMS: &str = include_str!("../../TERMS.txt");

fn platform() -> &'static str {
    if cfg!(windows) { "win32" } else if IS_MAC { "darwin" } else { "linux" }
}

/// Set by the automated builds: start everything, report, quit. Never set for real users.
fn smoke_test() -> bool {
    std::env::var("PULSE_SMOKE_TEST").map(|v| v == "1").unwrap_or(false)
}

pub struct Pulse {
    handle: AppHandle,
    data_dir: PathBuf,
    prefs: JsonFile,
    history: History,
    hub: Arc<Hub>,
    claude: ClaudeConfig,
    media: Arc<Media>,
    clips: Arc<ClipboardHistory>,
    sys: Arc<SystemStatus>,
    ask: Arc<Ask>,
    phone: OnceLock<Arc<PhoneBridge>>,
    lyrics: Arc<Lyrics>,
    updates: Arc<Updates>,
    push_pending: AtomicBool,
    /// The island's outline in page pixels, and whether the page wants the whole window to take the mouse.
    hit: Mutex<(f64, f64, f64, f64, bool)>,
    icon_cache: Mutex<HashMap<String, String>>,
}

static PULSE: OnceLock<Arc<Pulse>> = OnceLock::new();
fn pulse() -> &'static Arc<Pulse> {
    PULSE.get().expect("Pulse is running")
}

impl Pulse {
    fn win(&self) -> Option<WebviewWindow> {
        self.handle.get_webview_window("island")
    }

    fn send(&self, channel: &str, payload: Value) {
        let _ = self.handle.emit(channel, payload);
    }

    fn shelf(&self) -> Vec<Value> {
        self.prefs.get()["shelf"].as_array().cloned().unwrap_or_default()
    }
    fn pins(&self) -> Vec<Value> {
        self.prefs.get()["pins"].as_array().cloned().unwrap_or_default()
    }

    fn login_enabled(&self) -> bool {
        self.handle.autolaunch().is_enabled().unwrap_or(false)
    }

    fn state(&self) -> Value {
        let mut claude = self.claude.status();
        claude["model"] = json!(self.claude.get_model());
        json!({
            "hub": self.hub.snapshot(),
            "claude": claude,
            "media": *self.media.state.lock().unwrap(), "volume": *self.media.volume.lock().unwrap(), "lyrics": self.lyrics.current(),
            "system": *self.sys.state.lock().unwrap(), "clipboard": *self.clips.items.lock().unwrap(),
            "prefs": self.prefs.get(), "history": self.history.list(),
            "phone": self.phone.get().map(|p| p.status()).unwrap_or(json!({ "on": false })),
            "askBusy": self.ask.busy(),
            "startWithWindows": self.login_enabled(),
            "appInfo": { "version": self.handle.package_info().version.to_string(), "update": *self.updates.state.lock().unwrap(), "notificationsBlocked": false },
        })
    }

    /// Sends the state to the page, at most once every 40 ms.
    fn push(&self) {
        if self.push_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(40));
            let p = pulse();
            p.push_pending.store(false, Ordering::SeqCst);
            p.send("state", p.state());
        });
    }

    fn notify(&self, title: &str, body: &str) {
        if self.prefs.get()["notifications"] == false || self.win().and_then(|w| w.is_focused().ok()).unwrap_or(false) {
            return;
        }
        self.show_notification(title, body);
    }

    fn show_notification(&self, title: &str, body: &str) {
        let _ = self.handle.notification().builder().title(title).body(body).show();
    }

    fn add_to_shelf(&self, paths: &[String]) {
        let mut files = self.shelf();
        let mut fresh: Vec<Value> = paths.iter().filter(|p| Path::new(p).exists() && !files.iter().any(|f| f["path"] == p.as_str()))
            .map(|p| json!({ "path": p, "name": crate::util::base_name(p), "at": crate::util::now_ms() })).collect();
        fresh.append(&mut files);
        fresh.truncate(30);
        self.prefs.merge(&json!({ "shelf": fresh }));
        self.push();
    }

    fn add_pins(&self, entries: Vec<Value>) -> usize {
        let mut list = self.pins();
        let fresh: Vec<Value> = entries.into_iter().filter(|e| !list.iter().any(|p| p["target"] == e["target"]))
            .map(|mut e| { e["id"] = json!(uuid::Uuid::new_v4().to_string()); e }).collect();
        let n = fresh.len();
        list.extend(fresh);
        list.truncate(40);
        self.prefs.merge(&json!({ "pins": list }));
        self.push();
        n
    }

    /// Reminders fire from here so they go off even while the island is folded away.
    fn check_reminders(&self) {
        let mut list = self.prefs.get()["reminders"].as_array().cloned().unwrap_or_default();
        let now = crate::util::now_ms() as f64;
        let mut changed = false;
        for r in list.iter_mut() {
            if r["done"] == true || r["fired"] == true || !(r["at"].as_f64().map(|a| a <= now).unwrap_or(false)) {
                continue;
            }
            r["fired"] = json!(true);
            changed = true;
            self.send("reminder", r["id"].clone());
            self.show_notification("Reminder", r["text"].as_str().unwrap_or(""));
        }
        if changed {
            self.prefs.merge(&json!({ "reminders": list }));
            self.push();
        }
    }

    fn place(&self) {
        let Some(win) = self.win() else { return };
        let Ok(Some(m)) = win.primary_monitor() else { return };
        let (pos, size, scale) = (m.position(), m.size(), m.scale_factor());
        let w = (WIDTH * scale).round() as i32;
        let _ = win.set_size(tauri::LogicalSize::new(WIDTH, HEIGHT));
        let _ = win.set_position(tauri::PhysicalPosition::new(pos.x + (size.width as i32 - w) / 2, pos.y));
    }
}

fn pin_from_path(p: &str) -> Option<Value> {
    let meta = std::fs::metadata(p).ok()?;
    let lower = p.to_lowercase();
    let kind = if meta.is_dir() { "folder" } else if lower.ends_with(".exe") || lower.ends_with(".lnk") || lower.ends_with(".app") { "app" } else { "file" };
    let name = regex::Regex::new(r"(?i)\.(lnk|exe|url|app)$").unwrap().replace(&crate::util::base_name(p), "").into_owned();
    Some(json!({ "type": kind, "name": name, "target": p }))
}

fn arg_str(args: &[Value], i: usize) -> String {
    match args.get(i) { Some(Value::String(s)) => s.clone(), Some(Value::Null) | None => String::new(), Some(v) => v.to_string() }
}

fn open_path(p: &str) -> Result<Value, String> {
    pulse().handle.opener().open_path(p, None::<&str>).map(|_| Value::Null).map_err(|e| e.to_string())
}

/// Every call from the page comes through here and returns a value or an error message the page can show.
#[tauri::command]
async fn pulse_call(channel: String, args: Vec<Value>) -> Result<Value, String> {
    let p = pulse().clone();
    let a = |i| arg_str(&args, i);
    let pushed = |r: Result<(), String>| -> Result<Value, String> { pulse().push(); r.map(|_| Value::Null) };
    match channel.as_str() {
        "state" => Ok(p.state()),
        "island:interactive" => {
            p.hit.lock().unwrap().4 = args.first().and_then(Value::as_bool).unwrap_or(false);
            apply_hit(&p, true);
            Ok(Value::Null)
        }
        "island:rect" => {
            let n = |i: usize| args.get(i).and_then(Value::as_f64).unwrap_or(0.0);
            let mut h = p.hit.lock().unwrap();
            (h.0, h.1, h.2, h.3) = (n(0), n(1), n(2), n(3));
            if std::env::var_os("PULSE_DEBUG_HIT").is_some() { eprintln!("hit rect {:?}", *h); }
            Ok(Value::Null)
        }
        "island:focus" => {
            if let Some(w) = p.win() {
                let _ = w.set_ignore_cursor_events(false);
                let _ = w.set_focus();
            }
            Ok(Value::Null)
        }
        "claude:connect" => { let r = p.claude.connect(); p.push(); r }
        "claude:disconnect" => { let r = p.claude.disconnect(); p.push(); r }
        "claude:model" => pushed(p.claude.set_model(&a(0))),
        "session:allow" => p.hub.allow(&a(0)).map(|_| Value::Null),
        "session:deny" => p.hub.deny(&a(0)).map(|_| Value::Null),
        "session:answer" => p.hub.answer(&a(0), args.get(1).unwrap_or(&Value::Null)).map(|_| Value::Null),
        "session:plan" => p.hub.review_plan(&a(0), args.get(1).and_then(Value::as_bool).unwrap_or(false), &a(2)).map(|_| Value::Null),
        "session:reply" => p.hub.reply(&a(0), &a(1)).map(|_| Value::Null),
        "session:dismiss" => {
            p.hub.dismiss(&a(0));
            Ok(Value::Null)
        },
        "session:ack" => {
            p.hub.acknowledge();
            Ok(Value::Null)
        },
        "session:openFolder" => { let cwd = a(0); if !cwd.is_empty() && Path::new(&cwd).exists() { open_path(&cwd) } else { Ok(Value::Null) } }
        "history:clear" => { p.history.clear(); p.push(); Ok(Value::Null) }
        "media" => {
            p.media.command(&a(0));
            Ok(Value::Null)
        },
        "clip:copy" => p.clips.copy(&a(0)).map(|_| Value::Null),
        "clip:clear" => { p.clips.clear(); p.push(); Ok(Value::Null) }
        "prefs:set" => {
            let patch = args.first().cloned().unwrap_or(json!({}));
            let next = p.prefs.merge(&patch);
            if let Some(on) = patch.get("lyrics") {
                p.lyrics.set_enabled(on != &json!(false), &p.media.state.lock().unwrap().clone());
            }
            if patch.get("theme").is_some() {
                p.prefs.flush(); // write colours to disk right away, so they survive even a forced quit
            }
            p.push();
            Ok(next)
        }
        "login:set" => {
            let on = args.first().and_then(Value::as_bool).unwrap_or(false);
            let al = p.handle.autolaunch();
            let r = if on { al.enable() } else { al.disable() };
            p.push();
            r.map(|_| Value::Null).map_err(|e| e.to_string())
        }
        "ask" => {
            let req = args.first().cloned().unwrap_or(json!({}));
            let mut text = req["prompt"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Err("Ask something first.".into());
            }
            if req["screen"] == true {
                capture_screen(&p).await?;
                text = format!("A screenshot of my screen is saved as screen.png in the current folder. Look at it first.\n\n{text}");
            }
            let prompt = format!("{text}\n\nAnswer briefly and plainly; this is shown in a small panel.");
            let ask = p.ask.clone();
            let task = tauri::async_runtime::spawn_blocking(move || ask.run(&prompt));
            std::thread::sleep(Duration::from_millis(30));
            p.push();
            let r = task.await.map_err(|e| e.to_string())?;
            p.push();
            r.map(Value::String)
        }
        "ask:cancel" => { p.ask.cancel(); p.push(); Ok(Value::Null) }
        "shelf:add" => { p.add_to_shelf(&strings(args.first())); Ok(Value::Null) }
        "shelf:remove" => {
            let target = a(0);
            let list: Vec<Value> = p.shelf().into_iter().filter(|f| f["path"] != target.as_str()).collect();
            p.prefs.merge(&json!({ "shelf": list }));
            p.push();
            Ok(Value::Null)
        }
        "shelf:clear" => { p.prefs.merge(&json!({ "shelf": [] })); p.push(); Ok(Value::Null) }
        "shelf:open" => { let t = a(0); if p.shelf().iter().any(|f| f["path"] == t.as_str()) { open_path(&t) } else { Ok(Value::Null) } }
        "shelf:reveal" => {
            let t = a(0);
            if p.shelf().iter().any(|f| f["path"] == t.as_str()) {
                p.handle.opener().reveal_item_in_dir(&t).map_err(|e| e.to_string())?;
            }
            Ok(Value::Null)
        }
        "shelf:drag" => { start_drag(&p, a(0)); Ok(Value::Null) }
        "pins:add-paths" => Ok(json!(p.add_pins(strings(args.first()).iter().filter_map(|x| pin_from_path(x)).collect()))),
        "pins:pick" => {
            let folder = a(0) == "folder";
            let mut d = p.handle.dialog().file();
            if let Some(w) = p.win() { d = d.set_parent(&w); }
            let picked = if folder { d.set_title("Pin a folder").blocking_pick_folders() } else { d.set_title("Pin an app or file").blocking_pick_files() };
            let paths: Vec<String> = picked.unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect();
            Ok(json!(p.add_pins(paths.iter().filter_map(|x| pin_from_path(x)).collect())))
        }
        "pins:add-url" => {
            let raw = a(1);
            let with_scheme = if regex::Regex::new(r"(?i)^https?://").unwrap().is_match(&raw) { raw.clone() } else { format!("https://{raw}") };
            let u = url::Url::parse(&with_scheme).map_err(|_| "That doesn't look like a web address.".to_string())?;
            if !["http", "https"].contains(&u.scheme()) || u.host_str().is_none() {
                return Err("Only http and https links can be pinned.".into());
            }
            let name: String = a(0).trim().chars().take(40).collect();
            let name = if name.is_empty() { u.host_str().unwrap_or("").trim_start_matches("www.").to_string() } else { name };
            Ok(json!(p.add_pins(vec![json!({ "type": "url", "name": name, "target": u.as_str() })])))
        }
        "pins:set" => {
            // rename / reorder / remove: only pins that already exist are kept
            let by_id: HashMap<String, Value> = p.pins().into_iter().map(|x| (x["id"].as_str().unwrap_or("").to_string(), x)).collect();
            let next: Vec<Value> = args.first().and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter_map(|x| {
                let mut cur = by_id.get(x["id"].as_str()?)?.clone();
                let name = x["name"].as_str().filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| cur["name"].as_str().unwrap_or("").to_string());
                cur["name"] = json!(name.chars().take(40).collect::<String>());
                Some(cur)
            }).collect();
            p.prefs.merge(&json!({ "pins": next }));
            p.push();
            Ok(Value::Null)
        }
        "pins:open" => {
            let id = a(0);
            let pin = p.pins().into_iter().find(|x| x["id"] == id.as_str()).ok_or("That pin no longer exists.")?;
            let target = pin["target"].as_str().unwrap_or("").to_string();
            if pin["type"] == "url" {
                return p.handle.opener().open_url(&target, None::<&str>).map(|_| Value::Null).map_err(|e| e.to_string());
            }
            if !Path::new(&target).exists() {
                return Err(format!("{} was moved or deleted.", pin["name"].as_str().unwrap_or("That pin")));
            }
            open_path(&target)
        }
        "pins:icons" => {
            let mut out = serde_json::Map::new();
            for pin in p.pins() {
                if pin["type"] == "url" { continue; }
                let target = pin["target"].as_str().unwrap_or("").to_string();
                let cached = p.icon_cache.lock().unwrap().get(&target).cloned();
                let icon = match cached {
                    Some(i) => i,
                    None => {
                        let t = target.clone();
                        let i = tauri::async_runtime::spawn_blocking(move || crate::platform::file_icon(Path::new(&t)).unwrap_or_default()).await.unwrap_or_default();
                        p.icon_cache.lock().unwrap().insert(target, i.clone());
                        i
                    }
                };
                out.insert(pin["id"].as_str().unwrap_or("").to_string(), json!(icon));
            }
            Ok(Value::Object(out))
        }
        "phone:start" => match p.phone.get() { Some(ph) => ph.start().await, None => Err("Not ready yet.".into()) },
        "phone:stop" => { if let Some(ph) = p.phone.get() { ph.stop(); } Ok(Value::Null) }
        "app:terms" => {
            let f = p.data_dir.join("TERMS.txt");
            std::fs::write(&f, TERMS).map_err(|e| e.to_string())?;
            open_path(&f.to_string_lossy())
        }
        "app:update" => {
            let u = p.updates.state.lock().unwrap()["url"].as_str().unwrap_or("").to_string();
            p.handle.opener().open_url(&u, None::<&str>).map(|_| Value::Null).map_err(|e| e.to_string())
        }
        "app:check-update" => {
            let u = p.updates.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || u.check()).await;
            p.push();
            Ok(p.updates.state.lock().unwrap().clone())
        }
        "quit" => { p.handle.exit(0); Ok(Value::Null) }
        _ => Err(format!("Unknown call: {channel}")),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// Keeps the island out of the picture: hidden while the screen is captured.
async fn capture_screen(p: &Arc<Pulse>) -> Result<PathBuf, String> {
    let file = p.ask.dir.join("screen.png");
    let _ = std::fs::remove_file(&file);
    let win = p.win();
    if let Some(w) = &win { let _ = w.hide(); }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let f = file.clone();
    let r = tauri::async_runtime::spawn_blocking(move || crate::platform::capture_screen(&f)).await.map_err(|e| e.to_string()).and_then(|r| r);
    if let Some(w) = &win { let _ = w.show(); }
    r.map(|_| file)
}

/// Drag a shelf file out of the island into another app.
fn start_drag(p: &Arc<Pulse>, path: String) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        if !p.shelf().iter().any(|f| f["path"] == path.as_str()) || !Path::new(&path).exists() {
            return;
        }
        let Some(win) = p.win() else { return };
        let _ = p.handle.run_on_main_thread(move || {
            let icon = drag::Image::Raw(crate::icon::icon_png(32, crate::icon::PURPLE));
            let _ = drag::start_drag(&win, drag::DragItem::Files(vec![PathBuf::from(path)]), icon, |_, _| {}, drag::Options::default());
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (p, path);
}

/// The page sees the mouse only over the island; everywhere else clicks fall through to the apps below.
/// The island's outline comes from the page, the cursor from the system (polled with the eye tracking).
fn apply_hit(p: &Pulse, force_check: bool) {
    static LAST: Mutex<Option<bool>> = Mutex::new(None);
    let Some(win) = p.win() else { return };
    let (x, y, w, h, wanted) = *p.hit.lock().unwrap();
    let inside = (|| {
        let c = p.handle.cursor_position().ok()?;
        let pos = win.outer_position().ok()?;
        let scale = win.scale_factor().ok()?;
        let (cx, cy) = ((c.x - pos.x as f64) / scale, (c.y - pos.y as f64) / scale);
        Some(cx >= x - 2.0 && cx <= x + w + 2.0 && cy >= y - 2.0 && cy <= y + h + 2.0)
    })().unwrap_or(false);
    let take = wanted || inside;
    let mut last = LAST.lock().unwrap();
    if force_check || *last != Some(take) {
        *last = Some(take);
        if std::env::var_os("PULSE_DEBUG_HIT").is_some() { eprintln!("takes mouse: {take}"); }
        let _ = win.set_ignore_cursor_events(!take);
    }
}

/// The eyes glance toward the mouse, so the page gets the cursor relative to the top-centre of the island.
fn track_cursor() {
    std::thread::spawn(|| {
        let mut last = String::new();
        let mut tick = 0u32;
        let mut screen = String::new();
        let mut was_inside = false;
        loop {
            std::thread::sleep(Duration::from_millis(80));
            let p = pulse();
            let Some(win) = p.win() else { continue };
            apply_hit(p, false);
            let (Ok(c), Ok(pos), Ok(size), Ok(scale)) = (p.handle.cursor_position(), win.outer_position(), win.outer_size(), win.scale_factor()) else { continue };
            // clamped to where the eyes can still react, and snapped to 6 px, so far-away or tiny moves send nothing
            let q = |v: f64, lo: f64, hi: f64| ((v.clamp(lo, hi)) / 6.0).round() * 6.0;
            let dx = q((c.x - (pos.x as f64 + size.width as f64 / 2.0)) / scale, -540.0, 540.0);
            let dy = q((c.y - pos.y as f64) / scale, -360.0, 420.0);
            // Web views don't always see the pointer leave a window that ignores the mouse part of the time,
            // so say so: the page treats it like its own mouseleave and folds the island.
            let inside = c.x >= pos.x as f64 && c.y >= pos.y as f64 && c.x < (pos.x + size.width as i32) as f64 && c.y < (pos.y + size.height as i32) as f64;
            if was_inside && !inside {
                p.send("island:pointer-left", Value::Null);
            }
            was_inside = inside;
            let msg = format!("{dx},{dy}");
            if msg != last {
                last = msg;
                p.send("cursor", json!({ "dx": dx, "dy": dy }));
            }
            // follow display changes (resolution, scaling, a different main screen)
            tick += 1;
            if tick % 25 == 0 {
                if let Ok(Some(m)) = win.primary_monitor() {
                    let now = format!("{:?}{:?}{}", m.position(), m.size(), m.scale_factor());
                    if now != screen { screen = now; p.place(); }
                }
            }
        }
    });
}

/// Before Pulse starts for the first time (or after the terms change), ask the user to agree.
fn terms_accepted(handle: &AppHandle, prefs: &JsonFile) -> bool {
    if smoke_test() || prefs.get()["termsAccepted"] == TERMS_VERSION {
        return true;
    }
    loop {
        let r = handle.dialog().message("Pulse is free software provided \"as is\", without any warranty. You are responsible for every request \
you allow Claude Code to carry out through Pulse, so read each one before approving it and keep backups \
of anything important.\n\nPulse is not affiliated with Anthropic or any other company.\n\n\
By choosing \"Agree and continue\" you accept the Pulse Terms of Use and Software Licence.")
            .title("Before you start").kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::YesNoCancelCustom("Agree and continue".into(), "Read the terms".into(), "Quit".into()))
            .blocking_show_with_result();
        let agree = matches!(&r, MessageDialogResult::Yes) || matches!(&r, MessageDialogResult::Custom(s) if s == "Agree and continue");
        let read = matches!(&r, MessageDialogResult::No) || matches!(&r, MessageDialogResult::Custom(s) if s == "Read the terms");
        if agree {
            prefs.merge(&json!({ "termsAccepted": TERMS_VERSION, "termsAcceptedAt": chrono_now() }));
            prefs.flush();
            return true;
        }
        if !read {
            return false;
        }
        let f = dirs_data().join("TERMS.txt");
        if std::fs::write(&f, TERMS).is_ok() {
            let _ = handle.opener().open_path(f.to_string_lossy(), None::<&str>);
        }
    }
}

fn chrono_now() -> String {
    // ISO 8601 in UTC, without pulling in a date library
    let secs = crate::util::now_ms() / 1000;
    let (days, rem) = (secs / 86400, secs % 86400);
    let (h, m, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // civil-from-days (Howard Hinnant)
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if mo <= 2 { 1 } else { 0 };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Where Pulse keeps its settings: the same folder the Electron version used, so prefs, history and the hook
/// token carry over (%APPDATA%\Pulse on Windows, ~/Library/Application Support/Pulse on a Mac).
pub fn dirs_data() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Pulse")
}

fn create_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let init = format!("window.__PULSE_PLATFORM__ = {};", json!(platform()));
    let win = WebviewWindowBuilder::new(app, "island", WebviewUrl::App("index.html".into()))
        .title("Pulse")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(false)
        .visible(false)
        .focused(false)
        .visible_on_all_workspaces(true)
        .initialization_script(&init)
        .build()?;
    crate::platform::setup_window(&win);
    win.on_window_event(|e| match e {
        WindowEvent::Focused(false) => pulse().send("island:blur", Value::Null),
        WindowEvent::DragDrop(d) => {
            use tauri::DragDropEvent as D;
            let payload = match d {
                D::Enter { paths, .. } => json!({ "type": "enter", "paths": paths }),
                D::Over { .. } => return,
                D::Drop { paths, .. } => json!({ "type": "drop", "paths": paths }),
                D::Leave => json!({ "type": "leave" }),
                _ => return,
            };
            pulse().send("file-drag", payload);
        }
        WindowEvent::CloseRequested { api, .. } => api.prevent_close(),
        _ => {}
    });
    Ok(win)
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open island", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let login = CheckMenuItem::with_id(app, "login", if IS_MAC { "Open at login" } else { "Start with Windows" }, true, pulse().login_enabled(), None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Pulse", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &settings, &PredefinedMenuItem::separator(app)?, &login, &PredefinedMenuItem::separator(app)?, &quit])?;
    // macOS menu-bar icons are black "template" images that the system tints for light and dark menu bars.
    let icon = if IS_MAC {
        tauri::image::Image::new_owned(crate::icon::icon_rgba(36, [0, 0, 0]), 36, 36)
    } else {
        tauri::image::Image::new_owned(crate::icon::icon_rgba(32, crate::icon::PURPLE), 32, 32)
    };
    let login2 = login.clone();
    let tray = TrayIconBuilder::with_id("pulse");
    let tray = if IS_MAC { tray.icon_templated(icon) } else { tray.icon(icon) };
    tray.tooltip("Pulse")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, e| {
            let p = pulse();
            match e.id().as_ref() {
                "open" => p.send("island:open", Value::Null),
                "settings" => p.send("island:open", json!("settings")),
                "login" => {
                    let al = app.autolaunch();
                    let _ = if al.is_enabled().unwrap_or(false) { al.disable() } else { al.enable() };
                    let _ = login2.set_checked(p.login_enabled());
                    p.push();
                }
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|_, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                pulse().send("island:open", Value::Null);
            }
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|_, _, _| {
            if let Some(p) = PULSE.get() { p.send("island:open", Value::Null); }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![pulse_call])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory); // an island, not a window: no Dock icon
            let handle = app.handle().clone();
            let dir = dirs_data();
            let _ = std::fs::create_dir_all(&dir);
            let token = load_token(&dir);
            let prefs = JsonFile::open(dir.join("prefs.json"), json!({ "note": "", "shelf": [], "notifications": true, "sound": true, "autoOpen": true, "focusMinutes": 25 }));
            let history = History::open(&dir, 50);
            let ask = Ask::new(dir.join("ask"));
            let hub = Hub::new(&token, PORT, Some(ask.dir.to_string_lossy().into_owned()), Some(history.clone()), Box::new(|e| {
                let Some(p) = PULSE.get() else { return };
                match e {
                    HubEvent::Change => p.push(),
                    HubEvent::Attention(s) => {
                        p.send("island:attention", json!(s.id));
                        let who = if s.project.is_empty() { "Claude Code".to_string() } else { s.project.clone() };
                        p.notify(&format!("{who} needs you"), &s.label);
                    }
                    HubEvent::Finished(s) => {
                        p.send("island:finished", json!(s.state));
                        let who = if s.project.is_empty() { "Claude Code".to_string() } else { s.project.clone() };
                        p.notify(&format!("{who}: {}", if s.state == "failed" { "failed" } else { "done" }), &s.prompt);
                    }
                }
            }));
            let exe = std::env::current_exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|_| "pulse".into());
            let claude = ClaudeConfig::new(&token, &exe, ClaudeConfig::default_settings_file());
            let version = handle.package_info().version.to_string();
            let notify_push: Arc<dyn Fn() + Send + Sync> = Arc::new(|| if let Some(p) = PULSE.get() { p.push() });
            let lyrics = Lyrics::new(notify_push.clone());
            let pulse_app = Arc::new(Pulse {
                handle: handle.clone(), data_dir: dir.clone(), prefs, history, hub, claude, media: Media::new(), clips: ClipboardHistory::new(12),
                sys: SystemStatus::new(), ask, phone: OnceLock::new(), lyrics, updates: Updates::new(&version),
                push_pending: AtomicBool::new(false), hit: Mutex::new((0.0, 0.0, 0.0, 0.0, false)), icon_cache: Mutex::new(HashMap::new()),
            });
            let _ = PULSE.set(pulse_app.clone());

            let downloads = dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads"));
            let _ = pulse_app.phone.set(PhoneBridge::new(
                Box::new(|| pulse().shelf().iter().filter_map(|f| f["path"].as_str().map(PathBuf::from)).collect()),
                downloads.join("Pulse"), notify_push.clone(),
                Box::new(|file| { let p = pulse(); p.add_to_shelf(&[file.to_string_lossy().into_owned()]); p.send("island:open", json!("tray")); })));

            create_window(&handle)?;
            pulse_app.place();

            // The rest waits for the terms, which may show a dialog (that has to wait off the main thread).
            std::thread::spawn(move || {
                let p = pulse();
                if !terms_accepted(&p.handle, &p.prefs) {
                    p.handle.exit(0);
                    return;
                }
                start_services(p, downloads);
            });
            Ok(())
        });
    builder.build(tauri::generate_context!()).expect("Pulse failed to start").run(|_app, e| match e {
        tauri::RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(), // closing windows never quits; the tray does
        tauri::RunEvent::Exit => {
            if let Some(p) = PULSE.get() {
                p.hub.stop();
                p.ask.cancel();
                if let Some(ph) = p.phone.get() { ph.stop(); }
                p.prefs.flush();
                p.history.flush();
            }
        }
        _ => {}
    });
}

fn start_services(p: &'static Arc<Pulse>, downloads: PathBuf) {
    if !smoke_test() {
        crate::platform::ensure_start_menu_shortcut(APP_ID);
    }
    // If Pulse was connected before but now lives somewhere else (a moved folder, macOS running a downloaded
    // app from a temporary location, or the Electron version of Pulse), its hook commands point at the old place:
    // rewrite them quietly.
    if !smoke_test() && p.claude.has_ours() && p.claude.status()["connected"] != true {
        let _ = p.claude.connect();
    }
    tauri::async_runtime::spawn(p.hub.clone().serve());

    let notify_push: Arc<dyn Fn() + Send + Sync> = Arc::new(|| pulse().push());
    p.media.start(Arc::new(|| {
        let p = pulse();
        let media = p.media.state.lock().unwrap().clone();
        p.lyrics.update(&media);
        p.push();
    }));
    {
        let enabled = p.prefs.get()["lyrics"] != false;
        if !enabled { p.lyrics.set_enabled(false, &json!({})); }
    }
    p.clips.start(notify_push.clone());
    // CPU / RAM go out on their own channel so the page isn't re-rendered every 2 seconds.
    p.sys.start(notify_push.clone(), Arc::new(|stats| pulse().send("stats", stats)));
    watch_downloads(downloads, Duration::from_millis(1500), Arc::new(|file| {
        let p = pulse();
        if p.prefs.get()["watchDownloads"] == false { return; }
        let f = file.to_string_lossy().into_owned();
        p.add_to_shelf(std::slice::from_ref(&f));
        p.send("download", json!(crate::util::base_name(&f)));
    }));
    std::thread::spawn(|| loop {
        let p = pulse();
        if p.updates.check() {
            p.push();
            let st = p.updates.state.lock().unwrap().clone();
            if st["available"] == true {
                let latest = st["latest"].as_str().unwrap_or("");
                p.show_notification(&format!("Pulse {latest} is available"), "Open Settings in the island to download it.");
                p.send("notice", json!({ "icon": "download", "text": format!("Pulse {latest} is available"), "tag": "Settings" }));
            }
        }
        std::thread::sleep(Duration::from_secs(6 * 60 * 60));
    });
    std::thread::spawn(|| loop {
        pulse().check_reminders();
        std::thread::sleep(Duration::from_secs(5));
    });

    {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
        let _ = p.handle.global_shortcut().on_shortcut(if IS_MAC { "Command+Alt+P" } else { "Control+Alt+P" }, |_, _, e| {
            if e.state() == ShortcutState::Pressed { pulse().send("island:toggle", Value::Null); }
        });
    }
    let h = p.handle.clone();
    let _ = p.handle.run_on_main_thread(move || {
        if let Err(e) = create_tray(&h) { eprintln!("tray: {e}"); }
        if let Some(w) = pulse().win() {
            let _ = w.show();
            crate::platform::setup_window(&w);
            let _ = w.set_ignore_cursor_events(true); // after show: Linux can't do this to a window not yet on screen
        }
    });
    track_cursor();
    p.push();

    if smoke_test() {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(12));
            let p = pulse();
            let window = p.win().and_then(|w| w.is_visible().ok()).unwrap_or(false);
            let report = json!({ "platform": platform(), "arch": std::env::consts::ARCH, "version": p.handle.package_info().version.to_string(),
                "hub": p.hub.listening(), "window": window, "media": *p.media.state.lock().unwrap(), "volume": *p.media.volume.lock().unwrap(),
                "wifi": *p.sys.state.lock().unwrap() });
            println!("PULSE_SMOKE {report}");
            p.handle.exit(if p.hub.listening() && window { 0 } else { 1 });
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn iso_date() {
        let s = super::chrono_now();
        assert_eq!(s.len(), 20);
        assert!(s.starts_with("20"));
        assert!(s.ends_with('Z'));
    }
}
