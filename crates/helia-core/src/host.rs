//! The host interface the elaborator calls into. Implemented by `helia-build`,
//! stubbed by `helia-testing::StubHost`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::Content;
use crate::date::Date;
use crate::diag::Diagnostic;
use crate::facts::{Rows, Shape};
use crate::ids::{EntryId, Label, Symbol};
use crate::spec::{AssetRecord, CaptureRecord, CaptureRequest, ExternRequest, ExternResult, KindSpec};
use crate::value::Value;

/// What the elaborator may know about another entry (first-pass data).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct EntryInfo {
    pub id: EntryId,
    pub title: Option<Content>,
    /// Kind name (`None` = `note`).
    pub kind: Option<Symbol>,
    pub labels: BTreeSet<Label>,
    pub visibility: Option<String>,
}

/// A table-of-contents node, derived by the host from `heading` and
/// `transclude` facts, recursively.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TocItem {
    /// The entry this item belongs to.
    pub entry: EntryId,
    /// `Some` for headings; `None` for a transcluded entry's title node.
    pub label: Option<Label>,
    pub level: u8,
    pub title: Content,
    pub children: Vec<TocItem>,
}

impl TocItem {
    /// The HTML `id` this item has on the rendered page of `page`, so a
    /// table of contents can link to it in-page (`#` + anchor). See
    /// [`toc_anchor`].
    pub fn anchor(&self, page: &EntryId) -> String {
        toc_anchor(page, &self.entry, self.label.as_ref())
    }
}

/// The HTML `id` the HTML backend prints for a table-of-contents target on
/// the page of `page`:
///
/// - a heading labelled `label` of the page's own entry: the label;
/// - a heading labelled `label` inside a transcluded `entry`: `entry:label`;
/// - a transcluded `entry` (`label` is `None`): the entry ID (the backend
///   prints it on the title of the entry's first transclusion on the page).
///
/// Whitespace becomes `-`, as in every printed id.
pub fn toc_anchor(page: &EntryId, entry: &EntryId, label: Option<&Label>) -> String {
    let raw = match label {
        Some(l) if entry == page => l.as_str().to_string(),
        Some(l) => format!("{entry}:{l}"),
        None => entry.as_str().to_string(),
    };
    raw.chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect()
}

/// Host services available to elaboration. All calls are memoized by the
/// host; the elaborator records what it asked for in `Module.deps`.
pub trait Host: Send + Sync {
    /// Source text of an entry (by ID), for hosts that elaborate lazily.
    fn read_entry(&self, id: &EntryId) -> Option<Arc<str>>;

    /// One exported definition of another entry (its first-pass value).
    /// `Err` carries `E-IMPORT` or `E-IMPORT-CYCLE`.
    fn resolve_import(&self, id: &EntryId, name: &Symbol) -> Result<Value, Diagnostic>;

    /// All exported names of an entry, for `#import "id": *`.
    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic>;

    /// Run a Datalog program against the full fact database.
    fn query(&self, program: &str, shape: Option<&Shape>) -> Result<Rows, Diagnostic>;

    /// Run (or fetch the cached result of) an extern. Only called for data
    /// externs (`json`/`text`); other externs become islands.
    fn call_extern(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic>;

    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic>;

    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic>;

    /// Resolve a kind by name (for `extends:`), already inheritance-resolved.
    fn kind(&self, name: &Symbol) -> Option<Arc<KindSpec>>;

    /// First-pass info about another entry. `None` if it does not exist.
    fn entry_info(&self, id: &EntryId) -> Option<EntryInfo>;

    /// Table of contents for an entry (second pass).
    fn toc(&self, id: &EntryId) -> Vec<TocItem>;

    /// The build date (`HELIA_TODAY` in tests).
    fn today(&self) -> Date;

    /// Relative path of an entry's source (for the `path` fact).
    fn entry_path(&self, id: &EntryId) -> Option<String> {
        let _ = id;
        None
    }

    /// A profile that would publish an entry of visibility `from` but not
    /// the entry `to` (by the entries' declared visibilities, over every
    /// profile the project defines): `(profile, to's visibility)`. `None`
    /// when every profile writing `from` also writes `to`, or `to` is a base
    /// library or bibliography entry.
    fn visibility_conflict(&self, from: &str, to: &EntryId) -> Option<(String, String)> {
        let _ = (from, to);
        None
    }

    /// Project-wide defaults the elaborator needs (e.g. `default-visibility`).
    fn setting(&self, key: &str) -> Option<Value> {
        let _ = key;
        None
    }

    /// Format the citations of one entry (keys in first-citation order) with
    /// hayagriva. `style` overrides the project's CSL style. The default
    /// implementation numbers keys `[1]`, `[2]`, ... with plain-text entries.
    fn format_citations(&self, keys: &[EntryId], style: Option<&str>) -> Result<FormattedCitations, Diagnostic> {
        let _ = style;
        Ok(FormattedCitations {
            labels: keys.iter().enumerate().map(|(i, k)| (k.clone(), format!("[{}]", i + 1))).collect(),
            references: keys.iter().map(|k| (k.clone(), Content::text(k.as_str()))).collect(),
        })
    }

    /// Citation data (BibTeX, hayagriva YAML) of a reference entry `key`
    /// with metadata `get` (see [`crate::bibtex::CiteFields::from_meta`]).
    /// A pure function of its arguments (no dependency is recorded). The
    /// default gives the BibTeX only.
    fn cite_data(&self, key: &str, get: &dyn Fn(&str) -> Option<Value>) -> Option<CiteData> {
        Some(CiteData { key: key.to_string(), bibtex: crate::bibtex::bibtex_of(key, get), hayagriva: String::new() })
    }
}

/// Output of [`Host::cite_data`]: how to cite a reference entry.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CiteData {
    /// Citation key (the entry ID).
    pub key: String,
    /// The BibTeX item (the entry's `bibtex` field re-keyed, else generated).
    pub bibtex: String,
    /// The same item as hayagriva YAML (typst's `#bibliography`); empty
    /// when the host has no hayagriva.
    pub hayagriva: String,
}

/// Output of [`Host::format_citations`].
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct FormattedCitations {
    /// Citation label per key, e.g. `[1]` or `(Knuth 1984)`.
    pub labels: BTreeMap<EntryId, String>,
    /// Reference list entries in bibliography order.
    pub references: Vec<(EntryId, Content)>,
}

/// Convenience for building metadata records.
pub fn record_of(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> BTreeMap<Symbol, Value> {
    pairs.into_iter().map(|(k, v)| (Symbol::new(k), v)).collect()
}
