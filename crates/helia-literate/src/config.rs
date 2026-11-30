//! The `[literate]` table of `helia.toml` (read here rather than in
//! `helia_core::Config`, which ignores unknown tables):
//!
//! ```toml
//! [literate]
//! out = "tangle"                 # where `helia tangle` writes (relative to the project root)
//! line-directives = true         # true | false | ["python", "sh"]  (default: every language but agda)
//! comment = { lua = "-- ", ocaml = ["(* ", " *)"] }   # per-language comment syntax
//! ```

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::{Comment, default_comment};

/// Line-directive policy.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Directives {
    /// Every language with a known comment syntax except Agda.
    #[default]
    Default,
    All,
    None,
    Only(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LiterateConfig {
    /// Output directory of `helia tangle` (relative to the project root).
    pub out: Option<Utf8PathBuf>,
    pub directives: Directives,
    pub comments: BTreeMap<String, Comment>,
}

impl LiterateConfig {
    /// Read `<root>/helia.toml`; a missing file or table gives defaults.
    pub fn load(root: &Utf8Path) -> Result<LiterateConfig, String> {
        let p = helia_core::naming::config_path(root);
        let Ok(text) = std::fs::read_to_string(&p) else { return Ok(Self::default()) };
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<LiterateConfig, String> {
        let t: toml::Table = text.parse().map_err(|e| format!("helia.toml: {e}"))?;
        let mut c = LiterateConfig::default();
        let Some(toml::Value::Table(l)) = t.get("literate") else { return Ok(c) };
        if let Some(v) = l.get("out") {
            c.out = Some(v.as_str().ok_or("[literate] out must be a string")?.into());
        }
        if let Some(v) = l.get("line-directives") {
            c.directives = match v {
                toml::Value::Boolean(true) => Directives::All,
                toml::Value::Boolean(false) => Directives::None,
                toml::Value::Array(a) => {
                    Directives::Only(a.iter().filter_map(|x| x.as_str().map(|s| s.to_ascii_lowercase())).collect())
                }
                _ => return Err("[literate] line-directives must be a boolean or an array of languages".into()),
            };
        }
        if let Some(toml::Value::Table(m)) = l.get("comment") {
            for (k, v) in m {
                let com = match v {
                    toml::Value::String(s) => Comment::line(s),
                    toml::Value::Array(a) if a.len() == 2 => {
                        Comment { start: a[0].as_str().unwrap_or("").into(), end: a[1].as_str().unwrap_or("").into() }
                    }
                    _ => return Err(format!("[literate] comment.{k} must be a string or [start, end]")),
                };
                c.comments.insert(k.to_ascii_lowercase(), com);
            }
        }
        Ok(c)
    }

    /// Comment syntax for a language (configured, else the default).
    pub fn comment(&self, lang: &str) -> Option<Comment> {
        self.comments.get(&lang.to_ascii_lowercase()).cloned().or_else(|| default_comment(lang))
    }

    /// Markers to emit for a file of language `lang`, given an optional
    /// command-line override.
    pub fn markers(&self, lang: &str, force: Option<bool>) -> Option<Comment> {
        let on = match force {
            Some(b) => b,
            None => match &self.directives {
                Directives::Default => !lang.eq_ignore_ascii_case("agda"),
                Directives::All => true,
                Directives::None => false,
                Directives::Only(v) => v.iter().any(|l| l.eq_ignore_ascii_case(lang)),
            },
        };
        if on { self.comment(lang) } else { None }
    }

    /// The output directory (absolute).
    pub fn out_dir(&self, root: &Utf8Path) -> Utf8PathBuf {
        match &self.out {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => root.join(p),
            None => root.join("tangle"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_table() {
        let c = LiterateConfig::parse(
            "[project]\nentries=[\"e\"]\n[literate]\nout = \"src\"\nline-directives = [\"python\"]\ncomment = { lua = \"--\", ocaml = [\"(*\", \"*)\"] }\n",
        )
        .unwrap();
        assert_eq!(c.out.as_deref(), Some(Utf8Path::new("src")));
        assert!(c.markers("python", None).is_some());
        assert!(c.markers("js", None).is_none());
        assert!(c.markers("js", Some(true)).is_some());
        assert_eq!(c.comment("lua").unwrap().start, "--");
        assert_eq!(c.comment("ocaml").unwrap().end, "*)");
    }

    #[test]
    fn defaults() {
        let c = LiterateConfig::parse("").unwrap();
        assert!(c.markers("agda", None).is_none());
        assert!(c.markers("js", None).is_some());
        assert!(c.markers("brainfuck", None).is_none());
    }
}
