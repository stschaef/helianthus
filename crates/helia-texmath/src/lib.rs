//! LaTeX math to typst math, and small helpers for printing typst source.
//!
//! - [`math`]: [`tex_to_typst`] translates a subset of LaTeX math into typst
//!   math; formulas outside the subset are reported as [`Unsupported`] so the
//!   caller can fall back to the `katex` extern. Used by helia-external
//!   (nLab/Wikipedia math, remote sites) and, in tests, by helia-export.
//! - [`typst`]: escaping for typst string literals, markup text and raw
//!   blocks.

pub mod math;
pub mod typst;

pub use math::{MacroTable, Unsupported, tex_to_typst, tex_to_typst_mode};
