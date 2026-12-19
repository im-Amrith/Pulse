//! System status: Wi-Fi (every 15 s) and CPU / RAM use (every 2 s).
use crate::util::{command, run_output};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Windows: `netsh wlan show interfaces`.
pub fn parse_wlan(out: &str) -> Value {
    let field = |name: &str| -> String {
        Regex::new(&format!(r"(?mi)^\s*{name}\s*:\s*(.+)$")).unwrap().captures(out).map(|c| c[1].trim().to_string()).unwrap_or_default()
    };
    let state = field("State").to_lowercase();
    if state.is_empty() {
        return json!({ "wifi": "none" });
    }
    let signal: Option<i64> = field("Signal").trim_end_matches('%').trim().parse().ok();
    json!({ "wifi": if state == "connected" { "on" } else { "off" }, "ssid": field("SSID"), "signal": signal })
}

/// macOS: the Wi-Fi device ("Hardware Port: Wi-Fi" → "Device: en0") in `networksetup -listallhardwareports`.
pub fn mac_wifi_device(out: &str) -> Option<String> {
    Regex::new(r"(?i)Hardware Port:\s*(?:Wi-Fi|AirPort)\s*\r?\nDevice:\s*(\S+)").unwrap().captures(out).map(|c| c[1].to_string())
}

/// macOS: `networksetup -getairportpower <dev>` and `-getairportnetwork <dev>`. Newer macOS may hide the
/// network name without location permission; then we still know Wi-Fi is on.
pub fn parse_mac_wifi(power: &str, network: &str) -> Value {
    if !Regex::new(r"(?i):\s*On\b").unwrap().is_match(power) {
        let off = Regex::new(r"(?i):\s*Off\b").unwrap().is_match(power);
        return json!({ "wifi": if off { "off" } else { "none" } });
    }
    let ssid = Regex::new(r"(?i)Current Wi-Fi Network:\s*(.+)").unwrap().captures(network).map(|c| c[1].trim().to_string()).unwrap_or_default();
    json!({ "wifi": "on", "ssid": ssid, "signal": null })
}

/// macOS: free memory only counts completely unused pages, and macOS fills spare memory with file cache,
/// so it reads ~99% almost always. Activity Monitor's "Memory Used" is app memory + wired + compressed;
/// we take the same from `vm_stat` (app memory = anonymous pages minus purgeable ones).
pub fn parse_vm_stat(out: &str, total: u64) -> Option<u8> {
    let page: u64 = Regex::new(r"page size of (\d+) bytes").unwrap().captures(out).and_then(|c| c[1].parse().ok()).unwrap_or(4096);
    let n = |name: &str| -> Option<u64> {
        Regex::new(&format!(r"(?mi)^{name}:\s+(\d+)")).unwrap().captures(out).and_then(|c| c[1].parse().ok())
    };
    let wired = n("Pages wired down")?;
    if total == 0 {
        return None;
    }
    let app = match n("Anonymous pages") {
        Some(anon) => anon.saturating_sub(n("Pages purgeable").unwrap_or(0)),
        None => n("Pages active").unwrap_or(0),
    };
    let used = (app + wired + n("Pages occupied by compressor").unwrap_or(0)) * page;
    Some(((used as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u8)
}

pub struct SystemStatus {
    pub state: Mutex<Value>,
}

impl SystemStatus {
    pub fn new() -> Arc<Self> {
        Arc::new(SystemStatus { state: Mutex::new(json!({ "wifi": "none" })) })
    }

    /// `on_change` fires when Wi-Fi changes; `on_stats` gets { cpu, ram } every 2 seconds.
    pub fn start(self: &Arc<Self>, on_change: Notify, on_stats: Arc<dyn Fn(Value) + Send + Sync>) {
        std::thread::spawn(move || {
            use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
            let mut sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_cpu_usage()).with_memory(MemoryRefreshKind::nothing().with_ram()));
            let mut tick = 0u64;
            let mut mac_ram: Option<u8> = None;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                if cfg!(target_os = "macos") && tick % 3 == 0 {
                    // every 6 s is plenty for a percentage
                    if let Some(out) = run_output(command("/usr/bin/vm_stat"), 3000) {
                        mac_ram = parse_vm_stat(&out, sys.total_memory());
                    }
                }
                tick += 1;
                let total = sys.total_memory().max(1);
                let ram = mac_ram.unwrap_or_else(|| ((sys.used_memory() as f64 / total as f64) * 100.0).round() as u8);
                let cpu = sys.global_cpu_usage().round().clamp(0.0, 100.0) as u8;
                on_stats(json!({ "cpu": cpu, "ram": ram }));
            }
        });

        let me = self.clone();
        std::thread::spawn(move || {
            let mut dev: Option<String> = None;
            loop {
                let next = read_wifi(&mut dev);
                if let Some(next) = next {
                    let changed = {
                        let mut st = me.state.lock().unwrap();
                        let c = *st != next;
                        *st = next;
                        c
                    };
                    if changed {
                        on_change();
                    }
                } else {
                    return; // this system has no way to read Wi-Fi
                }
                std::thread::sleep(Duration::from_secs(15));
            }
        });
    }
}

