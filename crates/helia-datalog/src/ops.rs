//! Term operations: unification keys, comparison, expression evaluation.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

use helia_core::{Date, DateTime, Term};
use ordered_float::OrderedFloat;

use crate::ast::{ArithOp, CmpOp, Expr, StrPred};

/// Join/unification key. String-like terms (entry ids, strings, labels)
/// unify by text; everything else by exact term equality.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Text(Arc<str>),
    Term(Term),
}

impl Key {
    pub(crate) fn of(t: &Term) -> Key {
        match t {
            Term::Entry(e) => Key::Text(e.0.clone()),
            Term::Str(s) => Key::Text(s.clone()),
            Term::Label(l) => Key::Text(l.0.clone()),
            other => Key::Term(other.clone()),
        }
    }
}

/// Unification equality (see [`Key`]).
pub(crate) fn unify_eq(a: &Term, b: &Term) -> bool {
    match (a.as_text(), b.as_text()) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a == b,
        _ => false,
    }
}

/// When a variable meets several string-like terms with the same text, the
/// binding keeps the most specific one: entry > label > string. Returns
/// true when `new` should replace `old`.
pub(crate) fn prefer(new: &Term, old: &Term) -> bool {
    fn rank(t: &Term) -> u8 {
        match t {
            Term::Entry(_) => 3,
            Term::Label(_) => 2,
            Term::Str(_) => 1,
            _ => 0,
        }
    }
    rank(new) > rank(old)
}

/// Text used by `prefix`, `contains`, `regex`, and string comparison.
pub(crate) fn text_of(t: &Term) -> Option<Cow<'_, str>> {
    match t {
        Term::Entry(_) | Term::Str(_) | Term::Label(_) => t.as_text().map(Cow::Borrowed),
        Term::Content(c) => Some(Cow::Owned(c.plain_text())),
        Term::Date(d) => Some(Cow::Owned(d.to_string())),
        Term::DateTime(d) => Some(Cow::Owned(d.to_string())),
        Term::Int(i) => Some(Cow::Owned(i.to_string())),
        Term::Float(f) => Some(Cow::Owned(f.0.to_string())),
        Term::Bool(_) => None,
    }
}

fn as_datetime(t: &Term) -> Option<DateTime> {
    match t {
        Term::Date(d) => Some(DateTime { date: *d, hour: 0, minute: 0, second: 0 }),
        Term::DateTime(d) => Some(*d),
        Term::Str(s) => s.parse::<DateTime>().ok(),
        _ => None,
    }
}

fn as_date(t: &Term) -> Option<Date> {
    match t {
        Term::Date(d) => Some(*d),
        Term::DateTime(d) => Some(d.date),
        Term::Str(s) => s.parse::<Date>().ok().or_else(|| s.parse::<DateTime>().ok().map(|d| d.date)),
        _ => None,
    }
}

fn as_f64(t: &Term) -> Option<f64> {
    match t {
        Term::Int(i) => Some(*i as f64),
        Term::Float(f) => Some(f.0),
        _ => None,
    }
}

fn is_textual(t: &Term) -> bool {
    matches!(t, Term::Entry(_) | Term::Str(_) | Term::Label(_) | Term::Content(_))
}

/// Semantic comparison. `None` when the terms are incomparable.
///
/// - numbers compare numerically (ints and floats mix);
/// - dates and datetimes compare chronologically (a date is midnight), and a
///   string that parses as a date compares as one against a date;
/// - strings, entry ids, labels and content (by plain text) compare as text;
/// - booleans compare with booleans.
pub(crate) fn compare(a: &Term, b: &Term) -> Option<Ordering> {
    match (a, b) {
        (Term::Int(x), Term::Int(y)) => Some(x.cmp(y)),
        (Term::Int(_) | Term::Float(_), Term::Int(_) | Term::Float(_)) => {
            OrderedFloat(as_f64(a)?).partial_cmp(&OrderedFloat(as_f64(b)?))
        }
        (Term::Date(x), Term::Date(y)) => Some(x.cmp(y)),
        (Term::Date(_) | Term::DateTime(_), _) | (_, Term::Date(_) | Term::DateTime(_)) => {
            Some(as_datetime(a)?.cmp(&as_datetime(b)?))
        }
        (Term::Bool(x), Term::Bool(y)) => Some(x.cmp(y)),
        _ if is_textual(a) && is_textual(b) => match (a.as_text(), b.as_text()) {
            (Some(x), Some(y)) => Some(x.cmp(y)),
            _ => Some(text_of(a)?.cmp(&text_of(b)?)),
        },
        _ => None,
    }
}

