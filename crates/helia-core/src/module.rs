//! Elaboration output.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;

use crate::content::Content;
use crate::diag::Diagnostic;
use crate::facts::Fact;
use crate::ids::{EntryId, Symbol};
use crate::render_ctx::Target;
use crate::spec::{CaptureRequest, ExternRequest, KindSpec, QueryRequest};
use crate::value::{Record, Value};

/// Which elaboration pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Pass {
    /// First pass: `helia.query` returns no rows, `helia.backlinks` returns
    /// an empty list, link targets are not validated. Produces facts, exports
    /// and the unlaid-out body.
    Facts,
    /// Second pass: queries run against the full fact database, links are
    /// validated, the kind's layout for `target` is applied (filling
    /// `Module.page`) and its `transcluded` variant (filling
    /// `Module.transcluded`).
    Render { target: Target },
}

/// What `helia-elab` produces for one entry.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Module {
    pub id: EntryId,
    /// Top-level `let` bindings not starting with `_`.
    pub exports: BTreeMap<Symbol, Value>,
    /// Name of the applied kind (`None`: base kind `note`).
    pub kind: Option<Symbol>,
    /// The applied kind, resolved.
    pub kind_spec: Option<Arc<KindSpec>>,
    /// Metadata from `helia.meta` / `set document`, with kind defaults
    /// filled in.
    pub meta: Record,
    /// Facts emitted by this entry (sorted, deduplicated).
    pub facts: Vec<Fact>,
    pub deps: Deps,
    /// First pass: queries stubbed, layout not applied. Second pass: the
    /// body with real query results, still without layout.
    pub body: Content,
    /// Second pass only: page layout applied, transclusions unexpanded.
    pub page: Option<Content>,
    /// Second pass only: the `transcluded` layout variant applied (or the
    /// bare body when the kind has none). This is what a parent's
    /// `RenderCtx::child` returns.
    pub transcluded: Option<Content>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Dependency edges discovered during elaboration.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Deps {
    /// Definition-granularity import edges actually referenced.
    pub imports: BTreeSet<(EntryId, Symbol)>,
    pub links: BTreeSet<EntryId>,
    pub transcludes: BTreeSet<EntryId>,
    pub captures: Vec<CaptureRequest>,
    /// Every extern call made (data externs included).
    pub externs: Vec<ExternRequest>,
    /// Asset names requested through `helia.asset` / `image`.
    pub assets: BTreeSet<Arc<str>>,
    pub queries: Vec<QueryRequest>,
    /// Kinds looked up by name through `Host::kind`.
    pub kinds: BTreeSet<Symbol>,
    /// Entries whose info (`Host::entry_info`) was consulted.
    pub entry_infos: BTreeSet<EntryId>,
    pub uses_today: bool,
}
