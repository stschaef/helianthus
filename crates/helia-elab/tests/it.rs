//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod common;

mod diagnostics;
mod differential;
mod elaboration;
mod fuzz;
mod markup_parity;
mod math_macros;
mod minimal;
mod projects;
mod subset;
mod types;
