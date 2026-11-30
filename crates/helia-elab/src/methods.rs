//! Methods on values (typst's string, array, dictionary, content, datetime,
//! number and function methods).

use std::cmp::Ordering;
use std::sync::Arc;

use helia_core::{Args, Content, Dict, Func, FuncRepr, Value, codes};
use typst_syntax::Span as TSpan;
use typst_syntax::ast::Expr;
use unicode_segmentation::UnicodeSegmentation;

use crate::builtins::{expect_bool, expect_int, expect_str};
use crate::eval::{ArgList, R, Vm};
use crate::ops;

/// Grapheme clusters of a string.
pub fn clusters(s: &str) -> Vec<&str> {
    s.graphemes(true).collect()
}

/// Resolve a possibly negative index.
pub fn index(i: i64, len: usize) -> Option<usize> {
    let len_i = i64::try_from(len).ok()?;
    let j = if i < 0 { len_i.checked_add(i)? } else { i };
    if j < 0 || j >= len_i { None } else { Some(j as usize) }
}

/// Resolve a possibly negative slice bound (may equal `len`).
fn bound(i: i64, len: usize) -> Option<usize> {
    let len_i = i64::try_from(len).ok()?;
    let j = if i < 0 { len_i.checked_add(i)? } else { i };
    if j < 0 || j > len_i { None } else { Some(j as usize) }
}

pub fn is_mutating(name: &str) -> bool {
    matches!(name, "push" | "pop" | "insert" | "remove")
}

/// Call a mutating method on a place.
pub fn call_mutating(vm: &mut Vm, place: Expr, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let args: Vec<Value> = al.rest();
    let default = al.named("default");
    al.finish(vm)?;
    let name = name.to_string();
    vm.mutate(place, move |v| -> Result<Value, (&'static str, String)> {
        let rt = |m: String| (codes::E_RUNTIME, m);
        let arity = |m: &str| (codes::E_ARITY, m.to_string());
        match v {
            Value::Array(a) => match (name.as_str(), args.as_slice()) {
                ("push", [x]) => {
                    if a.len() >= ops::MAX_LEN {
                        return Err(rt("array is too large".into()));
                    }
                    let mut vec = a.to_vec();
                    vec.push(x.clone());
                    *a = vec.into();
                    Ok(Value::None)
                }
                ("pop", []) => {
                    let mut vec = a.to_vec();
                    let r = vec.pop().ok_or_else(|| rt("array is empty".into()))?;
                    *a = vec.into();
                    Ok(r)
                }
                ("insert", [Value::Int(i), x]) => {
                    let len = a.len();
                    let idx = bound(*i, len)
                        .ok_or_else(|| rt(format!("array index out of bounds (index: {i}, len: {len})")))?;
                    let mut vec = a.to_vec();
                    vec.insert(idx, x.clone());
                    *a = vec.into();
                    Ok(Value::None)
                }
                ("remove", [Value::Int(i)]) => {
                    let len = a.len();
                    match index(*i, len) {
                        Some(idx) => {
                            let mut vec = a.to_vec();
                            let r = vec.remove(idx);
                            *a = vec.into();
                            Ok(r)
                        }
                        None => match &default {
                            Some(d) => Ok(d.clone()),
                            None => Err(rt(format!("array index out of bounds (index: {i}, len: {len})"))),
                        },
                    }
                }
                ("push" | "pop" | "insert" | "remove", _) => Err(arity("wrong arguments for array method")),
                _ => Err(rt(format!("array does not have a method `{name}`"))),
            },
            Value::Dict(d) => match (name.as_str(), args.as_slice()) {
                ("insert", [Value::Str(k), x]) => {
                    Arc::make_mut(d).insert(k.clone(), x.clone());
                    Ok(Value::None)
                }
                ("remove", [Value::Str(k)]) => match Arc::make_mut(d).shift_remove(&**k) {
                    Some(x) => Ok(x),
                    None => match &default {
                        Some(x) => Ok(x.clone()),
                        None => Err(rt(format!("dictionary does not contain key {}", ops::repr_str(k)))),
                    },
                },
                ("insert" | "remove", _) => Err(arity("wrong arguments for dictionary method")),
                _ => Err(rt(format!("dictionary does not have a method `{name}`"))),
            },
            other => Err((codes::E_TYPE, format!("{} does not have a method `{name}`", ops::long_name(other)))),
        }
    })
    .map_err(|c| match c {
        crate::eval::Ctrl::Error(mut d) => {
            if d.span.is_none() {
                d.span = Some(vm.span(span));
            }
            crate::eval::Ctrl::Error(d)
        }
        c => c,
    })
}

