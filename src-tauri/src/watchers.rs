//! Downloads folder watcher, clipboard history and "Ask Pulse" (one-shot `claude -p` questions).
use crate::util::now_ms;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Notify = Arc<dyn Fn() + Send + Sync>;

// ---------------- downloads ----------------

/// Browsers write to a temporary name (.crdownload, .part…) first, so those are skipped.
pub fn is_partial(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["crdownload", "part", "partial", "tmp", "download", "opdownload", "!ut", "dtapart"].iter().any(|e| lower.ends_with(&format!(".{e}")))
        || name.starts_with("~$") || name.starts_with('.')
}

/// Reports files that appear in `dir` once they are really finished (their size stopped changing).
/// Checks the folder every `every`; a listing of one folder is cheap.
pub fn watch_downloads(dir: PathBuf, every: Duration, on_file: Arc<dyn Fn(PathBuf) + Send + Sync>) {
    std::thread::spawn(move || {
        let list = |d: &Path| -> HashSet<String> {
            std::fs::read_dir(d).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
        };
        let mut seen = list(&dir);
        let started = std::time::SystemTime::now() - Duration::from_secs(5);
        let mut pending: HashMap<String, u64> = HashMap::new(); // name -> last size
        loop {
            std::thread::sleep(every);
            for name in list(&dir) {
                if seen.contains(&name) || is_partial(&name) {
                    continue;
                }
                let path = dir.join(&name);
                let Ok(meta) = std::fs::metadata(&path) else { pending.remove(&name); continue };
                if !meta.is_file() || meta.modified().map(|m| m < started).unwrap_or(false) {
                    seen.insert(name);
                    continue;
                }
                let size = meta.len();
                match pending.get(&name) {
                    Some(&last) if last == size && size > 0 => {
                        pending.remove(&name);
                        seen.insert(name);
                        on_file(path);
                    }
                    _ => {
                        pending.insert(name, size);
                    }
                }
            }
            pending.retain(|n, _| dir.join(n).exists());
        }
    });
}

// ---------------- clipboard ----------------

/// Polls the clipboard and keeps the last few distinct text copies.
pub struct ClipboardHistory {
    pub items: Mutex<Vec<Value>>,
    last: Mutex<String>,
    limit: usize,
}

impl ClipboardHistory {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(ClipboardHistory { items: Mutex::new(vec![]), last: Mutex::new(String::new()), limit })
    }

    pub fn start(self: &Arc<Self>, notify: Notify) {
        let me = self.clone();
        std::thread::spawn(move || {
            let Ok(mut cb) = arboard::Clipboard::new() else { return };
            *me.last.lock().unwrap() = cb.get_text().unwrap_or_default();
            loop {
                std::thread::sleep(Duration::from_millis(800));
                let Ok(text) = cb.get_text() else { continue };
                if text.is_empty() || *me.last.lock().unwrap() == text {
                    continue;
                }
                *me.last.lock().unwrap() = text.clone();
                if text.chars().count() > 20000 {
                    continue;
                }
                me.push(text);
                notify();
            }
        });
    }

    fn push(&self, text: String) {
        let mut items = self.items.lock().unwrap();
        items.retain(|i| i["text"] != text.as_str());
        items.insert(0, json!({ "text": text, "at": now_ms() }));
        items.truncate(self.limit);
    }

    pub fn copy(&self, text: &str) -> Result<(), String> {
        *self.last.lock().unwrap() = text.to_string();
        arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).map_err(|e| e.to_string())
    }

    pub fn clear(&self) {
        self.items.lock().unwrap().clear();
    }
}

// ---------------- Ask Pulse ----------------

const ASK_TIMEOUT: Duration = Duration::from_secs(180);

/// One-shot questions answered by the user's own Claude Code CLI (`claude -p`), run in a private working
/// folder so the hub can ignore these sessions.
pub struct Ask {
    pub dir: PathBuf,
    child: Mutex<Option<Arc<Mutex<std::process::Child>>>>,
}

