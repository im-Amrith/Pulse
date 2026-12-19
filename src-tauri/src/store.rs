//! Tiny atomic JSON file store under Pulse's data folder (prefs, history, hook token).
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A JSON value kept in memory and written to disk shortly after each change
/// (through a temporary file and a rename, so a crash never leaves half a file).
#[derive(Clone)]
pub struct JsonFile {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    file: PathBuf,
    value: Value,
    generation: u64,
}

impl JsonFile {
    pub fn open(file: PathBuf, fallback: Value) -> Self {
        let value = fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(fallback);
        JsonFile { inner: Arc::new(Mutex::new(Inner { file, value, generation: 0 })) }
    }

    pub fn get(&self) -> Value {
        self.inner.lock().unwrap().value.clone()
    }

    /// Replace the value; it is written to disk 250 ms later unless another change comes first.
    pub fn set(&self, next: Value) {
        let gen = {
            let mut i = self.inner.lock().unwrap();
            i.value = next;
            i.generation += 1;
            i.generation
        };
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            if me.inner.lock().unwrap().generation == gen {
                me.flush();
            }
        });
    }

    /// Merge the keys of `patch` (an object) into the stored object.
    pub fn merge(&self, patch: &Value) -> Value {
        let mut v = self.get();
        if let (Some(obj), Some(p)) = (v.as_object_mut(), patch.as_object()) {
            for (k, val) in p {
                obj.insert(k.clone(), val.clone());
            }
        }
        self.set(v.clone());
        v
    }

    pub fn flush(&self) {
        let i = self.inner.lock().unwrap();
        let _ = write_atomic(&i.file, &serde_json::to_string_pretty(&i.value).unwrap_or_default());
    }
}

pub fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension(format!(
        "{}tmp",
        file.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
    ));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file)
}

/// The secret that hook requests must carry: 48 lowercase hex characters, created once and readable only by you.
pub fn load_token(dir: &Path) -> String {
    let file = dir.join("hook-token");
    if let Ok(t) = fs::read_to_string(&file) {
        let t = t.trim();
        if t.len() == 48 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return t.to_string();
        }
    }
    let token = random_hex(24);
    let _ = fs::create_dir_all(dir);
    let _ = write_private(&file, &token);
    token
}

#[cfg(unix)]
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file)?;
    f.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    // On Windows the user profile folder is already private to its owner.
    fs::write(file, text)
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("system random number generator");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// The last `limit` finished Claude Code turns, newest first.
#[derive(Clone)]
pub struct History {
    file: JsonFile,
    limit: usize,
}

impl History {
    pub fn open(dir: &Path, limit: usize) -> Self {
        let file = JsonFile::open(dir.join("history.json"), Value::Array(vec![]));
        if !file.get().is_array() {
            file.set(Value::Array(vec![]));
        }
        History { file, limit }
    }
    pub fn list(&self) -> Value {
        self.file.get()
    }
    pub fn add(&self, entry: Value) {
        let mut list = match self.file.get() {
            Value::Array(a) => a,
            _ => vec![],
        };
        list.insert(0, entry);
        list.truncate(self.limit);
        self.file.set(Value::Array(list));
    }
    pub fn clear(&self) {
        self.file.set(Value::Array(vec![]));
    }
    pub fn flush(&self) {
        self.file.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pulse-test-{name}-{}", random_hex(4)));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn json_file_flush_persists_through_rename() {
        let d = tmp("json");
        let f = JsonFile::open(d.join("prefs.json"), json!({"a": 1}));
        assert_eq!(f.get(), json!({"a": 1}));
        f.merge(&json!({"b": 2}));
        f.flush();
        let back: Value = serde_json::from_str(&fs::read_to_string(d.join("prefs.json")).unwrap()).unwrap();
        assert_eq!(back, json!({"a": 1, "b": 2}));
        assert!(!d.join("prefs.json.tmp").exists());
        let again = JsonFile::open(d.join("prefs.json"), json!({}));
        assert_eq!(again.get()["b"], 2);
    }

    #[test]
    fn token_is_created_once_and_reused() {
        let d = tmp("token");
        let t = load_token(&d);
        assert_eq!(t.len(), 48);
        assert!(t.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(load_token(&d), t);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(d.join("hook-token")).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn history_is_newest_first_bounded_and_clearable() {
        let d = tmp("history");
        let h = History::open(&d, 3);
        for i in 0..5 {
            h.add(json!({ "n": i }));
        }
        assert_eq!(h.list(), json!([{"n": 4}, {"n": 3}, {"n": 2}]));
        h.flush();
        assert_eq!(History::open(&d, 3).list().as_array().unwrap().len(), 3);
        h.clear();
        assert_eq!(h.list(), json!([]));
    }
}
