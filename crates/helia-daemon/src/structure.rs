//! Structure edits: `entry.extract`, `entry.inline`, `entry.refile`,
//! `todos.archive` (helia-build `structure`; schemas under `schema/`). The
//! parameters are decoded by `helia_build::structure::run_json` (shared with
//! the LSP); applied edits drop the overlays of the entries they rewrote
//! and trigger one rebuild.

use serde_json::Value;

use crate::methods::{Params, helia_error, to_value};
use crate::protocol::RpcError;
use crate::server::{Daemon, lock};

pub(crate) fn call(d: &Daemon, name: &str, p: &Params) -> Result<Value, RpcError> {
    let sh = &d.shared;
    let params = Value::Object(p.object().clone());
    let (rep, evs) = {
        let mut f = lock(&sh.project);
        let rep = match helia_build::structure::run_json(&mut f, name, &params) {
            Ok(r) => r,
            Err(helia_build::structure::JsonError::Params(m)) => return Err(RpcError::invalid_params(m)),
            Err(helia_build::structure::JsonError::Op(e)) => return Err(helia_error(&e, None)),
        };
        let paths: Vec<camino::Utf8PathBuf> = rep.paths.iter().map(camino::Utf8PathBuf::from).collect();
        let evs = if rep.applied && !paths.is_empty() {
            {
                let mut ov = lock(&sh.overlays);
                for c in &rep.files {
                    if let Some(id) = &c.id {
                        ov.remove(id.as_str());
                    }
                }
            }
            d.rebuild_locked(&mut f, paths)
        } else {
            None
        };
        (rep, evs)
    };
    if let Some((e, n)) = evs {
        d.publish_notes(&e, n);
    }
    to_value(&rep)
}
