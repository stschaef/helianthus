//! Encryption at rest (helia-build `crypt`; schemas `encryption.*.json`):
//! `encryption.status`, `encryption.encrypt`, `encryption.decrypt`,
//! `encryption.save` (editor saves of `<id>.hel.age` buffers) and
//! `encryption.rekey`. Every call first reloads `[encryption]` and the
//! identity (cheap when unchanged). `entry.get`, `entry.set` and
//! `entry.source.set` work on encrypted entries unchanged (the project holds
//! the decrypted text; `entry.set` re-encrypts).

use camino::Utf8PathBuf;
use helia_core::EntryId;
use serde_json::{Value, json};

use crate::methods::{Params, helia_error, to_value};
use crate::protocol::RpcError;
use crate::server::{Daemon, lock};

/// Method names handled here.
pub const METHODS: &[&str] =
    &["encryption.status", "encryption.encrypt", "encryption.decrypt", "encryption.save", "encryption.rekey"];

fn str_param(p: &Params, k: &str) -> Result<String, RpcError> {
    match p.object().get(k) {
        Some(Value::String(s)) if !s.is_empty() || k == "text" => Ok(s.clone()),
        _ => Err(RpcError::invalid_params(format!("missing string parameter `{k}`"))),
    }
}

fn bool_param(p: &Params, k: &str) -> Result<bool, RpcError> {
    match p.object().get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Object(o)) if o.is_empty() => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(RpcError::invalid_params(format!("`{k}` must be a boolean"))),
    }
}

pub(crate) fn call(d: &Daemon, name: &str, p: &Params) -> Result<Value, RpcError> {
    let sh = &d.shared;
    let (out, evs) = {
        let mut f = lock(&sh.project);
        f.encryption_reload();
        let rel = |f: &helia_build::Project, s: &str| f.root().join(s);
        let (out, changed): (Value, Vec<(Option<String>, Utf8PathBuf)>) = match name {
            "encryption.status" => (to_value(&f.encryption_status())?, vec![]),
            "encryption.encrypt" => {
                let ids: Vec<EntryId> = match p.object().get("ids") {
                    None | Some(Value::Null) => vec![],
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|v| v.as_str().map(EntryId::new))
                        .collect::<Option<_>>()
                        .ok_or_else(|| RpcError::invalid_params("`ids` must be an array of strings"))?,
                    Some(Value::String(s)) => vec![EntryId::new(s)],
                    _ => return Err(RpcError::invalid_params("`ids` must be an array of strings")),
                };
                let ch = f.encrypt_entries(&ids, bool_param(p, "marked")?).map_err(|e| helia_error(&e, None))?;
                let mut changed = vec![];
                for c in &ch {
                    changed.push((Some(c.id.to_string()), rel(&f, &c.from)));
                    changed.push((None, rel(&f, &c.to)));
                }
                (to_value(&ch)?, changed)
            }
            "encryption.decrypt" => {
                let id = EntryId::new(str_param(p, "id")?);
                let write = bool_param(p, "write")?;
                let before = f.entry_file(&id);
                let text = f.decrypt_entry(&id, write).map_err(|e| helia_error(&e, None))?;
                if write {
                    let after = f.entry_file(&id);
                    let changed = before.into_iter().chain(after.clone()).map(|p| (Some(id.to_string()), p)).collect();
                    (json!({ "id": id.as_str(), "path": after.map(|p| p.to_string()) }), changed)
                } else {
                    (json!({ "id": id.as_str(), "text": text }), vec![])
                }
            }
            "encryption.save" => {
                let path = Utf8PathBuf::from(str_param(p, "path")?);
                let text = str_param(p, "text")?;
                let written = f.save_encrypted(&path, &text).map_err(|e| helia_error(&e, None))?;
                let id = helia_crypt::encrypted_stem(&written).map(str::to_string);
                (json!({ "path": written.to_string(), "id": id }), vec![(id, written)])
            }
            "encryption.rekey" => {
                let ch = f.encryption_rekey().map_err(|e| helia_error(&e, None))?;
                let changed = ch.iter().map(|c| (Some(c.id.to_string()), rel(&f, &c.to))).collect();
                (to_value(&ch)?, changed)
            }
            other => return Err(RpcError::invalid_params(format!("unknown encryption method `{other}`"))),
        };
        let evs = if changed.is_empty() {
            None
        } else {
            {
                let mut ov = lock(&sh.overlays);
                for (id, _) in &changed {
                    if let Some(id) = id {
                        ov.remove(id.as_str());
                    }
                }
            }
            d.rebuild_locked(&mut f, changed.into_iter().map(|(_, p)| p).collect())
        };
        (out, evs)
    };
    if let Some((e, n)) = evs {
        d.publish_notes(&e, n);
    }
    Ok(out)
}