/// Apps opened from Finder or the Dock get a minimal PATH, not the one from your terminal,
/// so add the places Claude Code and Node usually live on a Mac.
fn ask_path() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = dirs::home_dir().unwrap_or_default().to_string_lossy().into_owned();
    let extra = [format!("{home}/.local/bin"), format!("{home}/.claude/local"), format!("{home}/.npm-global/bin"), format!("{home}/.volta/bin"),
        "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    Some(format!("{}:{}", extra.join(":"), std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into())))
}

impl Ask {
    pub fn new(dir: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        Arc::new(Ask { dir, child: Mutex::new(None) })
    }

    pub fn busy(&self) -> bool {
        self.child.lock().unwrap().is_some()
    }

    pub fn cancel(&self) {
        if let Some(c) = self.child.lock().unwrap().take() {
            let _ = c.lock().unwrap().kill();
        }
    }

    /// Blocking: call from a background thread.
    pub fn run(&self, prompt: &str) -> Result<String, String> {
        use std::io::{Read, Write};
        use std::process::Stdio;
        if self.busy() {
            return Err("Still answering the previous question.".into());
        }
        // through the shell, like a terminal would, so `claude` is found the same way (claude.cmd on Windows)
        let mut cmd = if cfg!(windows) {
            let mut c = crate::util::command("cmd");
            c.args(["/C", "claude -p --output-format json"]);
            c
        } else {
            let mut c = crate::util::command("/bin/sh");
            c.args(["-c", "claude -p --output-format json"]);
            c
        };
        if let Some(p) = ask_path() {
            cmd.env("PATH", p);
        }
        let mut child = cmd.current_dir(&self.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            .map_err(|e| format!("Could not start Claude Code: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
        }
        let mut stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let out_t = std::thread::spawn(move || { let mut s = String::new(); let _ = stdout.read_to_string(&mut s); s });
        let err_t = std::thread::spawn(move || { let mut s = String::new(); let _ = stderr.read_to_string(&mut s); s });
        let child = Arc::new(Mutex::new(child));
        *self.child.lock().unwrap() = Some(child.clone());
        let start = std::time::Instant::now();
        let code = loop {
            if let Some(status) = child.lock().unwrap().try_wait().ok().flatten() {
                break status.code();
            }
            if self.child.lock().unwrap().is_none() {
                return Err("Cancelled.".into());
            }
            if start.elapsed() > ASK_TIMEOUT {
                let _ = child.lock().unwrap().kill();
                *self.child.lock().unwrap() = None;
                return Err("Claude took too long to answer.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        *self.child.lock().unwrap() = None;
        let out = out_t.join().unwrap_or_default();
        let err = err_t.join().unwrap_or_default();
        let parsed: Option<Value> = serde_json::from_str(&out).ok();
        if let Some(p) = &parsed {
            if let (Some(r), false) = (p["result"].as_str(), p["is_error"].as_bool().unwrap_or(false)) {
                if !r.is_empty() {
                    return Ok(r.trim().to_string());
                }
            }
        }
        let lower = err.to_lowercase();
        if lower.contains("not recognized") || lower.contains("not found") {
            return Err("Claude Code CLI was not found on PATH.".into());
        }
        let msg = parsed.as_ref().and_then(|p| p["result"].as_str().map(String::from)).filter(|s| !s.is_empty())
            .or_else(|| (!err.trim().is_empty()).then(|| err.clone()))
            .unwrap_or_else(|| format!("Claude exited with code {}", code.unwrap_or(-1)));
        Err(msg.trim().chars().take(300).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_names() {
        for n in ["a.crdownload", "b.part", "~$doc.docx", "c.tmp", ".hidden"] {
            assert!(is_partial(n), "{n}");
        }
        assert!(!is_partial("slides.pptx"));
    }

    #[test]
    fn downloads_reports_finished_files_once() {
        let dir = std::env::temp_dir().join(format!("pulse-dl-{}", crate::store::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.txt"), "already here").unwrap();
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        watch_downloads(dir.clone(), Duration::from_millis(60), Arc::new(move |p| g.lock().unwrap().push(p)));
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(dir.join("report.pdf.crdownload"), "partial").unwrap();
        std::fs::write(dir.join("report.pdf"), "done").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let names: Vec<String> = got.lock().unwrap().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["report.pdf"]);
    }
}
