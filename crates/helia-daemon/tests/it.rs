//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod common;

mod actions;
mod contract;
mod editing;
mod edits;
mod emacs;
mod encryption;
mod fragments;
mod fragments_perf;
mod golden;
mod perf;
mod structure;
mod tasks;
