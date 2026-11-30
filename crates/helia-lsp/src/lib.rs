//! `helia-lsp`: the language server of the Helianthus compiler
//! (docs/manual/cli.md, "Language server").
//!
//! The server speaks LSP over stdio ([`run_stdio`]) or any
//! [`lsp_server::Connection`] ([`run`], used by the tests). Compiler
//! services come through the [`Backend`] trait: [`InProcessBackend`] owns an
//! [`helia_build::Project`]; with the `daemon` feature, `DaemonBackend` talks to
//! a running `helia daemon` and is preferred whenever its socket is live.
//!
//! Features: diagnostics (on open, change and save), go to definition
//! (imports, `@id`, `@id:label`, `helia.link`/`transclude`, `#include`,
//! local and imported `let` names), hover (entry title, kind, metadata and
//! path; kind field docs; `let` signatures with `///` docs), completion
//! (entry IDs after `@` and in entry string arguments, labels after
//! `@id:`, kind fields and enum values inside `helia.meta`), document
//! symbols (headings nested by level, labels, top-level `let`s), code
//! actions (create a missing entry from a dangling link, cycle an enum
//! field), and a rename that refuses because entry IDs are immutable.

mod backend;
mod complete;
#[cfg(feature = "daemon")]
mod daemon;
mod links;
mod router;
mod server;
pub mod syntax;
pub mod text;

use std::error::Error;

use camino::{Utf8Path, Utf8PathBuf};

pub use backend::{
    BResult, Backend, Diag, EntryDetail, EntryRow, FieldRow, InProcessBackend, KindRow, LinkInfo, valid_new_id,
};
#[cfg(feature = "daemon")]
pub use daemon::DaemonBackend;
pub use server::CMD_CREATE_ENTRY;

/// Server options (`helia lsp` flags).
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Project root; by default discovered from the workspace folder (or the
    /// first opened document) by walking up to `helia.toml`.
    pub root: Option<Utf8PathBuf>,
    /// Daemon socket; by default `$HELIA_DAEMON_SOCKET`, else the project's
    /// `<root>/.helia/daemon.sock`.
    pub socket: Option<Utf8PathBuf>,
    /// Never use a daemon; always compile in-process.
    pub in_process: bool,
}

/// Choose a backend for the project at `root`: a live daemon when the
/// `daemon` feature is enabled and one answers, else in-process.
pub fn open_backend(root: &Utf8Path, opts: &Options) -> BResult<Box<dyn Backend>> {
    #[cfg(feature = "daemon")]
    if !opts.in_process
        && let Some(b) = DaemonBackend::connect(
            root,
            opts.socket
                .clone()
                .or_else(|| helia_core::naming::env_var("HELIA_DAEMON_SOCKET").map(Utf8PathBuf::from))
                .as_deref(),
        )
    {
        return Ok(Box::new(b));
    }
    let _ = opts;
    server::in_process(root)
}

/// Run the server on an established connection until `shutdown`/`exit`.
pub fn run(conn: lsp_server::Connection, opts: Options) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (id, params) = conn.initialize_start()?;
    let init: lsp_types::InitializeParams = serde_json::from_value(params)?;
    let result = serde_json::json!({
        "capabilities": server::capabilities(),
        "serverInfo": { "name": "helia-lsp", "version": env!("CARGO_PKG_VERSION") },
    });
    conn.initialize_finish(id, result)?;
    let shared = std::sync::Arc::new(complete::Shared::default());
    // The router ends with the client's `exit` (or its going away).
    let (inbox, _router) = router::spawn(conn.receiver.clone(), conn.sender.clone(), shared.clone());
    let mut s = server::Server::new(&conn, inbox, shared, opts, &init);
    s.main_loop()
}

/// Run the server over stdin/stdout (`helia lsp`).
pub fn run_stdio(opts: Options) -> Result<(), Box<dyn Error + Send + Sync>> {
    let (conn, io) = lsp_server::Connection::stdio();
    run(conn, opts)?;
    io.join()?;
    Ok(())
}
