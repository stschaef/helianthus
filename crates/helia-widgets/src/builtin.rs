//! Built-in widgets: prebuilt ES modules shipped with helia under
//! `base/widgets/`, used when a page mounts a widget that no entry declares
//! (no `widget-source` fact). They need no bundler. A project can still
//! declare a widget with the same name, which then wins.
//!
//! - `helia-runner`: the runtime of `@base/runner` (a console that runs a
//!   program in a Web Worker: JavaScript, or WebAssembly through a WASI
//!   shim). Its worker (`helia-runner-worker.js`) is inlined into the module.
//! - `helia-cite-formats`: the "Cite" panel of `@base/reference` pages
//!   (BibTeX / hayagriva YAML / `@key` tabs with copy and download).

use helia_core::{Diagnostic, Hash, Symbol, codes};
use helia_store::Store;

use crate::{STORE_NS, WidgetBundle, bundle_file};

/// The helia-runner widget module (with a placeholder for the worker source).
pub const HELIA_RUNNER_JS: &str = include_str!("../../../base/widgets/helia-runner.js");
/// The helia-runner Web Worker (plain script).
pub const HELIA_RUNNER_WORKER_JS: &str = include_str!("../../../base/widgets/helia-runner-worker.js");

/// The helia-cite-formats widget module (the "Cite" panel of reference pages).
pub const CITE_FORMATS_JS: &str = include_str!("../../../base/widgets/cite-formats.js");

/// Names of the built-in widgets.
pub const BUILTIN_WIDGETS: &[&str] = &["helia-runner", "helia-cite-formats"];

/// The module source of a built-in widget.
pub fn builtin_source(name: &str) -> Option<String> {
    match name {
        "helia-runner" => {
            let worker = serde_json::to_string(HELIA_RUNNER_WORKER_JS).unwrap_or_else(|_| "\"\"".into());
            Some(HELIA_RUNNER_JS.replacen("__HELIA_RUNNER_WORKER__", &worker, 1))
        }
        "helia-cite-formats" => Some(CITE_FORMATS_JS.to_string()),
        _ => None,
    }
}

/// A bundle for a built-in widget: its source stored as-is in the store.
/// `None` when `name` is not built in.
pub fn builtin_bundle(store: &Store, name: &str) -> Option<Result<WidgetBundle, Diagnostic>> {
    let src = builtin_source(name)?;
    let key = Hash::of_parts([b"fx-builtin-widget-v1".as_slice(), name.as_bytes(), src.as_bytes()]);
    let hash = match store.lookup_keyed(STORE_NS, &key) {
        Some(h) => Ok(h),
        None => store
            .put_keyed(STORE_NS, &key, src.as_bytes())
            .map_err(|e| Diagnostic::error(codes::E_WIDGET, format!("widget `{name}`: cannot store bundle: {e}"))),
    };
    Some(hash.map(|hash| WidgetBundle {
        name: Symbol::new(name),
        hash,
        source_key: key,
        file: bundle_file(name, &hash),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_source_inlines_worker() {
        let s = builtin_source("helia-runner").unwrap();
        assert!(!s.contains("__HELIA_RUNNER_WORKER__"));
        assert!(s.contains("heliaRunnerWorker"));
        assert!(builtin_source("nope").is_none());
    }
}