/// Call a method on a value.
pub fn call(vm: &mut Vm, target: Value, name: &str, al: ArgList, name_span: TSpan) -> R<Value> {
    let _ = name_span;
    match target {
        Value::Str(s) => str_method(vm, s, name, al),
        Value::Array(a) => array_method(vm, a, name, al),
        Value::Dict(d) => dict_method(vm, DictLike::Dict(d), name, al),
        Value::Record(r) if crate::value::is_args(&Value::Record(r.clone())) => {
            args_method(vm, Value::Record(r), name, al)
        }
        Value::Record(r) => dict_method(vm, DictLike::Record(r), name, al),
        Value::Content(c) => content_method(vm, c, name, al),
        Value::Int(i) => int_method(vm, i, name, al),
        Value::Float(f) => float_method(vm, f, name, al),
        Value::Date(_) | Value::DateTime(_) => crate::datetime::method(vm, &target, name, al),
        Value::Func(f) => func_method(vm, f, name, al),
        Value::Label(_) => Err(vm.ty(al.span, format!("label does not have a method `{name}`"))),
        other => Err(vm.ty(al.span, format!("{} does not have a method `{name}`", ops::long_name(&other)))),
    }
}

/// Call a bound method (`FuncRepr::Bound`).
pub fn call_bound(vm: &mut Vm, method: &str, receiver: Value, mut al: ArgList) -> R<Value> {
    let span = al.span;
    match method {
        "func.with" => {
            let Value::Func(f) = receiver else { return Err(vm.rt(span, "malformed with")) };
            let pos = al.rest();
            let named = al.take_named();
            Ok(Value::func(Func {
                name: f.name.clone(),
                repr: FuncRepr::With { func: f, args: Args { pos, named } },
                span: None,
            }))
        }
        "func.where" => {
            let named = al.take_named();
            al.finish(vm)?;
            let d: Dict = named.into_iter().map(|(k, v)| (Arc::from(k.as_str()), v)).collect();
            Ok(Value::func(Func::bound("selector.where", Value::array([receiver, Value::Dict(Arc::new(d))]))))
        }
        "capture.code" => crate::namespace::capture_code(vm, receiver, al),
        "link-type.link" => crate::links::method_link(vm, receiver, al),
        "regex" => Err(vm.ty(span, "a regex is not callable")),
        "selector.where" => Err(vm.ty(span, "a selector is not callable")),
        other => call(vm, receiver, other.rsplit('.').next().unwrap_or(other), al, span),
    }
}

// ------------------------------------------------------------------ patterns

enum Pattern {
    Str(Arc<str>),
    Regex(regex::Regex),
}

fn pattern(vm: &Vm, v: &Value, span: TSpan) -> R<Pattern> {
    match v {
        Value::Str(s) => Ok(Pattern::Str(s.clone())),
        Value::Func(f) => match &f.repr {
            FuncRepr::Bound { method, receiver: Value::Str(p) } if method.as_str() == "regex" => {
                regex::Regex::new(p).map(Pattern::Regex).map_err(|e| vm.rt(span, format!("invalid regex: {e}")))
            }
            _ => Err(vm.ty(span, "expected string or regex, found function")),
        },
        other => Err(vm.ty(span, format!("expected string or regex, found {}", ops::long_name(other)))),
    }
}

impl Pattern {
    /// All matches as (start, end, captures).
    fn find_all(&self, s: &str) -> Vec<(usize, usize, Vec<Value>)> {
        match self {
            Pattern::Str(p) => s.match_indices(&**p).map(|(i, m)| (i, i + m.len(), vec![])).collect(),
            Pattern::Regex(r) => r
                .captures_iter(s)
                .filter_map(|c| {
                    let m = c.get(0)?;
                    let caps =
                        c.iter().skip(1).map(|g| g.map(|g| Value::str(g.as_str())).unwrap_or(Value::None)).collect();
                    Some((m.start(), m.end(), caps))
                })
                .collect(),
        }
    }

    fn find_first(&self, s: &str) -> Option<(usize, usize, Vec<Value>)> {
        match self {
            Pattern::Str(p) => s.find(&**p).map(|i| (i, i + p.len(), vec![])),
            Pattern::Regex(_) => self.find_all(s).into_iter().next(),
        }
    }
}

fn match_dict(s: &str, (start, end, caps): (usize, usize, Vec<Value>)) -> Value {
    Value::dict([
        (Arc::from("start"), Value::Int(start as i64)),
        (Arc::from("end"), Value::Int(end as i64)),
        (Arc::from("text"), Value::str(&s[start..end])),
        (Arc::from("captures"), Value::array(caps)),
    ])
}

