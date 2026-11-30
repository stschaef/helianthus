//! A minimal loopback HTTP server for `helia serve`: static files from the
//! profile's output directory, live reload over server-sent events at
//! `/_helia/live`, and the daemon's JSON-RPC endpoint at `/api` (with its
//! notification stream at `/api/events`), served by `helia_daemon`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};

/// Script injected into served HTML pages: reload on a `reload` event, and
/// when the stream reconnects after losing the server (a restarted `helia
/// serve` has rebuilt the page, but has no event to send for it).
const LIVE_JS: &str = "<script>(function(){try{var s=new EventSource('/_helia/live'),lost=false;s.onmessage=function(e){if(e.data==='reload')location.reload()};s.onerror=function(){lost=true};s.onopen=function(){if(lost)location.reload()}}catch(e){}})()</script>";

/// Injected into served HTML pages under `--allow-edit`.
const EDIT_MARKER: &str = "<meta name=\"helia-api\" content=\"edit\">\n";
/// Injected into served HTML pages without `--allow-edit`: the daemon API
/// answers read-only methods (`ref.search`; the widget runtime's `api.served`).
const READ_MARKER: &str = "<meta name=\"helia-api\" content=\"read\">\n";

#[derive(Clone)]
pub struct Server {
    inner: Arc<Inner>,
}

struct Inner {
    port: u16,
    dir: Utf8PathBuf,
    clients: Mutex<Vec<TcpStream>>,
    /// The daemon answering `/api`, and whether mutating methods are allowed.
    api: Option<(helia_daemon::Daemon, bool)>,
}

impl Server {
    /// Bind `127.0.0.1:port` (0 picks a free port) and serve `dir`; `/api`
    /// is answered by `api` (the daemon and `--allow-edit`).
    pub fn start(port: u16, dir: Utf8PathBuf, api: Option<(helia_daemon::Daemon, bool)>) -> std::io::Result<Server> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let server = Server { inner: Arc::new(Inner { port, dir, clients: Mutex::new(vec![]), api }) };
        let s = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let s = s.clone();
                std::thread::spawn(move || s.handle(stream));
            }
        });
        Ok(server)
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.inner.port)
    }

    /// Tell every connected page to reload.
    pub fn notify_reload(&self) {
        let mut clients = self.inner.clients.lock().expect("clients lock");
        clients.retain_mut(|c| c.write_all(b"data: reload\n\n").and_then(|_| c.flush()).is_ok());
    }

    fn handle(&self, mut stream: TcpStream) {
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        });
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("/").to_string();
        let mut content_length = 0usize;
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).is_err() || h == "\r\n" || h == "\n" || h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let path = target.split(['?', '#']).next().unwrap_or("/").to_string();
        if path == "/_helia/live" {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n: connected\n\n",
            );
            let _ = stream.flush();
            self.inner.clients.lock().expect("clients lock").push(stream);
            return;
        }
        if path == "/api" || path.starts_with("/api/") {
            let Some((daemon, allow_edit)) = &self.inner.api else {
                respond(
                    &mut stream,
                    501,
                    "application/json",
                    br#"{"jsonrpc":"2.0","error":{"code":-32601,"message":"no daemon API on this server"},"id":null}"#,
                );
                return;
            };
            if method == "GET" && path == "/api/events" {
                daemon.http_events(stream, &headers);
                return;
            }
            let mut body = vec![0u8; content_length.min(16 << 20)];
            let _ = reader.read_exact(&mut body);
            let req = helia_daemon::HttpRequest { method: &method, path: &path, headers: &headers, body: &body };
            let r = daemon.http_api(&req, *allow_edit);
            respond(&mut stream, r.status, r.content_type, &r.body);
            return;
        }
        if method != "GET" && method != "HEAD" {
            respond(&mut stream, 405, "text/plain", b"method not allowed");
            return;
        }
        match self.resolve(&path) {
            Some(file) => match std::fs::read(&file) {
                Ok(mut bytes) => {
                    let ct = content_type(&file);
                    if ct.starts_with("text/html") {
                        let s = String::from_utf8_lossy(&bytes).into_owned();
                        let mut s = match s.rfind("</body>") {
                            Some(i) => format!("{}{LIVE_JS}{}", &s[..i], &s[i..]),
                            None => s + LIVE_JS,
                        };
                        // Tell widgets they can write back through /api
                        // (the widget runtime's `api.canEdit`).
                        let marker = match self.inner.api {
                            Some((_, true)) => Some(EDIT_MARKER),
                            Some((_, false)) => Some(READ_MARKER),
                            None => None,
                        };
                        if let Some(m) = marker
                            && let Some(i) = s.find("</head>")
                        {
                            s.insert_str(i, m);
                        }
                        bytes = s.into_bytes();
                    }
                    if method == "HEAD" {
                        bytes.clear();
                    }
                    respond(&mut stream, 200, ct, &bytes)
                }
                Err(_) => respond(&mut stream, 404, "text/plain", b"not found"),
            },
            None => respond(&mut stream, 404, "text/plain", b"not found"),
        }
    }

    fn resolve(&self, url_path: &str) -> Option<Utf8PathBuf> {
        let decoded = percent_decode(url_path);
        let rel = decoded.trim_start_matches('/');
        if rel.split('/').any(|c| c == "..") {
            return None;
        }
        let base = &self.inner.dir;
        let p = base.join(rel);
        if p.is_file() {
            return Some(p);
        }
        if p.is_dir() && p.join("index.html").is_file() {
            return Some(p.join("index.html"));
        }
        let html = base.join(format!("{}.html", rel.trim_end_matches('/')));
        if html.is_file() {
            return Some(html);
        }
        if rel.is_empty() {
            // No index page: list the pages.
            return first_html(base);
        }
        None
    }
}

fn first_html(dir: &Utf8Path) -> Option<Utf8PathBuf> {
    let mut v: Vec<_> = dir
        .read_dir_utf8()
        .ok()?
        .flatten()
        .map(|e| e.path().to_owned())
        .filter(|p| p.extension() == Some("html"))
        .collect();
    v.sort();
    v.into_iter().next()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..(i + 3).min(b.len())]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn content_type(p: &Utf8Path) -> &'static str {
    match p.extension().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "xml" => "application/xml",
        // Browsers apply an `<?xml-stylesheet?>` only when it is served as XML.
        "xsl" | "xslt" => "text/xsl",
        "ics" => "text/calendar; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

fn respond(stream: &mut TcpStream, status: u16, ct: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        415 => "Unsupported Media Type",
        501 => "Not Implemented",
        _ => "Status",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::content_type;
    use camino::Utf8Path;

    #[test]
    fn prebuilt_pages_get_usable_types() {
        // An XML page styled by XSLT (a Forester deck under `[project] static`).
        assert_eq!(content_type(Utf8Path::new("deck/index.xml")), "application/xml");
        assert_eq!(content_type(Utf8Path::new("default.xsl")), "text/xsl");
        assert_eq!(content_type(Utf8Path::new("fonts/a.woff")), "font/woff");
        assert_eq!(content_type(Utf8Path::new("fonts/a.ttf")), "font/ttf");
    }
}
