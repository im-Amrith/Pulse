//! Pulse hub: a tiny HTTP server on 127.0.0.1 that receives Claude Code hook events,
//! keeps a live model of every session, and can hold a PermissionRequest open until
//! you answer it from the island.
use crate::store::History;
use crate::util::{base_name, clip, lines, now_ms};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;

pub const PORT: u16 = 47900;
pub const ROUTE_HOOK: &str = "/pulse/hook";
pub const ROUTE_STATUS: &str = "/pulse/status";
pub const ROUTE_WAIT: &str = "/pulse/wait";
const PERMISSION_TIMEOUT_S: u64 = 300;
const REPLY_TIMEOUT_S: u64 = 1800;
const MAX_BODY: usize = 1_000_000;

/// Higher number = needs you more = shown first.
fn priority(state: &str) -> u8 {
    match state {
        "asking" => 4,
        "failed" => 3,
        "working" => 2,
        "finished" => 1,
        _ => 0,
    }
}

pub fn kind_of(tool: &str) -> &'static str {
    match tool {
        "Read" | "LS" => "read",
        "Glob" | "Grep" => "search",
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => "edit",
        "Bash" | "PowerShell" => "run",
        "WebFetch" | "WebSearch" => "web",
        "Task" | "Agent" => "agent",
        t if t.starts_with("mcp__") => "mcp",
        _ => "other",
    }
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

pub fn describe(tool: &str, input: &Value) -> (String, String) {
    let file = [s(input, "file_path"), s(input, "notebook_path"), s(input, "path")].into_iter().find(|x| !x.is_empty()).unwrap_or_default();
    let pick = |keys: &[&str]| keys.iter().map(|k| s(input, k)).find(|x| !x.is_empty()).unwrap_or_default();
    let (verb, target) = match kind_of(tool) {
        "read" => ("Reading", base_name(&file)),
        "search" => ("Searching", s(input, "pattern")),
        "edit" => (if tool == "Write" { "Writing" } else { "Editing" }, base_name(&file)),
        "run" => ("Running", s(input, "command")),
        "web" => ("Browsing", pick(&["url", "query"])),
        "agent" => ("Delegating", s(input, "description")),
        "mcp" => ("Using", tool.split("__").skip(1).collect::<Vec<_>>().join(" / ")),
        _ => ("Using", tool.to_string()),
    };
    (verb.to_string(), target)
}

/// Line number where an edit starts (PreToolUse runs before the edit, so the old text is still there).
fn start_line(file: &str, old_text: &str) -> Option<usize> {
    if old_text.is_empty() {
        return Some(1);
    }
    let meta = std::fs::metadata(file).ok()?;
    if meta.len() > 2_000_000 {
        return None;
    }
    let body = std::fs::read_to_string(file).ok()?;
    let at = body.find(old_text)?;
    Some(body[..at].matches('\n').count() + 1)
}

/// Does the final assistant message end by asking the user something?
pub fn ends_with_question(text: &str) -> bool {
    let kept: Vec<&str> = text.trim().lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = kept[kept.len().saturating_sub(2)..].join(" ");
    let t = tail.trim_end().trim_end_matches(|c: char| "*_)`".contains(c) || c.is_whitespace());
    t.ends_with('?')
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    tool: String,
    kind: &'static str,
    verb: String,
    target: String,
    status: &'static str,
    at: u64,
}

#[derive(Clone, Serialize)]
pub struct Diff {
    file: String,
    ext: String,
    start: Option<usize>,
    removed: Vec<String>,
    added: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct Output {
    command: String,
    tail: Vec<String>,
    failed: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    kind: &'static str,
    tool: String,
    #[serde(skip)]
    input: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    verb: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    questions: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub state: &'static str,
    pub label: String,
    pub project: String,
    pub cwd: String,
    pub prompt: String,
    pub model: String,
    pub started_at: u64,
    pub ended_at: u64,
    pub updated_at: u64,
    /// Counts up as Pulse meets new sessions, so the island can number and order them by when they started.
    pub order: u64,
    pub context: Option<f64>,
    steps: Vec<Step>,
    files: Vec<String>,
    commands: Vec<String>,
    diff: Option<Diff>,
    output: Option<Output>,
    /// 0 exploring, 1 editing, 2 verifying (ran something after editing)
    phase: u8,
    step_count: u32,
    pending: Option<Pending>,
    last_message: String,
    can_reply: bool,
    holding: bool,
}

static SESSION_ORDER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Session {
    fn new(id: &str) -> Self {
        Session {
            order: SESSION_ORDER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            id: id.into(), state: "idle", label: "Ready".into(), project: String::new(), cwd: String::new(),
            prompt: String::new(), model: String::new(), started_at: 0, ended_at: 0, updated_at: now_ms(),
            context: None, steps: vec![], files: vec![], commands: vec![], diff: None, output: None,
            phase: 0, step_count: 0, pending: None, last_message: String::new(), can_reply: false, holding: false,
        }
    }
}

pub enum HubEvent {
    Change,
    Attention(Session),
    Finished(Session),
}

struct Waiter {
    tx: oneshot::Sender<String>,
    gen: u64,
}

#[derive(Default)]
struct State {
    sessions: HashMap<String, Session>,
    holds: HashMap<String, Waiter>,   // PermissionRequest responses held open
    replies: HashMap<String, Waiter>, // Stop reply hook waiting for a typed answer
    usage: Value,
    error: String,
    last_heard: u64,
    listening: bool,
    gen: u64,
}

pub struct Hub {
    st: Mutex<State>,
    token: Vec<u8>,
    port: u16,
    ignore_cwd: Option<String>,
    history: Option<History>,
    listener: Box<dyn Fn(HubEvent) + Send + Sync>,
}

fn norm_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    p.trim_end_matches('/').to_lowercase()
}