/// Total order for sorting results. Terms are grouped into classes (numbers,
/// then dates and datetimes, then text-like terms, then booleans), ordered
/// semantically within a class, with the structural order of [`Term`] as
/// the final tie-break. Unlike [`compare`], strings are never parsed as
/// dates here, which keeps the order transitive.
pub(crate) fn sort_cmp(a: &Term, b: &Term) -> Ordering {
    fn class(t: &Term) -> u8 {
        match t {
            Term::Int(_) | Term::Float(_) => 0,
            Term::Date(_) | Term::DateTime(_) => 1,
            Term::Entry(_) | Term::Str(_) | Term::Label(_) | Term::Content(_) => 2,
            Term::Bool(_) => 3,
        }
    }
    let within = match (class(a), class(b)) {
        (x, y) if x != y => return x.cmp(&y),
        (0, _) => match (a, b) {
            (Term::Int(x), Term::Int(y)) => x.cmp(y),
            _ => OrderedFloat(as_f64(a).unwrap_or(0.0)).cmp(&OrderedFloat(as_f64(b).unwrap_or(0.0))),
        },
        (1, _) => as_datetime(a).cmp(&as_datetime(b)),
        (2, _) => match (a.as_text(), b.as_text()) {
            (Some(x), Some(y)) => x.cmp(y),
            _ => text_of(a).cmp(&text_of(b)),
        },
        _ => Ordering::Equal,
    };
    within.then_with(|| a.cmp(b))
}

pub(crate) fn cmp_holds(op: CmpOp, a: &Term, b: &Term) -> bool {
    let c = compare(a, b);
    match op {
        CmpOp::Eq => c == Some(Ordering::Equal),
        CmpOp::Ne => c != Some(Ordering::Equal),
        CmpOp::Lt => c == Some(Ordering::Less),
        CmpOp::Le => matches!(c, Some(Ordering::Less | Ordering::Equal)),
        CmpOp::Gt => c == Some(Ordering::Greater),
        CmpOp::Ge => matches!(c, Some(Ordering::Greater | Ordering::Equal)),
    }
}

pub(crate) fn str_pred_holds(p: &StrPred, a: &Term, b: &Term) -> bool {
    let (Some(x), Some(y)) = (text_of(a), text_of(b)) else { return false };
    match p {
        StrPred::Prefix => x.starts_with(&*y),
        StrPred::Contains => x.contains(&*y),
        StrPred::Regex(Some(re)) => re.is_match(&x),
        StrPred::Regex(None) => regex_lite::Regex::new(&y).is_ok_and(|re| re.is_match(&x)),
    }
}

fn as_days(t: &Term) -> Option<i64> {
    match t {
        Term::Int(i) => Some(*i),
        Term::Float(f) if f.0.fract() == 0.0 && f.0.abs() < 1e12 => Some(f.0 as i64),
        _ => None,
    }
}

fn date_add(d: &Term, n: &Term) -> Option<Term> {
    let n = as_days(n)?;
    match d {
        Term::DateTime(dt) => Some(Term::DateTime(DateTime { date: dt.date.add_days(n), ..*dt })),
        other => Some(Term::Date(as_date(other)?.add_days(n))),
    }
}

fn arith(op: ArithOp, a: &Term, b: &Term) -> Option<Term> {
    match (a, b) {
        (Term::Int(x), Term::Int(y)) => Some(Term::Int(match op {
            ArithOp::Add => x.checked_add(*y)?,
            ArithOp::Sub => x.checked_sub(*y)?,
            ArithOp::Mul => x.checked_mul(*y)?,
        })),
        (Term::Int(_) | Term::Float(_), Term::Int(_) | Term::Float(_)) => {
            let (x, y) = (as_f64(a)?, as_f64(b)?);
            Some(Term::Float(OrderedFloat(match op {
                ArithOp::Add => x + y,
                ArithOp::Sub => x - y,
                ArithOp::Mul => x * y,
            })))
        }
        (Term::Date(_) | Term::DateTime(_), Term::Int(_)) => match op {
            ArithOp::Add => date_add(a, b),
            ArithOp::Sub => date_add(a, &Term::Int(-as_days(b)?)),
            ArithOp::Mul => None,
        },
        (Term::Date(_) | Term::DateTime(_), Term::Date(_) | Term::DateTime(_)) if op == ArithOp::Sub => {
            Some(Term::Int(as_date(b)?.days_until(as_date(a)?)))
        }
        _ => None,
    }
}

