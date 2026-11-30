//! The wire protocol, over one WebSocket per device.
//!
//! Text frames carry JSON control messages ([`Msg`]). Binary frames carry
//! data: `0x01` + Loro updates, or `0x02` + a 64-character BLAKE3 hex hash +
//! the blob's bytes.
//!
//! A session: the client sends `hello` (its device, its token, its version
//! vector); the server answers `welcome` with its own version vector; from
//! then on each side sends the updates the other lacks, as they happen, and
//! asks for blobs it is missing with `want`. A client that only calls
//! methods (`helia history`, `helia deploy`) says `rpc: true` and is sent no
//! updates.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use loro::VersionVector;
use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 1;
pub const UPDATES: u8 = 1;
pub const BLOB: u8 = 2;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Msg {
    Hello {
        proto: u32,
        device: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(default)]
        vv: String,
        #[serde(default)]
        rpc: bool,
    },
    Welcome {
        vv: String,
        device: String,
    },
    Want {
        hashes: Vec<String>,
    },
    Rpc {
        id: u64,
        method: String,
        #[serde(default)]
        params: serde_json::Value,
    },
    RpcResult {
        id: u64,
        ok: bool,
        result: serde_json::Value,
    },
    Error {
        message: String,
    },
}

impl Msg {
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("messages serialize")
    }
}

pub fn vv_to_b64(vv: &VersionVector) -> String {
    B64.encode(vv.encode())
}

pub fn vv_from_b64(s: &str) -> VersionVector {
    if s.is_empty() {
        return VersionVector::default();
    }
    B64.decode(s).ok().and_then(|b| VersionVector::decode(&b).ok()).unwrap_or_default()
}

pub fn updates_frame(u: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(u.len() + 1);
    f.push(UPDATES);
    f.extend_from_slice(u);
    f
}

pub fn blob_frame(hash: &str, bytes: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(bytes.len() + 65);
    f.push(BLOB);
    f.extend_from_slice(hash.as_bytes());
    f.extend_from_slice(bytes);
    f
}

/// A binary frame, decoded.
pub enum Frame<'a> {
    Updates(&'a [u8]),
    Blob(&'a str, &'a [u8]),
}

pub fn parse_frame(b: &[u8]) -> Option<Frame<'_>> {
    match *b.first()? {
        UPDATES => Some(Frame::Updates(&b[1..])),
        BLOB if b.len() >= 65 => {
            let h = std::str::from_utf8(&b[1..65]).ok()?;
            h.bytes().all(|c| c.is_ascii_hexdigit()).then_some(Frame::Blob(h, &b[65..]))
        }
        _ => None,
    }
}

/// The highest version the update bytes `u` reach, to advance what a peer
/// is known to have.
pub fn end_vv(u: &[u8]) -> Option<VersionVector> {
    loro::LoroDoc::decode_import_blob_meta(u, false).ok().map(|m| m.partial_end_vv)
}
