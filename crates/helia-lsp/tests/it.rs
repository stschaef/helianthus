//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod common;

mod daemon;
mod latency;
mod links;
mod lsp;
mod structure;
