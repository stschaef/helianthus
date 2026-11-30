//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod common;

mod extract;
mod refresh;
mod refs;
mod render;
mod search;
mod wrap;
