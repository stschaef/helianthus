//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

mod docs_examples;
mod perf;
mod s01_s02_concepts;
mod s03_language;
mod s03_modules;
mod s04_kinds;
mod s05_facts_queries;
mod s06_1_pdf;
mod s06_rendering;
mod s07_externs;
mod s08_captures;
mod s09_widgets;
mod s10_build;
mod s11_config;
mod s12_cli_daemon;
mod s13_storage;
mod s15_landed_features;
mod smoke;
mod t0_diagnostics;
mod t16_security;
