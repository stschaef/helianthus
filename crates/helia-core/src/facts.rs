//! Facts, terms, query result rows.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::content::Content;
use crate::date::{Date, DateTime};
use crate::hash::{Hash, StableHash};
use crate::ids::{EntryId, Label, Symbol};
use crate::value::Value;

/// A ground term in a fact or query result.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", content = "v", rename_all = "lowercase")]
pub enum Term {
    Entry(EntryId),
    Str(Arc<str>),
    Int(i64),
    Float(OrderedFloat<f64>),
    Bool(bool),
    Date(Date),
    DateTime(DateTime),
    /// Content (titles, headings). Compared and hashed by stable hash.
    Content(Arc<Content>),
    Label(Label),
}

impl Term {
    fn rank(&self) -> u8 {
        match self {
            Term::Entry(_) => 0,
            Term::Str(_) => 1,
            Term::Int(_) => 2,
            Term::Float(_) => 3,
            Term::Bool(_) => 4,
            Term::Date(_) => 5,
            Term::DateTime(_) => 6,
            Term::Content(_) => 7,
            Term::Label(_) => 8,
        }
    }

    pub fn str(s: impl AsRef<str>) -> Self {
        Term::Str(Arc::from(s.as_ref()))
    }

    /// The textual value for string-like terms (entry ids, strings, labels).
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Term::Entry(e) => Some(e.as_str()),
            Term::Str(s) => Some(s),
            Term::Label(l) => Some(l.as_str()),
            _ => None,
        }
    }

    /// Convert to a language value (entries become strings, as in typst).
    pub fn to_value(&self) -> Value {
        match self {
            Term::Entry(e) => Value::str(e.as_str()),
            Term::Str(s) => Value::Str(s.clone()),
            Term::Int(i) => Value::Int(*i),
            Term::Float(f) => Value::Float(f.0),
            Term::Bool(b) => Value::Bool(*b),
            Term::Date(d) => Value::Date(*d),
            Term::DateTime(d) => Value::DateTime(*d),
            Term::Content(c) => Value::Content(c.clone()),
            Term::Label(l) => Value::Label(l.clone()),
        }
    }

    /// Convert a language value to a term, if it is ground and representable.
    pub fn from_value(v: &Value) -> Option<Term> {
        Some(match v {
            Value::Str(s) => Term::Str(s.clone()),
            Value::Int(i) => Term::Int(*i),
            Value::Float(f) => Term::Float(OrderedFloat(*f)),
            Value::Bool(b) => Term::Bool(*b),
            Value::Date(d) => Term::Date(*d),
            Value::DateTime(d) => Term::DateTime(*d),
            Value::Content(c) => Term::Content(c.clone()),
            Value::Label(l) => Term::Label(l.clone()),
            _ => return None,
        })
    }
}

impl PartialEq for Term {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Term {}
impl PartialOrd for Term {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Term {
    /// Total order: by variant rank, then value; content by plain text then
    /// stable hash. Entries and strings compare as text *within* their
    /// variant; use [`Term::as_text`] for cross-variant string comparison.
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Term::Entry(a), Term::Entry(b)) => a.cmp(b),
            (Term::Str(a), Term::Str(b)) => a.cmp(b),
            (Term::Int(a), Term::Int(b)) => a.cmp(b),
            (Term::Float(a), Term::Float(b)) => a.cmp(b),
            (Term::Bool(a), Term::Bool(b)) => a.cmp(b),
            (Term::Date(a), Term::Date(b)) => a.cmp(b),
            (Term::DateTime(a), Term::DateTime(b)) => a.cmp(b),
            (Term::Label(a), Term::Label(b)) => a.cmp(b),
            (Term::Content(a), Term::Content(b)) => {
                if Arc::ptr_eq(a, b) {
                    return Ordering::Equal;
                }
                a.plain_text().cmp(&b.plain_text()).then_with(|| a.stable_hash().cmp(&b.stable_hash()))
            }
            _ => self.rank().cmp(&other.rank()),
        }
    }
}
impl std::hash::Hash for Term {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.rank().hash(state);
        match self {
            Term::Entry(e) => e.hash(state),
            Term::Str(s) => s.hash(state),
            Term::Int(i) => i.hash(state),
            Term::Float(f) => f.hash(state),
            Term::Bool(b) => b.hash(state),
            Term::Date(d) => d.hash(state),
            Term::DateTime(d) => d.hash(state),
            Term::Label(l) => l.hash(state),
            Term::Content(c) => c.stable_hash().hash(state),
        }
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Entry(e) => write!(f, "{e}"),
            Term::Str(s) => write!(f, "{s:?}"),
            Term::Int(i) => write!(f, "{i}"),
            Term::Float(x) => write!(f, "{}", x.0),
            Term::Bool(b) => write!(f, "{b}"),
            Term::Date(d) => write!(f, "{d}"),
            Term::DateTime(d) => write!(f, "{d}"),
            Term::Content(c) => write!(f, "[{}]", c.plain_text()),
            Term::Label(l) => write!(f, "<{l}>"),
        }
    }
}

/// A tuple in a named relation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Fact {
    pub relation: Symbol,
    pub args: SmallVec<[Term; 4]>,
}

impl Fact {
    pub fn new(relation: impl Into<Symbol>, args: impl IntoIterator<Item = Term>) -> Self {
        Self { relation: relation.into(), args: args.into_iter().collect() }
    }
}

impl fmt::Display for Fact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.relation)?;
        for a in &self.args {
            write!(f, " {a}")?;
        }
        Ok(())
    }
}

/// Hash of the full contents of one relation (order-independent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RelationHash(pub Hash);

/// Declared type of a query result column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColumnType {
    EntryRef,
    String,
    Number,
    Date,
    Content,
    Any,
}

/// Optional declared result shape of a query: column name -> type.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Shape(pub Vec<(Symbol, ColumnType)>);

/// Query result: ordered columns (variable names without `?`) and rows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Rows {
    pub columns: Vec<Symbol>,
    pub rows: Vec<Vec<Term>>,
}

impl Rows {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// Rows as the language sees them: an array of dictionaries keyed by
    /// variable name.
    pub fn to_value(&self) -> Value {
        Value::array(
            self.rows
                .iter()
                .map(|r| Value::dict(self.columns.iter().zip(r).map(|(c, t)| (Arc::from(c.as_str()), t.to_value())))),
        )
    }
}
