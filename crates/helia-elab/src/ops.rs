//! Operations on values: repr, display, equality, ordering, arithmetic and
//! joining, following typst's semantics for the supported subset.

use std::cmp::Ordering;
use std::sync::Arc;

use helia_core::{Content, Dict, FuncRepr, Inline, TypeTag, Value};

use crate::content::join_content;

/// Maximum length of strings, arrays and content sequences built by the
/// evaluator (guards against memory blowup from doubling loops).
pub const MAX_LEN: usize = 1 << 24;

/// The minus sign typst uses when displaying negative numbers.
pub const MINUS: char = '\u{2212}';

/// Long type names used in error messages (as typst prints them).
pub fn long_name(v: &Value) -> &'static str {
    if crate::value::is_args(v) {
        return "arguments";
    }
    match v.type_tag() {
        TypeTag::None => "none",
        TypeTag::Auto => "auto",
        TypeTag::Bool => "boolean",
        TypeTag::Int => "integer",
        TypeTag::Float => "float",
        TypeTag::Str => "string",
        TypeTag::Date | TypeTag::Datetime => "datetime",
        TypeTag::Array => "array",
        TypeTag::Dictionary | TypeTag::Record => "dictionary",
        TypeTag::Function => "function",
        TypeTag::Content => "content",
        TypeTag::Type => "type",
        TypeTag::Label => "label",
        TypeTag::Module => "module",
    }
}

// ------------------------------------------------------------------ repr

/// Format a float like typst's `repr`.
pub fn repr_float(f: f64) -> String {
    if f.is_nan() {
        "float.nan".into()
    } else if f.is_infinite() {
        if f < 0.0 { "-float.inf".into() } else { "float.inf".into() }
    } else {
        format!("{f:?}")
    }
}

/// Display a float in markup / `str()` (no forced separator, minus sign).
pub fn display_float(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f < 0.0 { format!("{MINUS}\u{221e}") } else { "\u{221e}".into() }
    } else if f < 0.0 {
        format!("{MINUS}{}", -f)
    } else {
        format!("{}", f.abs())
    }
}

/// Display an integer in markup / `str()`.
pub fn display_int(i: i64) -> String {
    if i < 0 { format!("{MINUS}{}", i.unsigned_abs()) } else { i.to_string() }
}

/// typst's string repr.
pub fn repr_str(s: &str) -> String {
    let mut r = String::with_capacity(s.len() + 2);
    r.push('"');
    for c in s.chars() {
        match c {
            '\0' => r.push_str("\\u{0}"),
            '\'' => r.push('\''),
            '"' => r.push_str("\\\""),
            _ => c.escape_debug().for_each(|c| r.push(c)),
        }
    }
    r.push('"');
    r
}

/// typst's `pretty_comma_list`.
pub fn pretty_comma_list(pieces: &[String], trailing_comma: bool) -> String {
    const MAX_WIDTH: usize = 50;
    let mut buf = String::new();
    let len = pieces.iter().map(|s| s.len()).sum::<usize>() + 2 * pieces.len().saturating_sub(1);
    if len <= MAX_WIDTH {
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                buf.push_str(", ");
            }
            buf.push_str(piece);
        }
        if trailing_comma {
            buf.push(',');
        }
    } else {
        for piece in pieces {
            buf.push_str(piece.trim());
            buf.push_str(",\n");
        }
    }
    buf
}

/// typst's `pretty_array_like`.
pub fn pretty_array_like(parts: &[String], trailing_comma: bool) -> String {
    let list = pretty_comma_list(parts, trailing_comma);
    let mut buf = String::new();
    buf.push('(');
    if list.contains('\n') {
        buf.push('\n');
        for (i, line) in list.lines().enumerate() {
            if i > 0 {
                buf.push('\n');
            }
            buf.push_str("  ");
            buf.push_str(line);
        }
        buf.push('\n');
    } else {
        buf.push_str(&list);
    }
    buf.push(')');
    buf
}

fn is_ident(s: &str) -> bool {
    typst_syntax::is_ident(s)
}

fn repr_key(k: &str) -> String {
    if is_ident(k) { k.to_string() } else { repr_str(k) }
}

