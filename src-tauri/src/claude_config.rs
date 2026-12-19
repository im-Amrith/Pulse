//! Connects / disconnects Pulse in ~/.claude/settings.json.
//! Only entries Pulse wrote are ever touched; a backup is kept next to the file.
use crate::hub::{PORT, ROUTE_HOOK};
use crate::store::write_atomic;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;

pub const EVENTS: [&str; 10] = ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure",
    "PermissionRequest", "Notification", "Stop", "StopFailure", "SessionEnd"];

pub fn hook_url() -> String {
    format!("http://127.0.0.1:{PORT}{ROUTE_HOOK}")
}

pub struct ClaudeConfig {
    token: String,
    settings_file: PathBuf,
    status_command: String,
    reply_command: String,
}

// Pulse 0.2 (Electron) ran Node scripts; Pulse 0.3 runs its own executable with a flag. Both count as ours,
// so connecting again cleanly replaces the old entries.
fn is_our_hook(h: &Value) -> bool {
    h.get("url").and_then(Value::as_str).map(|u| u.starts_with(&hook_url())).unwrap_or(false)
        || h.get("command").and_then(Value::as_str).map(|c| c.contains("pulse-reply.js") || c.contains("--pulse-reply")).unwrap_or(false)
}
fn is_our_status(l: &Value) -> bool {
    l.get("command").and_then(Value::as_str).map(|c| c.contains("pulse-status.js") || c.contains("--pulse-status")).unwrap_or(false)
}

impl ClaudeConfig {
    /// `exe` is the Pulse executable that Claude Code runs for the status line and the reply hook.
    pub fn new(token: &str, exe: &str, settings_file: PathBuf) -> Self {
        ClaudeConfig {
            token: token.into(),
            settings_file,
            status_command: format!("\"{exe}\" --pulse-status {token}"),
            reply_command: format!("\"{exe}\" --pulse-reply {token}"),
        }
    }

    pub fn default_settings_file() -> PathBuf {
        dirs::home_dir().unwrap_or_default().join(".claude").join("settings.json")
    }

    fn read(&self) -> Result<Value, String> {
        match fs::read_to_string(&self.settings_file) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(v @ Value::Object(_)) => Ok(v),
                _ => Err(format!("{} is not valid JSON; nothing was changed.", self.settings_file.display())),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, settings: &Value) -> Result<(), String> {
        if self.settings_file.exists() {
            let mut backup = self.settings_file.clone().into_os_string();
            backup.push(".pulse-backup");
            fs::copy(&self.settings_file, PathBuf::from(backup)).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())? + "\n";
        write_atomic(&self.settings_file, &text).map_err(|e| e.to_string())
    }

