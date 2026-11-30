//! `helia-build`: the incremental build graph of the Helianthus compiler.
//!
//! The compiler is a library. A [`Project`] holds the resident graph (the
//! daemon keeps one alive); every operation of the CLI, the daemon and the
//! LSP is a method on it:
//!
//! | Method | Purpose |
//! |---|---|
//! | [`Project::open`] | load `helia.toml`, scan sources (nothing elaborated yet) |
//! | [`Project::build`] / [`Project::build_with`] | incremental build of a profile into its output directory |
//! | [`Project::check`] | diagnostics for every entry, nothing written |
//! | [`Project::apply_changes`] / [`Project::set_source`] | feed file changes / unsaved buffers |
//! | [`Project::query`] | run Datalog against the facts |
//! | [`Project::entry_facts`], [`Project::backlinks`], [`Project::get`], [`Project::entry_get`] | inspect entries |
//! | [`Project::render_entry`] | body HTML for previews |
//! | [`Project::pdf`] | PDF export through the embedded typst |
//! | [`Project::with_export_pages`], [`Project::profile_entries`] | inputs for Markdown/LaTeX export (`helia-export`) |
//! | [`Project::new_entry`], [`Project::set`] | create entries, edit metadata by syntax tree |
//! | [`Project::diagnostics`], [`Project::kinds`], [`Project::entries_list`], [`Project::status`] | editor services |
//! | [`Project::gc`], [`Project::capture_refresh`], [`Project::link_resolve`] | maintenance |
//! | [`watch::watch`] | debounced file watching emitting [`watch::WatchEvent`]s |
//!
//! ## The graph
//!
//! Inputs are source texts, `helia.toml`, asset bytes, capture
//! fingerprints, extern results, bibliography files and `base/rules.dl`.
//! Derived computations, each memoized with the `(dependency, hash)` pairs
//! it observed (salsa-style verification with early cutoff):
//!
//! 1. **parse**: read and hash a source file (plus a syntactic prescan of
//!    import and kind edges);
//! 2. **first pass** (`elab1`): `helia_elab::elaborate(.., Pass::Facts)`;
//!    depends on the source, the imported definitions actually used (hashed
//!    per definition), kinds resolved by name, assets, captures, data
//!    externs and settings;
//! 3. **facts**: each entry's facts are diffed into the global
//!    [`helia_datalog::FactStore`], which maintains per-relation hashes;
//! 4. **queries**: memoized on `Engine::memo_key` (program + hashes of the
//!    relations read + rule sets + `today` if used);
//! 5. **second pass** (`elab2`): `Pass::Render`; additionally depends on the
//!    rows of the queries it ran, the info (title, kind, labels) of the
//!    entries it links, its table of contents and formatted citations;
//! 6. **render**: `helia_render::render_page`; depends on the page content, the
//!    transcluded content, titles and URLs of other entries, and extern
//!    results;
//! 7. **write**: skipped when the bytes are unchanged.
//!
//! Every re-executed computation is logged as an [`Event`]
//! ([`Project::take_events`]); the incrementality tests assert exact sets.
//!
//! See `README.md` for the daemon/LSP-facing contract.

pub mod actions;
mod api;
mod babel;
mod build;
pub mod calendar;
mod cite;
pub mod clock;
pub mod crypt;
mod ctx;
pub mod data;
mod deps;
pub mod edit;
pub mod edits;
mod export;
mod external;
mod graph;
mod islands;
mod links;
mod literate;
pub mod locate;
mod output;
mod passes;
mod pdf;
pub mod prescan;
mod project;
mod rctx;
mod search;
pub mod structure;
mod tagpages;
pub mod tasks;
mod types;
mod views;
pub mod watch;

pub use api::term_json;
pub use babel::ChunkEval;
pub use build::BuildOptions;
pub use calendar::CalendarOptions;
pub use crypt::{CryptChange, EncryptedEntry, EncryptionStatus, StagedCheck};
pub use edits::{ApplyOptions, ApplyReport, EditResult};
pub use external::{FetchPdfOpts, FetchedPdf, PdfJob, RefAddJob};
pub use helia_search::{Hit as SearchHit, HitHeading as SearchHitHeading};
pub use literate::{DetangleReport, DetangledEntry, TangleReport, TangleRequest};
pub use output::MANIFEST;
pub use pdf::PdfResult;
pub use project::{OpenError, Project, ProjectOptions};
pub use types::*;