#[allow(unused_variables)]
fn read_wifi(dev: &mut Option<String>) -> Option<Value> {
    #[cfg(windows)]
    {
        let mut c = command("netsh");
        c.args(["wlan", "show", "interfaces"]);
        return Some(run_output(c, 4000).map(|o| parse_wlan(&o)).unwrap_or(json!({ "wifi": "none" })));
    }
    #[cfg(target_os = "macos")]
    {
        let ns = |args: &[&str]| {
            let mut c = command("/usr/sbin/networksetup");
            c.args(args);
            run_output(c, 4000).unwrap_or_default()
        };
        if dev.is_none() {
            *dev = mac_wifi_device(&ns(&["-listallhardwareports"]));
        }
        let Some(d) = dev.clone() else { return Some(json!({ "wifi": "none" })) };
        return Some(parse_mac_wifi(&ns(&["-getairportpower", &d]), &ns(&["-getairportnetwork", &d])));
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netsh_output() {
        let out = "    Name                   : Wi-Fi\n    State                  : connected\n    SSID                   : Studio 5G\n    BSSID                  : aa:bb\n    Signal                 : 87%\n";
        assert_eq!(parse_wlan(out), json!({ "wifi": "on", "ssid": "Studio 5G", "signal": 87 }));
        assert_eq!(parse_wlan("    State : disconnected\n")["wifi"], "off");
        assert_eq!(parse_wlan("There is no wireless interface on the system."), json!({ "wifi": "none" }));
    }

    #[test]
    fn mac_wifi() {
        let ports = "Hardware Port: Ethernet\nDevice: en1\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: x\n";
        assert_eq!(mac_wifi_device(ports).as_deref(), Some("en0"));
        assert_eq!(mac_wifi_device("Hardware Port: Thunderbolt Bridge\nDevice: bridge0\n"), None);
        assert_eq!(parse_mac_wifi("Wi-Fi Power (en0): On", "Current Wi-Fi Network: Studio 5G"), json!({ "wifi": "on", "ssid": "Studio 5G", "signal": null }));
        assert_eq!(parse_mac_wifi("Wi-Fi Power (en0): On", "You are not associated with an AirPort network.")["ssid"], "");
        assert_eq!(parse_mac_wifi("Wi-Fi Power (en0): Off", ""), json!({ "wifi": "off" }));
    }

    #[test]
    fn mac_ram_counts_app_wired_and_compressed_memory() {
        let out = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               3000.\nPages active:                           200000.\nPages wired down:                       100000.\nPages purgeable:                         20000.\nPages occupied by compressor:            50000.\nAnonymous pages:                        220000.\n";
        let total = 16u64 * 1024 * 1024 * 1024; // 16 GB = 1,048,576 pages of 16 KB
        // (200000 app + 100000 wired + 50000 compressed) / 1048576 = 33.4%
        assert_eq!(parse_vm_stat(out, total), Some(33));
        assert_eq!(parse_vm_stat("nothing", total), None);
    }
}
