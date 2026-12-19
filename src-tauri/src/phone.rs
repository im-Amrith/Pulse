//! Phone bridge: a temporary page on your local network (reached by QR code) to send files
//! between your phone and the Pulse shelf. Secret random URL, stops by itself after an hour.
use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const LIFETIME: Duration = Duration::from_secs(60 * 60);
const MAX_UPLOAD: u64 = 4 * 1024 * 1024 * 1024;

type Body = BoxBody<Bytes, std::io::Error>;

/// The address other devices on your network reach this computer at. The OS picks the interface it would
/// use for the internet; asking it costs nothing (a UDP "connect" sends no packets).
pub fn lan_address() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:80").ok()?; // a documentation-only address: never actually contacted
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

pub fn safe_name(n: &str) -> String {
    let base = crate::util::base_name(n);
    let cleaned: String = base.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 0x20 { '_' } else { c }).take(180).collect();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

pub struct PhoneBridge {
    st: Mutex<PhoneState>,
    get_shelf: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    save_dir: PathBuf,
    on_change: Arc<dyn Fn() + Send + Sync>,
    on_received: Box<dyn Fn(PathBuf) + Send + Sync>,
}

#[derive(Default)]
struct PhoneState {
    token: String,
    url: String,
    qr: String,
    connected: bool,
    received: u32,
    ends_at: u64,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl PhoneBridge {
    pub fn new(get_shelf: Box<dyn Fn() -> Vec<PathBuf> + Send + Sync>, save_dir: PathBuf, on_change: Arc<dyn Fn() + Send + Sync>,
               on_received: Box<dyn Fn(PathBuf) + Send + Sync>) -> Arc<Self> {
        Arc::new(PhoneBridge { st: Mutex::new(PhoneState::default()), get_shelf, save_dir, on_change, on_received })
    }

    pub fn status(&self) -> Value {
        let st = self.st.lock().unwrap();
        json!({ "on": st.stop.is_some(), "url": st.url, "qr": st.qr, "connected": st.connected, "received": st.received, "endsAt": st.ends_at })
    }

    pub async fn start(self: &Arc<Self>) -> Result<Value, String> {
        if self.st.lock().unwrap().stop.is_some() {
            return Ok(self.status());
        }
        let ip = lan_address().ok_or("No local network found. Connect to Wi-Fi first.")?;
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", 0)).await.map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = crate::store::random_hex(16);
        let url = format!("http://{ip}:{port}/p/{token}");
        let qr = qrcode::QrCode::new(url.as_bytes()).map_err(|e| e.to_string())?
            .render::<qrcode::render::svg::Color>().min_dimensions(360, 360).quiet_zone(true).build();
        use base64::Engine;
        let qr = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(qr));
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        {
            let mut st = self.st.lock().unwrap();
            *st = PhoneState { token, url, qr, connected: false, received: 0, ends_at: crate::util::now_ms() + LIFETIME.as_millis() as u64, stop: Some(tx) };
        }
        let me = self.clone();
        tokio::spawn(async move {
            let deadline = tokio::time::sleep(LIFETIME);
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _ = &mut deadline => break,
                    _ = &mut rx => break,
                    acc = listener.accept() => {
                        let Ok((stream, _)) = acc else { continue };
                        let me = me.clone();
                        tokio::spawn(async move {
                            let io = hyper_util::rt::TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req| { let me = me.clone(); async move { Ok::<_, std::convert::Infallible>(me.route(req).await) } });
                            let _ = hyper::server::conn::http1::Builder::new().serve_connection(io, svc).await;
                        });
                    }
                }
            }
            me.stop();
        });
        (self.on_change)();
        Ok(self.status())
    }

    pub fn stop(&self) {
        let was_on = {
            let mut st = self.st.lock().unwrap();
            let on = st.stop.take().map(|tx| { let _ = tx.send(()); }).is_some();
            *st = PhoneState::default();
            on
        };
        if was_on {
            (self.on_change)();
        }
    }

    async fn route(self: Arc<Self>, req: Request<Incoming>) -> Response<Body> {
        let (token, first) = {
            let st = self.st.lock().unwrap();
            let first = !st.connected;
            (st.token.clone(), first)
        };
        let path = req.uri().path().to_string();
        let prefix = format!("/p/{token}");
        if token.is_empty() || !path.starts_with(&prefix) {
            return text(StatusCode::NOT_FOUND, "");
        }
        if first {
            self.st.lock().unwrap().connected = true;
            (self.on_change)();
        }
        let rest = &path[prefix.len()..];
        let rest = if rest.is_empty() { "/" } else { rest };
        let shelf = (self.get_shelf)();
        match (req.method().clone(), rest) {
            (Method::GET, "/") => Response::builder().header("content-type", "text/html; charset=utf-8").body(full(PAGE)).unwrap(),
            (Method::GET, "/files") => {
                let list: Vec<Value> = shelf.iter().map(|p| json!({ "name": crate::util::base_name(&p.to_string_lossy()) })).collect();
                Response::builder().header("content-type", "application/json").body(full(&Value::Array(list).to_string())).unwrap()
            }
            (Method::GET, r) if r.starts_with("/file/") => {
                let Some(f) = r[6..].parse::<usize>().ok().and_then(|i| shelf.get(i)) else { return text(StatusCode::NOT_FOUND, "") };
                let Ok(file) = tokio::fs::File::open(f).await else { return text(StatusCode::NOT_FOUND, "") };
                let meta = match file.metadata().await { Ok(m) if m.is_file() => m, _ => return text(StatusCode::NOT_FOUND, "") };
                let name = crate::util::base_name(&f.to_string_lossy());
                let enc: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>().replace('+', "%20");
                let stream = tokio_util::io::ReaderStream::new(file).map_ok(Frame::data);
                Response::builder().header("content-type", "application/octet-stream").header("content-length", meta.len())
                    .header("content-disposition", format!("attachment; filename*=UTF-8''{enc}"))
                    .body(BodyExt::boxed(StreamBody::new(stream))).unwrap()
            }
            (Method::PUT, "/upload") => {
                let name = req.uri().query().and_then(|q| url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == "name").map(|(_, v)| v.into_owned())).unwrap_or_default();
                match self.receive(req.into_body(), &safe_name(&name)).await {
                    Ok(target) => {
                        self.st.lock().unwrap().received += 1;
                        (self.on_received)(target);
                        (self.on_change)();
                        text(StatusCode::OK, "ok")
                    }
                    Err(_) => text(StatusCode::INTERNAL_SERVER_ERROR, ""),
                }
            }
            _ => text(StatusCode::NOT_FOUND, ""),
        }
    }

    async fn receive(&self, mut body: Incoming, name: &str) -> std::io::Result<PathBuf> {
        tokio::fs::create_dir_all(&self.save_dir).await?;
        let target = free_name(&self.save_dir, name);
        let mut out = tokio::fs::File::create(&target).await?;
        let mut size: u64 = 0;
        let result: std::io::Result<()> = async {
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(std::io::Error::other)?;
                if let Some(chunk) = frame.data_ref() {
                    size += chunk.len() as u64;
                    if size > MAX_UPLOAD {
                        return Err(std::io::Error::other("too large"));
                    }
                    out.write_all(chunk).await?;
                }
            }
            out.flush().await
        }.await;
        if result.is_err() {
            drop(out);
            let _ = tokio::fs::remove_file(&target).await;
        }
        result.map(|_| target)
    }
}

