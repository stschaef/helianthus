//! Host side of custom link types (helia-elab `links.rs`, `@base/links`).
//!
//! - `setting("link-types")`: the entries of `[links] types`.
//! - `setting("entry-by:FIELD:VALUE")`: the entry whose literal `FIELD`
//!   (`doi`, `eprint`, `isbn`, from the prescan of `helia.meta(..)`, or a
//!   bibliography item's field) equals `VALUE`, case-insensitively. The
//!   answer is an ordinary setting dependency, so adding or removing a
//!   reference re-elaborates the entries whose typed links it resolves.

use helia_core::{EntryId, Term, Value};

use crate::project::Project;

/// Metadata fields a typed link can resolve by.
pub const IDENT_FIELDS: &[&str] = &["doi", "eprint", "isbn", "arxiv"];

fn norm(field: &str, v: &str) -> String {
    let v = v.trim().to_lowercase();
    match field {
        // arXiv versions (`2101.00001v2`) resolve to the unversioned entry.
        "eprint" | "arxiv" => match v.rfind('v') {
            Some(i) if i > 0 && v[i + 1..].chars().all(|c| c.is_ascii_digit()) && i + 1 < v.len() => v[..i].to_string(),
            _ => v,
        },
        "isbn" => v.chars().filter(|c| c.is_ascii_alphanumeric()).collect(),
        _ => v,
    }
}

impl Project {
    /// The entry whose identifier field `field` is `value` (smallest ID when
    /// several are).
    pub(crate) fn entry_by_field(&self, field: &str, value: &str) -> Option<EntryId> {
        if !IDENT_FIELDS.contains(&field) {
            return None;
        }
        let want = norm(field, value);
        let mut best: Option<EntryId> = None;
        let mut consider = |id: &EntryId| {
            if best.as_ref().is_none_or(|b| id < b) {
                best = Some(id.clone());
            }
        };
        for (id, s) in self.slots.iter() {
            if s.prescan.idents.iter().any(|(f, v)| f == field && norm(field, v) == want) {
                consider(id);
            }
        }
        for (m, _) in self.bib_modules.iter() {
            for f in &m.facts {
                if f.relation.as_str() == "meta"
                    && f.args.get(1).and_then(Term::as_text) == Some(field)
                    && f.args.get(2).and_then(Term::as_text).is_some_and(|v| norm(field, v) == want)
                {
                    consider(&m.id);
                }
            }
        }
        best
    }

    /// `Host::setting` keys owned by link types.
    pub(crate) fn link_setting(&self, key: &str) -> Option<Value> {
        if key == "link-types" {
            return Some(Value::array(self.config.links.types.iter().map(Value::str)));
        }
        let rest = key.strip_prefix("entry-by:")?;
        let (field, value) = rest.split_once(':')?;
        self.entry_by_field(field, value).map(|id| Value::str(id.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::norm;

    #[test]
    fn normalization() {
        assert_eq!(norm("doi", " 10.1016/ABC "), "10.1016/abc");
        assert_eq!(norm("eprint", "2101.00001v3"), "2101.00001");
        assert_eq!(norm("eprint", "hep-th/9901001"), "hep-th/9901001");
        assert_eq!(norm("isbn", "978-0-262-51087-5"), "9780262510875");
    }
}
