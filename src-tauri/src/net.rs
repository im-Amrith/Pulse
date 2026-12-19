//! Lyrics (LRCLIB), the update check (GitHub releases) and HTTP fetching shared by them.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Notify = Arc<dyn Fn() + Send + Sync>;

fn agent(timeout_s: u64) -> ureq::Agent {
    // the operating system's own TLS and certificates (SChannel on Windows, Security.framework on a Mac)
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(timeout_s))).tls_config(tls).build().into()
}

pub fn get_json(url: &str, headers: &[(&str, &str)], timeout_s: u64) -> Option<Value> {
    let mut req = agent(timeout_s).get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    serde_json::from_str(&req.call().ok()?.body_mut().read_to_string().ok()?).ok()
}

/// Fetches an image and returns it as a data: URL (so the page's strict content policy still applies).
pub fn get_data_url(url: &str, max_bytes: u64) -> Option<String> {
    use base64::Engine;
    let mut res = agent(6).get(url).call().ok()?;
    let mime = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("image/jpeg").to_string();
    let bytes = res.body_mut().with_config().limit(max_bytes).read_to_vec().ok()?;
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

// ---------------- lyrics ----------------

/// "[01:02.34] text" -> [{ t: 62.34, text }]
pub fn parse_lrc(lrc: &str) -> Vec<Value> {
    let stamp = regex::Regex::new(r"\[(\d+):(\d+(?:\.\d+)?)\]").unwrap();
    let tag = regex::Regex::new(r"\[[^\]]*\]").unwrap();
    let mut out: Vec<(f64, String)> = vec![];
    for raw in lrc.lines() {
        let text = tag.replace_all(raw, "").trim().to_string();
        for c in stamp.captures_iter(raw) {
            let t = c[1].parse::<f64>().unwrap_or(0.0) * 60.0 + c[2].parse::<f64>().unwrap_or(0.0);
            out.push((t, text.clone()));
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    out.into_iter().map(|(t, text)| json!({ "t": (t * 1000.0).round() / 1000.0, "text": text })).collect()
}

/// Player titles often carry extras that lyric databases don't: "Song - Remastered 2011", "Song (feat. X)".
pub fn clean_title(t: &str) -> String {
    let a = regex::Regex::new(r"(?i)\s+-\s+(.*remaster.*|.*version.*|live.*|mono|stereo)$").unwrap().replace(t, "");
    regex::Regex::new(r"(?i)\s*[(\[](feat\.?|ft\.?|with)\s[^)\]]*[)\]]").unwrap().replace(&a, "").trim().to_string()
}
pub fn clean_artist(a: &str) -> String {
    regex::Regex::new(r"(?i),|;| & | feat\.? ").unwrap().split(a).next().unwrap_or("").trim().to_string()
}

const LRCLIB: &str = "https://lrclib.net/api";
const UA: &str = "Pulse island (personal desktop app)";

/// Time-synced lyrics for the song that's playing, looked up on LRCLIB (https://lrclib.net), a free public
/// lyrics database. Only the track name, artist and length are sent. Results are cached per song.
pub struct Lyrics {
    inner: Mutex<LyricsState>,
    notify: Notify,
}

#[derive(Default)]
struct LyricsState {
    cache: HashMap<String, Option<Vec<Value>>>,
    key: String,
    current: Option<(String, Vec<Value>)>,
    pub enabled: bool,
}

impl Lyrics {
    pub fn new(notify: Notify) -> Arc<Self> {
        Arc::new(Lyrics { inner: Mutex::new(LyricsState { enabled: true, ..Default::default() }), notify })
    }

    pub fn current(&self) -> Value {
        match &self.inner.lock().unwrap().current {
            Some((key, lines)) => json!({ "key": key, "lines": lines }),
            None => Value::Null,
        }
    }

    pub fn set_enabled(self: &Arc<Self>, on: bool, media: &Value) {
        {
            let mut st = self.inner.lock().unwrap();
            st.enabled = on;
            st.key.clear();
        }
        self.update(media);
    }

    /// Called whenever the media state changes; looks up lyrics when the song changes.
    pub fn update(self: &Arc<Self>, media: &Value) {
        let title = media["title"].as_str().unwrap_or("").to_string();
        let artist = media["artist"].as_str().unwrap_or("").to_string();
        let active = media["active"].as_bool().unwrap_or(false);
        let key = format!("{artist}\u{0}{title}");
        {
            let mut st = self.inner.lock().unwrap();
            if !st.enabled || !active || title.is_empty() || artist.is_empty() {
                st.key.clear();
                drop(st);
                self.set("", None);
                return;
            }
            if st.key == key {
                return;
            }
            st.key = key.clone();
            if let Some(hit) = st.cache.get(&key).cloned() {
                drop(st);
                self.set(&key, hit);
                return;
            }
        }
        self.set(&key, None);
        let duration = media["duration"].as_f64().unwrap_or(0.0);
        let me = self.clone();
        std::thread::spawn(move || {
            let lines = lookup(&clean_title(&title), &clean_artist(&artist), duration);
            let still = {
                let mut st = me.inner.lock().unwrap();
                st.cache.insert(key.clone(), lines.clone());
                if st.cache.len() > 200 {
                    if let Some(k) = st.cache.keys().next().cloned() { st.cache.remove(&k); }
                }
                st.key == key
            };
            if still {
                me.set(&key, lines);
            }
        });
    }

    fn set(&self, key: &str, lines: Option<Vec<Value>>) {
        let next = lines.filter(|l| !l.is_empty()).map(|l| (key.to_string(), l));
        let changed = {
            let mut st = self.inner.lock().unwrap();
            let same = next.as_ref().map(|n| &n.0) == st.current.as_ref().map(|c| &c.0);
            if same { false } else { st.current = next; true }
        };
        if changed {
            (self.notify)();
        }
    }
}

fn lookup(title: &str, artist: &str, duration: f64) -> Option<Vec<Value>> {
    let q = url::form_urlencoded::Serializer::new(String::new()).append_pair("track_name", title).append_pair("artist_name", artist).finish();
    let headers = [("User-Agent", UA)];
    if duration > 0.0 {
        if let Some(exact) = get_json(&format!("{LRCLIB}/get?{q}&duration={}", duration.round() as i64), &headers, 7) {
            if let Some(lrc) = exact["syncedLyrics"].as_str() {
                return Some(parse_lrc(lrc));
            }
        }
    }
    let found = get_json(&format!("{LRCLIB}/search?{q}"), &headers, 7)?;
    let mut synced: Vec<&Value> = found.as_array()?.iter().filter(|x| x["syncedLyrics"].is_string()).collect();
    synced.sort_by(|a, b| {
        let d = |x: &Value| (x["duration"].as_f64().unwrap_or(0.0) - duration).abs();
        d(a).partial_cmp(&d(b)).unwrap()
    });
    synced.first().map(|x| parse_lrc(x["syncedLyrics"].as_str().unwrap()))
}

// ---------------- updates ----------------

pub const RELEASES_REPO: &str = "im-Amrith/Pulse-releases";

/// "0.2.0" > "0.1.9"; ignores a leading "v" and anything after a hyphen (pre-release tags count as older)
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        let v = v.trim_start_matches(['v', 'V']);
        v.split('-').next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parse(latest), parse(current));
    for i in 0..3 {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Checks the public Pulse-releases repo for a newer version (a version number only; nothing about you is sent).
pub struct Updates {
    pub state: Mutex<Value>,
}

impl Updates {
    pub fn new(current: &str) -> Arc<Self> {
        Arc::new(Updates { state: Mutex::new(json!({ "current": current, "latest": null,
            "url": format!("https://github.com/{RELEASES_REPO}/releases/latest"), "available": false, "checkedAt": 0 })) })
    }

    /// Returns true when the check found a version.
    pub fn check(&self) -> bool {
        let Some(j) = get_json(&format!("https://api.github.com/repos/{RELEASES_REPO}/releases/latest"),
            &[("Accept", "application/vnd.github+json"), ("User-Agent", "Pulse")], 8) else { return false };
        let latest = j["tag_name"].as_str().unwrap_or("").trim_start_matches(['v', 'V']).to_string();
        if latest.is_empty() {
            return false;
        }
        let mut st = self.state.lock().unwrap();
        let current = st["current"].as_str().unwrap_or("").to_string();
        st["available"] = json!(is_newer(&latest, &current));
        st["latest"] = json!(latest);
        if let Some(u) = j["html_url"].as_str() { st["url"] = json!(u); }
        st["checkedAt"] = json!(crate::util::now_ms());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing_and_title_cleanup() {
        let lines = parse_lrc("[ar:The Quiet Hours]\n[00:12.50]First line\n[00:05.00][01:00.00]Paper lanterns\nno stamp");
        assert_eq!(lines, vec![json!({ "t": 5.0, "text": "Paper lanterns" }), json!({ "t": 12.5, "text": "First line" }), json!({ "t": 60.0, "text": "Paper lanterns" })]);
        assert_eq!(clean_title("Paper Lanterns - Remastered 2011"), "Paper Lanterns");
        assert_eq!(clean_title("Paper Lanterns (feat. Someone)"), "Paper Lanterns");
        assert_eq!(clean_title("Paper Lanterns"), "Paper Lanterns");
        assert_eq!(clean_artist("The Quiet Hours, Someone"), "The Quiet Hours");
        assert_eq!(clean_artist("The Quiet Hours & Friends"), "The Quiet Hours");
    }

    /// Talks to GitHub for real: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn live_https() {
        let j = get_json("https://api.github.com/repos/im-Amrith/Pulse", &[("User-Agent", "Pulse")], 8).expect("reached GitHub over HTTPS");
        assert_eq!(j["name"], "Pulse");
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("0.3.0", "0.2.2"));
        assert!(is_newer("v0.2.10", "0.2.9"));
        assert!(!is_newer("0.2.2", "0.2.2"));
        assert!(!is_newer("0.3.0-beta", "0.3.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
    }
}