impl Hub {
    pub fn new(token: &str, port: u16, ignore_cwd: Option<String>, history: Option<History>, listener: Box<dyn Fn(HubEvent) + Send + Sync>) -> Arc<Self> {
        Arc::new(Hub {
            st: Mutex::new(State { usage: json!({ "fiveHour": null, "sevenDay": null, "at": 0 }), ..Default::default() }),
            token: token.as_bytes().to_vec(),
            port,
            ignore_cwd: ignore_cwd.map(|p| norm_path(&p)),
            history,
            listener,
        })
    }

    fn changed(&self) {
        (self.listener)(HubEvent::Change);
    }

    pub fn listening(&self) -> bool {
        self.st.lock().unwrap().listening
    }

    // ---------- server ----------
    pub async fn serve(self: Arc<Self>) {
        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", self.port)).await {
            Ok(l) => l,
            Err(e) => {
                self.st.lock().unwrap().error = if e.kind() == std::io::ErrorKind::AddrInUse {
                    format!("Port {} is already in use (is Pulse running twice?)", self.port)
                } else {
                    e.to_string()
                };
                self.changed();
                return;
            }
        };
        {
            let mut st = self.st.lock().unwrap();
            st.listening = true;
            st.error.clear();
        }
        self.changed();
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let hub = self.clone();
            tokio::spawn(async move {
                let io = hyper_util::rt::TokioIo::new(stream);
                let svc = hyper::service::service_fn(move |req| {
                    let hub = hub.clone();
                    async move { Ok::<_, std::convert::Infallible>(hub.on_request(req).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(io, svc).await;
            });
        }
    }

    fn authorized(&self, req: &Request<Incoming>) -> bool {
        let given = req.headers().get("x-pulse-token").map(|v| v.as_bytes()).unwrap_or(b"");
        given.len() == self.token.len() && bool::from(given.ct_eq(&self.token))
    }

    async fn on_request(self: Arc<Self>, req: Request<Incoming>) -> Response<Full<Bytes>> {
        let route = req.uri().path().to_string();
        if req.method() != Method::POST || ![ROUTE_HOOK, ROUTE_STATUS, ROUTE_WAIT].contains(&route.as_str()) || !self.authorized(&req) {
            // Read the (capped) body first: closing with unread data makes some systems (macOS) reset the
            // connection, and the caller would see a reset instead of the 403.
            let _ = Limited::new(req.into_body(), MAX_BODY).collect().await;
            return respond(StatusCode::FORBIDDEN, None);
        }
        let body = match Limited::new(req.into_body(), MAX_BODY).collect().await {
            Ok(b) => b.to_bytes(),
            Err(_) => return respond(StatusCode::OK, None),
        };
        // malformed JSON: let Claude Code continue
        let data: Value = serde_json::from_slice(if body.is_empty() { b"{}" } else { &body }).unwrap_or(Value::Null);
        if !data.is_object() {
            return respond(StatusCode::OK, None);
        }
        match route.as_str() {
            ROUTE_HOOK => match self.handle_event(&data, true) {
                Some((id, gen, rx)) => {
                    let guard = HoldGuard { hub: self.clone(), id: id.clone(), gen, reply: false };
                    let out = tokio::time::timeout(Duration::from_secs(PERMISSION_TIMEOUT_S), rx).await;
                    drop(guard);
                    match out {
                        Ok(Ok(body)) if !body.is_empty() => respond(StatusCode::OK, Some(body)),
                        _ => respond(StatusCode::OK, None),
                    }
                }
                None => respond(StatusCode::OK, None),
            },
            ROUTE_STATUS => {
                self.handle_status(&data);
                respond(StatusCode::OK, None)
            }
            _ => {
                let id = s(&data, "session_id");
                let Some((gen, rx)) = self.hold_reply(&id) else { return respond(StatusCode::OK, None) };
                let guard = HoldGuard { hub: self.clone(), id, gen, reply: true };
                let out = tokio::time::timeout(Duration::from_secs(REPLY_TIMEOUT_S), rx).await;
                drop(guard);
                let reply = match out { Ok(Ok(t)) => t, _ => String::new() };
                respond(StatusCode::OK, Some(json!({ "reply": reply }).to_string()))
            }
        }
    }

    // ---------- events ----------
    /// Updates the session model. When `hold` is set and this is a PermissionRequest, returns a receiver
    /// that gets the decision JSON (or "" for no decision) when you answer in the island.
    pub fn handle_event(&self, ev: &Value, hold: bool) -> Option<(String, u64, oneshot::Receiver<String>)> {
        let id = match ev.get("session_id") { Some(Value::String(x)) if !x.is_empty() => x.clone(), _ => return None };
        let name = s(ev, "hook_event_name");
        if name.is_empty() {
            return None;
        }
        let cwd = s(ev, "cwd");
        if let (Some(ign), false) = (&self.ignore_cwd, cwd.is_empty()) {
            if &norm_path(&cwd) == ign {
                return None;
            }
        }
        let mut emit: Vec<HubEvent> = vec![];
        let mut result = None;
        {
            let mut st = self.st.lock().unwrap();
            st.last_heard = now_ms();
            // Anything after a permission request (other than more pre-tool calls) means it was answered in the terminal.
            if !["PermissionRequest", "Notification", "PreToolUse"].contains(&name.as_str()) {
                release(&mut st, &id, None);
            }
            if name == "UserPromptSubmit" || name == "SessionEnd" {
                send_reply(&mut st, &id, "");
            }
            if name == "SessionEnd" {
                st.sessions.remove(&id);
                drop(st);
                self.changed();
                return None;
            }
            let now = now_ms();
            let holding_now = st.holds.contains_key(&id);
            let mut s0 = st.sessions.remove(&id).unwrap_or_else(|| Session::new(&id));
            let sess = &mut s0;
            sess.updated_at = now;
            if !cwd.is_empty() {
                sess.project = base_name(&cwd);
                sess.cwd = cwd.clone();
            }
            let begin = |sess: &mut Session| {
                if sess.started_at == 0 || sess.ended_at != 0 {
                    sess.started_at = now;
                }
                sess.ended_at = 0;
            };
            let tool = s(ev, "tool_name");
            let input = match ev.get("tool_input") { Some(v @ Value::Object(_)) => v.clone(), _ => json!({}) };

            match name.as_str() {
                "SessionStart" => {
                    sess.state = "idle";
                    sess.label = "Ready".into();
                }
                "UserPromptSubmit" => {
                    let prompt = s(ev, "prompt").split_whitespace().collect::<Vec<_>>().join(" ");
                    let keep = (sess.project.clone(), sess.cwd.clone(), sess.model.clone(), sess.context);
                    *sess = Session::new(&id);
                    (sess.project, sess.cwd, sess.model, sess.context) = keep;
                    sess.state = "working";
                    sess.label = "Thinking".into();
                    sess.started_at = now;
                    sess.prompt = clip(&prompt, 280);
                }
                "PreToolUse" => {
                    begin(sess);
                    if tool != "AskUserQuestion" && tool != "ExitPlanMode" {
                        let (verb, target) = describe(&tool, &input);
                        let kind = kind_of(&tool);
                        sess.steps.push(Step { tool: tool.clone(), kind, verb: verb.clone(), target: clip(&target, 120), status: "running", at: now });
                        if sess.steps.len() > 15 {
                            sess.steps.remove(0);
                        }
                        sess.step_count += 1;
                        if kind == "edit" {
                            sess.phase = sess.phase.max(1);
                        }
                        if kind == "run" && sess.phase >= 1 {
                            sess.phase = 2;
                        }
                        let path = s(&input, "file_path");
                        let file = base_name(&path);
                        if kind == "edit" && !file.is_empty() {
                            if !sess.files.contains(&file) {
                                sess.files.push(file.clone());
                            }
                            let edit = match input.get("edits") {
                                Some(Value::Array(a)) => a.first().cloned().unwrap_or(json!({})),
                                _ => input.clone(),
                            };
                            let old = s(&edit, "old_string");
                            let new = match edit.get("new_string") { Some(_) => s(&edit, "new_string"), None => s(&edit, "content") };
                            let before = lines(&old, 4, 90);
                            let after = lines(&new, if before.is_empty() { 8 } else { 4 }, 90);
                            let ext = std::path::Path::new(&file).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                            sess.diff = Some(Diff { file: file.clone(), ext, start: start_line(&path, &old), removed: before, added: after });
                        }
                        let command = s(&input, "command");
                        if kind == "run" && !command.is_empty() {
                            sess.commands.push(clip(&command, 100));
                            sess.output = Some(Output { command: clip(&command, 100), tail: vec![], failed: false });
                        }
                        if !holding_now {
                            sess.state = "working";
                            sess.label = format!("{verb} {}", clip(&target, 50)).trim().to_string();
                            sess.pending = None;
                        }
                    }
                }
                "PostToolUse" | "PostToolUseFailure" => {
                    begin(sess);
                    let failed = name == "PostToolUseFailure";
                    let idx = sess.steps.iter().rposition(|x| x.status == "running" && x.tool == tool)
                        .or_else(|| sess.steps.iter().position(|x| x.status == "running"));
                    if let Some(i) = idx {
                        sess.steps[i].status = if failed { "failed" } else { "done" };
                    }
                    if kind_of(&tool) == "run" {
                        if let Some(out) = sess.output.as_mut() {
                            let r = ev.get("tool_response").cloned().unwrap_or(Value::Null);
                            let text = match &r {
                                Value::String(t) => t.clone(),
                                _ => ["stdout", "stderr", "output", "error"].iter().map(|k| s(&r, k)).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("\n"),
                            };
                            out.tail = lines(&text, 4, 100);
                            out.failed = failed;
                        }
                    }
                    sess.state = "working";
                    sess.pending = None;
                }
                "PermissionRequest" => {
                    release(&mut st, &id, None); // a previous open request for this session is stale
                    let (verb, target) = describe(&tool, &input);
                    sess.state = "asking";
                    if tool == "AskUserQuestion" && input.get("questions").map(Value::is_array).unwrap_or(false) {
                        sess.label = "Has a question".into();
                        let qs = input["questions"].as_array().unwrap().iter().take(4).map(|q| {
                            let opts: Vec<Value> = q.get("options").and_then(Value::as_array).map(|a| a.iter().take(6)
                                .map(|o| json!({ "label": s(o, "label"), "description": s(o, "description") })).collect()).unwrap_or_default();
                            json!({ "question": s(q, "question"), "header": clip(&s(q, "header"), 24),
                                    "multiSelect": q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false), "options": opts })
                        }).collect();
                        sess.pending = Some(Pending { kind: "ask", tool: tool.clone(), input: input.clone(), verb: None, detail: None, questions: Some(qs), plan: None });
                    } else if tool == "ExitPlanMode" {
                        sess.label = "Plan ready for review".into();
                        sess.pending = Some(Pending { kind: "plan", tool: tool.clone(), input: input.clone(), verb: None, detail: None, questions: None, plan: Some(clip(&s(&input, "plan"), 20000)) });
                    } else {
                        sess.label = "Wants permission".into();
                        let detail = ["command", "file_path", "url"].iter().map(|k| s(&input, k)).find(|x| !x.is_empty())
                            .or_else(|| (!target.is_empty()).then(|| target.clone()))
                            .unwrap_or_else(|| input.to_string());
                        sess.pending = Some(Pending { kind: "tool", tool: tool.clone(), input: input.clone(), verb: Some(verb), detail: Some(clip(&detail, 600)), questions: None, plan: None });
                    }
                    if hold {
                        let (tx, rx) = oneshot::channel();
                        st.gen += 1;
                        let gen = st.gen;
                        st.holds.insert(id.clone(), Waiter { tx, gen });
                        result = Some((id.clone(), gen, rx));
                    }
                    emit.push(HubEvent::Attention(sess.clone()));
                }
                "Notification" => {
                    let t = s(ev, "notification_type");
                    if ["elicitation_dialog", "agent_needs_input", "idle_prompt"].contains(&t.as_str()) && sess.state != "asking" {
                        sess.state = "asking";
                        let m = s(ev, "message");
                        sess.label = clip(if m.is_empty() { "Needs you" } else { &m }, 80);
                        emit.push(HubEvent::Attention(sess.clone()));
                    }
                }
                "Stop" => {
                    let msg = s(ev, "last_assistant_message");
                    let question = ends_with_question(&msg);
                    sess.ended_at = now;
                    sess.pending = None;
                    sess.state = if question { "asking" } else { "finished" };
                    sess.label = if question { "Asked you something" } else { "Done" }.into();
                    let chars: Vec<char> = msg.chars().collect();
                    sess.last_message = if chars.len() > 3000 { format!("…{}", chars[chars.len() - 3000..].iter().collect::<String>()) } else { msg };
                    for step in sess.steps.iter_mut() {
                        if step.status == "running" {
                            step.status = "done";
                        }
                    }
                    self.record(sess, if question { "question" } else { "done" });
                    emit.push(HubEvent::Finished(sess.clone()));
                }
                "StopFailure" => {
                    sess.ended_at = now;
                    sess.pending = None;
                    sess.state = "failed";
                    let e = [s(ev, "error_type"), s(ev, "error")].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "unknown error".into());
                    sess.label = format!("Failed: {}", clip(&e, 60));
                    self.record(sess, "error");
                    emit.push(HubEvent::Finished(sess.clone()));
                }
                _ => {}
            }
            st.sessions.insert(id.clone(), s0);
        }
        self.changed();
        for e in emit {
            (self.listener)(e);
        }
        result
    }

