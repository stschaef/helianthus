//! `[graph]` of `helia.toml` (read directly: helia-core's `Config` ignores
//! unknown keys), exposed to layouts as `helia.setting("graph-neighborhood")`.
//!
//! ```toml
//! [graph]
//! neighborhood = true                     # every entry page
//! neighborhood = ["reference", "theorem"] # entries of these kinds
//! ```
//!
//! `@base/note`'s `neighborhood-section` shows the 1-2 hop graph
//! neighbourhood when this is on (or the entry sets `graph: true`).

use helia_core::Value;

use crate::project::Project;

/// The `[graph] neighborhood` value: a boolean, an array of kind names, or
/// `None` when absent or of another type.
pub fn neighborhood_setting(toml_text: &str) -> Option<Value> {
    let t = toml_text.parse::<toml::Table>().ok()?;
    match t.get("graph")?.as_table()?.get("neighborhood")? {
        toml::Value::Boolean(b) => Some(Value::Bool(*b)),
        toml::Value::Array(a) => Some(Value::array(a.iter().filter_map(|v| v.as_str()).map(Value::str))),
        _ => None,
    }
}

impl Project {
    /// Parsed when the config is (re)loaded, not per call: every entry's
    /// layout reads it.
    pub(crate) fn graph_setting(&self) -> Option<Value> {
        self.graph_neighborhood.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bool_and_kind_lists() {
        assert_eq!(neighborhood_setting("[graph]\nneighborhood = true\n"), Some(Value::Bool(true)));
        assert_eq!(
            neighborhood_setting("[graph]\nneighborhood = [\"reference\", 3]\n"),
            Some(Value::array([Value::str("reference")]))
        );
        assert_eq!(neighborhood_setting("[project]\n"), None);
        assert_eq!(neighborhood_setting("[graph]\nneighborhood = 1\n"), None);
    }
}
