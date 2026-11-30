//! Intermediate representation of parsed programs.

use std::ops::Range;
use std::sync::Arc;

use helia_core::{Symbol, Term};

/// Index of a variable within one rule or query.
pub(crate) type VarId = usize;

/// An argument of a body atom.
#[derive(Clone, Debug)]
pub(crate) enum Arg {
    Var(VarId),
    Const(Term),
    Wild,
}

/// A relational atom `rel a1 .. an`.
#[derive(Clone, Debug)]
pub(crate) struct Atom {
    pub rel: Symbol,
    pub args: Vec<Arg>,
}

/// Arithmetic operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArithOp {
    Add,
    Sub,
    Mul,
}

/// Expressions (comparison operands and string predicate arguments).
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Var(VarId),
    Const(Term),
    Today,
    DateAdd(Box<Expr>, Box<Expr>),
    DaysBetween(Box<Expr>, Box<Expr>),
    /// `date-key D`: a date as the number YYYYMMDD (a number stays itself).
    DateKey(Box<Expr>),
    Arith(ArithOp, Box<Expr>, Box<Expr>),
}

impl Expr {
    pub(crate) fn vars(&self, out: &mut Vec<VarId>) {
        match self {
            Expr::Var(v) => out.push(*v),
            Expr::Const(_) | Expr::Today => {}
            Expr::DateKey(a) => a.vars(out),
            Expr::DateAdd(a, b) | Expr::DaysBetween(a, b) | Expr::Arith(_, a, b) => {
                a.vars(out);
                b.vars(out);
            }
        }
    }
    pub(crate) fn uses_today(&self) -> bool {
        match self {
            Expr::Today => true,
            Expr::Var(_) | Expr::Const(_) => false,
            Expr::DateKey(a) => a.uses_today(),
            Expr::DateAdd(a, b) | Expr::DaysBetween(a, b) | Expr::Arith(_, a, b) => a.uses_today() || b.uses_today(),
        }
    }
}

/// Comparison operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// String predicates.
#[derive(Clone, Debug)]
pub(crate) enum StrPred {
    Prefix,
    Contains,
    /// Regex; precompiled when the pattern is a constant.
    Regex(Option<Arc<regex_lite::Regex>>),
}

/// A body literal.
#[derive(Clone, Debug)]
pub(crate) enum LitKind {
    Atom(Atom),
    Cmp(CmpOp, Expr, Expr),
    Str(StrPred, Expr, Expr),
}

/// A possibly negated body literal with its source range.
#[derive(Clone, Debug)]
pub(crate) struct Literal {
    pub negated: bool,
    pub kind: LitKind,
    pub range: Range<usize>,
}

impl Literal {
    /// Variables mentioned by this literal (with repetitions).
    pub(crate) fn vars(&self) -> Vec<VarId> {
        let mut out = Vec::new();
        match &self.kind {
            LitKind::Atom(a) => {
                for arg in &a.args {
                    if let Arg::Var(v) = arg {
                        out.push(*v);
                    }
                }
            }
            LitKind::Cmp(_, l, r) | LitKind::Str(_, l, r) => {
                l.vars(&mut out);
                r.vars(&mut out);
            }
        }
        out
    }
    pub(crate) fn uses_today(&self) -> bool {
        match &self.kind {
            LitKind::Atom(_) => false,
            LitKind::Cmp(_, l, r) | LitKind::Str(_, l, r) => l.uses_today() || r.uses_today(),
        }
    }
}

/// Aggregate functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggKind {
    Count,
    Sum,
    Min,
    Max,
    First,
    Last,
    Collect,
}

impl AggKind {
    pub(crate) fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "count" => AggKind::Count,
            "sum" => AggKind::Sum,
            "min" => AggKind::Min,
            "max" => AggKind::Max,
            "first" => AggKind::First,
            "last" => AggKind::Last,
            "collect" => AggKind::Collect,
            _ => return None,
        })
    }
}

/// An aggregate term in a head: `count ?X`, `first ?X by ?K`, ...
#[derive(Clone, Debug)]
pub(crate) struct Agg {
    pub kind: AggKind,
    pub var: VarId,
    pub key: Option<VarId>,
}

/// A head argument.
#[derive(Clone, Debug)]
pub(crate) enum HeadArg {
    Var(VarId),
    Const(Term),
    Agg(Agg),
}

/// A rule `head <- body` (a fact when the body is empty).
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub head: Symbol,
    pub args: Vec<HeadArg>,
    pub body: Vec<Literal>,
    pub vars: Vec<String>,
    pub range: Range<usize>,
}

impl Rule {
    pub(crate) fn has_agg(&self) -> bool {
        self.args.iter().any(|a| matches!(a, HeadArg::Agg(_)))
    }
    pub(crate) fn uses_today(&self) -> bool {
        self.body.iter().any(Literal::uses_today)
    }
    pub(crate) fn body_atoms(&self) -> impl Iterator<Item = (&Atom, bool)> {
        self.body.iter().filter_map(|l| match &l.kind {
            LitKind::Atom(a) => Some((a, l.negated)),
            _ => None,
        })
    }
}

/// Sort direction in `order by`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    Asc,
    Desc,
}

/// The query of a program: `?A, ?B -: body order by .. limit ..`.
#[derive(Clone, Debug)]
pub(crate) struct Query {
    /// Output column names (without `?`) and their head arguments.
    pub columns: Vec<(String, HeadArg)>,
    pub body: Vec<Literal>,
    pub order: Vec<(VarId, Dir)>,
    pub limit: Option<usize>,
    pub vars: Vec<String>,
    pub range: Range<usize>,
}
