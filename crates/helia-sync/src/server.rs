//! The hub server: the durable copy, the relay between devices, the only
//! history writer, and the host of the web app.
//!
//! It listens on loopback only; `tailscale serve` publishes it on the
//! tailnet with HTTPS and adds the `Tailscale-User-Login` header, which is
//! checked against `allow-logins` on every request. A replica must also
//! present its device token. A browser (the web app) is let in by its
//! tailnet login and an `Origin` matching the configured one; it can edit,
//! but methods that change history or deploy need a device token.

use std::collections::BTreeSet;
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use serde_json::{Value, json};
use tungstenite::WebSocket;

use crate::config::{Devices, ServerConfig, expand};
use crate::history;
use crate::hub::{Hub, log, report};
use crate::net::{self, Head};
use crate::proto::{self, Msg, PROTOCOL};
use crate::replica::Replica;
use crate::session::{self, Peer};

/// The content security policy. `{nonce}` is a fresh value per page load:
/// CodeMirror adds its stylesheet with it, and nothing else inline runs.
const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'nonce-{nonce}'; \
img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// A web app file: path, content type, body, and its gzip encoding if any.
type WebFile = (&'static str, &'static str, &'static [u8], Option<&'static [u8]>);

/// The web app, built by `web/build.sh` into `web/dist/`.
const WEB: &[WebFile] = &[
    ("/", "text/html; charset=utf-8", include_bytes!("../web/dist/index.html"), None),
    (
        "/app.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../web/dist/app.js"),
        Some(include_bytes!("../web/dist/app.js.gz")),
    ),
    ("/app.css", "text/css; charset=utf-8", include_bytes!("../web/dist/app.css"), None),
    ("/manifest.webmanifest", "application/manifest+json", include_bytes!("../web/dist/manifest.webmanifest"), None),
    ("/icon.svg", "image/svg+xml", include_bytes!("../web/dist/icon.svg"), None),
];

struct Server {
    hub: Arc<Hub>,
    config: ServerConfig,
    devices_path: Utf8PathBuf,
    root: Utf8PathBuf,
}

/// Run the server. Blocks.
pub fn serve(config: ServerConfig) -> io::Result<()> {
    let root = expand(&config.root);
    let mut replica = Replica::open(&root, "server")?;
    replica.track_new_blobs = false;
    if !replica.joined() {
        log(format!("starting the document from {root}"));
        let ch = replica.init_from_disk()?;
        report(&ch);
    } else {
        let ch = replica.scan()?;
        report(&ch);
    }
    replica.save()?;
    log(format!("{} files in sync", replica.tracked()));
    let hub = Hub::new(replica);
    let server =
        Arc::new(Server { hub: hub.clone(), devices_path: expand(&config.devices), root, config: config.clone() });
    {
        let h = hub.clone();
        std::thread::spawn(move || {
            if let Err(e) = h.watch("server") {
                log(format!("the watcher stopped: {e}"));
            }
        });
    }
    {
        let h = hub.clone();
        std::thread::spawn(move || h.saver());
    }
    {
        let h = hub.clone();
        let d = "server".to_string();
        std::thread::spawn(move || {
            if let Err(e) = crate::local::serve(h, d) {
                log(format!("the editor socket stopped: {e}"));
            }
        });
    }
    {
        let s = server.clone();
        std::thread::spawn(move || s.history_writer());
    }
    let listener = TcpListener::bind(&config.listen)?;
    log(format!("listening on {}", config.listen));
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let s = server.clone();
        std::thread::spawn(move || {
            if let Err(e) = s.handle(stream) {
                log(format!("connection: {e}"));
            }
        });
    }
    Ok(())
}

impl Server {
    fn history_writer(&self) {
        loop {
            std::thread::sleep(Duration::from_secs(15));
            if self.hub.quiet_for() < Duration::from_secs(self.config.quiet_secs) {
                continue;
            }
            let devices = self.hub.take_devices();
            if devices.is_empty() {
                continue;
            }
            self.commit_now(&devices);
        }
    }

