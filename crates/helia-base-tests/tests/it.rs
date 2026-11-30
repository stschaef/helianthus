//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod externs;
mod integration;
mod parse;
mod rules;
mod typst_eval;