    /// From the status line: account-wide limits plus per-session context use.
    pub fn handle_status(&self, d: &Value) {
        let win = |w: Option<&Value>| -> Option<Value> {
            let w = w?;
            let used = w.get("used")?.as_f64()?;
            Some(json!({ "used": used.clamp(0.0, 100.0), "resetsAt": w.get("resets_at").cloned().unwrap_or(Value::Null) }))
        };
        {
            let mut st = self.st.lock().unwrap();
            let five = win(d.get("five_hour")).unwrap_or_else(|| st.usage["fiveHour"].clone());
            let seven = win(d.get("seven_day")).unwrap_or_else(|| st.usage["sevenDay"].clone());
            st.usage = json!({ "fiveHour": five, "sevenDay": seven, "at": now_ms() });
            if let Some(sess) = st.sessions.get_mut(&s(d, "session_id")) {
                if let Some(c) = d.get("context").and_then(Value::as_f64) {
                    sess.context = Some(c);
                }
                let m = s(d, "model");
                if !m.is_empty() {
                    sess.model = clip(&m, 40);
                }
            }
            st.last_heard = now_ms();
        }
        self.changed();
    }

    fn record(&self, sess: &Session, result: &str) {
        // Prompts starting with "<" are Claude Code's own (e.g. <task-notification>), not something you asked.
        let Some(h) = &self.history else { return };
        if sess.prompt.is_empty() || sess.prompt.starts_with('<') {
            return;
        }
        let seconds = if sess.started_at > 0 { (now_ms().saturating_sub(sess.started_at) as f64 / 1000.0).round() as u64 } else { 0 };
        h.add(json!({ "at": now_ms(), "project": sess.project, "cwd": sess.cwd, "prompt": sess.prompt, "result": result,
            "files": sess.files.len(), "commands": sess.commands.len(), "seconds": seconds, "summary": clip(&sess.last_message, 600) }));
    }