    fn strip(settings: &mut Value) {
        if let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) {
            let events: Vec<String> = hooks.keys().cloned().collect();
            for ev in events {
                let groups: Vec<Value> = hooks[&ev].as_array().cloned().unwrap_or_default().into_iter().filter_map(|mut g| {
                    let kept: Vec<Value> = g.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default().into_iter().filter(|h| !is_our_hook(h)).collect();
                    if kept.is_empty() { return None; }
                    g["hooks"] = Value::Array(kept);
                    Some(g)
                }).collect();
                if groups.is_empty() { hooks.remove(&ev); } else { hooks.insert(ev, Value::Array(groups)); }
            }
            if hooks.is_empty() {
                settings.as_object_mut().unwrap().remove("hooks");
            }
        }
        if settings.get("statusLine").map(is_our_status).unwrap_or(false) {
            settings.as_object_mut().unwrap().remove("statusLine");
        }
    }

    fn ours_for(settings: &Value, ev: &str) -> Vec<Value> {
        settings.pointer(&format!("/hooks/{ev}")).and_then(Value::as_array).cloned().unwrap_or_default().iter()
            .flat_map(|g| g.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default())
            .filter(is_our_hook).collect()
    }

    pub fn status(&self) -> Value {
        let settings = match self.read() {
            Ok(s) => s,
            Err(e) => return json!({ "connected": false, "error": e }),
        };
        let url = hook_url();
        let ours: Vec<Value> = EVENTS.iter().flat_map(|ev| Self::ours_for(&settings, ev)).collect();
        // connected = every event reports to us with the right token, and the reply hook and our status line
        // point at *this* copy of Pulse (they go stale when the app is moved)
        let status_line = settings.get("statusLine");
        let hooks_ok = EVENTS.iter().all(|ev| Self::ours_for(&settings, ev).iter().any(|h| h["url"] == url.as_str()))
            && ours.iter().filter(|h| h.get("url").is_some()).all(|h| h.pointer("/headers/X-Pulse-Token").and_then(Value::as_str) == Some(&self.token))
            && Self::ours_for(&settings, "Stop").iter().any(|h| h["command"] == self.reply_command.as_str())
            && ours.iter().filter(|h| h.get("command").is_some()).all(|h| h["command"] == self.reply_command.as_str())
            && status_line.map(|l| !is_our_status(l) || l["command"] == self.status_command.as_str()).unwrap_or(true);
        let line = match status_line {
            None | Some(Value::Null) => "none",
            Some(l) if is_our_status(l) => "pulse",
            _ => "custom",
        };
        json!({ "connected": hooks_ok, "statusLine": line, "settingsFile": self.settings_file.to_string_lossy() })
    }

    pub fn connect(&self) -> Result<Value, String> {
        let mut settings = self.read()?;
        Self::strip(&mut settings);
        let obj = settings.as_object_mut().unwrap();
        let hooks = obj.entry("hooks").or_insert_with(|| Value::Object(Map::new())).as_object_mut().unwrap();
        for ev in EVENTS {
            let timeout = if ev == "PermissionRequest" { 310 } else { 3 };
            let list = hooks.entry(ev).or_insert_with(|| json!([]));
            list.as_array_mut().unwrap().push(json!({ "hooks": [{ "type": "http", "url": hook_url(), "timeout": timeout, "headers": { "X-Pulse-Token": self.token } }] }));
        }
        // Background Stop hook: lets you type a follow-up in the island; exit code 2 wakes Claude with it.
        hooks["Stop"].as_array_mut().unwrap().push(json!({ "hooks": [{ "type": "command", "command": self.reply_command, "asyncRewake": true, "timeout": 1810 }] }));
        // Never replace a status line you made yourself.
        if obj.get("statusLine").map(Value::is_null).unwrap_or(true) {
            obj.insert("statusLine".into(), json!({ "type": "command", "command": self.status_command, "padding": 0 }));
        }
        self.write(&settings)?;
        Ok(self.status())
    }

    pub fn disconnect(&self) -> Result<Value, String> {
        let mut settings = self.read()?;
        Self::strip(&mut settings);
        self.write(&settings)?;
        Ok(self.status())
    }

    /// The model Claude Code starts with ("model" in settings.json); "" means Claude Code's own default.
    pub fn get_model(&self) -> String {
        self.read().ok().and_then(|s| s.get("model").and_then(Value::as_str).map(String::from)).unwrap_or_default()
    }

    pub fn set_model(&self, model: &str) -> Result<(), String> {
        if !["", "opus", "sonnet", "haiku", "opusplan"].contains(&model) {
            return Err("Unknown model.".into());
        }
        let mut settings = self.read()?;
        let obj = settings.as_object_mut().unwrap();
        if model.is_empty() { obj.remove("model"); } else { obj.insert("model".into(), json!(model)); }
        self.write(&settings)
    }

    /// Any Pulse entries at all (even ones pointing at an old location or written by Pulse 0.2)?
    pub fn has_ours(&self) -> bool {
        let Ok(s) = self.read() else { return false };
        s.get("statusLine").map(is_our_status).unwrap_or(false)
            || s.get("hooks").and_then(Value::as_object).map(|h| h.keys().any(|ev| !Self::ours_for(&s, ev).is_empty())).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "abababababababababababababababababababababababab";

    fn tmp_settings(initial: Option<Value>) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pulse-cfg-{}", crate::store::random_hex(4)));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        if let Some(v) = initial { fs::write(&f, v.to_string()).unwrap(); }
        f
    }

    #[test]
    fn connect_and_disconnect_keep_the_users_own_hooks_and_status_line() {
        let mine = json!({ "type": "command", "command": "my-linter" });
        let f = tmp_settings(Some(json!({ "model": "opus", "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [mine] }] },
            "statusLine": { "type": "command", "command": "my-status" } })));
        let c = ClaudeConfig::new(TOKEN, "/Apps/Pulse.app/Contents/MacOS/pulse", f.clone());
        assert_eq!(c.status()["connected"], false);
        let st = c.connect().unwrap();
        assert_eq!(st["connected"], true);
        assert_eq!(st["statusLine"], "custom");
        let s: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        for ev in EVENTS { assert!(!ClaudeConfig::ours_for(&s, ev).is_empty(), "{ev}"); }
        assert_eq!(s["hooks"]["PreToolUse"][0]["hooks"][0], mine);
        assert_eq!(s["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 310);
        assert_eq!(s["statusLine"]["command"], "my-status");
        let stop = ClaudeConfig::ours_for(&s, "Stop");
        assert!(stop.iter().any(|h| h["command"] == "\"/Apps/Pulse.app/Contents/MacOS/pulse\" --pulse-reply abababababababababababababababababababababababab" && h["asyncRewake"] == true));
        assert!(f.with_file_name("settings.json.pulse-backup").exists());

        // connecting twice doesn't duplicate anything
        c.connect().unwrap();
        let s: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(ClaudeConfig::ours_for(&s, "Stop").len(), 2);

        let st = c.disconnect().unwrap();
        assert_eq!(st["connected"], false);
        let s: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(s, json!({ "model": "opus", "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [mine] }] },
            "statusLine": { "type": "command", "command": "my-status" } }));
    }

    #[test]
    fn adds_its_status_line_when_there_is_none_and_notices_old_locations() {
        let f = tmp_settings(None);
        let old = ClaudeConfig::new(TOKEN, "/old/place/pulse", f.clone());
        old.connect().unwrap();
        assert_eq!(old.status()["statusLine"], "pulse");
        let moved = ClaudeConfig::new(TOKEN, "/new/place/pulse", f.clone());
        assert!(moved.has_ours());
        assert_eq!(moved.status()["connected"], false, "commands point at the old copy");
        moved.connect().unwrap();
        assert_eq!(moved.status()["connected"], true);
    }

    #[test]
    fn replaces_entries_written_by_the_electron_version() {
        let f = tmp_settings(Some(json!({
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "ELECTRON_RUN_AS_NODE=1 \"C:\\Pulse\\Pulse.exe\" \"C:\\Pulse\\resources\\app\\src\\bin\\pulse-reply.js\" x", "asyncRewake": true }] }] },
            "statusLine": { "type": "command", "command": "node \"/x/src/bin/pulse-status.js\" x" } })));
        let c = ClaudeConfig::new(TOKEN, "C:\\Pulse\\pulse.exe", f.clone());
        assert!(c.has_ours());
        c.connect().unwrap();
        let s: Value = serde_json::from_str(&fs::read_to_string(&f).unwrap()).unwrap();
        assert!(!s.to_string().contains("pulse-reply.js"));
        assert!(s["statusLine"]["command"].as_str().unwrap().contains("--pulse-status"));
        assert_eq!(c.status()["connected"], true);
    }

    #[test]
    fn invalid_json_is_left_alone_and_models_are_checked() {
        let f = tmp_settings(None);
        fs::write(&f, "{ nope").unwrap();
        let c = ClaudeConfig::new(TOKEN, "pulse", f.clone());
        assert!(c.connect().is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "{ nope");
        fs::write(&f, "{}").unwrap();
        c.set_model("sonnet").unwrap();
        assert_eq!(c.get_model(), "sonnet");
        assert!(c.set_model("gpt").is_err());
        c.set_model("").unwrap();
        assert_eq!(c.get_model(), "");
    }
}
