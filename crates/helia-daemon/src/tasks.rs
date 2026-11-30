//! Clock methods (`clock.in`, `clock.out`, `clock.status`, `clock.cancel`,
//! `clock.report`; docs/manual/tasks.md, "Clocking"). They share the running
//! clock in `<root>/.helia/clock.json` with the CLI, so a daemon restart (or
//! crash) keeps it. Clock-in/out that write an entry rebuild like
//! `entry.set`.

use helia_core::EntryId;
use serde_json::{Value, json};

use crate::methods::Params;
use crate::protocol::{RpcError, codes};
use crate::server::{Daemon, Shared, lock};

fn err(msg: impl Into<String>) -> RpcError {
    RpcError::new(codes::HELIA_ERROR, msg.into())
}

fn opt_str<'a>(p: &'a Params, k: &str) -> Result<Option<&'a str>, RpcError> {
    match p.object().get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(RpcError::invalid_params(format!("`{k}` must be a string"))),
    }
}

fn json_of<T: serde::Serialize>(v: &T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| err(e.to_string()))
}

pub(crate) fn clock_method(d: &Daemon, sh: &Shared, name: &str, p: &Params) -> Result<Value, RpcError> {
    match name {
        "clock.status" => json_of(&lock(&sh.project).clock_status()),
        "clock.cancel" => {
            let old = lock(&sh.project).clock_cancel().map_err(|e| err(e.message))?;
            Ok(json!({ "cancelled": old }))
        }
        "clock.report" => {
            let by = opt_str(p, "by")?.unwrap_or("entry");
            let r = lock(&sh.project)
                .clock_report_named(opt_str(p, "range")?, opt_str(p, "from")?, opt_str(p, "to")?, by)
                .map_err(RpcError::invalid_params)?;
            json_of(&r)
        }
        "clock.in" | "clock.out" => {
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let at = match opt_str(p, "at")? {
                    Some(a) => Some(f.parse_at(a).map_err(RpcError::invalid_params)?),
                    None => None,
                };
                let (v, paths) = if name == "clock.in" {
                    let id = opt_str(p, "id")?.ok_or_else(|| RpcError::invalid_params("missing parameter `id`"))?;
                    let r = f.clock_in(&EntryId::new(id), at).map_err(|e| err(e.message))?;
                    let paths: Vec<_> = r.closed.iter().map(|c| camino::Utf8PathBuf::from(&c.path)).collect();
                    (json_of(&r)?, paths)
                } else {
                    let r = f.clock_out(at).map_err(|e| err(e.message))?;
                    let path = camino::Utf8PathBuf::from(&r.path);
                    (json_of(&r)?, vec![path])
                };
                let evs = if paths.is_empty() { None } else { d.rebuild_locked(&mut f, paths) };
                (v, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            Ok(res)
        }
        _ => Err(RpcError::new(codes::METHOD_NOT_FOUND, format!("unknown method `{name}`"))),
    }
}