// ------------------------------------------------------------------ str

fn str_method(vm: &mut Vm, s: Arc<str>, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let r = match name {
        "len" => Value::Int(s.len() as i64),
        "first" | "last" => {
            let default = al.named("default");
            let g = if name == "first" { s.graphemes(true).next() } else { s.graphemes(true).next_back() };
            match (g, default) {
                (Some(g), _) => Value::str(g),
                (None, Some(d)) => d,
                (None, None) => return Err(vm.rt(span, "string is empty")),
            }
        }
        "at" => {
            let i = al.expect(vm, "index")?;
            let default = al.named("default");
            let i = expect_int(vm, &i, span, "index")?;
            let len = s.len();
            match bound(i, len).filter(|&j| j < len) {
                Some(j) if s.is_char_boundary(j) => {
                    let g = s[j..].graphemes(true).next().unwrap_or("");
                    Value::str(g)
                }
                Some(_) => return Err(vm.rt(span, format!("string index {i} is not a character boundary"))),
                None => {
                    match default {
                        Some(d) => d,
                        None => {
                            return Err(vm.rt(span, format!("string index out of bounds (index: {i}, len: {len}) and no default value was specified")));
                        }
                    }
                }
            }
        }
        "slice" => {
            let start = al.expect(vm, "start")?;
            let end = al.eat().or_else(|| al.named("end"));
            let count = al.named("count");
            let len = s.len();
            let start_i = expect_int(vm, &start, span, "start")?;
            let a = bound(start_i, len)
                .ok_or_else(|| vm.rt(span, format!("string index out of bounds (index: {start_i}, len: {len})")))?;
            let b = match (end, count) {
                (Some(Value::None) | None, None) => len,
                (Some(e), None) => {
                    let e = expect_int(vm, &e, span, "end")?;
                    bound(e, len)
                        .ok_or_else(|| vm.rt(span, format!("string index out of bounds (index: {e}, len: {len})")))?
                }
                (_, Some(c)) => {
                    let c = expect_int(vm, &c, span, "count")?;
                    let e = start_i.saturating_add(c);
                    bound(e, len)
                        .ok_or_else(|| vm.rt(span, format!("string index out of bounds (index: {e}, len: {len})")))?
                }
            };
            let b = b.max(a);
            if !s.is_char_boundary(a) || !s.is_char_boundary(b) {
                return Err(vm.rt(span, "string index is not a character boundary"));
            }
            Value::str(&s[a..b])
        }
        "clusters" => Value::array(s.graphemes(true).map(Value::str)),
        "codepoints" => Value::array(s.chars().map(|c| Value::str(c.to_string()))),
        "contains" | "starts-with" | "ends-with" => {
            let p = al.expect(vm, "pattern")?;
            let p = pattern(vm, &p, span)?;
            let b = match (&p, name) {
                (Pattern::Str(p), "contains") => s.contains(&**p),
                (Pattern::Str(p), "starts-with") => s.starts_with(&**p),
                (Pattern::Str(p), _) => s.ends_with(&**p),
                (Pattern::Regex(r), "contains") => r.is_match(&s),
                (Pattern::Regex(r), "starts-with") => r.find(&s).is_some_and(|m| m.start() == 0),
                (Pattern::Regex(r), _) => r.find_iter(&s).last().is_some_and(|m| m.end() == s.len()),
            };
            Value::Bool(b)
        }
        "find" => {
            let p = al.expect(vm, "pattern")?;
            let p = pattern(vm, &p, span)?;
            p.find_first(&s).map(|(a, b, _)| Value::str(&s[a..b])).unwrap_or(Value::None)
        }
        "position" => {
            let p = al.expect(vm, "pattern")?;
            let p = pattern(vm, &p, span)?;
            p.find_first(&s).map(|(a, _, _)| Value::Int(a as i64)).unwrap_or(Value::None)
        }
        "match" => {
            let p = al.expect(vm, "pattern")?;
            let p = pattern(vm, &p, span)?;
            p.find_first(&s).map(|m| match_dict(&s, m)).unwrap_or(Value::None)
        }
        "matches" => {
            let p = al.expect(vm, "pattern")?;
            let p = pattern(vm, &p, span)?;
            Value::array(p.find_all(&s).into_iter().map(|m| match_dict(&s, m)))
        }
        "replace" => {
            let p = al.expect(vm, "pattern")?;
            let rep = al.expect(vm, "replacement")?;
            let count = match al.named("count") {
                Some(Value::None) | None => usize::MAX,
                Some(c) => expect_int(vm, &c, span, "count")?.max(0) as usize,
            };
            let p = pattern(vm, &p, span)?;
            if !matches!(rep, Value::Str(_) | Value::Func(_)) {
                return Err(vm.ty(span, format!("expected string or function, found {}", ops::long_name(&rep))));
            }
            let mut out = String::new();
            let mut last = 0;
            for m in p.find_all(&s).into_iter().take(count) {
                let (a, b) = (m.0, m.1);
                out.push_str(&s[last..a]);
                match &rep {
                    Value::Str(r) => out.push_str(r),
                    Value::Func(f) => {
                        let f = f.clone();
                        let v =
                            vm.call_func(&f, Args { pos: vec![match_dict(&s, m)], named: Default::default() }, span)?;
                        let r = expect_str(vm, &v, span, "replacement")?;
                        out.push_str(&r);
                    }
                    other => {
                        return Err(
                            vm.ty(span, format!("expected string or function, found {}", ops::long_name(other)))
                        );
                    }
                }
                last = b;
                if out.len() > ops::MAX_LEN {
                    return Err(vm.rt(span, "string is too large"));
                }
            }
            out.push_str(&s[last..]);
            Value::str(out)
        }
        "rev" => Value::str(s.graphemes(true).rev().collect::<String>()),
        "split" => {
            let p = al.eat();
            match p {
                None | Some(Value::None) => Value::array(s.split_whitespace().map(Value::str)),
                Some(p) => {
                    let p = pattern(vm, &p, span)?;
                    match p {
                        Pattern::Str(ps) if ps.is_empty() => {
                            let mut v = vec![Value::str("")];
                            v.extend(s.graphemes(true).map(Value::str));
                            v.push(Value::str(""));
                            Value::array(v)
                        }
                        Pattern::Str(ps) => Value::array(s.split(&*ps).map(Value::str)),
                        Pattern::Regex(r) => Value::array(r.split(&s).map(Value::str)),
                    }
                }
            }
        }
        "trim" => {
            let p = al.eat().or_else(|| al.named("pattern"));
            let at = al.named("at");
            let repeat = match al.named("repeat") {
                Some(v) => expect_bool(vm, &v, span, "repeat")?,
                None => true,
            };
            let side = match &at {
                None | Some(Value::None) => None,
                Some(v) => match crate::builtins::alignment(v) {
                    Some("start") => Some(true),
                    Some("end") => Some(false),
                    _ => return Err(vm.ty(span, "expected either `start` or `end`")),
                },
            };
            let mut start = side != Some(false);
            let end = side != Some(true);
            let pat = match p {
                None | Some(Value::None) => None,
                Some(v) => Some(pattern(vm, &v, span)?),
            };
            let out: String = match pat {
                None => match side {
                    None => s.trim().into(),
                    Some(true) => s.trim_start().into(),
                    Some(false) => s.trim_end().into(),
                },
                Some(Pattern::Str(p)) => {
                    let mut t: &str = &s;
                    if repeat {
                        if start {
                            t = t.trim_start_matches(&*p);
                        }
                        if end {
                            t = t.trim_end_matches(&*p);
                        }
                    } else {
                        if start {
                            t = t.strip_prefix(&*p).unwrap_or(t);
                        }
                        if end {
                            t = t.strip_suffix(&*p).unwrap_or(t);
                        }
                    }
                    t.into()
                }
                Some(Pattern::Regex(re)) => {
                    let mut last = None;
                    let mut range = 0..s.len();
                    for m in re.find_iter(&s) {
                        let consecutive = last == Some(m.start());
                        start &= m.start() == 0 || consecutive;
                        if start {
                            range.start = m.end();
                            start &= repeat;
                        }
                        if end && (!consecutive || !repeat) {
                            range.end = m.start();
                        }
                        last = Some(m.end());
                    }
                    if last.is_some_and(|last| last < s.len()) {
                        range.end = s.len();
                    }
                    s[range.start..range.start.max(range.end)].into()
                }
            };
            Value::str(out)
        }
        "to-unicode" => {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Value::Int(c as i64),
                _ => return Err(vm.rt(span, "expected exactly one character")),
            }
        }
        "normalize" => {
            use unicode_normalization::UnicodeNormalization;
            let form = match al.named("form") {
                None => "nfc".to_string(),
                Some(Value::Str(f)) => f.to_lowercase(),
                Some(other) => return Err(vm.ty(span, format!("expected string, found {}", ops::long_name(&other)))),
            };
            Value::str(match form.as_str() {
                "nfc" => s.nfc().collect::<String>(),
                "nfd" => s.nfd().collect::<String>(),
                "nfkc" => s.nfkc().collect::<String>(),
                "nfkd" => s.nfkd().collect::<String>(),
                _ => return Err(vm.rt(span, "expected one of \"nfc\", \"nfd\", \"nfkc\", \"nfkd\"")),
            })
        }
        _ => return Err(vm.ty(span, format!("string does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

// ------------------------------------------------------------------ array

fn call1(vm: &mut Vm, f: &Value, x: Value, span: TSpan) -> R<Value> {
    vm.call_value(f.clone(), Args { pos: vec![x], named: Default::default() }, span)
}

fn call2(vm: &mut Vm, f: &Value, x: Value, y: Value, span: TSpan) -> R<Value> {
    vm.call_value(f.clone(), Args { pos: vec![x, y], named: Default::default() }, span)
}

fn want_bool(vm: &Vm, v: Value, span: TSpan) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(b),
        other => Err(vm.ty(span, format!("expected boolean from function, found {}", ops::long_name(&other)))),
    }
}

fn array_method(vm: &mut Vm, a: Arc<[Value]>, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let len = a.len();
    let r = match name {
        "len" => Value::Int(len as i64),
        "first" | "last" => {
            let default = al.named("default");
            let x = if name == "first" { a.first() } else { a.last() };
            match (x, default) {
                (Some(x), _) => x.clone(),
                (None, Some(d)) => d,
                (None, None) => return Err(vm.rt(span, "array is empty")),
            }
        }
        "at" => {
            let i = al.expect(vm, "index")?;
            let default = al.named("default");
            let i = expect_int(vm, &i, span, "index")?;
            match (index(i, len), default) {
                (Some(j), _) => a[j].clone(),
                (None, Some(d)) => d,
                (None, None) => {
                    return Err(vm.rt(
                        span,
                        format!(
                            "array index out of bounds (index: {i}, len: {len}) and no default value was specified"
                        ),
                    ));
                }
            }
        }
        "slice" => {
            let start = al.expect(vm, "start")?;
            let end = al.eat().or_else(|| al.named("end"));
            let count = al.named("count");
            let s = expect_int(vm, &start, span, "start")?;
            let x = bound(s, len)
                .ok_or_else(|| vm.rt(span, format!("array index out of bounds (index: {s}, len: {len})")))?;
            let y = match (end, count) {
                (Some(Value::None) | None, None) => len,
                (Some(e), None) => {
                    let e = expect_int(vm, &e, span, "end")?;
                    bound(e, len)
                        .ok_or_else(|| vm.rt(span, format!("array index out of bounds (index: {e}, len: {len})")))?
                }
                (_, Some(c)) => {
                    let c = expect_int(vm, &c, span, "count")?;
                    let e = s.saturating_add(c);
                    bound(e, len)
                        .ok_or_else(|| vm.rt(span, format!("array index out of bounds (index: {e}, len: {len})")))?
                }
            };
            Value::Array(a[x..y.max(x)].to_vec().into())
        }
        "contains" => {
            let x = al.expect(vm, "value")?;
            Value::Bool(a.iter().any(|v| ops::equal(v, &x)))
        }
        "find" | "position" => {
            let f = al.expect(vm, "searcher")?;
            let mut out = Value::None;
            for (i, x) in a.iter().enumerate() {
                let r = call1(vm, &f, x.clone(), span)?;
                if want_bool(vm, r, span)? {
                    out = if name == "find" { x.clone() } else { Value::Int(i as i64) };
                    break;
                }
            }
            out
        }
        "filter" => {
            let f = al.expect(vm, "test")?;
            let mut out = Vec::new();
            for x in a.iter() {
                let r = call1(vm, &f, x.clone(), span)?;
                if want_bool(vm, r, span)? {
                    out.push(x.clone());
                }
            }
            Value::Array(out.into())
        }
        "map" => {
            let f = al.expect(vm, "mapper")?;
            let mut out = Vec::with_capacity(len);
            for x in a.iter() {
                out.push(call1(vm, &f, x.clone(), span)?);
            }
            Value::Array(out.into())
        }
        "enumerate" => {
            let start = match al.named("start") {
                Some(s) => expect_int(vm, &s, span, "start")?,
                None => 0,
            };
            Value::array(a.iter().enumerate().map(|(i, x)| Value::array([Value::Int(start + i as i64), x.clone()])))
        }
        "zip" => {
            let exact = match al.named("exact") {
                Some(v) => expect_bool(vm, &v, span, "exact")?,
                None => false,
            };
            let others = al.rest();
            let mut arrs = vec![a.clone()];
            for o in others {
                match o {
                    Value::Array(x) => arrs.push(x),
                    other => return Err(vm.ty(span, format!("expected array, found {}", ops::long_name(&other)))),
                }
            }
            if exact && arrs.iter().any(|x| x.len() != len) {
                return Err(vm.rt(span, "array lengths do not match"));
            }
            let n = arrs.iter().map(|x| x.len()).min().unwrap_or(0);
            if arrs.len() == 1 {
                Value::array(a.iter().map(|x| Value::array([x.clone()])))
            } else {
                Value::array((0..n).map(|i| Value::array(arrs.iter().map(|x| x[i].clone()))))
            }
        }
        "fold" => {
            let init = al.expect(vm, "init")?;
            let f = al.expect(vm, "folder")?;
            let mut acc = init;
            for x in a.iter() {
                acc = call2(vm, &f, acc, x.clone(), span)?;
            }
            acc
        }
        "reduce" => {
            let f = al.expect(vm, "reducer")?;
            let mut it = a.iter();
            match it.next() {
                None => Value::None,
                Some(first) => {
                    let mut acc = first.clone();
                    for x in it {
                        acc = call2(vm, &f, acc, x.clone(), span)?;
                    }
                    acc
                }
            }
        }
        "sum" | "product" => {
            let default = al.named("default");
            let mut it = a.iter();
            match it.next() {
                None => match default {
                    Some(d) => d,
                    None => {
                        return Err(vm.rt(
                            span,
                            format!(
                                "cannot calculate {} of empty array with no default",
                                if name == "sum" { "sum" } else { "product" }
                            ),
                        ));
                    }
                },
                Some(first) => {
                    let mut acc = first.clone();
                    for x in it {
                        let r = if name == "sum" { ops::add(acc, x.clone()) } else { ops::mul(acc, x.clone()) };
                        acc = r.map_err(|m| vm.ty(span, m))?;
                    }
                    acc
                }
            }
        }
        "any" | "all" => {
            let f = al.expect(vm, "test")?;
            let want = name == "any";
            let mut out = !want;
            for x in a.iter() {
                let r = call1(vm, &f, x.clone(), span)?;
                if want_bool(vm, r, span)? == want {
                    out = want;
                    break;
                }
            }
            Value::Bool(out)
        }
        "flatten" => {
            let mut out = Vec::new();
            flatten(&a, &mut out, 0);
            if out.len() > ops::MAX_LEN {
                return Err(vm.rt(span, "array is too large"));
            }
            Value::Array(out.into())
        }
        "rev" => Value::Array(a.iter().rev().cloned().collect()),
        "split" => {
            let at = al.expect(vm, "at")?;
            let mut out = Vec::new();
            let mut cur = Vec::new();
            for x in a.iter() {
                if ops::equal(x, &at) {
                    out.push(Value::Array(std::mem::take(&mut cur).into()));
                } else {
                    cur.push(x.clone());
                }
            }
            out.push(Value::Array(cur.into()));
            Value::Array(out.into())
        }
        "join" => {
            let sep = al.eat().or_else(|| al.named("separator"));
            let last = al.named("last");
            let default = al.named("default");
            if len == 0 {
                match default {
                    Some(d) => d,
                    None => Value::None,
                }
            } else {
                let mut acc = Value::None;
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        let s = if i == len - 1 { last.clone().or_else(|| sep.clone()) } else { sep.clone() };
                        if let Some(s) = s {
                            acc = ops::join(acc, s).map_err(|m| vm.ty(span, m))?;
                        }
                    }
                    acc = ops::join(acc, x.clone()).map_err(|m| vm.ty(span, m))?;
                }
                acc
            }
        }
        "intersperse" => {
            let sep = al.expect(vm, "separator")?;
            let mut out = Vec::with_capacity(len * 2);
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(sep.clone());
                }
                out.push(x.clone());
            }
            Value::Array(out.into())
        }
        "chunks" | "windows" => {
            let n = al.expect(vm, "size")?;
            let exact = match al.named("exact") {
                Some(v) => expect_bool(vm, &v, span, "exact")?,
                None => false,
            };
            let n = expect_int(vm, &n, span, "size")?;
            if n <= 0 {
                return Err(vm.rt(span, "number must be positive"));
            }
            let n = n as usize;
            if name == "chunks" {
                Value::array(a.chunks(n).filter(|c| !exact || c.len() == n).map(|c| Value::Array(c.to_vec().into())))
            } else {
                Value::array(a.windows(n.max(1)).map(|c| Value::Array(c.to_vec().into())))
            }
        }
        "sorted" => {
            let key = al.named("key");
            let by = al.named("by");
            let mut items: Vec<(Value, Value)> = Vec::with_capacity(len);
            for x in a.iter() {
                let k = match &key {
                    Some(f) => call1(vm, f, x.clone(), span)?,
                    None => x.clone(),
                };
                items.push((k, x.clone()));
            }
            let mut err: Option<crate::eval::Ctrl> = None;
            if let Some(by) = by {
                // Insertion sort through the user comparator (stable).
                let mut out: Vec<(Value, Value)> = Vec::with_capacity(items.len());
                for it in items {
                    let mut pos = out.len();
                    while pos > 0 {
                        let r = call2(vm, &by, it.0.clone(), out[pos - 1].0.clone(), span)?;
                        if want_bool(vm, r, span)? {
                            pos -= 1;
                        } else {
                            break;
                        }
                    }
                    out.insert(pos, it);
                }
                Value::array(out.into_iter().map(|(_, v)| v))
            } else {
                items.sort_by(|x, y| match ops::compare(&x.0, &y.0) {
                    Ok(o) => o,
                    Err(m) => {
                        if err.is_none() {
                            err = Some(vm.ty(span, m));
                        }
                        Ordering::Equal
                    }
                });
                if let Some(e) = err {
                    return Err(e);
                }
                Value::array(items.into_iter().map(|(_, v)| v))
            }
        }
        "dedup" => {
            let key = al.named("key");
            let mut keys: Vec<Value> = Vec::new();
            let mut out = Vec::new();
            for x in a.iter() {
                let k = match &key {
                    Some(f) => call1(vm, f, x.clone(), span)?,
                    None => x.clone(),
                };
                if !keys.iter().any(|y| ops::equal(y, &k)) {
                    keys.push(k);
                    out.push(x.clone());
                }
            }
            Value::Array(out.into())
        }
        "to-dict" => {
            let mut d = Dict::new();
            for x in a.iter() {
                match x {
                    Value::Array(p) if p.len() == 2 => match &p[0] {
                        Value::Str(k) => {
                            d.insert(k.clone(), p[1].clone());
                        }
                        other => {
                            return Err(vm.ty(span, format!("expected string key, found {}", ops::long_name(other))));
                        }
                    },
                    _ => return Err(vm.rt(span, "expected pairs of (key, value)")),
                }
            }
            Value::Dict(Arc::new(d))
        }
        "push" | "pop" | "insert" | "remove" => return Err(vm.rt(span, "cannot mutate a temporary value")),
        _ => return Err(vm.ty(span, format!("array does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

fn flatten(a: &[Value], out: &mut Vec<Value>, depth: usize) {
    for x in a {
        match x {
            Value::Array(inner) if depth < 256 => flatten(inner, out, depth + 1),
            other => out.push(other.clone()),
        }
        if out.len() > ops::MAX_LEN {
            return;
        }
    }
}

// ------------------------------------------------------------------ dict

enum DictLike {
    Dict(Arc<Dict>),
    Record(Arc<helia_core::Record>),
}

impl DictLike {
    fn get(&self, k: &str) -> Option<Value> {
        match self {
            DictLike::Dict(d) => d.get(k).cloned(),
            DictLike::Record(r) => r.get(k).cloned(),
        }
    }
    fn pairs(&self) -> Vec<(Arc<str>, Value)> {
        match self {
            DictLike::Dict(d) => d.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            DictLike::Record(r) => r.iter().map(|(k, v)| (Arc::from(k.as_str()), v.clone())).collect(),
        }
    }
    fn len(&self) -> usize {
        match self {
            DictLike::Dict(d) => d.len(),
            DictLike::Record(r) => r.len(),
        }
    }
}

fn dict_method(vm: &mut Vm, d: DictLike, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let r = match name {
        "len" => Value::Int(d.len() as i64),
        "at" => {
            let k = al.expect(vm, "key")?;
            let default = al.named("default");
            let k = expect_str(vm, &k, span, "key")?;
            match (d.get(&k), default) {
                (Some(v), _) => v,
                (None, Some(x)) => x,
                (None, None) => {
                    return Err(vm.rt(
                        span,
                        format!(
                            "dictionary does not contain key {} and no default value was specified",
                            ops::repr_str(&k)
                        ),
                    ));
                }
            }
        }
        "keys" => Value::array(d.pairs().into_iter().map(|(k, _)| Value::Str(k))),
        "values" => Value::array(d.pairs().into_iter().map(|(_, v)| v)),
        "pairs" => Value::array(d.pairs().into_iter().map(|(k, v)| Value::array([Value::Str(k), v]))),
        "insert" | "remove" => return Err(vm.rt(span, "cannot mutate a temporary value")),
        _ => return Err(vm.ty(span, format!("dictionary does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

fn args_method(vm: &mut Vm, v: Value, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let Some((pos, named)) = crate::value::args_parts(&v) else { return Err(vm.rt(span, "malformed arguments")) };
    let r = match name {
        "pos" => Value::Array(pos),
        "named" => Value::Dict(named),
        "at" => {
            let k = al.expect(vm, "key")?;
            let default = al.named("default");
            let found = match &k {
                Value::Int(i) => index(*i, pos.len()).map(|j| pos[j].clone()),
                Value::Str(s) => named.get(&**s).cloned(),
                other => {
                    return Err(vm.ty(span, format!("expected integer or string, found {}", ops::long_name(other))));
                }
            };
            match (found, default) {
                (Some(x), _) => x,
                (None, Some(d)) => d,
                (None, None) => {
                    return Err(vm.rt(span, "arguments do not contain this key and no default value was specified"));
                }
            }
        }
        _ => return Err(vm.ty(span, format!("arguments do not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

// ------------------------------------------------------------------ content

fn content_method(vm: &mut Vm, c: Arc<Content>, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let r = match name {
        "func" => crate::builtins::element_func(&c),
        "fields" => crate::builtins::fields_value(&c),
        "has" => {
            let f = al.expect(vm, "field")?;
            let f = expect_str(vm, &f, span, "field")?;
            Value::Bool(crate::content::field(&c, &f).is_some())
        }
        "at" => {
            let f = al.expect(vm, "field")?;
            let default = al.named("default");
            let f = expect_str(vm, &f, span, "field")?;
            match (crate::content::field(&c, &f), default) {
                (Some(v), _) => v,
                (None, Some(d)) => d,
                (None, None) => {
                    return Err(vm.rt(
                        span,
                        format!(
                            "content does not contain field {} and no default value was specified",
                            ops::repr_str(&f)
                        ),
                    ));
                }
            }
        }
        "location" => return Err(vm.unsupported(span, "`location` (introspection)")),
        _ => return Err(vm.ty(span, format!("content does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

// ------------------------------------------------------------------ numbers

fn int_method(vm: &mut Vm, i: i64, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let r = match name {
        "signum" => Value::Int(i.signum()),
        "bit-not" => Value::Int(!i),
        "bit-and" | "bit-or" | "bit-xor" | "bit-lshift" | "bit-rshift" => {
            let o = al.expect(vm, "other")?;
            let o = expect_int(vm, &o, span, "other")?;
            match name {
                "bit-and" => Value::Int(i & o),
                "bit-or" => Value::Int(i | o),
                "bit-xor" => Value::Int(i ^ o),
                "bit-lshift" => {
                    let s = u32::try_from(o).map_err(|_| vm.rt(span, "number must be at least zero"))?;
                    Value::Int(i.checked_shl(s).ok_or_else(|| vm.rt(span, "the result is too large"))?)
                }
                _ => {
                    let logical = match al.named("logical") {
                        Some(v) => expect_bool(vm, &v, span, "logical")?,
                        None => false,
                    };
                    let s = u32::try_from(o).map_err(|_| vm.rt(span, "number must be at least zero"))?;
                    if logical {
                        Value::Int((i as u64).checked_shr(s).unwrap_or(0) as i64)
                    } else {
                        Value::Int(i.checked_shr(s).unwrap_or(if i < 0 { -1 } else { 0 }))
                    }
                }
            }
        }
        _ => return Err(vm.ty(span, format!("integer does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

fn float_method(vm: &mut Vm, f: f64, name: &str, al: ArgList) -> R<Value> {
    let span = al.span;
    let r = match name {
        "is-nan" => Value::Bool(f.is_nan()),
        "is-infinite" => Value::Bool(f.is_infinite()),
        "signum" => Value::Float(if f.is_nan() { f64::NAN } else { f.signum() }),
        _ => return Err(vm.ty(span, format!("float does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

// ------------------------------------------------------------------ functions

fn func_method(vm: &mut Vm, f: Arc<Func>, name: &str, al: ArgList) -> R<Value> {
    match name {
        "with" => call_bound(vm, "func.with", Value::Func(f), al),
        "where" => call_bound(vm, "func.where", Value::Func(f), al),
        _ => {
            if let Some(member) = crate::builtins::func_member(&f, name) {
                let args = Args { pos: al.pos[al.idx..].to_vec(), named: al.named.clone() };
                return vm.call_value(member, args, al.span);
            }
            Err(vm.ty(al.span, format!("function does not have a method `{name}`")))
        }
    }
}