    fn commit_now(&self, devices: &BTreeSet<String>) {
        match history::commit(&self.root, devices, None) {
            Ok(Some(rev)) => {
                log(format!("history: committed {rev}"));
                if self.config.push
                    && let Err(e) = history::push(&self.root)
                {
                    log(format!("history: push failed (will retry after the next commit): {e}"));
                }
            }
            Ok(None) => {}
            Err(e) => log(format!("history: {e}")),
        }
    }

    fn handle(&self, mut stream: TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let head = net::read_head(&mut stream)?;
        if let Err(why) = self.admit(&head) {
            log(format!("refused {} {}: {why}", head.method, head.path));
            return net::respond(&mut stream, "403 Forbidden", "text/plain", &[], b"forbidden\n");
        }
        let upgrade = head.header("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
        if head.path == "/sync" && upgrade {
            let browser = head.header("origin").is_some();
            let ws = net::accept_ws(stream, &head)?;
            return self.session(ws, browser);
        }
        if head.method != "GET" {
            return net::respond(&mut stream, "405 Method Not Allowed", "text/plain", &[], b"");
        }
        let Some((_, ctype, body, gz)) =
            WEB.iter().find(|(p, ..)| *p == head.path || (head.path == "/index.html" && *p == "/"))
        else {
            return net::respond(&mut stream, "404 Not Found", "text/plain", &[], b"not found\n");
        };
        let mut nb = [0u8; 16];
        getrandom::fill(&mut nb).map_err(|e| io::Error::other(e.to_string()))?;
        let nonce: String = nb.iter().map(|b| format!("{b:02x}")).collect();
        let csp = CSP.replace("{nonce}", &nonce);
        let page;
        let body: &[u8] = if head.path == "/" || head.path == "/index.html" {
            page = String::from_utf8_lossy(body).replace("__CSP_NONCE__", &nonce);
            page.as_bytes()
        } else {
            body
        };
        let etag = format!("\"{}\"", &blake3::hash(body).to_hex()[..16]);
        let mut headers = vec![
            ("Content-Security-Policy", csp.as_str()),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            ("Cache-Control", "no-cache"),
            ("ETag", etag.as_str()),
            ("Vary", "Accept-Encoding"),
        ];
        if head.header("if-none-match") == Some(etag.as_str()) {
            return net::respond(&mut stream, "304 Not Modified", ctype, &headers, b"");
        }
        let gzip_ok = head.header("accept-encoding").is_some_and(|a| a.contains("gzip"));
        match gz {
            Some(z) if gzip_ok => {
                headers.push(("Content-Encoding", "gzip"));
                net::respond(&mut stream, "200 OK", ctype, &headers, z)
            }
            _ => net::respond(&mut stream, "200 OK", ctype, &headers, body),
        }
    }

    /// The tailnet login and, for browsers, the origin.
    fn admit(&self, head: &Head) -> Result<(), String> {
        if !self.config.allow_logins.is_empty() {
            let login = head.header("tailscale-user-login").unwrap_or("");
            if !self.config.allow_logins.iter().any(|l| l == login) {
                return Err(format!("tailnet login {login:?} is not allowed"));
            }
        }
        if let Some(origin) = head.header("origin")
            && self.config.origin.as_deref() != Some(origin)
        {
            return Err(format!("origin {origin} is not the web app's"));
        }
        Ok(())
    }

    fn session(&self, mut ws: WebSocket<TcpStream>, browser: bool) -> io::Result<()> {
        let Msg::Hello { proto: p, device, token, vv, rpc } = session::read_msg(&mut ws, Duration::from_secs(10))?
        else {
            return session::send_msg(&mut ws, &Msg::Error { message: "expected hello".into() });
        };
        if p != PROTOCOL {
            return session::send_msg(
                &mut ws,
                &Msg::Error { message: format!("protocol {p}; the server speaks {PROTOCOL}") },
            );
        }
        let verified = token.as_deref().and_then(|t| Devices::load(&self.devices_path).check(t));
        let name = match (&verified, browser) {
            (Some(n), _) => n.clone(),
            (None, true) => format!(
                "web:{}",
                device.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(32).collect::<String>()
            ),
            (None, false) => {
                log(format!("refused {device}: no valid device token"));
                return session::send_msg(&mut ws, &Msg::Error { message: "no valid device token".into() });
            }
        };
        let server_vv = self.hub.lock().ws.doc.oplog_vv();
        session::send_msg(&mut ws, &Msg::Welcome { vv: proto::vv_to_b64(&server_vv), device: name.clone() })?;
        let trusted = verified.is_some();
        if rpc {
            log(format!("{name}: method call"));
            loop {
                match session::read(&mut ws)? {
                    Some(tungstenite::Message::Text(t)) => {
                        if let Ok(Msg::Rpc { id, method, params }) = serde_json::from_str(&t) {
                            let r = self.call(&method, &params, trusted);
                            session::send_msg(&mut ws, &result(id, r))?;
                        }
                    }
                    Some(tungstenite::Message::Close(_)) => return Ok(()),
                    _ => {}
                }
            }
        }
        log(format!("{name} connected"));
        let mut peer = Peer::new(proto::vv_from_b64(&vv), &name, false);
        let out = session::run(&mut ws, &self.hub, &mut peer, |ws, m| {
            if let Msg::Rpc { id, method, params } = m {
                let r = self.call(&method, &params, trusted);
                session::send_msg(ws, &result(id, r))?;
            }
            Ok(())
        });
        log(format!("{name} disconnected"));
        out
    }

    fn call(&self, method: &str, params: &Value, trusted: bool) -> io::Result<Value> {
        let s = |k: &str| params.get(k).and_then(Value::as_str);
        let need_token = || {
            if trusted { Ok(()) } else { Err(io::Error::other(format!("{method} needs a device token"))) }
        };
        match method {
            "status" => {
                let r = self.hub.lock();
                Ok(json!({
                    "files": r.tracked(),
                    "quiet-secs": self.hub.quiet_for().as_secs(),
                    "site": self.config.site,
                    "deploy": self.config.deploy.keys().collect::<Vec<_>>(),
                }))
            }
            "history.log" => {
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                history::log(&self.root, s("path"), limit)
            }
            "history.diff" => Ok(Value::String(history::diff(&self.root, s("rev"), s("path"))?)),
            "history.commit" => {
                need_token()?;
                let mut devices = self.hub.take_devices();
                devices.insert("server".into());
                self.commit_now(&devices);
                Ok(Value::Null)
            }
            "history.label" => {
                need_token()?;
                let name = s("name").ok_or_else(|| io::Error::other("history.label needs a name"))?;
                Ok(Value::String(history::label(&self.root, name, s("message"))?))
            }
            "history.restore" => {
                need_token()?;
                let rev = s("rev").ok_or_else(|| io::Error::other("history.restore needs a rev"))?;
                Ok(Value::String(history::restore(&self.root, rev, s("path"))?))
            }
            "deploy" => {
                need_token()?;
                let target = s("target").ok_or_else(|| io::Error::other("deploy needs a target"))?;
                let dry = params.get("dry-run").and_then(Value::as_bool).unwrap_or(false);
                self.deploy(target, dry)
            }
            _ => Err(io::Error::other(format!("unknown method {method}"))),
        }
    }

    fn deploy(&self, target: &str, dry: bool) -> io::Result<Value> {
        let cmd = self.config.deploy.get(target).ok_or_else(|| {
            io::Error::other(format!(
                "no deploy target {target} (configured: {})",
                self.config.deploy.keys().cloned().collect::<Vec<_>>().join(", ")
            ))
        })?;
        let (prog, args) = cmd.split_first().ok_or_else(|| io::Error::other("empty deploy command"))?;
        let mut c = std::process::Command::new(prog);
        c.args(args).current_dir(&self.root);
        if dry {
            c.arg("--dry-run");
        }
        log(format!("deploy {target}{}", if dry { " (dry run)" } else { "" }));
        let out = c.output()?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok(json!({"ok": out.status.success(), "output": text}))
    }
}

fn result(id: u64, r: io::Result<Value>) -> Msg {
    match r {
        Ok(v) => Msg::RpcResult { id, ok: true, result: v },
        Err(e) => Msg::RpcResult { id, ok: false, result: Value::String(e.to_string()) },
    }
}
