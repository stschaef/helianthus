//! Types for the checker in `helia-elab`. Other crates treat these as opaque.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::content::Category;
use crate::ids::Symbol;

/// Scalar types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Scalar {
    None,
    Auto,
    Bool,
    Int,
    Float,
    Str,
    Date,
    DateTime,
    Label,
    Type,
    /// An entry reference (a string known to name an entry).
    EntryRef,
}

/// A type variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TyVar(pub u32);

/// A record row: known fields plus an optional row variable (open record).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Row {
    pub fields: BTreeMap<Symbol, Type>,
    pub rest: Option<TyVar>,
}

/// A function parameter.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Param {
    Pos(Type),
    /// Named parameter; `true` if it has a default.
    Named(Symbol, Type, bool),
    /// `..rest`.
    Sink(Type),
}

/// A type.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    Scalar(Scalar),
    /// Content indexed by category; `None` means "either" (unknown category).
    Content(Option<Category>),
    List(Box<Type>),
    Record(Row),
    Func(Vec<Param>, Box<Type>),
    Var(TyVar),
    /// Union of alternatives (for `none`-able values and typst's permissive
    /// arithmetic); kept small by the checker.
    Union(Vec<Type>),
    Dynamic,
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Scalar(s) => write!(f, "{}", format!("{s:?}").to_lowercase()),
            Type::Content(None) => write!(f, "content"),
            Type::Content(Some(Category::Block)) => write!(f, "content<block>"),
            Type::Content(Some(Category::Inline)) => write!(f, "content<inline>"),
            Type::List(t) => write!(f, "array<{t}>"),
            Type::Record(r) => {
                write!(f, "(")?;
                for (i, (k, v)) in r.fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{k}: {v}")?;
                }
                if let Some(v) = r.rest {
                    if !r.fields.is_empty() {
                        write!(f, ", ")?;
                    }
                    write!(f, "..'r{}", v.0)?;
                }
                write!(f, ")")
            }
            Type::Func(ps, r) => {
                write!(f, "(")?;
                for (i, p) in ps.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match p {
                        Param::Pos(t) => write!(f, "{t}")?,
                        Param::Named(n, t, d) => write!(f, "{n}{}: {t}", if *d { "?" } else { "" })?,
                        Param::Sink(t) => write!(f, "..{t}")?,
                    }
                }
                write!(f, ") -> {r}")
            }
            Type::Var(v) => write!(f, "'t{}", v.0),
            Type::Union(ts) => {
                for (i, t) in ts.iter().enumerate() {
                    if i > 0 {
                        write!(f, " | ")?;
                    }
                    write!(f, "{t}")?;
                }
                Ok(())
            }
            Type::Dynamic => write!(f, "dynamic"),
        }
    }
}