    // ---------- answers from the island ----------
    fn settle(&self, id: &str, decision: Value, label: &str) -> Result<(), String> {
        {
            let mut st = self.st.lock().unwrap();
            if !release(&mut st, id, Some(decision)) {
                return Err("That request was already answered (maybe in the terminal).".into());
            }
            if let Some(sess) = st.sessions.get_mut(id) {
                sess.pending = None;
                sess.state = "working";
                sess.label = label.into();
            }
        }
        self.changed();
        Ok(())
    }

    fn pending(&self, id: &str) -> Option<Pending> {
        self.st.lock().unwrap().sessions.get(id).and_then(|x| x.pending.clone())
    }

    pub fn allow(&self, id: &str) -> Result<(), String> {
        let input = self.pending(id).map(|p| p.input).unwrap_or(json!({}));
        self.settle(id, json!({ "behavior": "allow", "updatedInput": input }), "Allowed, continuing")
    }

    pub fn deny(&self, id: &str) -> Result<(), String> {
        self.settle(id, json!({ "behavior": "deny", "message": "Denied from Pulse." }), "Denied")
    }

    pub fn answer(&self, id: &str, answers: &Value) -> Result<(), String> {
        let p = self.pending(id).filter(|p| p.kind == "ask").ok_or("No open question.")?;
        let mut out = serde_json::Map::new();
        for q in p.questions.clone().unwrap_or_default() {
            let key = s(&q, "question");
            let text = match answers.get(&key) {
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", "),
                Some(Value::String(t)) => t.trim().to_string(),
                _ => String::new(),
            };
            if text.is_empty() {
                return Err("Answer every question first.".into());
            }
            out.insert(key, Value::String(clip(&text, 2000)));
        }
        let mut input = p.input.clone();
        input["answers"] = Value::Object(out);
        self.settle(id, json!({ "behavior": "allow", "updatedInput": input }), "Answer sent")
    }

    pub fn review_plan(&self, id: &str, approve: bool, feedback: &str) -> Result<(), String> {
        let p = self.pending(id).filter(|p| p.kind == "plan").ok_or("No open plan.")?;
        let note = feedback.trim();
        let decision = if approve {
            json!({ "behavior": "allow", "updatedInput": p.input })
        } else if note.is_empty() {
            json!({ "behavior": "deny", "message": "The user rejected the plan. Ask what should change." })
        } else {
            json!({ "behavior": "deny", "message": format!("The user wants changes to the plan: {note}") })
        };
        self.settle(id, decision, if approve { "Plan approved" } else { "Feedback sent" })
    }

    /// The Stop reply hook waits here; a typed answer wakes Claude up again.
    fn hold_reply(&self, id: &str) -> Option<(u64, oneshot::Receiver<String>)> {
        if id.is_empty() {
            return None;
        }
        let r = {
            let mut st = self.st.lock().unwrap();
            send_reply(&mut st, id, "");
            let (tx, rx) = oneshot::channel();
            st.gen += 1;
            let gen = st.gen;
            st.replies.insert(id.to_string(), Waiter { tx, gen });
            (gen, rx)
        };
        self.changed();
        Some(r)
    }

    pub fn reply(&self, id: &str, text: &str) -> Result<(), String> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err("Type something first.".into());
        }
        {
            let mut st = self.st.lock().unwrap();
            if !send_reply(&mut st, id, &clip(clean, 5000)) {
                return Err("Claude Code is no longer waiting for a reply.".into());
            }
            if let Some(sess) = st.sessions.get_mut(id) {
                sess.state = "working";
                sess.label = "Reply sent".into();
                sess.started_at = now_ms();
                sess.ended_at = 0;
            }
        }
        self.changed();
        Ok(())
    }

    /// You looked at it: finished/failed sessions calm down. Open permissions stay.
    pub fn acknowledge(&self) {
        {
            let mut st = self.st.lock().unwrap();
            let holds: Vec<String> = st.holds.keys().cloned().collect();
            for sess in st.sessions.values_mut() {
                if sess.state == "finished" || sess.state == "failed" || (sess.state == "asking" && !holds.contains(&sess.id)) {
                    sess.state = "idle";
                    sess.label = "Ready".into();
                }
            }
        }
        self.changed();
    }

    pub fn dismiss(&self, id: &str) {
        {
            let mut st = self.st.lock().unwrap();
            release(&mut st, id, None);
            send_reply(&mut st, id, "");
            st.sessions.remove(id);
        }
        self.changed();
    }

    /// Releases everything that is held (used when Pulse quits).
    pub fn stop(&self) {
        let mut st = self.st.lock().unwrap();
        let ids: Vec<String> = st.holds.keys().chain(st.replies.keys()).cloned().collect();
        for id in ids {
            release(&mut st, &id, None);
            send_reply(&mut st, &id, "");
        }
    }

    // ---------- view ----------
    pub fn snapshot(&self) -> Value {
        let st = self.st.lock().unwrap();
        let mut list: Vec<Session> = st.sessions.values().cloned().map(|mut x| {
            x.holding = st.holds.contains_key(&x.id);
            x.can_reply = st.replies.contains_key(&x.id);
            x
        }).collect();
        list.sort_by(|a, b| priority(b.state).cmp(&priority(a.state)).then(b.updated_at.cmp(&a.updated_at)));
        let mood = list.first().map(|x| x.state).unwrap_or("idle");
        json!({ "listening": st.listening, "error": st.error, "lastHeard": st.last_heard, "usage": st.usage,
                "sessions": list, "mood": mood })
    }

    fn forget(&self, id: &str, gen: u64, reply: bool) {
        let removed = {
            let mut st = self.st.lock().unwrap();
            let map = if reply { &mut st.replies } else { &mut st.holds };
            if map.get(id).map(|w| w.gen) == Some(gen) {
                map.remove(id);
                true
            } else {
                false
            }
        };
        if removed {
            self.changed();
        }
    }
}