/// typst's `repr()`.
pub fn repr(v: &Value) -> String {
    match v {
        Value::None => "none".into(),
        Value::Auto => "auto".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => repr_float(*f),
        Value::Str(s) => repr_str(s),
        Value::Date(d) => format!(
            "datetime{}",
            pretty_array_like(
                &[format!("year: {}", d.year), format!("month: {}", d.month), format!("day: {}", d.day)],
                false
            )
        ),
        Value::DateTime(d) => format!(
            "datetime{}",
            pretty_array_like(
                &[
                    format!("year: {}", d.date.year),
                    format!("month: {}", d.date.month),
                    format!("day: {}", d.date.day),
                    format!("hour: {}", d.hour),
                    format!("minute: {}", d.minute),
                    format!("second: {}", d.second),
                ],
                false
            )
        ),
        Value::Array(a) => {
            let max = 40;
            let mut parts: Vec<String> = a.iter().take(max).map(repr).collect();
            if a.len() > max {
                parts.push(format!(".. ({} items omitted)", a.len() - max));
            }
            pretty_array_like(&parts, a.len() == 1)
        }
        Value::Dict(d) => repr_dict(d.iter().map(|(k, v)| (&**k, v)), d.len()),
        Value::Record(r) => {
            if let Some((pos, named)) = crate::value::args_parts(v) {
                // typst lists named arguments first in a collected sink.
                let mut parts: Vec<String> = named.iter().map(|(k, v)| format!("{}: {}", k, repr(v))).collect();
                parts.extend(pos.iter().map(repr));
                return format!("arguments{}", pretty_array_like(&parts, false));
            }
            repr_dict(r.iter().map(|(k, v)| (k.as_str(), v)), r.len())
        }
        Value::Func(f) => match &f.repr {
            FuncRepr::Closure(_) => f.name.as_ref().map(|n| n.to_string()).unwrap_or_else(|| "(..) => ..".into()),
            FuncRepr::Bound { method, receiver: Value::Str(p) } if method.as_str() == "regex" => {
                format!("regex({})", repr_str(p))
            }
            FuncRepr::Bound { method, receiver: Value::Str(p) } if method.as_str() == "alignment" => p.to_string(),
            FuncRepr::With { .. } => "(..) => ..".into(),
            FuncRepr::Builtin(n) => n.as_str().rsplit('.').next().unwrap_or(n.as_str()).to_string(),
            _ => f.display_name(),
        },
        Value::Content(c) => repr_content(c),
        Value::Type(t) => match t {
            TypeTag::None => "type(none)".into(),
            TypeTag::Auto => "type(auto)".into(),
            t => crate::value::type_display_name(*t).into(),
        },
        Value::Label(l) => {
            if typst_syntax::is_valid_label_literal_id(l.as_str()) {
                format!("<{l}>")
            } else {
                format!("label({})", repr_str(l.as_str()))
            }
        }
        Value::Module(m) => format!("<module {}>", m.name),
    }
}

fn repr_dict<'a>(it: impl Iterator<Item = (&'a str, &'a Value)>, len: usize) -> String {
    if len == 0 {
        return "(:)".into();
    }
    let max = 40;
    let mut parts: Vec<String> = it.take(max).map(|(k, v)| format!("{}: {}", repr_key(k), repr(v))).collect();
    if len > max {
        parts.push(format!(".. ({} pairs omitted)", len - max));
    }
    pretty_array_like(&parts, false)
}

/// An approximation of typst's content repr: `[text]` for plain text,
/// otherwise the element name with its plain text.
pub fn repr_content(c: &Content) -> String {
    let t = c.plain_text();
    let mut s = String::from("[");
    for ch in t.chars() {
        if matches!(ch, '[' | ']' | '\\' | '#' | '*' | '_' | '$' | '`' | '<' | '>' | '@') {
            s.push('\\');
        }
        s.push(ch);
    }
    s.push(']');
    s
}