/// Evaluate an expression under a binding environment. `None` means the
/// expression is undefined (type mismatch, overflow, unbound variable); the
/// enclosing literal then fails.
pub(crate) fn eval(e: &Expr, env: &[Option<Term>], today: Date) -> Option<Term> {
    match e {
        Expr::Var(v) => env[*v].clone(),
        Expr::Const(t) => Some(t.clone()),
        Expr::Today => Some(Term::Date(today)),
        Expr::DateAdd(d, n) => date_add(&eval(d, env, today)?, &eval(n, env, today)?),
        Expr::DaysBetween(a, b) => {
            let (a, b) = (as_date(&eval(a, env, today)?)?, as_date(&eval(b, env, today)?)?);
            Some(Term::Int(a.days_until(b)))
        }
        Expr::DateKey(a) => match eval(a, env, today)? {
            n @ Term::Int(_) => Some(n),
            t => as_date(&t).map(|d| Term::Int(d.year as i64 * 10000 + d.month as i64 * 100 + d.day as i64)),
        },
        Expr::Arith(op, a, b) => arith(*op, &eval(a, env, today)?, &eval(b, env, today)?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helia_core::EntryId;

    #[test]
    fn unify_text_like() {
        assert!(unify_eq(&Term::Entry(EntryId::new("a")), &Term::str("a")));
        assert!(!unify_eq(&Term::Int(1), &Term::str("1")));
        assert_eq!(Key::of(&Term::Entry(EntryId::new("a"))), Key::of(&Term::str("a")));
    }

    #[test]
    fn comparisons() {
        let d = |s: &str| Term::Date(s.parse().unwrap());
        assert_eq!(compare(&d("2026-01-01"), &d("2026-01-02")), Some(Ordering::Less));
        assert_eq!(compare(&d("2026-01-01"), &Term::str("2026-01-01")), Some(Ordering::Equal));
        assert_eq!(compare(&Term::Int(2), &Term::Float(OrderedFloat(2.5))), Some(Ordering::Less));
        assert_eq!(compare(&Term::Int(2), &Term::str("x")), None);
        assert!(cmp_holds(CmpOp::Ne, &Term::Int(2), &Term::str("x")));
        let dt = Term::DateTime("2026-01-01T10:00:00".parse().unwrap());
        assert_eq!(compare(&d("2026-01-01"), &dt), Some(Ordering::Less));
    }

    #[test]
    fn sort_order_is_total_and_transitive() {
        let terms = vec![
            Term::Int(2),
            Term::Float(OrderedFloat(2.0)),
            Term::Float(OrderedFloat(-1.5)),
            Term::Date("2026-01-01".parse().unwrap()),
            Term::DateTime("2026-01-01T00:00:00".parse().unwrap()),
            Term::str("2030-01-01"),
            Term::str("zzz"),
            Term::Entry(EntryId::new("zzz")),
            Term::Label(helia_core::Label::new("a")),
            Term::Content(std::sync::Arc::new(helia_core::Content::text("m"))),
            Term::Bool(false),
        ];
        for a in &terms {
            assert_eq!(sort_cmp(a, a), Ordering::Equal);
            for b in &terms {
                assert_eq!(sort_cmp(a, b), sort_cmp(b, a).reverse());
                for c in &terms {
                    if sort_cmp(a, b).is_le() && sort_cmp(b, c).is_le() {
                        assert!(sort_cmp(a, c).is_le(), "{a} {b} {c}");
                    }
                }
            }
        }
    }

    #[test]
    fn arithmetic() {
        let d = |s: &str| Term::Date(s.parse().unwrap());
        assert_eq!(arith(ArithOp::Sub, &d("2026-03-01"), &d("2026-02-01")), Some(Term::Int(28)));
        assert_eq!(arith(ArithOp::Add, &d("2026-02-28"), &Term::Int(1)), Some(d("2026-03-01")));
        assert_eq!(arith(ArithOp::Add, &Term::Int(i64::MAX), &Term::Int(1)), None);
    }
}
