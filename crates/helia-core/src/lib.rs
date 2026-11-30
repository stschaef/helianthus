//! Shared types for the Helianthus compiler.
//!
//! Every type that crosses a crate boundary lives here: identifiers and spans,
//! runtime [`Value`]s, the HTML-oriented [`Content`] tree, [`Fact`]s, the
//! checker's [`Type`]s, [`Diagnostic`]s, the elaborator's [`Module`] output,
//! the [`Host`] trait the elaborator calls into, the [`RenderCtx`] trait the
//! backends call into, and the project [`Config`].
//!

pub mod bibtex;
pub mod config;
pub mod content;
pub mod date;
pub mod diag;
pub mod expand;
pub mod facts;
pub mod hash;
pub mod host;
pub mod ids;
pub mod module;
pub mod naming;
pub mod render_ctx;
pub mod spec;
pub mod types;
pub mod value;
pub mod works;

pub use config::{Config, glob_match};
pub use content::{Attrs, Block, Category, Content, EnumItem, ImageSrc, Inline, TermItem, TitleOpt, TranscludeOpts};
pub use date::{Date, DateTime};
pub use diag::{Diagnostic, Severity, codes};
pub use facts::{ColumnType, Fact, RelationHash, Rows, Shape, Term};
pub use hash::{Hash, StableHash};
pub use host::{CiteData, EntryInfo, FormattedCitations, Host, TocItem, toc_anchor};
pub use ids::{EntryId, Label, Span, Symbol};
pub use module::{Deps, Module, Pass};
pub use render_ctx::{RenderCtx, Target};
pub use spec::*;
pub use types::{Param, Row, Scalar, TyVar, Type};
pub use value::{Args, Closure, Dict, Func, FuncRepr, Record, TypeTag, Value};
