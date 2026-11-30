//! The replica's local socket, for editors: one JSON request per line, one
//! JSON reply per line. It lives at a short path under
//! `~/.cache/helia/sync/` (Unix socket paths are limited to about 100
//! bytes), owner only; `.helia/sync/socket` in the tree names it.
//!
//! - `{"op": "edit", "path": P, "base": B, "text": T}`: the buffer `T` of
//!   file `P`, edited from `B` (what the buffer last had from the replica).
//!   Reply `{"ok": true, "text": M}`: the merged content, already on disk.
//! - `{"op": "ping"}`: reply `{"ok": true}`.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::hub::{Hub, log};
use crate::replica::Replica;

pub fn socket_path(hub: &Hub) -> camino::Utf8PathBuf {
    let id = blake3::hash(hub.root.as_str().as_bytes()).to_hex();
    crate::config::expand("~/.cache/helia/sync").join(format!("{}.sock", &id[..16]))
}

/// Serve the socket. Blocks.
pub fn serve(hub: Arc<Hub>, device: String) -> io::Result<()> {
    let path = socket_path(&hub);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let _ = std::fs::remove_file(&path);
    std::fs::set_permissions(path.parent().expect("has a parent"), std::fs::Permissions::from_mode(0o700))?;
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let pointer = Replica::state_dir(&hub.root).join("socket");
    std::fs::create_dir_all(Replica::state_dir(&hub.root))?;
    std::fs::write(&pointer, path.as_str())?;
    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let hub = hub.clone();
        let device = device.clone();
        std::thread::spawn(move || {
            if let Err(e) = handle(stream, &hub, &device) {
                log(format!("editor socket: {e}"));
            }
        });
    }
    Ok(())
}

fn handle(stream: UnixStream, hub: &Arc<Hub>, device: &str) -> io::Result<()> {
    let mut out = stream.try_clone()?;
    for line in BufReader::new(stream).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => answer(&req, hub, device),
            Err(e) => json!({"ok": false, "error": format!("bad request: {e}")}),
        };
        out.write_all(reply.to_string().as_bytes())?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}

fn answer(req: &Value, hub: &Arc<Hub>, device: &str) -> Value {
    let s = |k: &str| req.get(k).and_then(Value::as_str);
    match s("op") {
        Some("ping") => json!({"ok": true}),
        Some("edit") => {
            let (Some(path), Some(base), Some(text)) = (s("path"), s("base"), s("text")) else {
                return json!({"ok": false, "error": "edit needs path, base and text"});
            };
            match hub.with(device, |r| r.edit_from(path, base, text)) {
                Ok(merged) => json!({"ok": true, "text": merged}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            }
        }
        _ => json!({"ok": false, "error": "unknown op"}),
    }
}
