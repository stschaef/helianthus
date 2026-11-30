//! JSON-RPC over HTTP (`POST /api`) and notifications as server-sent
//! events (`GET /api/events`), for `helia serve`.
//!
//! The HTTP server itself (loopback only) lives in `helia-cli`; it hands API
//! requests to [`Daemon::http_api`] and event streams to
//! [`Daemon::http_events`]. Guards, in order:
//!
//! 1. `Host` must name a loopback address (`127.0.0.1`, `localhost`,
//!    `[::1]`), which defeats DNS rebinding;
//! 2. an `Origin` header, when present, must be a loopback origin;
//! 3. `POST /api` requires `Content-Type: application/json`, so a
//!    cross-site page cannot send a CORS "simple request";
//! 4. mutating methods are refused (`-32001`) unless `--allow-edit`.

use std::io::Write;
use std::net::TcpStream;
use std::sync::Mutex;

use serde_json::json;

use crate::protocol::{RpcError, codes};
use crate::server::{CallCtx, Daemon, error_response};

/// An HTTP request as parsed by the server.
#[derive(Clone, Copy, Debug)]
pub struct HttpRequest<'a> {
    pub method: &'a str,
    /// The path without query string.
    pub path: &'a str,
    /// Header names and values.
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

/// A response to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

fn is_loopback_host(hostport: &str) -> bool {
    let host = if let Some(rest) = hostport.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        hostport.rsplit_once(':').map(|(h, _)| h).unwrap_or(hostport)
    };
    let host = host.to_ascii_lowercase();
    host == "localhost" || host == "::1" || host.starts_with("127.")
}

/// Check `Host` and `Origin` (see the module documentation).
pub fn check_request_origin(headers: &[(String, String)]) -> Result<(), String> {
    if let Some(h) = header(headers, "host")
        && !is_loopback_host(h)
    {
        return Err(format!("refusing request for host {h:?} (the API answers loopback hosts only)"));
    }
    if let Some(o) = header(headers, "origin") {
        let hostport = o.strip_prefix("http://").or_else(|| o.strip_prefix("https://"));
        if !hostport.is_some_and(|hp| is_loopback_host(hp.trim_end_matches('/'))) {
            return Err(format!("refusing cross-origin request from {o:?}"));
        }
    }
    Ok(())
}

fn rpc_error(status: u16, code: i64, msg: impl Into<String>) -> HttpResponse {
    let body =
        serde_json::to_vec(&error_response(serde_json::Value::Null, RpcError::new(code, msg))).unwrap_or_default();
    HttpResponse { status, content_type: "application/json", body }
}

impl Daemon {
    /// Answer a request for `/api` (JSON-RPC over `POST`). `allow_edit`
    /// enables the mutating methods.
    pub fn http_api(&self, req: &HttpRequest<'_>, allow_edit: bool) -> HttpResponse {
        if let Err(msg) = check_request_origin(req.headers) {
            return rpc_error(403, codes::FORBIDDEN, msg);
        }
        match (req.method, req.path) {
            ("POST", "/api") => {
                let ct = header(req.headers, "content-type").unwrap_or("");
                if !ct.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json")) {
                    return rpc_error(415, codes::INVALID_REQUEST, "POST /api requires Content-Type: application/json");
                }
                match self.handle_text(req.body, &CallCtx::http(allow_edit)) {
                    Some(body) => HttpResponse { status: 200, content_type: "application/json", body },
                    None => HttpResponse { status: 204, content_type: "application/json", body: vec![] },
                }
            }
            (_, "/api") => rpc_error(405, codes::INVALID_REQUEST, "use POST /api with a JSON-RPC 2.0 body"),
            ("GET", "/api/events") => {
                rpc_error(400, codes::INVALID_REQUEST, "/api/events is a server-sent event stream (use EventSource)")
            }
            _ => rpc_error(404, codes::METHOD_NOT_FOUND, format!("no API endpoint {}", req.path)),
        }
    }

    /// Serve `GET /api/events`: write the response head, then every
    /// notification as a server-sent event (`event: <method>`, `data:
    /// <params JSON>`). Returns at once; the daemon keeps the stream until
    /// a write fails (the client went away).
    pub fn http_events(&self, mut stream: TcpStream, headers: &[(String, String)]) {
        if let Err(msg) = check_request_origin(headers) {
            let r = rpc_error(403, codes::FORBIDDEN, msg);
            let _ = write!(
                stream,
                "HTTP/1.1 403 Forbidden\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                r.content_type,
                r.body.len()
            );
            let _ = stream.write_all(&r.body);
            return;
        }
        let hello = json!({ "ready": self.is_ready() });
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n: helia daemon events\n\nevent: subscribed\ndata: {hello}\n\n"
        );
        if stream.write_all(head.as_bytes()).and_then(|_| stream.flush()).is_err() {
            return;
        }
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));
        let stream = Mutex::new(stream);
        self.subscribe(Box::new(move |n| {
            let data = serde_json::to_string(&n.params).unwrap_or_default();
            let msg = format!("event: {}\ndata: {data}\n\n", n.method);
            let mut s = stream.lock().unwrap_or_else(|e| e.into_inner());
            s.write_all(msg.as_bytes()).and_then(|_| s.flush()).is_ok()
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn origin_checks() {
        assert!(check_request_origin(&h(&[("Host", "127.0.0.1:1313")])).is_ok());
        assert!(check_request_origin(&h(&[("Host", "localhost:1313"), ("Origin", "http://localhost:1313")])).is_ok());
        assert!(check_request_origin(&h(&[("Host", "[::1]:80")])).is_ok());
        assert!(check_request_origin(&h(&[])).is_ok());
        assert!(check_request_origin(&h(&[("Host", "evil.example:1313")])).is_err());
        assert!(check_request_origin(&h(&[("Host", "127.0.0.1:1"), ("Origin", "https://evil.example")])).is_err());
        assert!(check_request_origin(&h(&[("Host", "127.0.0.1:1"), ("Origin", "null")])).is_err());
    }
}