/// Convert a value to text for `str()`.
pub fn to_str(v: &Value) -> Option<String> {
    Some(match v {
        Value::Int(i) => display_int(*i),
        Value::Float(f) => display_float(*f),
        Value::Str(s) => s.to_string(),
        // Extension: typst rejects datetimes in `str()`; we use `display()`.
        Value::Date(d) => d.to_string(),
        Value::DateTime(d) => format!("{} {:02}:{:02}:{:02}", d.date, d.hour, d.minute, d.second),
        Value::Label(l) => l.to_string(),
        Value::Type(t) => crate::value::type_long_name(*t).into(),
        _ => return None,
    })
}

/// Convert a value placed into markup into content (typst's `display`).
pub fn display(v: &Value) -> Content {
    match v {
        Value::None => Content::empty(),
        Value::Int(i) => Content::text(display_int(*i)),
        Value::Float(f) => Content::text(display_float(*f)),
        // A newline in a displayed string is a line break, as in typst.
        Value::Str(s) if s.contains(['\n', '\r']) => {
            let mut v = Vec::new();
            for (i, line) in s.replace("\r\n", "\n").split(['\n', '\r']).enumerate() {
                if i > 0 {
                    v.push(Inline::Break);
                }
                if !line.is_empty() {
                    v.push(Inline::text(line));
                }
            }
            Content::Inline(v)
        }
        Value::Str(s) => Content::Inline(vec![Inline::Text(s.clone())]),
        Value::Content(c) => (**c).clone(),
        Value::Label(_) => Content::empty(),
        other => Content::Inline(vec![Inline::RawSpan { lang: Some("typc".into()), text: repr(other).into() }]),
    }
}

// ------------------------------------------------------------------ equality

/// typst's `==`.
pub fn equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Float(y)) | (Value::Float(y), Value::Int(x)) => (*x as f64) == *y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| equal(a, b)),
        (Value::Dict(x), Value::Dict(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| equal(v, w)))
        }
        (Value::Record(x), Value::Record(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| equal(v, w)))
        }
        (Value::Dict(x), Value::Record(y)) | (Value::Record(y), Value::Dict(x)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(&**k).is_some_and(|w| equal(v, w)))
        }
        (Value::Func(x), Value::Func(y)) => {
            use helia_core::StableHash;
            std::sync::Arc::ptr_eq(x, y) || x.repr.stable_hash() == y.repr.stable_hash()
        }
        (Value::Date(x), Value::DateTime(y)) | (Value::DateTime(y), Value::Date(x)) => {
            y.hour == 0 && y.minute == 0 && y.second == 0 && y.date == *x
        }
        _ => a == b,
    }
}

/// typst's ordering comparison. `Err` carries the message.
pub fn compare(a: &Value, b: &Value) -> Result<Ordering, String> {
    let fail = || format!("cannot compare {} and {}", repr_short(a), repr_short(b));
    Ok(match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Int(x), Value::Float(y)) => cmp_f(*x as f64, *y).ok_or_else(fail)?,
        (Value::Float(x), Value::Int(y)) => cmp_f(*x, *y as f64).ok_or_else(fail)?,
        (Value::Float(x), Value::Float(y)) => cmp_f(*x, *y).ok_or_else(fail)?,
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Date(x), Value::Date(y)) => x.cmp(y),
        (Value::DateTime(x), Value::DateTime(y)) => x.cmp(y),
        // A date compares as its midnight (typst errors here; project metadata
        // mixes `date` fields with `helia.date.today()` and datetimes).
        (Value::Date(x), Value::DateTime(y)) => (*x, 0u8, 0u8, 0u8).cmp(&(y.date, y.hour, y.minute, y.second)),
        (Value::DateTime(x), Value::Date(y)) => (x.date, x.hour, x.minute, x.second).cmp(&(*y, 0, 0, 0)),
        (Value::Array(x), Value::Array(y)) => {
            for (p, q) in x.iter().zip(y.iter()) {
                match compare(p, q)? {
                    Ordering::Equal => continue,
                    o => return Ok(o),
                }
            }
            x.len().cmp(&y.len())
        }
        _ => return Err(fail()),
    })
}

fn cmp_f(a: f64, b: f64) -> Option<Ordering> {
    a.partial_cmp(&b)
}

/// Short description of a value for error messages: its repr if short,
/// else its type.
pub fn repr_short(v: &Value) -> String {
    match v {
        Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::None | Value::Auto => repr(v),
        Value::Str(s) if s.len() <= 20 => repr(v),
        _ => long_name(v).to_string(),
    }
}

