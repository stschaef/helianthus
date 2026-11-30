//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod common;

mod memo;
mod naive_equivalence;
mod rules;
mod sample_queries;
mod semantics;
