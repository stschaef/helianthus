//! Fact store and Datalog evaluator for the Helianthus compiler.
//!
//! - [`FactStore`]: per-relation indexed fact sets with incrementally
//!   maintained, order-independent [`RelationHash`](helia_core::RelationHash)es.
//! - [`parse`] / [`Program`]: the dialect (documented in this
//!   crate's `README.md`): rules `head <- body`, a query `?X, ?Y -: body`,
//!   stratified negation, aggregates, comparisons, string predicates, date
//!   arithmetic, `today`, `order by` and `limit`.
//! - [`Engine`]: holds rule sets (the `base/rules.dl` prelude and rule sets
//!   exported by entries), runs queries with semi-naive evaluation, and
//!   computes memo keys from the hashes of the relations a query reads.
//! - [`textfmt`]: a plain-text fact format and a stable rendering of rows.
//!
//! Diagnostics: `E-DATALOG-PARSE`, `E-DATALOG-UNSAFE`,
//! `E-DATALOG-UNSTRATIFIABLE`, and `E-QUERY-SHAPE`. Spans carry an empty
//! entry id and a byte range relative to the program string; callers
//! rewrite the entry and shift the range to the raw block's offset.
//!
//! ```
//! use helia_core::{Date, EntryId, Fact, Term};
//! use helia_datalog::{Engine, FactStore};
//!
//! let mut store = FactStore::new();
//! store.insert(Fact::new("tag", [Term::Entry(EntryId::new("a")), Term::str("x")]));
//! let rows = Engine::new()
//!     .run(&store, r#"?X -: tag ?X "x""#, None, Date::new(2026, 9, 24).unwrap())
//!     .unwrap();
//! assert_eq!(rows.rows, vec![vec![Term::Entry(EntryId::new("a"))]]);
//! ```

#![warn(missing_docs)]

mod ast;
mod engine;
mod error;
mod eval;
mod lexer;
#[doc(hidden)]
pub mod naive;
mod ops;
mod parser;
mod plan;
mod store;
mod stratify;
pub mod textfmt;

pub use engine::{Engine, Program, apply_shape, parse};
pub use store::FactStore;
