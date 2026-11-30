//! Citation data of reference entries (BibTeX, hayagriva YAML): the
//! per-entry `<id>.bib` / `<id>.yml` files written next to reference pages
//! and `helia export --to bib|hayagriva`.

use helia_core::{CiteData, Diagnostic, EntryId, Symbol, Term, Value, codes};

use crate::project::Project;

impl Project {
    /// Whether an entry is a reference (kind `reference` or a kind that
    /// extends it; bibliography items included), after its first pass.
    pub(crate) fn is_reference(&self, id: &EntryId) -> bool {
        let Some(p1) = self.slots.get(id).and_then(|s| s.p1()) else { return false };
        let m = &p1.module;
        m.kind.as_ref().is_some_and(|k| k.as_str() == "reference")
            || m.kind_spec.as_ref().and_then(|k| k.extends.as_ref()).is_some_and(|k| k.as_str() == "reference")
    }

    /// Citation data of a reference entry (the same data its page shows).
    pub(crate) fn entry_cite_data(&self, id: &EntryId) -> Option<CiteData> {
        if !self.is_reference(id) {
            return None;
        }
        let p1 = self.slots.get(id)?.p1()?;
        let meta = &p1.module.meta;
        let title = p1.info.title.clone();
        // People given by entry ID (the rolodex) are cited by name: their
        // `cite-as` ("Last, First"), else the entry's title (as `helia.cite-data`
        // does for the page's Cite section).
        let name = |x: &Value| match x {
            Value::Str(pid) => match self.slots.get(&EntryId::new(&**pid)).and_then(|s| s.p1()) {
                Some(p) => match (p.module.meta.get(&Symbol::new("cite-as")), &p.info.title) {
                    (Some(Value::Str(c)), _) => Value::Str(c.clone()),
                    (_, Some(t)) => Value::str(t.plain_text().trim()),
                    _ => x.clone(),
                },
                None => x.clone(),
            },
            _ => x.clone(),
        };
        let get = |k: &str| -> Option<Value> {
            let v = meta.get(&Symbol::new(k)).cloned().filter(|v| !matches!(v, Value::None));
            match k {
                "title" => v.or_else(|| title.clone().map(Value::content)),
                "author" | "editor" => v.map(|v| match v {
                    Value::Array(a) => Value::array(a.iter().map(name)),
                    other => name(&other),
                }),
                _ => v,
            }
        };
        Some(helia_extern::cite::cite_data(id.as_str(), &get))
    }

    /// Citation data of the references visible under `profile` (all of
    /// them, or the entries a Datalog `query` selects in its first column),
    /// sorted by key.
    pub fn references_cite_data(
        &mut self,
        profile: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<CiteData>, Diagnostic> {
        self.analyze();
        let prof = self.profile_ctx(profile);
        let mut ids: Vec<EntryId> = match query {
            None => prof.visible.iter().cloned().collect(),
            Some(q) => {
                let rows = self.query_as(q, None, profile)?;
                rows.rows
                    .iter()
                    .filter_map(|r| match r.first()? {
                        Term::Entry(e) => Some(e.clone()),
                        Term::Str(s) => Some(EntryId::new(&**s)),
                        _ => None,
                    })
                    .filter(|e| prof.is_visible(e))
                    .collect()
            }
        };
        ids.sort();
        ids.dedup();
        let out: Vec<CiteData> = ids.iter().filter_map(|id| self.entry_cite_data(id)).collect();
        if out.is_empty() && query.is_some() {
            return Err(Diagnostic::error(codes::E_CITE, "the query selects no reference entry"));
        }
        Ok(out)
    }

    /// Output paths of an entry's citation files, next to its page.
    pub(crate) fn cite_file_rels(&self, id: &EntryId) -> (String, String) {
        let safe = id.as_str().replace('/', "_");
        let dir = if self.config.build.pretty_urls { format!("{safe}/") } else { String::new() };
        (format!("{dir}{safe}.bib"), format!("{dir}{safe}.yml"))
    }
}
