//! Transport: WebSocket clients over plain TCP or TLS (rustls, ring, the
//! webpki roots that `tailscale serve` certificates chain to), and the
//! request head of the server's minimal HTTP.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use tungstenite::WebSocket;
use tungstenite::protocol::WebSocketConfig;

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// Frames up to 256 MB: a PDF is sent whole.
pub fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20))
}

/// The poll interval of sessions: reads time out after it.
pub const POLL: Duration = Duration::from_millis(100);

struct Url {
    tls: bool,
    host: String,
    port: u16,
}

fn parse_url(url: &str) -> io::Result<Url> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, format!("not a ws:// or wss:// URL: {url}"));
    let (tls, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err(bad());
    };
    let hostport = rest.split('/').next().ok_or_else(bad)?;
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().map_err(|_| bad())?),
        None => (hostport.to_string(), if tls { 443 } else { 80 }),
    };
    Ok(Url { tls, host, port })
}

/// Connect to a `ws://` or `wss://` URL.
pub fn connect(url: &str) -> io::Result<WebSocket<Stream>> {
    let u = parse_url(url)?;
    let tcp = TcpStream::connect((u.host.as_str(), u.port))?;
    tcp.set_nodelay(true)?;
    let stream = if u.tls {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(u.host.clone()).map_err(io::Error::other)?;
        let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(io::Error::other)?;
        Stream::Tls(Box::new(rustls::StreamOwned::new(conn, tcp.try_clone()?)))
    } else {
        Stream::Plain(tcp.try_clone()?)
    };
    let (ws, _) = tungstenite::client::client_with_config(url, stream, Some(ws_config()))
        .map_err(|e| io::Error::other(format!("{url}: {e}")))?;
    tcp.set_read_timeout(Some(POLL))?;
    Ok(ws)
}

/// Whether a read error only means nothing arrived within [`POLL`].
pub fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

/// A parsed HTTP request head.
pub struct Head {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Read a request head (up to the blank line, at most 16 KB) without
/// reading past it.
pub fn read_head(s: &mut TcpStream) -> io::Result<Head> {
    let mut buf = Vec::with_capacity(1024);
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if buf.len() > 16 << 10 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "request head too long"));
        }
        if s.read(&mut b)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed"));
        }
        buf.push(b[0]);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/").to_string();
    let headers =
        lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    Ok(Head { method, path, headers })
}

pub fn respond(s: &mut TcpStream, status: &str, ctype: &str, extra: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    s.flush()
}

/// Complete a WebSocket upgrade for `head` on `s`.
pub fn accept_ws(mut s: TcpStream, head: &Head) -> io::Result<WebSocket<TcpStream>> {
    let key = head
        .header("sec-websocket-key")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no Sec-WebSocket-Key"))?;
    let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    s.write_all(resp.as_bytes())?;
    s.set_read_timeout(Some(POLL))?;
    s.set_nodelay(true)?;
    Ok(WebSocket::from_raw_socket(s, tungstenite::protocol::Role::Server, Some(ws_config())))
}