/// Clears a held request when its HTTP exchange ends for any reason (answered, timed out, or Claude Code hung up).
struct HoldGuard {
    hub: Arc<Hub>,
    id: String,
    gen: u64,
    reply: bool,
}
impl Drop for HoldGuard {
    fn drop(&mut self) {
        self.hub.forget(&self.id, self.gen, self.reply);
    }
}

fn release(st: &mut State, id: &str, decision: Option<Value>) -> bool {
    let Some(w) = st.holds.remove(id) else { return false };
    let body = decision.map(|d| json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": d } }).to_string()).unwrap_or_default();
    let _ = w.tx.send(body);
    true
}

fn send_reply(st: &mut State, id: &str, text: &str) -> bool {
    let Some(w) = st.replies.remove(id) else { return false };
    let _ = w.tx.send(text.to_string());
    true
}

fn respond(status: StatusCode, json_body: Option<String>) -> Response<Full<Bytes>> {
    let mut b = Response::builder().status(status);
    if json_body.is_some() {
        b = b.header("content-type", "application/json");
    }
    b.body(Full::new(Bytes::from(json_body.unwrap_or_default()))).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicU16, Ordering};

    static NEXT_PORT: AtomicU16 = AtomicU16::new(47950);
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

    fn hub(history: Option<History>, ignore: Option<String>) -> Arc<Hub> {
        Hub::new(TOKEN, NEXT_PORT.fetch_add(1, Ordering::SeqCst), ignore, history, Box::new(|_| {}))
    }

    /// Minimal HTTP/1.1 POST used by the tests (and the same shape the hook commands use).
    fn post(port: u16, path: &str, token: &str, body: &Value) -> (u16, String) {
        let body = body.to_string();
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nX-Pulse-Token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let status = out[9..12].parse().unwrap();
        let body = out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default();
        (status, body)
    }

    fn start(h: &Arc<Hub>) -> tokio::runtime::Runtime {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        rt.spawn(h.clone().serve());
        for _ in 0..100 {
            if h.listening() { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
        rt
    }

    fn ev(id: &str, name: &str, extra: Value) -> Value {
        let mut v = json!({ "session_id": id, "hook_event_name": name, "cwd": "/home/me/aurora-web" });
        for (k, x) in extra.as_object().unwrap() { v[k] = x.clone(); }
        v
    }

    fn session(h: &Hub, id: &str) -> Value {
        h.snapshot()["sessions"].as_array().unwrap().iter().find(|x| x["id"] == id).cloned().unwrap()
    }

    #[test]
    fn rejects_requests_without_the_token() {
        let h = hub(None, None);
        let _rt = start(&h);
        assert_eq!(post(h.port, ROUTE_HOOK, "nope", &json!({})).0, 403);
        assert_eq!(post(h.port, "/other", TOKEN, &json!({})).0, 403);
        assert_eq!(post(h.port, ROUTE_HOOK, TOKEN, &json!({})).0, 200);
    }

    #[test]
    fn tracks_a_turn_into_history() {
        let dir = std::env::temp_dir().join(format!("pulse-hub-{}", crate::store::random_hex(4)));
        let history = History::open(&dir, 50);
        let h = hub(Some(history.clone()), None);
        h.handle_event(&ev("s1", "UserPromptSubmit", json!({ "prompt": "Fix the   Navbar\nplease" })), false);
        h.handle_event(&ev("s1", "PreToolUse", json!({ "tool_name": "Read", "tool_input": { "file_path": "/x/src/Navbar.tsx" } })), false);
        h.handle_event(&ev("s1", "PostToolUse", json!({ "tool_name": "Read" })), false);
        h.handle_event(&ev("s1", "PreToolUse", json!({ "tool_name": "Edit", "tool_input": { "file_path": "/x/src/Navbar.tsx", "old_string": "a", "new_string": "b\nc" } })), false);
        let s1 = session(&h, "s1");
        assert_eq!(s1["prompt"], "Fix the Navbar please");
        assert_eq!(s1["label"], "Editing Navbar.tsx");
        assert_eq!(s1["phase"], 1);
        assert_eq!(s1["diff"]["file"], "Navbar.tsx");
        assert_eq!(s1["diff"]["ext"], "tsx");
        assert_eq!(s1["diff"]["added"], json!(["b", "c"]));
        assert_eq!(s1["steps"][0]["status"], "done");
        assert_eq!(s1["project"], "aurora-web");
        h.handle_event(&ev("s1", "PreToolUse", json!({ "tool_name": "Bash", "tool_input": { "command": "npm test" } })), false);
        h.handle_event(&ev("s1", "PostToolUseFailure", json!({ "tool_name": "Bash", "tool_response": { "stderr": "1 failing" } })), false);
        let s1 = session(&h, "s1");
        assert_eq!(s1["phase"], 2);
        assert_eq!(s1["output"]["tail"], json!(["1 failing"]));
        assert_eq!(s1["output"]["failed"], true);
        h.handle_event(&ev("s1", "Stop", json!({ "last_assistant_message": "All fixed." })), false);
        assert_eq!(session(&h, "s1")["state"], "finished");
        let list = history.list();
        assert_eq!(list[0]["result"], "done");
        assert_eq!(list[0]["files"], 1);
        assert_eq!(list[0]["commands"], 1);
        h.handle_event(&ev("s1", "SessionEnd", json!({})), false);
        assert!(h.snapshot()["sessions"].as_array().unwrap().is_empty());
    }

    #[test]
    fn keeps_parallel_sessions_apart() {
        let h = hub(None, None);
        let _rt = start(&h);
        let port = h.port;
        // Two chats in the same folder and one in another, all running at once.
        h.handle_event(&ev("a", "UserPromptSubmit", json!({ "prompt": "Fix the Navbar" })), false);
        h.handle_event(&ev("b", "UserPromptSubmit", json!({ "prompt": "Add a footer", "cwd": "/home/me/aurora-web" })), false);
        h.handle_event(&ev("c", "UserPromptSubmit", json!({ "prompt": "Write tests", "cwd": "/home/me/aurora-api" })), false);
        h.handle_event(&ev("c", "Stop", json!({ "last_assistant_message": "Done.", "cwd": "/home/me/aurora-api" })), false);
        let ask = |id: &'static str, cmd: &'static str| std::thread::spawn(move || post(port, ROUTE_HOOK, TOKEN, &ev(id, "PermissionRequest", json!({ "tool_name": "Bash", "tool_input": { "command": cmd } }))));
        let ta = ask("a", "npm test");
        let tb = ask("b", "npm run build");
        for _ in 0..300 {
            let held = h.snapshot()["sessions"].as_array().unwrap().iter().filter(|x| x["holding"] == true).count();
            if held == 2 { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
        let snap = h.snapshot();
        let list = snap["sessions"].as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(session(&h, "a")["pending"]["detail"], "npm test");
        assert_eq!(session(&h, "b")["pending"]["detail"], "npm run build");
        assert_eq!(session(&h, "c")["state"], "finished");
        assert_eq!(session(&h, "c")["project"], "aurora-api");
        let order = |id| session(&h, id)["order"].as_u64().unwrap();
        assert!(order("a") < order("b") && order("b") < order("c"), "sessions are numbered in the order they started");
        // Answering one leaves the other waiting.
        h.deny("b").unwrap();
        let (_, body) = tb.join().unwrap();
        assert!(body.contains("deny"));
        assert_eq!(session(&h, "a")["holding"], true);
        assert_eq!(session(&h, "a")["state"], "asking");
        h.allow("a").unwrap();
        let (_, body) = ta.join().unwrap();
        assert!(body.contains("allow") && body.contains("npm test"));
        // Ending one session doesn't touch the others.
        h.handle_event(&ev("b", "SessionEnd", json!({})), false);
        let ids: Vec<String> = h.snapshot()["sessions"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).collect();
        assert!(ids.contains(&"a".into()) && ids.contains(&"c".into()) && !ids.contains(&"b".into()));
    }

    #[test]
    fn holds_a_permission_request_until_allowed() {
        let h = hub(None, None);
        let _rt = start(&h);
        let port = h.port;
        let t = std::thread::spawn(move || post(port, ROUTE_HOOK, TOKEN, &ev("s2", "PermissionRequest", json!({ "tool_name": "Bash", "tool_input": { "command": "rm -rf build" } }))));
        for _ in 0..200 {
            if h.snapshot()["sessions"].as_array().map(|a| a.iter().any(|x| x["holding"] == true)).unwrap_or(false) { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
        let s2 = session(&h, "s2");
        assert_eq!(s2["state"], "asking");
        assert_eq!(s2["pending"]["detail"], "rm -rf build");
        assert!(s2["pending"].get("input").is_none(), "tool input stays out of the UI snapshot");
        h.allow("s2").unwrap();
        let (status, body) = t.join().unwrap();
        assert_eq!(status, 200);
        let d: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(d["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(d["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(d["hookSpecificOutput"]["decision"]["updatedInput"]["command"], "rm -rf build");
        assert!(h.allow("s2").is_err(), "a second answer is refused");
        assert_eq!(session(&h, "s2")["holding"], false);
    }

    #[test]
    fn deny_and_question_answers() {
        let h = hub(None, None);
        let (_, _, rx) = h.handle_event(&ev("s3", "PermissionRequest", json!({ "tool_name": "Write", "tool_input": { "file_path": "/a/b.txt" } })), true).unwrap();
        h.deny("s3").unwrap();
        let d: Value = serde_json::from_str(&rx.blocking_recv().unwrap()).unwrap();
        assert_eq!(d["hookSpecificOutput"]["decision"]["behavior"], "deny");

        let q = json!({ "tool_name": "AskUserQuestion", "tool_input": { "questions": [
            { "question": "Which colour?", "header": "Colour", "options": [{ "label": "Gold" }, { "label": "Blue" }] },
            { "question": "Ship it?", "multiSelect": true, "options": [{ "label": "Yes" }] } ] } });
        let (_, _, rx) = h.handle_event(&ev("s3", "PermissionRequest", q), true).unwrap();
        assert_eq!(session(&h, "s3")["pending"]["kind"], "ask");
        assert!(h.answer("s3", &json!({ "Which colour?": "Gold" })).is_err(), "every question needs an answer");
        h.answer("s3", &json!({ "Which colour?": "Gold", "Ship it?": ["Yes", "Today"] })).unwrap();
        let d: Value = serde_json::from_str(&rx.blocking_recv().unwrap()).unwrap();
        let input = &d["hookSpecificOutput"]["decision"]["updatedInput"];
        assert_eq!(input["answers"]["Ship it?"], "Yes, Today");
        assert_eq!(input["questions"][0]["header"], "Colour");

        let (_, _, rx) = h.handle_event(&ev("s3", "PermissionRequest", json!({ "tool_name": "ExitPlanMode", "tool_input": { "plan": "1. Do it" } })), true).unwrap();
        h.review_plan("s3", false, "smaller steps").unwrap();
        let d: Value = serde_json::from_str(&rx.blocking_recv().unwrap()).unwrap();
        assert_eq!(d["hookSpecificOutput"]["decision"]["message"], "The user wants changes to the plan: smaller steps");
    }

    #[test]
    fn a_later_event_releases_a_permission_answered_in_the_terminal() {
        let h = hub(None, None);
        let (_, _, rx) = h.handle_event(&ev("s4", "PermissionRequest", json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } })), true).unwrap();
        h.handle_event(&ev("s4", "PreToolUse", json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } })), false);
        assert_eq!(session(&h, "s4")["state"], "asking", "pre-tool calls keep the request open");
        h.handle_event(&ev("s4", "PostToolUse", json!({ "tool_name": "Bash" })), false);
        assert_eq!(rx.blocking_recv().unwrap(), "", "released with no decision");
        assert!(h.allow("s4").is_err());
    }

    #[test]
    fn reply_hook_receives_the_typed_reply() {
        let h = hub(None, None);
        let _rt = start(&h);
        let port = h.port;
        let t = std::thread::spawn(move || post(port, ROUTE_WAIT, TOKEN, &json!({ "session_id": "s5" })));
        for _ in 0..200 {
            if h.reply("s5", "  use the gold one ").is_ok() { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (_, body) = t.join().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["reply"], "use the gold one");
        assert!(h.reply("s5", "again").is_err());
        assert!(h.reply("s5", "  ").is_err());
    }

    #[test]
    fn status_line_updates_usage_and_context() {
        let h = hub(None, None);
        h.handle_event(&ev("s6", "SessionStart", json!({})), false);
        h.handle_status(&json!({ "session_id": "s6", "model": "Opus", "context": 42, "five_hour": { "used": 130, "resets_at": 99 } }));
        let snap = h.snapshot();
        assert_eq!(snap["usage"]["fiveHour"]["used"], 100.0);
        assert_eq!(snap["usage"]["sevenDay"], Value::Null);
        assert_eq!(session(&h, "s6")["context"], 42.0);
        assert_eq!(session(&h, "s6")["model"], "Opus");
    }

    #[test]
    fn ignores_own_ask_sessions_and_system_prompts() {
        let dir = std::env::temp_dir().join(format!("pulse-hub-{}", crate::store::random_hex(4)));
        let history = History::open(&dir, 50);
        let h = hub(Some(history.clone()), Some("/data/Pulse/ask/".into()));
        let mut e = ev("a", "UserPromptSubmit", json!({ "prompt": "hi" }));
        e["cwd"] = json!("/data/pulse/ask");
        assert!(h.handle_event(&e, false).is_none());
        assert!(h.snapshot()["sessions"].as_array().unwrap().is_empty());
        h.handle_event(&ev("b", "UserPromptSubmit", json!({ "prompt": "<task-notification>x" })), false);
        h.handle_event(&ev("b", "Stop", json!({ "last_assistant_message": "ok" })), false);
        assert!(history.list().as_array().unwrap().is_empty());
    }

    #[test]
    fn question_detection() {
        assert!(ends_with_question("Done.\n\nWant me to push it?"));
        assert!(ends_with_question("Should I continue?**"));
        assert!(ends_with_question("Ready? `yes`?)"));
        assert!(!ends_with_question("Is it done? Yes, it is."));
        assert!(!ends_with_question(""));
    }

    #[test]
    fn mood_follows_the_neediest_session() {
        let h = hub(None, None);
        h.handle_event(&ev("x", "UserPromptSubmit", json!({ "prompt": "a" })), false);
        h.handle_event(&ev("y", "Stop", json!({ "last_assistant_message": "ok" })), false);
        assert_eq!(h.snapshot()["mood"], "working");
        h.handle_event(&ev("y", "Notification", json!({ "notification_type": "idle_prompt", "message": "Waiting" })), false);
        assert_eq!(h.snapshot()["mood"], "asking");
        h.acknowledge();
        assert_eq!(h.snapshot()["mood"], "working");
    }
}
