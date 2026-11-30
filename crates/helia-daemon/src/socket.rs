//! The Unix-socket transport: socket location, stale-socket detection,
//! the accept loop and per-connection request handling.

use std::io::{self, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use camino::{Utf8Path, Utf8PathBuf};

use crate::framing::{Framing, read_message, write_message};
use crate::protocol::Notification;
use crate::server::{CallCtx, ConnSink, Daemon, lock};

/// Default socket of a project: `<root>/.helia/daemon.sock`.
pub fn default_socket(root: &Utf8Path) -> Utf8PathBuf {
    helia_core::naming::state_dir(root).join("daemon.sock")
}

/// What is at a socket path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketState {
    /// Nothing there.
    Absent,
    /// A daemon accepts connections.
    Live,
    /// A file that nobody listens on (a daemon that died).
    Stale,
}

/// Probe a socket path.
pub fn probe(path: &Utf8Path) -> SocketState {
    if std::fs::symlink_metadata(path).is_err() {
        return SocketState::Absent;
    }
    match UnixStream::connect(path) {
        Ok(_) => SocketState::Live,
        Err(_) => SocketState::Stale,
    }
}

static CONN_IDS: AtomicU64 = AtomicU64::new(1);

/// A listening socket. Dropping it (or [`Listener::close`]) stops
/// accepting, and removes the socket file.
pub struct Listener {
    path: Utf8PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    daemon: Daemon,
}

impl Listener {
    /// The socket path.
    pub fn path(&self) -> &Utf8Path {
        &self.path
    }

    /// Stop accepting and remove the socket file.
    pub fn close(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        // Wake the accept loop.
        let _ = UnixStream::connect(&self.path);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
        let mut s = lock(&self.daemon.shared.socket);
        if s.as_deref() == Some(self.path.as_path()) {
            *s = None;
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Daemon {
    /// Listen on a Unix socket (created with mode 0600; the parent
    /// directory is created if needed). A stale socket file is replaced;
    /// a live one is an `AddrInUse` error.
    pub fn listen(&self, path: impl AsRef<Utf8Path>) -> io::Result<Listener> {
        let path = path.as_ref().to_owned();
        match probe(&path) {
            SocketState::Live => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("a daemon is already listening on {path}"),
                ));
            }
            SocketState::Stale => std::fs::remove_file(&path)?,
            SocketState::Absent => {}
        }
        if let Some(dir) = path.parent()
            && !dir.as_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        // Create the socket with no group/other permissions from the start.
        // SAFETY: umask is process-wide but has no memory-safety concerns.
        let old = unsafe { libc::umask(0o077) };
        let res = UnixListener::bind(&path);
        // SAFETY: as above.
        unsafe { libc::umask(old) };
        let listener = res?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        *lock(&self.shared.socket) = Some(path.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let d = self.clone();
        let thread = std::thread::Builder::new().name("helia-daemon-accept".into()).spawn(move || {
            for stream in listener.incoming() {
                if stop2.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let d = d.clone();
                let _ =
                    std::thread::Builder::new().name("helia-daemon-conn".into()).spawn(move || serve_conn(d, stream));
            }
        })?;
        Ok(Listener { path, stop, thread: Some(thread), daemon: self.clone() })
    }
}

/// The writing half of a connection, shared by the request loop and the
/// notification fan-out.
struct Conn {
    id: u64,
    writer: Mutex<UnixStream>,
    framing: Mutex<Framing>,
    open: AtomicBool,
}

impl Conn {
    fn write(&self, body: &[u8]) -> bool {
        if !self.open.load(Ordering::SeqCst) {
            return false;
        }
        let framing = *lock(&self.framing);
        // Content-Length counts bytes; clients that count characters (such
        // as the Emacs client, which decodes before framing) stay in sync
        // when the body is pure ASCII.
        let escaped;
        let body = if framing == Framing::ContentLength && !body.is_ascii() {
            escaped = crate::framing::ascii_json(body);
            &escaped[..]
        } else {
            body
        };
        match write_message(&mut *lock(&self.writer), framing, body) {
            Ok(()) => true,
            Err(e) => {
                if self.open.swap(false, Ordering::SeqCst) {
                    eprintln!("helia daemon: closing connection {}: {e}", self.id);
                }
                false
            }
        }
    }
}

impl ConnSink for Conn {
    fn send(&self, n: &Notification) -> bool {
        self.write(&serde_json::to_vec(&n.to_json()).unwrap_or_default())
    }

    fn conn_id(&self) -> u64 {
        self.id
    }
}

fn serve_conn(d: Daemon, stream: UnixStream) {
    let Ok(w) = stream.try_clone() else { return };
    // A client that stops reading must not stall notifications for others.
    let _ = w.set_write_timeout(Some(std::time::Duration::from_secs(10)));
    let conn = Arc::new(Conn {
        id: CONN_IDS.fetch_add(1, Ordering::Relaxed),
        writer: Mutex::new(w),
        framing: Mutex::new(Framing::Newline),
        open: AtomicBool::new(true),
    });
    let ctx = CallCtx { allow_mutation: true, http: false, conn: Some(conn.clone()) };
    let mut reader = BufReader::new(stream);
    loop {
        let (framing, body) = match read_message(&mut reader) {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                // Framing is lost; report once and close.
                let err = crate::protocol::RpcError::new(crate::protocol::codes::PARSE_ERROR, e.to_string());
                let v = crate::server::error_response(serde_json::Value::Null, err);
                conn.write(&serde_json::to_vec(&v).unwrap_or_default());
                break;
            }
            Err(e) => {
                eprintln!("helia daemon: closing connection {}: {e}", conn.id);
                break;
            }
        };
        *lock(&conn.framing) = framing;
        if let Some(resp) = d.handle_text(&body, &ctx)
            && !conn.write(&resp)
        {
            break;
        }
    }
    conn.open.store(false, Ordering::SeqCst);
    d.remove_conn(conn.id);
}
