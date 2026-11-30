//! Per-entry elaboration state: metadata, applied kind, recorded effects.

use std::collections::BTreeSet;
use std::sync::Arc;

use helia_core::{Content, Deps, EntryId, Fact, KindSpec, Label, Span, Symbol, Term, Value};
use indexmap::IndexMap;

/// What a reference in the body needs checked in pass 2.
#[derive(Clone, Debug)]
pub enum Check {
    /// Entry link, optionally to a label in that entry.
    Link { id: EntryId, label: Option<Label>, span: Span },
    /// Local label reference.
    LocalLabel { label: Label, span: Span },
    /// Citation of a reference entry.
    Cite { key: EntryId, span: Span },
    /// Transclusion of another entry.
    Transclude { id: EntryId, span: Span },
    /// `#import` of another entry (checked for visibility only).
    Import { id: EntryId, span: Span },
}

/// Mutable state of one entry's elaboration.
pub struct EntryState {
    pub id: EntryId,
    /// `helia.meta` fields in declaration order, with the span of the call.
    pub meta: IndexMap<Symbol, (Value, Option<Span>)>,
    /// The applied kind and where it was applied.
    pub kind: Option<(Arc<KindSpec>, Option<Span>)>,
    /// The kind's byline applied to this entry (`entry.byline` in layouts).
    pub byline: Option<Content>,
    /// Facts emitted directly by builtins (capture, uses-extern, ...).
    pub facts: Vec<Fact>,
    pub deps: Deps,
    /// Labels declared anywhere in the entry (static prescan).
    pub local_labels: BTreeSet<Label>,
    /// Checks to run in pass 2.
    pub checks: Vec<Check>,
    /// Citation keys in first-citation order.
    pub cite_order: Vec<EntryId>,
    /// Table of contents (pass 2), as a value.
    pub toc: Option<Value>,
    /// Exported top-level definitions (the entry record's `definitions`),
    /// filled after the body is evaluated.
    pub definitions: Value,
    /// Strict mode: warn on metadata fields the kind does not declare.
    pub strict: bool,
    /// Whether the `W-DEPRECATED-FOREST` warning was already given.
    pub warned_legacy_namespace: bool,
    /// Registered link types (`[links] types`), resolved on first use.
    pub link_types: Option<Arc<std::collections::BTreeMap<String, Arc<helia_core::Record>>>>,
    /// Evaluated chunks of this entry (`helia.chunk-eval`), by name.
    pub babel: std::collections::BTreeMap<String, crate::babel::Local>,
}

impl EntryState {
    pub fn new(id: EntryId) -> Self {
        EntryState {
            id,
            meta: IndexMap::new(),
            kind: None,
            byline: None,
            facts: Vec::new(),
            deps: Deps::default(),
            local_labels: BTreeSet::new(),
            checks: Vec::new(),
            cite_order: Vec::new(),
            toc: None,
            definitions: Value::array([]),
            strict: false,
            warned_legacy_namespace: false,
            link_types: None,
            babel: Default::default(),
        }
    }

    pub fn fact(&mut self, rel: &str, args: impl IntoIterator<Item = Term>) {
        self.facts.push(Fact::new(rel, args));
    }

    pub fn entry_term(&self) -> Term {
        Term::Entry(self.id.clone())
    }

    pub fn note_cite(&mut self, key: &EntryId) {
        if !self.cite_order.contains(key) {
            self.cite_order.push(key.clone());
        }
    }
}
