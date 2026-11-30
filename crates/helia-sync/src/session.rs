//! One sync session, the same at both ends: send the updates and blobs the
//! peer lacks as the document changes, import what arrives, ask for
//! missing blobs.

use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use loro::{ExportMode, VersionVector};
use tungstenite::{Message, WebSocket};

use crate::hub::{Hub, log, report};
use crate::proto::{self, Frame, Msg};

pub struct Peer {
    /// What the peer is known to have.
    pub vv: VersionVector,
    /// The peer's device name, for history.
    pub device: String,
    /// Whether to push new local blobs before the updates naming them (the
    /// client does; the server answers `want`s).
    pub push_blobs: bool,
    sent_version: u64,
    wanted: BTreeSet<String>,
    last_want: Instant,
    last_ping: Instant,
}

impl Peer {
    pub fn new(vv: VersionVector, device: &str, push_blobs: bool) -> Peer {
        Peer {
            vv,
            device: device.to_string(),
            push_blobs,
            sent_version: 0,
            wanted: BTreeSet::new(),
            last_want: Instant::now(),
            last_ping: Instant::now(),
        }
    }
}

fn io_err(e: tungstenite::Error) -> io::Error {
    match e {
        tungstenite::Error::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

pub fn send<S: Read + Write>(ws: &mut WebSocket<S>, m: Message) -> io::Result<()> {
    ws.send(m).map_err(io_err)
}

pub fn send_msg<S: Read + Write>(ws: &mut WebSocket<S>, m: &Msg) -> io::Result<()> {
    send(ws, Message::text(m.to_text()))
}

/// Read one message, `None` when nothing arrived within the poll interval.
pub fn read<S: Read + Write>(ws: &mut WebSocket<S>) -> io::Result<Option<Message>> {
    match ws.read() {
        Ok(m) => Ok(Some(m)),
        Err(e) if crate::net::is_timeout(&e) => Ok(None),
        Err(e) => Err(io_err(e)),
    }
}

/// Wait up to `limit` for a text message.
pub fn read_msg<S: Read + Write>(ws: &mut WebSocket<S>, limit: Duration) -> io::Result<Msg> {
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if let Some(Message::Text(t)) = read(ws)? {
            return serde_json::from_str(&t).map_err(|e| io::Error::other(format!("bad message: {e}")));
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "no reply"))
}

fn want<S: Read + Write>(ws: &mut WebSocket<S>, peer: &mut Peer, wanted: Vec<String>) -> io::Result<()> {
    peer.wanted = wanted.into_iter().collect();
    peer.last_want = Instant::now();
    if !peer.wanted.is_empty() {
        send_msg(ws, &Msg::Want { hashes: peer.wanted.iter().cloned().collect() })?;
    }
    Ok(())
}

/// Run a session until the peer closes it or the connection fails. Text
/// messages other than `want` go to `on_msg`.
pub fn run<S: Read + Write>(
    ws: &mut WebSocket<S>,
    hub: &Arc<Hub>,
    peer: &mut Peer,
    mut on_msg: impl FnMut(&mut WebSocket<S>, Msg) -> io::Result<()>,
) -> io::Result<()> {
    loop {
        match read(ws)? {
            None => {}
            Some(Message::Binary(b)) => match proto::parse_frame(&b) {
                Some(Frame::Updates(u)) => {
                    let device = peer.device.clone();
                    let res = hub.with(&device, |r| r.import(u));
                    if let Some(v) = proto::end_vv(u) {
                        peer.vv.merge(&v);
                    }
                    match res {
                        Ok(ch) => {
                            report(&ch);
                            want(ws, peer, ch.wanted)?;
                        }
                        Err(e) => log(format!("importing from {}: {e}", peer.device)),
                    }
                }
                Some(Frame::Blob(h, bytes)) => {
                    let device = peer.device.clone();
                    let res = hub.with(&device, |r| {
                        if r.receive_blob(h, bytes.to_vec()) { r.materialize().map(Some) } else { Ok(None) }
                    });
                    match res {
                        Ok(Some(ch)) => {
                            report(&ch);
                            want(ws, peer, ch.wanted)?;
                        }
                        Ok(None) => log(format!("{} sent a blob that does not match its hash", peer.device)),
                        Err(e) => log(format!("writing a blob from {}: {e}", peer.device)),
                    }
                }
                None => log(format!("{} sent an unknown frame", peer.device)),
            },
            Some(Message::Text(t)) => match serde_json::from_str::<Msg>(&t) {
                Ok(Msg::Want { hashes }) => {
                    for h in hashes.iter().take(10_000) {
                        let b = hub.lock().blob(h);
                        if let Some(b) = b {
                            send(ws, Message::binary(proto::blob_frame(h, &b)))?;
                        }
                    }
                }
                Ok(m) => on_msg(ws, m)?,
                Err(e) => log(format!("{} sent a bad message: {e}", peer.device)),
            },
            Some(Message::Close(_)) => return Ok(()),
            Some(_) => {}
        }
        let version = hub.version();
        if version != peer.sent_version {
            peer.sent_version = version;
            let (blobs, update) = {
                let mut r = hub.lock();
                let blobs: Vec<(String, Vec<u8>)> = if peer.push_blobs {
                    r.take_new_blobs().into_iter().filter_map(|h| r.blob(&h).map(|b| (h, b))).collect()
                } else {
                    Vec::new()
                };
                let vv = r.ws.doc.oplog_vv();
                let update = if peer.vv.includes_vv(&vv) {
                    None
                } else {
                    // A peer with nothing gets a snapshot: it loads far faster
                    // than replaying every operation.
                    let mode = if peer.vv.is_empty() { ExportMode::Snapshot } else { ExportMode::updates(&peer.vv) };
                    let u = r.ws.doc.export(mode).map_err(io::Error::other)?;
                    peer.vv.merge(&vv);
                    Some(u)
                };
                (blobs, update)
            };
            for (h, b) in blobs {
                send(ws, Message::binary(proto::blob_frame(&h, &b)))?;
            }
            if let Some(u) = update {
                send(ws, Message::binary(proto::updates_frame(&u)))?;
            }
        }
        if !peer.wanted.is_empty() && peer.last_want.elapsed() > Duration::from_secs(30) {
            let w: Vec<String> = peer.wanted.iter().cloned().collect();
            want(ws, peer, w)?;
        }
        if peer.last_ping.elapsed() > Duration::from_secs(20) {
            peer.last_ping = Instant::now();
            send(ws, Message::Ping(Vec::new().into()))?;
        }
    }
}
