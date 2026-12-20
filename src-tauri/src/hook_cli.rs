//! The two small jobs Claude Code runs Pulse's executable for, without opening any window:
//!
//!   pulse --pulse-status <token>   status line: prints a compact line and forwards plan usage + context fill
//!   pulse --pulse-reply <token>    background (asyncRewake) Stop hook: waits for a reply typed in the island;
//!                                  exit 2 + stderr wakes Claude with that reply, exit 0 means nothing to send
use crate::hub::{PORT, ROUTE_STATUS, ROUTE_WAIT};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Returns Some(exit code) when the arguments asked for a hook job.
pub fn run(args: &[String]) -> Option<i32> {
    let flag = args.get(1)?.as_str();
    let token = args.get(2).cloned().unwrap_or_default();
    match flag {
        "--pulse-status" => Some(status(&token)),
        "--pulse-reply" => Some(reply(&token)),
        _ => None,
    }
}

fn stdin_json() -> Value {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    serde_json::from_str(&raw).unwrap_or(json!({}))
}

/// POSTs JSON to the island and returns the response body.
fn post(path: &str, token: &str, body: &Value, timeout: Option<Duration>) -> Option<String> {
    let body = body.to_string();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], PORT));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).ok()?;
    s.set_read_timeout(timeout).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(s, "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nContent-Type: application/json\r\nX-Pulse-Token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok()?;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") {
        return None;
    }
    Some(rest.to_string())
}

fn pct(v: Option<&Value>) -> Value {
    v.and_then(Value::as_f64).map(|x| json!(x.round() as i64)).unwrap_or(Value::Null)
}

pub fn status_payload(d: &Value) -> Value {
    let win = |w: Option<&Value>| match w {
        Some(w) if w.is_object() => json!({ "used": pct(w.get("used_percentage")), "resets_at": w.get("resets_at").cloned().unwrap_or(Value::Null) }),
        _ => Value::Null,
    };
    let model = d.pointer("/model/display_name").or_else(|| d.pointer("/model/id")).and_then(Value::as_str).unwrap_or("");
    json!({
        "session_id": d.get("session_id").and_then(Value::as_str).unwrap_or(""),
        "model": model,
        "context": pct(d.pointer("/context_window/used_percentage")),
        "five_hour": win(d.pointer("/rate_limits/five_hour")),
        "seven_day": win(d.pointer("/rate_limits/seven_day")),
    })
}

pub fn status_line(p: &Value) -> String {
    let model = p["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("Claude");
    let mut bits = vec![model.to_string()];
    if let Some(u) = p.pointer("/five_hour/used").and_then(Value::as_i64) { bits.push(format!("5h {u}%")); }
    if let Some(u) = p.pointer("/seven_day/used").and_then(Value::as_i64) { bits.push(format!("7d {u}%")); }
    if let Some(c) = p["context"].as_i64() { bits.push(format!("ctx {c}%")); }
    format!("◉ {}", bits.join("  ·  "))
}

fn status(token: &str) -> i32 {
    let payload = status_payload(&stdin_json());
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{}", status_line(&payload));
    let _ = out.flush();
    let _ = post(ROUTE_STATUS, token, &payload, Some(Duration::from_millis(800)));
    0
}

fn reply(token: &str) -> i32 {
    let id = stdin_json().get("session_id").and_then(Value::as_str).unwrap_or("").to_string();
    if id.is_empty() {
        return 0;
    }
    let Some(body) = post(ROUTE_WAIT, token, &json!({ "session_id": id }), None) else { return 0 };
    let reply = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["reply"].as_str().map(|s| s.trim().to_string())).unwrap_or_default();
    if reply.is_empty() {
        return 0;
    }
    let _ = writeln!(std::io::stderr(), "The user replied from the Pulse island: {reply}");
    2
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_line_and_payload() {
        let d = json!({ "session_id": "s", "model": { "display_name": "Opus" }, "context_window": { "used_percentage": 41.6 },
            "rate_limits": { "five_hour": { "used_percentage": 12.2, "resets_at": 5 } } });
        let p = status_payload(&d);
        assert_eq!(p["context"], 42);
        assert_eq!(p["five_hour"]["used"], 12);
        assert_eq!(p["seven_day"], Value::Null);
        assert_eq!(status_line(&p), "◉ Opus  ·  5h 12%  ·  ctx 42%");
        assert_eq!(status_line(&status_payload(&json!({}))), "◉ Claude");
    }
}
