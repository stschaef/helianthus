//! `helia-daemon`: the resident helia compiler behind a JSON-RPC 2.0 API
//! (docs/manual/cli.md).
//!
//! - [`Daemon`] holds one [`helia_build::Project`] behind a mutex, runs the
//!   file watcher, dispatches requests and fans notifications out to
//!   subscribers.
//! - Transports: a Unix socket ([`Daemon::listen`]; default
//!   `<root>/.helia/daemon.sock`, mode 0600, newline-delimited JSON or
//!   `Content-Length` framing detected per message) and HTTP
//!   ([`Daemon::http_api`] for `POST /api`, [`Daemon::http_events`] for the
//!   `GET /api/events` server-sent event stream), mounted by `helia serve`.
//! - [`Client`]: a synchronous socket client with typed helpers, used by
//!   `helia build` & co. when a daemon is running and by `helia-lsp`.
//! - [`protocol`]: error codes, the method table, result and notification
//!   shapes; [`schema`]: the JSON schemas of every method (the contract).
//!
//! See `README.md` for the protocol reference.

pub mod client;
mod crypt;
pub mod fragments;
pub mod framing;
pub mod http;
mod methods;
pub mod protocol;
pub mod schema;
mod server;
pub mod signals;
pub mod socket;
mod structure;
mod tasks;

pub use client::{Client, ClientError};
pub use framing::Framing;
pub use http::{HttpRequest, HttpResponse};
pub use protocol::{Notification, RpcError};
pub use server::{CallCtx, Daemon, DaemonOptions, Hook, Sink};
pub use socket::{Listener, SocketState, default_socket, probe};
