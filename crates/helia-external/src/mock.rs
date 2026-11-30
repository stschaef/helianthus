//! A tiny HTTP/1.1 server serving canned responses, for tests (this crate's
//! and helia-cli's). Counts every connection so tests can assert that a build
//! made none.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// What holds a route's answer back until a test opens it ([`Route::held`]):
/// a request seen while it is shut waits, so that a test can do something
/// while a client is in the middle of a fetch.
#[derive(Clone, Debug, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    /// A shut gate.
    pub fn new() -> Gate {
        Gate::default()
    }

    /// Let every answer waiting at it, and every later one, go.
    pub fn open(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }

    fn wait(&self) {
        let mut open = self.0.0.lock().unwrap();
        while !*open {
            open = self.0.1.wait(open).unwrap();
        }
    }
}

/// A canned response.
#[derive(Clone, Debug)]
pub struct Route {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
    /// Answered only once this is open.
    pub gate: Option<Gate>,
}

impl Route {
    pub fn ok(content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Route { status: 200, content_type: content_type.into(), body: body.into(), headers: vec![], gate: None }
    }
    pub fn status(status: u16) -> Self {
        Route { status, content_type: "text/plain".into(), body: vec![], headers: vec![], gate: None }
    }
    pub fn redirect(to: &str) -> Self {
        Route {
            status: 302,
            content_type: "text/plain".into(),
            body: vec![],
            headers: vec![("Location".into(), to.into())],
            gate: None,
        }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    /// Answer only once `gate` is open.
    pub fn held(mut self, gate: &Gate) -> Self {
        self.gate = Some(gate.clone());
        self
    }
}

/// A recorded request.
#[derive(Clone, Debug)]
pub struct Seen {
    pub path: String,
    pub headers: Vec<(String, String)>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

struct State {
    routes: Mutex<HashMap<String, Route>>,
    seen: Mutex<Vec<Seen>>,
    connections: AtomicUsize,
    stop: AtomicBool,
}

/// The server; stops when dropped.
pub struct MockServer {
    addr: String,
    state: Arc<State>,
}

impl MockServer {
    pub fn start() -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(State {
            routes: Mutex::new(HashMap::new()),
            seen: Mutex::new(Vec::new()),
            connections: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let st = state.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if st.stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                st.connections.fetch_add(1, Ordering::SeqCst);
                let st = st.clone();
                std::thread::spawn(move || {
                    let _ = serve(conn, &st);
                });
            }
        });
        MockServer { addr, state }
    }

    /// `http://127.0.0.1:PORT`.
    pub fn url(&self) -> &str {
        &self.addr
    }

    /// Serve `route` at `path` (path plus query, exactly as requested;
    /// `PATH?*` matches any query of `PATH` when there is no exact route).
    pub fn route(&self, path: &str, route: Route) -> &Self {
        self.state.routes.lock().unwrap().insert(path.to_string(), route);
        self
    }

    pub fn connections(&self) -> usize {
        self.state.connections.load(Ordering::SeqCst)
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.state.seen.lock().unwrap().clone()
    }

    pub fn paths(&self) -> Vec<String> {
        self.seen().into_iter().map(|s| s.path).collect()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop.
        let _ = TcpStream::connect(self.addr.trim_start_matches("http://"));
    }
}

fn serve(conn: TcpStream, st: &State) -> std::io::Result<()> {
    let mut reader = BufReader::new(conn.try_clone()?);
    {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut parts = line.split_whitespace();
        let _method = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("/").to_string();
        let mut headers = Vec::new();
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h)? == 0 {
                return Ok(());
            }
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap_or(0);
                }
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if len > 0 {
            let mut body = vec![0; len];
            reader.read_exact(&mut body)?;
        }
        let seen = Seen { path: path.clone(), headers };
        let inm = seen.header("if-none-match").map(str::to_string);
        st.seen.lock().unwrap().push(seen);
        // Exact path and query first, then `PATH?*` (any query).
        let route = {
            let routes = st.routes.lock().unwrap();
            routes.get(&path).cloned().or_else(|| {
                let bare = path.split('?').next().unwrap_or(&path);
                routes.get(&format!("{bare}?*")).cloned()
            })
        };
        if let Some(gate) = route.as_ref().and_then(|r| r.gate.as_ref()) {
            gate.wait();
        }
        let mut w = conn.try_clone()?;
        let (status, ctype, body, extra) = match route {
            Some(r) => {
                let etag = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("etag")).map(|(_, v)| v.clone());
                if etag.is_some() && etag == inm {
                    (304, r.content_type, vec![], r.headers)
                } else {
                    (r.status, r.content_type, r.body, r.headers)
                }
            }
            None => (404, "text/plain".to_string(), b"not found".to_vec(), vec![]),
        };
        let reason = match status {
            200 => "OK",
            302 => "Found",
            304 => "Not Modified",
            404 => "Not Found",
            _ => "Status",
        };
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in extra {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        w.write_all(head.as_bytes())?;
        w.write_all(&body)?;
        w.flush()?;
        Ok(())
    }
}