// ------------------------------------------------------------------ arithmetic

type OpResult = Result<Value, String>;

fn too_large() -> String {
    "value is too large".into()
}

fn check_len(n: usize) -> Result<(), String> {
    if n > MAX_LEN { Err("value is too large (length limit exceeded)".into()) } else { Ok(()) }
}

/// `a + b`.
pub fn add(a: Value, b: Value) -> OpResult {
    Ok(match (a, b) {
        (a, Value::None) => a,
        (Value::None, b) => b,
        (Value::Int(x), Value::Int(y)) => Value::Int(x.checked_add(y).ok_or_else(too_large)?),
        (Value::Int(x), Value::Float(y)) => Value::Float(x as f64 + y),
        (Value::Float(x), Value::Int(y)) => Value::Float(x + y as f64),
        (Value::Float(x), Value::Float(y)) => Value::Float(x + y),
        (Value::Str(x), Value::Str(y)) => {
            check_len(x.len() + y.len())?;
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(&x);
            s.push_str(&y);
            Value::Str(s.into())
        }
        (Value::Content(x), Value::Content(y)) => Value::content(join_content((*x).clone(), (*y).clone())),
        (Value::Content(x), Value::Str(y)) => Value::content(join_content((*x).clone(), Content::text(&*y))),
        (Value::Str(x), Value::Content(y)) => Value::content(join_content(Content::text(&*x), (*y).clone())),
        (Value::Array(x), Value::Array(y)) => {
            check_len(x.len() + y.len())?;
            Value::Array(x.iter().chain(y.iter()).cloned().collect())
        }
        (Value::Dict(x), Value::Dict(y)) => {
            let mut d = (*x).clone();
            for (k, v) in y.iter() {
                d.insert(k.clone(), v.clone());
            }
            Value::Dict(Arc::new(d))
        }
        (a, b) => return Err(format!("cannot add {} and {}", long_name(&a), long_name(&b))),
    })
}

/// `a - b`.
pub fn sub(a: Value, b: Value) -> OpResult {
    Ok(match (a, b) {
        (Value::Int(x), Value::Int(y)) => Value::Int(x.checked_sub(y).ok_or_else(too_large)?),
        (Value::Int(x), Value::Float(y)) => Value::Float(x as f64 - y),
        (Value::Float(x), Value::Int(y)) => Value::Float(x - y as f64),
        (Value::Float(x), Value::Float(y)) => Value::Float(x - y),
        (a, b) => return Err(format!("cannot subtract {} from {}", long_name(&b), long_name(&a))),
    })
}

fn repeat_count(n: i64) -> Result<usize, String> {
    usize::try_from(n).map_err(|_| "number must be at least zero".to_string())
}

/// `a * b`.
pub fn mul(a: Value, b: Value) -> OpResult {
    Ok(match (a, b) {
        (Value::Int(x), Value::Int(y)) => Value::Int(x.checked_mul(y).ok_or_else(too_large)?),
        (Value::Int(x), Value::Float(y)) => Value::Float(x as f64 * y),
        (Value::Float(x), Value::Int(y)) => Value::Float(x * y as f64),
        (Value::Float(x), Value::Float(y)) => Value::Float(x * y),
        (Value::Str(s), Value::Int(n)) | (Value::Int(n), Value::Str(s)) => {
            let n = repeat_count(n)?;
            check_len(s.len().saturating_mul(n))?;
            Value::Str(s.repeat(n).into())
        }
        (Value::Array(a), Value::Int(n)) | (Value::Int(n), Value::Array(a)) => {
            let n = repeat_count(n)?;
            check_len(a.len().saturating_mul(n))?;
            let mut v = Vec::with_capacity(a.len() * n);
            for _ in 0..n {
                v.extend(a.iter().cloned());
            }
            Value::Array(v.into())
        }
        (Value::Content(c), Value::Int(n)) | (Value::Int(n), Value::Content(c)) => {
            let n = repeat_count(n)?;
            check_len(crate::content::width(&c).saturating_mul(n))?;
            let mut out = Content::empty();
            for _ in 0..n {
                out = join_content(out, (*c).clone());
            }
            Value::content(out)
        }
        (a, b) => return Err(format!("cannot multiply {} with {}", long_name(&a), long_name(&b))),
    })
}

