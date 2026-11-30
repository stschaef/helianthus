//! TeX math to typst math, through the 0BSD `helia-texmath` crate.
//!
//! Macro bodies exported as typst functions refer to their parameters as
//! `\fxparam{name}` (see [`crate::ir`]); the translator turns these into
//! `#name`.

pub use helia_texmath::math::EMITTED_NAMES;
pub use helia_texmath::{MacroTable, Unsupported};

/// The TeX command standing for a macro parameter inside math.
const PARAM_COMMAND: &str = "fxparam";

fn with_params(macros: &MacroTable) -> MacroTable {
    let mut m = macros.clone();
    m.define_variable_command(PARAM_COMMAND);
    m
}

/// Translate inline TeX math to typst math (without the `$` delimiters).
pub fn tex_to_typst(tex: &str, macros: &MacroTable) -> Result<String, Unsupported> {
    tex_to_typst_mode(tex, macros, false)
}

/// Translate TeX math; `display` selects the display branch of `\mathchoice`.
pub fn tex_to_typst_mode(tex: &str, macros: &MacroTable, display: bool) -> Result<String, Unsupported> {
    helia_texmath::tex_to_typst_mode(tex, &with_params(macros), display)
}
