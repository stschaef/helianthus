//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod bib;
mod cite;
mod mathml;
mod packages;
mod runner;
mod typst;
mod world_perf;
