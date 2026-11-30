//! Externs for the Helianthus compiler.
//!
//! - [`ExternRunner`]: runs `RunSpec::Command` externs in a scratch
//!   directory with a timeout, cleared environment and path-discipline
//!   sandbox (optionally bubblewrap), types their stdout, and caches results
//!   in the store (namespace `"extern"`). In-process externs (`typst-math`,
//!   `typst`, `hayagriva`) go through the same cache.
//! - [`TypstWorld`]: the persistent typst world (fonts, library, packages
//!   loaded once) rendering math and fragments to themable SVG and compiling
//!   PDFs for `helia-pdf`.
//! - [`Bibliography`]: hayagriva bibliographies, CSL formatting and
//!   `reference` virtual entries.
//! - [`fetch_package`]: `helia typst fetch`.

pub mod bib;
pub mod cite;
pub mod mathml;
pub mod packages;
pub mod runner;
pub mod sandbox;
pub mod svg;
pub mod world;

pub use bib::Bibliography;
pub use packages::fetch_package;
pub use runner::{ExternRunner, RunnerConfig, RunnerStats};
pub use sandbox::SandboxMode;
pub use world::{Compiled, MathMarkup, TypstOpts, TypstWorld};
