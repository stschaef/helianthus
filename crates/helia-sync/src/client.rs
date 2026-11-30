//! A device's replica: keeps the local tree in sync with the server,
//! reconnecting whenever the connection drops. Edits made offline are
//! merged when it comes back.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::config::{ClientConfig, expand};
use crate::hub::{Hub, log, report};
use crate::net;
use crate::proto::{self, Msg, PROTOCOL};
use crate::replica::Replica;
use crate::session::{self, Peer};

/// Run the replica. Blocks.
pub fn run(config: &ClientConfig) -> io::Result<()> {
    let root = expand(&config.root);
    let token = config.token()?;
    let mut replica = Replica::open(&root, &config.device)?;
    if replica.joined() {
        let ch = replica.scan()?;
        report(&ch);
        replica.save()?;
    } else {
        log(format!("{root} joins on first contact with the server"));
    }
    let hub = Hub::new(replica);
    {
        let h = hub.clone();
        let d = config.device.clone();
        std::thread::spawn(move || {
            if let Err(e) = h.watch(&d) {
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
        let d = config.device.clone();
        std::thread::spawn(move || {
            if let Err(e) = crate::local::serve(h, d) {
                log(format!("the editor socket stopped: {e}"));
            }
        });
    }
    let mut backoff = Duration::from_secs(1);
    loop {
        match connect_once(config, &token, &hub) {
            Ok(()) => backoff = Duration::from_secs(1),
            Err(e) => log(format!("{}: {e}; retrying in {}s", config.server, backoff.as_secs())),
        }
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

fn connect_once(config: &ClientConfig, token: &str, hub: &Arc<Hub>) -> io::Result<()> {
    let mut ws = net::connect(&config.server)?;
    let vv = hub.lock().ws.doc.oplog_vv();
    session::send_msg(
        &mut ws,
        &Msg::Hello {
            proto: PROTOCOL,
            device: config.device.clone(),
            token: Some(token.to_string()),
            vv: proto::vv_to_b64(&vv),
            rpc: false,
        },
    )?;
    let server_vv = match session::read_msg(&mut ws, Duration::from_secs(30))? {
        Msg::Welcome { vv, .. } => proto::vv_from_b64(&vv),
        Msg::Error { message } => return Err(io::Error::other(message)),
        m => return Err(io::Error::other(format!("expected welcome, got {m:?}"))),
    };
    log(format!("connected to {}", config.server));
    let joined = hub.lock().joined();
    let mut peer = Peer::new(server_vv, "server", true);
    if !joined {
        // Nothing to send until the server's state has arrived.
        peer.vv = hub.lock().ws.doc.oplog_vv();
    }
    session::run(&mut ws, hub, &mut peer, |_, m| {
        if let Msg::Error { message } = m {
            return Err(io::Error::other(message));
        }
        Ok(())
    })
}

/// Call a server method (`helia history`, `helia deploy`).
pub fn call(config: &ClientConfig, method: &str, params: Value, wait: Duration) -> io::Result<Value> {
    let mut ws = net::connect(&config.server)?;
    session::send_msg(
        &mut ws,
        &Msg::Hello {
            proto: PROTOCOL,
            device: config.device.clone(),
            token: Some(config.token()?),
            vv: String::new(),
            rpc: true,
        },
    )?;
    match session::read_msg(&mut ws, Duration::from_secs(30))? {
        Msg::Welcome { .. } => {}
        Msg::Error { message } => return Err(io::Error::other(message)),
        m => return Err(io::Error::other(format!("expected welcome, got {m:?}"))),
    }
    session::send_msg(&mut ws, &Msg::Rpc { id: 1, method: method.to_string(), params })?;
    let out = match session::read_msg(&mut ws, wait)? {
        Msg::RpcResult { ok: true, result, .. } => Ok(result),
        Msg::RpcResult { ok: false, result, .. } => {
            Err(io::Error::other(result.as_str().map(str::to_string).unwrap_or_else(|| result.to_string())))
        }
        m => Err(io::Error::other(format!("unexpected reply {m:?}"))),
    };
    let _ = ws.close(None);
    out
}