/// `a / b`.
pub fn div(a: Value, b: Value) -> OpResult {
    let zero = match &b {
        Value::Int(0) => true,
        Value::Float(f) => *f == 0.0,
        _ => false,
    };
    if zero && matches!(a, Value::Int(_) | Value::Float(_)) {
        return Err("cannot divide by zero".into());
    }
    Ok(match (a, b) {
        (Value::Int(x), Value::Int(y)) => Value::Float(x as f64 / y as f64),
        (Value::Int(x), Value::Float(y)) => Value::Float(x as f64 / y),
        (Value::Float(x), Value::Int(y)) => Value::Float(x / y as f64),
        (Value::Float(x), Value::Float(y)) => Value::Float(x / y),
        (a, b) => return Err(format!("cannot divide {} by {}", long_name(&a), long_name(&b))),
    })
}

/// Unary minus.
pub fn neg(a: Value) -> OpResult {
    Ok(match a {
        Value::Int(x) => Value::Int(x.checked_neg().ok_or_else(too_large)?),
        Value::Float(x) => Value::Float(-x),
        a => return Err(format!("cannot apply unary '-' to {}", long_name(&a))),
    })
}

/// Unary plus.
pub fn pos(a: Value) -> OpResult {
    Ok(match a {
        Value::Int(_) | Value::Float(_) => a,
        a => return Err(format!("cannot apply unary '+' to {}", long_name(&a))),
    })
}

/// `not a`.
pub fn not(a: Value) -> OpResult {
    Ok(match a {
        Value::Bool(b) => Value::Bool(!b),
        a => return Err(format!("cannot apply 'not' to {}", long_name(&a))),
    })
}

/// `a in b`.
pub fn contains(a: &Value, b: &Value) -> Result<bool, String> {
    Ok(match (a, b) {
        (Value::Str(x), Value::Str(y)) => y.contains(&**x),
        (a, Value::Array(arr)) => arr.iter().any(|v| equal(a, v)),
        (Value::Str(k), Value::Dict(d)) => d.contains_key(&**k),
        (Value::Str(k), Value::Record(r)) => r.contains_key(&**k),
        (Value::Str(k), Value::Module(m)) => m.members.contains_key(&**k),
        _ => return Err(format!("cannot apply 'in' to {} and {}", long_name(a), long_name(b))),
    })
}

/// typst's join, used by code blocks and loops.
pub fn join(a: Value, b: Value) -> OpResult {
    Ok(match (a, b) {
        (a, Value::None) => a,
        (Value::None, b) => b,
        (Value::Str(x), Value::Str(y)) => {
            check_len(x.len() + y.len())?;
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(&x);
            s.push_str(&y);
            Value::Str(s.into())
        }
        (Value::Array(x), Value::Array(y)) => {
            check_len(x.len() + y.len())?;
            Value::Array(x.iter().chain(y.iter()).cloned().collect())
        }
        (Value::Dict(x), Value::Dict(y)) => {
            let mut d: Dict = (*x).clone();
            for (k, v) in y.iter() {
                d.insert(k.clone(), v.clone());
            }
            Value::Dict(Arc::new(d))
        }
        (Value::Content(x), Value::Content(y)) => {
            check_len(crate::content::width(&x) + crate::content::width(&y))?;
            Value::content(join_content(unwrap_arc(x), unwrap_arc(y)))
        }
        (Value::Content(x), b) if joinable_display(&b) => Value::content(join_content(unwrap_arc(x), display(&b))),
        (a, Value::Content(y)) if joinable_display(&a) => Value::content(join_content(display(&a), unwrap_arc(y))),
        (a, b) => return Err(format!("cannot join {} with {}", long_name(&a), long_name(&b))),
    })
}

fn joinable_display(_v: &Value) -> bool {
    true
}

/// Take the content out of an `Arc` without cloning when uniquely owned.
pub fn unwrap_arc(c: Arc<Content>) -> Content {
    Arc::try_unwrap(c).unwrap_or_else(|c| (*c).clone())
}