/// "photo.jpg", or "photo (1).jpg", "photo (2).jpg"… if that name is taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let mut target = dir.join(name);
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 1;
    while target.exists() {
        target = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    target
}

fn full(s: &str) -> Body {
    Full::new(Bytes::from(s.to_string())).map_err(|never| match never {}).boxed()
}
fn text(status: StatusCode, s: &str) -> Response<Body> {
    Response::builder().status(status).body(full(s)).unwrap()
}

const PAGE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Pulse</title><style>
body{margin:0;font:16px system-ui,sans-serif;background:#000;color:#eee;padding:24px}
h1{font-size:22px;margin:0 0 4px}p{color:#999;margin:0 0 20px}
.btn{display:block;width:100%;padding:16px;border-radius:16px;border:0;background:#ffc533;color:#211800;font-weight:700;font-size:17px}
ul{list-style:none;padding:0;margin:20px 0}li{padding:14px;border-radius:12px;background:#151515;margin-bottom:8px}
a{color:#7cc4ff;text-decoration:none;word-break:break-all}#s{color:#7ff0ad;margin-top:12px;min-height:20px}
</style></head><body><h1>Pulse</h1><p>Send files to your PC, or download what's on the shelf.</p>
<input id="f" type="file" multiple hidden><button class="btn" onclick="f.click()">Send files to PC</button><div id="s"></div>
<h1 style="margin-top:28px;font-size:18px">On the shelf</h1><ul id="l"></ul>
<script>
const base=location.pathname.replace(/\/$/,'');
async function load(){const r=await fetch(base+'/files');const files=await r.json();l.innerHTML='';
 if(!files.length)l.innerHTML='<li style="color:#777">Nothing yet. Drop files on the island.</li>';
 files.forEach((x,i)=>{const li=document.createElement('li');const a=document.createElement('a');a.href=base+'/file/'+i;a.textContent=x.name;a.download=x.name;li.append(a);l.append(li);});}
f.onchange=async()=>{for(const file of f.files){s.textContent='Sending '+file.name+'…';
 const r=await fetch(base+'/upload?name='+encodeURIComponent(file.name),{method:'PUT',body:file});
 s.textContent=r.ok?'Sent '+file.name+' ✓':'Failed: '+file.name;}f.value='';};
load();setInterval(load,4000);
</script></body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("a<b>c?.txt"), "a_b_c_.txt");
        assert_eq!(safe_name(""), "file");
        let d = std::env::temp_dir().join(format!("pulse-ph-{}", crate::store::random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("photo.jpg"), "x").unwrap();
        assert_eq!(free_name(&d, "photo.jpg").file_name().unwrap(), "photo (1).jpg");
        assert_eq!(free_name(&d, "new.jpg").file_name().unwrap(), "new.jpg");
    }
}
