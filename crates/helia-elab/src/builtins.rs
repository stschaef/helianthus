//! Global builtins: types and constructors, `repr`, `range`, `calc`,
//! `datetime`, data decoding, and content functions.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use helia_core::value::ModuleValue;
use helia_core::{
    Block, Content, Date, DateTime, Dict, EnumItem, Func, FuncRepr, ImageSrc, Inline, Label, Symbol, TermItem, TypeTag,
    Value, codes,
};

use crate::content::{to_blocks, to_inlines};
use crate::eval::{ArgList, R, Vm};
use crate::ops;

fn builtin(name: &str) -> Value {
    Value::func(Func::builtin(name))
}

const CONTENT_FUNCS: &[&str] = &[
    "emph",
    "strong",
    "heading",
    "list",
    "enum",
    "terms",
    "quote",
    "raw",
    "figure",
    "table",
    "image",
    "link",
    "footnote",
    "linebreak",
    "parbreak",
    "text",
    "smallcaps",
    "underline",
    "strike",
    "sub",
    "super",
    "highlight",
    "overline",
    "lower",
    "upper",
    "cite",
    "ref",
];

const OTHER_FUNCS: &[&str] = &["repr", "range", "panic", "assert", "json", "yaml", "toml", "regex"];

const CALC_FUNCS: &[&str] = &[
    "abs",
    "pow",
    "exp",
    "sqrt",
    "root",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "sinh",
    "cosh",
    "tanh",
    "log",
    "ln",
    "fact",
    "perm",
    "binom",
    "gcd",
    "lcm",
    "floor",
    "ceil",
    "round",
    "trunc",
    "fract",
    "clamp",
    "min",
    "max",
    "even",
    "odd",
    "rem",
    "div-euclid",
    "rem-euclid",
    "quo",
    "norm",
];

/// `helia.*` members that are functions.
pub const HELIA_FUNCS: &[&str] = &[
    "meta",
    "link",
    "transclude",
    "query",
    "backlinks",
    "entry",
    "extern",
    "capture",
    "widget",
    "asset",
    "withheld",
    "embed-pdf",
    "html",
    "kind",
    "cite",
    "references",
    "cite-data",
    "group",
    "span",
    "chunk",
    "tangle",
    "chunk-code",
    "link-type",
    "chunk-eval",
    "chunk-result",
    "action",
    "setting",
];

struct Globals {
    pure: HashMap<&'static str, Value>,
    helia: Value,
}

fn globals() -> &'static Globals {
    static G: OnceLock<Globals> = OnceLock::new();
    G.get_or_init(|| {
        let mut m: HashMap<&'static str, Value> = HashMap::new();
        for (n, t) in [
            ("int", TypeTag::Int),
            ("float", TypeTag::Float),
            ("str", TypeTag::Str),
            ("bool", TypeTag::Bool),
            ("array", TypeTag::Array),
            ("dictionary", TypeTag::Dictionary),
            ("content", TypeTag::Content),
            ("function", TypeTag::Function),
            ("datetime", TypeTag::Datetime),
            ("type", TypeTag::Type),
            ("label", TypeTag::Label),
            ("module", TypeTag::Module),
        ] {
            m.insert(n, Value::Type(t));
        }
        for a in ["start", "end"] {
            m.insert(a, Value::func(Func::bound("alignment", Value::str(a))));
        }
        for n in CONTENT_FUNCS.iter().chain(OTHER_FUNCS) {
            m.insert(n, builtin(n));
        }
        let mut calc = BTreeMap::new();
        for n in CALC_FUNCS {
            calc.insert(Symbol::new(*n), builtin(&format!("calc.{n}")));
        }
        calc.insert(Symbol::new("pi"), Value::Float(std::f64::consts::PI));
        calc.insert(Symbol::new("tau"), Value::Float(std::f64::consts::TAU));
        calc.insert(Symbol::new("e"), Value::Float(std::f64::consts::E));
        calc.insert(Symbol::new("inf"), Value::Float(f64::INFINITY));
        m.insert("calc", Value::Module(Arc::new(ModuleValue { name: Symbol::new("calc"), members: calc })));

        let mut helia = BTreeMap::new();
        for n in HELIA_FUNCS {
            helia.insert(Symbol::new(*n), builtin(&format!("helia.{n}")));
        }
        let mut date = BTreeMap::new();
        date.insert(Symbol::new("today"), builtin("helia.date.today"));
        helia.insert(
            Symbol::new("date"),
            Value::Module(Arc::new(ModuleValue { name: Symbol::new("helia.date"), members: date })),
        );
        let helia = Value::Module(Arc::new(ModuleValue { name: Symbol::new("helia"), members: helia }));
        Globals { pure: m, helia }
    })
}

/// Look up a global name. `project` is the deprecated alias of the `helia`
/// namespace: the same module value.
pub fn global(name: &str, pure: bool) -> Option<Value> {
    let g = globals();
    if helia_core::naming::is_namespace(name) {
        return if pure { None } else { Some(g.helia.clone()) };
    }
    g.pure.get(name).cloned()
}

/// typst names we know but reject, with the construct to name.
pub fn rejected(name: &str) -> Option<&'static str> {
    Some(match name {
        "page" | "pagebreak" | "place" | "layout" | "measure" | "box" | "block" | "align" | "pad" | "stack"
        | "grid" | "columns" | "colbreak" | "h" | "v" | "move" | "rotate" | "scale" | "skew" | "hide" | "repeat"
        | "par" => "typst's page and layout functions (content has no dimensions)",
        "counter" => "`counter`",
        "state" => "`state`",
        "locate" => "`locate`",
        "here" => "`here`",
        "query" => "typst's `query` (use `helia.query`)",
        "bibliography" => "typst's `bibliography` (use the project bibliography and `helia.references`)",
        "plugin" => "`plugin`",
        "read" => "`read` (use captures and assets)",
        "outline" => "`outline` (the table of contents is supplied to layouts)",
        "metadata" => "`metadata` (use `helia.meta`)",
        "eval" => "`eval`",
        "csv" | "xml" | "cbor" | "bytes" => "binary and file data loading",
        "sys" => "`sys`",
        "location" | "selector" => "introspection",
        "rect" | "square" | "circle" | "ellipse" | "line" | "polygon" | "path" | "curve" => "typst's shape functions",
        "rgb" | "cmyk" | "luma" | "oklab" | "oklch" | "color" | "gradient" | "tiling" | "pattern" | "stroke"
        | "black" | "white" | "gray" | "silver" | "navy" | "aqua" | "teal" | "eastern" | "purple" | "fuchsia"
        | "maroon" | "red" | "orange" | "yellow" | "olive" | "green" | "lime" | "blue" => "colors and strokes",
        "length" | "ratio" | "angle" | "fraction" | "relative" | "direction" | "alignment" | "left" | "right"
        | "center" | "top" | "bottom" | "horizon" | "ltr" | "rtl" | "ttb" | "btt" => {
            "lengths, angles and alignments (content has no dimensions)"
        }
        "math" => "math functions in code (math is verbatim typst source)",
        "sym" | "emoji" => "symbol modules",
        "numbering" => "`numbering`",
        "lorem" => "`lorem`",
        "document" => "`document` (use `set document(..)` or `helia.meta`)",
        "version" | "duration" | "decimal" => "this type",
        "footnote.entry" | "smartquote" | "symbol" => "this element",
        _ => return None,
    })
}

/// Static members of types (`str.from-unicode`, `datetime.today`).
pub fn type_member(t: TypeTag, field: &str) -> Option<Value> {
    Some(match (t, field) {
        (TypeTag::Str, "from-unicode") => builtin("str.from-unicode"),
        (TypeTag::Datetime, "today") => builtin("datetime.today"),
        (TypeTag::Float, "nan") => Value::Float(f64::NAN),
        (TypeTag::Float, "inf") => Value::Float(f64::INFINITY),
        (t, m) if type_methods(t).contains(&m) => builtin(&format!("{}.{m}", t.name())),
        _ => return None,
    })
}

/// Methods callable through their type (`str.len("a")`).
pub fn type_methods(t: TypeTag) -> &'static [&'static str] {
    match t {
        TypeTag::Str => &[
            "len",
            "first",
            "last",
            "at",
            "slice",
            "clusters",
            "codepoints",
            "contains",
            "starts-with",
            "ends-with",
            "find",
            "position",
            "match",
            "matches",
            "replace",
            "rev",
            "split",
            "trim",
            "to-unicode",
            "normalize",
        ],
        TypeTag::Array => &[
            "len",
            "first",
            "last",
            "at",
            "slice",
            "contains",
            "find",
            "position",
            "filter",
            "map",
            "enumerate",
            "zip",
            "fold",
            "reduce",
            "sum",
            "product",
            "any",
            "all",
            "flatten",
            "rev",
            "split",
            "join",
            "intersperse",
            "chunks",
            "windows",
            "sorted",
            "dedup",
            "to-dict",
            "push",
            "pop",
            "insert",
            "remove",
        ],
        TypeTag::Dictionary => &["len", "at", "keys", "values", "pairs", "insert", "remove"],
        TypeTag::Int => &["signum", "bit-not", "bit-and", "bit-or", "bit-xor", "bit-lshift", "bit-rshift"],
        TypeTag::Float => &["is-nan", "is-infinite", "signum"],
        TypeTag::Content => &["func", "fields", "has", "at"],
        TypeTag::Datetime => &["year", "month", "day", "hour", "minute", "second", "weekday", "ordinal", "display"],
        TypeTag::Function => &["with", "where"],
        _ => &[],
    }
}

/// Members of function values (`f.with`, `json.decode`, `table.header`).
pub fn func_member(f: &Arc<Func>, field: &str) -> Option<Value> {
    match field {
        "with" => return Some(Value::func(Func::bound("func.with", Value::Func(f.clone())))),
        "where" => return Some(Value::func(Func::bound("func.where", Value::Func(f.clone())))),
        _ => {}
    }
    if let FuncRepr::Builtin(n) = &f.repr {
        let name = match (n.as_str(), field) {
            ("json" | "yaml" | "toml", "decode" | "encode") => format!("{n}.{field}"),
            ("assert", "eq" | "ne") => format!("assert.{field}"),
            ("table", "header" | "cell" | "hline" | "vline" | "footer") => format!("table.{field}"),
            ("list" | "enum" | "terms", "item") => format!("{n}.item"),
            _ => return None,
        };
        return Some(builtin(&name));
    }
    None
}

/// Datetime fields (typst exposes these as methods only).
pub fn date_field(_v: &Value, _field: &str) -> Option<Value> {
    None
}

// ------------------------------------------------------------------ helpers

pub fn expect_int(vm: &Vm, v: &Value, span: typst_syntax::Span, what: &str) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(vm.ty(span, format!("expected integer for {what}, found {}", ops::long_name(other)))),
    }
}

pub fn expect_num(vm: &Vm, v: &Value, span: typst_syntax::Span, what: &str) -> R<f64> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(vm.ty(span, format!("expected integer or float for {what}, found {}", ops::long_name(other)))),
    }
}

pub fn expect_str(vm: &Vm, v: &Value, span: typst_syntax::Span, what: &str) -> R<Arc<str>> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        other => Err(vm.ty(span, format!("expected string for {what}, found {}", ops::long_name(other)))),
    }
}

pub fn expect_bool(vm: &Vm, v: &Value, span: typst_syntax::Span, what: &str) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => Err(vm.ty(span, format!("expected boolean for {what}, found {}", ops::long_name(other)))),
    }
}

/// A content argument: content, strings and other displayable values.
pub fn to_content(vm: &mut Vm, v: Value, span: typst_syntax::Span) -> R<Content> {
    match v {
        Value::Func(_) | Value::Module(_) => {
            Err(vm.ty(span, format!("expected content, found {}", ops::long_name(&v))))
        }
        v => crate::markup::value_to_content(vm, v, span),
    }
}

/// An inline content argument; block content is a category error.
pub fn to_inline(vm: &mut Vm, v: Value, span: typst_syntax::Span, slot: &str) -> R<Vec<Inline>> {
    let c = to_content(vm, v, span)?;
    match to_inlines(c) {
        Ok(v) => Ok(crate::content::trim_inlines(v)),
        Err(_) => {
            Err(vm.error(codes::E_CATEGORY, span, format!("block content cannot appear in {slot} (inline-only)")))
        }
    }
}

fn opt_inline(vm: &mut Vm, v: Option<Value>, span: typst_syntax::Span, slot: &str) -> R<Option<Vec<Inline>>> {
    match v {
        None | Some(Value::None) => Ok(None),
        Some(v) => Ok(Some(to_inline(vm, v, span, slot)?)),
    }
}

fn opt_string(vm: &Vm, v: Option<Value>, span: typst_syntax::Span, what: &str) -> R<Option<String>> {
    match v {
        None | Some(Value::None) | Some(Value::Auto) => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.to_string())),
        Some(Value::Content(c)) => Ok(Some(c.plain_text())),
        Some(other) => {
            Err(vm.ty(span, format!("expected string or none for {what}, found {}", ops::long_name(&other))))
        }
    }
}

/// Discard named layout/styling arguments that have no meaning here.
fn ignore_named(al: &mut ArgList, names: &[&str]) {
    for n in names {
        al.named(n);
    }
}

// ------------------------------------------------------------------ dispatch

/// Call a builtin by fully qualified name.
pub fn call(vm: &mut Vm, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    if let Some(rest) = name.strip_prefix("calc.") {
        return calc(vm, rest, al);
    }
    if name.starts_with("helia.") {
        if vm.pure {
            return Err(vm.error(codes::E_UNKNOWN_NAME, span, "unknown variable: helia"));
        }
        return crate::namespace::call(vm, name, al);
    }
    match name {
        "repr" => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            Ok(Value::str(ops::repr(&v)))
        }
        "range" => range(vm, al),
        "panic" => {
            let vals = al.rest();
            let msg = if vals.is_empty() {
                "panicked".to_string()
            } else {
                format!("panicked with: {}", vals.iter().map(ops::repr).collect::<Vec<_>>().join(", "))
            };
            Err(vm.rt(span, msg))
        }
        "assert" => {
            let c = al.expect(vm, "condition")?;
            let msg = al.named("message");
            al.finish(vm)?;
            match c {
                Value::Bool(true) => Ok(Value::None),
                Value::Bool(false) => Err(vm.rt(
                    span,
                    match msg {
                        Some(Value::Str(m)) => format!("assertion failed: {m}"),
                        _ => "assertion failed".into(),
                    },
                )),
                other => Err(vm.ty(span, format!("expected boolean, found {}", ops::long_name(&other)))),
            }
        }
        "assert.eq" | "assert.ne" => {
            let a = al.expect(vm, "left")?;
            let b = al.expect(vm, "right")?;
            let msg = al.named("message");
            al.finish(vm)?;
            let eq = ops::equal(&a, &b);
            if eq == (name == "assert.eq") {
                Ok(Value::None)
            } else {
                let m = match msg {
                    Some(Value::Str(m)) => format!("assertion failed: {m}"),
                    _ if name == "assert.eq" => {
                        format!("equality assertion failed: value {} was not equal to {}", ops::repr(&a), ops::repr(&b))
                    }
                    _ => format!("inequality assertion failed: value {} was equal to {}", ops::repr(&a), ops::repr(&b)),
                };
                Err(vm.rt(span, m))
            }
        }
        "json" | "json.decode" | "yaml" | "yaml.decode" | "toml" | "toml.decode" => {
            let v = al.expect(vm, "source")?;
            al.finish(vm)?;
            let text = match &v {
                Value::Str(s) => s.clone(),
                Value::Content(c) => Arc::from(c.plain_text()),
                other => return Err(vm.ty(span, format!("expected string, found {}", ops::long_name(other)))),
            };
            let fmt = name.split('.').next().unwrap_or("json");
            crate::data::decode(fmt, &text).map_err(|m| vm.rt(span, format!("failed to parse {fmt}: {m}")))
        }
        "json.encode" | "yaml.encode" | "toml.encode" => {
            let v = al.expect(vm, "value")?;
            let pretty = match al.named("pretty") {
                Some(Value::Bool(b)) => b,
                _ => true,
            };
            al.finish(vm)?;
            let fmt = name.split('.').next().unwrap_or("json");
            crate::data::encode(fmt, &v, pretty).map(Value::str).map_err(|m| vm.rt(span, m))
        }
        "regex" => {
            let p = al.expect(vm, "regex")?;
            al.finish(vm)?;
            let s = expect_str(vm, &p, span, "regex")?;
            if let Err(e) = regex::Regex::new(&s) {
                return Err(vm.rt(span, format!("invalid regex: {e}")));
            }
            Ok(Value::func(Func::bound("regex", Value::Str(s))))
        }
        "str.from-unicode" => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            let i = expect_int(vm, &v, span, "value")?;
            let c = u32::try_from(i)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| vm.rt(span, format!("{i} is not a valid codepoint")))?;
            Ok(Value::str(c.to_string()))
        }
        "str.to-unicode" => {
            let v = al.expect(vm, "character")?;
            al.finish(vm)?;
            let s = expect_str(vm, &v, span, "character")?;
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Ok(Value::Int(c as i64)),
                _ => Err(vm.rt(span, "expected exactly one character")),
            }
        }
        "datetime.today" => Err(vm.unsupported(span, "`datetime.today()` (use `helia.date.today()`)")),
        _ if type_method_call(name).is_some() => {
            let Some((t, m)) = type_method_call(name) else { return Err(vm.rt(span, "malformed method")) };
            let recv = al.expect(vm, "self")?;
            let tag = match recv.type_tag() {
                TypeTag::Record => TypeTag::Dictionary,
                TypeTag::Date => TypeTag::Datetime,
                x => x,
            };
            if tag != t {
                return Err(vm.ty(
                    span,
                    format!("expected {}, found {}", crate::value::type_long_name(t), ops::long_name(&recv)),
                ));
            }
            let rest = helia_core::Args { pos: al.rest(), named: al.take_named() };
            crate::methods::call(vm, recv, m, ArgList::new(rest, span), span)
        }
        "func.where" | "selector.where" => Err(vm.rt(span, "malformed selector")),
        _ => content_func(vm, name, al),
    }
}

/// Construct a value by calling a type.
pub fn construct(vm: &mut Vm, t: TypeTag, mut al: ArgList) -> R<Value> {
    let span = al.span;
    match t {
        TypeTag::Type => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            let tag = match v.type_tag() {
                TypeTag::Record if crate::value::is_args(&v) => TypeTag::Record,
                TypeTag::Record => TypeTag::Dictionary,
                TypeTag::Date => TypeTag::Datetime,
                t => t,
            };
            Ok(Value::Type(tag))
        }
        TypeTag::Int => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            match v {
                Value::Int(i) => Ok(Value::Int(i)),
                Value::Bool(b) => Ok(Value::Int(b as i64)),
                Value::Float(f) => {
                    if f.is_finite() && f.trunc() >= i64::MIN as f64 && f.trunc() < i64::MAX as f64 {
                        Ok(Value::Int(f.trunc() as i64))
                    } else {
                        Err(vm.rt(span, format!("number too large to convert to integer: {}", ops::repr_float(f))))
                    }
                }
                Value::Str(s) => {
                    let t = s.replace(ops::MINUS, "-");
                    t.parse::<i64>().map(Value::Int).map_err(|_| vm.rt(span, format!("invalid integer: {s}")))
                }
                other => Err(vm.ty(
                    span,
                    format!("expected integer, boolean, float, or string, found {}", ops::long_name(&other)),
                )),
            }
        }
        TypeTag::Float => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            match v {
                Value::Int(i) => Ok(Value::Float(i as f64)),
                Value::Bool(b) => Ok(Value::Float(if b { 1.0 } else { 0.0 })),
                Value::Float(f) => Ok(Value::Float(f)),
                Value::Str(s) => {
                    let t = s.replace(ops::MINUS, "-");
                    let f = match t.as_str() {
                        "inf" => Some(f64::INFINITY),
                        "-inf" => Some(f64::NEG_INFINITY),
                        "nan" | "NaN" => Some(f64::NAN),
                        _ => t.parse::<f64>().ok(),
                    };
                    f.map(Value::Float).ok_or_else(|| vm.rt(span, format!("invalid float: {s}")))
                }
                other => Err(vm.ty(
                    span,
                    format!("expected float, boolean, integer, or string, found {}", ops::long_name(&other)),
                )),
            }
        }
        TypeTag::Str => {
            let v = al.expect(vm, "value")?;
            let base = al.named("base");
            al.finish(vm)?;
            if let Some(b) = base {
                let b = expect_int(vm, &b, span, "base")?;
                let Value::Int(i) = v else {
                    return Err(vm.rt(span, "base is only supported for integers"));
                };
                if !(2..=36).contains(&b) {
                    return Err(vm.rt(span, "base must be between 2 and 36"));
                }
                return Ok(Value::str(format_int_base(i, b as u32)));
            }
            match ops::to_str(&v) {
                Some(s) => Ok(Value::str(s)),
                None => Err(vm.ty(
                    span,
                    format!("expected integer, float, string, label, or type, found {}", ops::long_name(&v)),
                )),
            }
        }
        TypeTag::Label => {
            let v = al.expect(vm, "name")?;
            al.finish(vm)?;
            let s = expect_str(vm, &v, span, "label name")?;
            if s.is_empty() {
                return Err(vm.rt(span, "label name must not be empty"));
            }
            Ok(Value::Label(Label::new(&*s)))
        }
        TypeTag::Array => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            match v {
                Value::Array(a) => Ok(Value::Array(a)),
                other => Err(vm.ty(span, format!("expected array, found {}", ops::long_name(&other)))),
            }
        }
        TypeTag::Datetime | TypeTag::Date => datetime(vm, al),
        TypeTag::Dictionary => {
            let v = al.expect(vm, "value")?;
            al.finish(vm)?;
            match v {
                Value::Module(m) => Ok(Value::dict(m.members.iter().map(|(k, v)| (Arc::from(k.as_str()), v.clone())))),
                other => Err(vm.ty(span, format!("expected dictionary or module, found {}", ops::long_name(&other)))),
            }
        }
        other => Err(vm.ty(span, format!("type {} is not constructible", other.name()))),
    }
}

fn format_int_base(i: i64, base: u32) -> String {
    if base == 10 {
        return ops::display_int(i);
    }
    let neg = i < 0;
    let mut n = i.unsigned_abs();
    if n == 0 {
        return "0".into();
    }
    let mut digits = Vec::new();
    while n > 0 {
        let d = (n % base as u64) as u32;
        digits.push(std::char::from_digit(d, base).unwrap_or('0'));
        n /= base as u64;
    }
    let mut s = String::new();
    if neg {
        s.push(ops::MINUS);
    }
    s.extend(digits.iter().rev());
    s
}

fn range(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let first = al.expect(vm, "end")?;
    let second = al.eat();
    let step = al.named("step");
    al.finish(vm)?;
    let (start, end) = match second {
        Some(e) => (expect_int(vm, &first, span, "start")?, expect_int(vm, &e, span, "end")?),
        None => (0, expect_int(vm, &first, span, "end")?),
    };
    let step = match step {
        Some(s) => expect_int(vm, &s, span, "step")?,
        None => 1,
    };
    if step == 0 {
        return Err(vm.rt(span, "step must not be zero"));
    }
    let len = if step > 0 {
        if end > start { ((end as i128 - start as i128 + step as i128 - 1) / step as i128) as u128 } else { 0 }
    } else if start > end {
        ((start as i128 - end as i128 + (-step) as i128 - 1) / (-step) as i128) as u128
    } else {
        0
    };
    if len > ops::MAX_LEN as u128 {
        return Err(vm.rt(span, "range is too large"));
    }
    vm.charge(len as u64, span)?;
    let mut v = Vec::with_capacity(len as usize);
    let mut x = start as i128;
    for _ in 0..len {
        v.push(Value::Int(x as i64));
        x += step as i128;
    }
    Ok(Value::Array(v.into()))
}

// ------------------------------------------------------------------ datetime

fn datetime(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let get = |al: &mut ArgList, k: &str| -> R<Option<i64>> {
        match al.named(k) {
            None => Ok(None),
            Some(v) => Ok(Some(expect_int(vm, &v, span, k)?)),
        }
    };
    let year = get(&mut al, "year")?;
    let month = get(&mut al, "month")?;
    let day = get(&mut al, "day")?;
    let hour = get(&mut al, "hour")?;
    let minute = get(&mut al, "minute")?;
    let second = get(&mut al, "second")?;
    al.finish(vm)?;
    let date = match (year, month, day) {
        (Some(y), Some(m), Some(d)) => {
            let ok = i32::try_from(y).ok().zip(u8::try_from(m).ok()).zip(u8::try_from(d).ok());
            match ok.and_then(|((y, m), d)| Date::new(y, m, d)) {
                Some(date) => Some(date),
                None => return Err(vm.rt(span, "datetime is invalid")),
            }
        }
        (None, None, None) => None,
        _ => return Err(vm.rt(span, "date is incomplete")),
    };
    let time = match (hour, minute, second) {
        (Some(h), Some(m), Some(s)) => Some((h, m, s)),
        (None, None, None) => None,
        _ => return Err(vm.rt(span, "time is incomplete")),
    };
    match (date, time) {
        (Some(d), None) => Ok(Value::Date(d)),
        (Some(d), Some((h, m, s))) => {
            let ok = u8::try_from(h).ok().zip(u8::try_from(m).ok()).zip(u8::try_from(s).ok());
            match ok.and_then(|((h, m), s)| DateTime::new(d, h, m, s)) {
                Some(dt) => Ok(Value::DateTime(dt)),
                None => Err(vm.rt(span, "time is invalid")),
            }
        }
        (None, Some(_)) => Err(vm.unsupported(span, "a datetime with only a time")),
        (None, None) => Err(vm.rt(span, "at least one of date or time must be fully specified")),
    }
}

// ------------------------------------------------------------------ calc

fn calc(vm: &mut Vm, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let num = |vm: &Vm, v: &Value| expect_num(vm, v, span, "value");
    let too_large = |vm: &Vm| vm.rt(span, "the result is too large");
    let float_fn = |vm: &mut Vm, al: &mut ArgList, f: fn(f64) -> f64| -> R<Value> {
        let v = al.expect(vm, "value")?;
        let x = expect_num(vm, &v, span, "value")?;
        Ok(Value::Float(f(x)))
    };
    let r = match name {
        "abs" => {
            let v = al.expect(vm, "value")?;
            match v {
                Value::Int(i) => Value::Int(i.checked_abs().ok_or_else(|| too_large(vm))?),
                Value::Float(f) => Value::Float(f.abs()),
                other => {
                    return Err(vm.ty(span, format!("expected integer or float, found {}", ops::long_name(&other))));
                }
            }
        }
        "pow" => {
            let b = al.expect(vm, "base")?;
            let e = al.expect(vm, "exponent")?;
            let bf = num(vm, &b)?;
            let ef = num(vm, &e)?;
            if ef == 0.0 && bf == 0.0 {
                return Err(vm.rt(span, "zero to the power of zero is undefined"));
            }
            match &e {
                Value::Int(i) if i32::try_from(*i).is_err() => return Err(vm.rt(span, "exponent is too large")),
                Value::Float(f) if !f.is_normal() && *f != 0.0 => {
                    return Err(vm.rt(span, "exponent may not be infinite, subnormal, or NaN"));
                }
                _ => {}
            }
            match (&b, &e) {
                (Value::Int(a), Value::Int(x)) if *x >= 0 => {
                    Value::Int(a.checked_pow(*x as u32).ok_or_else(|| vm.rt(span, "value is too large"))?)
                }
                _ => {
                    let r = if bf == std::f64::consts::E {
                        libm::exp(ef)
                    } else if bf == 2.0 {
                        libm::exp2(ef)
                    } else if let Value::Int(x) = &e {
                        bf.powi(*x as i32)
                    } else {
                        libm::pow(bf, ef)
                    };
                    if r.is_nan() {
                        return Err(vm.rt(span, "the result is not a real number"));
                    }
                    Value::Float(r)
                }
            }
        }
        "exp" => {
            let v = al.expect(vm, "exponent")?;
            match &v {
                Value::Int(i) if i32::try_from(*i).is_err() => return Err(vm.rt(span, "exponent is too large")),
                Value::Float(f) if !f.is_normal() && *f != 0.0 => {
                    return Err(vm.rt(span, "exponent may not be infinite, subnormal, or NaN"));
                }
                _ => {}
            }
            let r = libm::exp(num(vm, &v)?);
            if r.is_nan() {
                return Err(vm.rt(span, "the result is not a real number"));
            }
            Value::Float(r)
        }
        "sqrt" => {
            let v = al.expect(vm, "value")?;
            let x = num(vm, &v)?;
            if x < 0.0 {
                return Err(vm.rt(span, "cannot take square root of negative number"));
            }
            Value::Float(x.sqrt())
        }
        "root" => {
            let v = al.expect(vm, "radicand")?;
            let n = al.expect(vm, "index")?;
            let x = num(vm, &v)?;
            let n = expect_int(vm, &n, span, "index")?;
            if n == 0 {
                return Err(vm.rt(span, "cannot take the 0th root of a number"));
            }
            if x < 0.0 {
                if n % 2 == 0 {
                    return Err(vm.rt(span, "negative numbers do not have a real nth root when n is even"));
                }
                Value::Float(-libm::pow(-x, 1.0 / n as f64))
            } else {
                Value::Float(libm::pow(x, 1.0 / n as f64))
            }
        }
        "sin" => float_fn(vm, &mut al, libm::sin)?,
        "cos" => float_fn(vm, &mut al, libm::cos)?,
        "tan" => float_fn(vm, &mut al, libm::tan)?,
        "sinh" => float_fn(vm, &mut al, libm::sinh)?,
        "cosh" => float_fn(vm, &mut al, libm::cosh)?,
        "tanh" => float_fn(vm, &mut al, libm::tanh)?,
        "asin" | "acos" => {
            let v = al.expect(vm, "value")?;
            let x = num(vm, &v)?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(vm.rt(span, "value must be between -1 and 1"));
            }
            Value::Float(if name == "asin" { libm::asin(x) } else { libm::acos(x) })
        }
        "atan" => float_fn(vm, &mut al, libm::atan)?,
        "atan2" => {
            let x = al.expect(vm, "x")?;
            let y = al.expect(vm, "y")?;
            Value::Float(libm::atan2(num(vm, &y)?, num(vm, &x)?))
        }
        "log" => {
            let v = al.expect(vm, "value")?;
            let base = match al.named("base") {
                Some(b) => num(vm, &b)?,
                None => 10.0,
            };
            let x = num(vm, &v)?;
            if x <= 0.0 {
                return Err(vm.rt(span, "value must be strictly positive"));
            }
            if !base.is_normal() {
                return Err(vm.rt(span, "base may not be zero, NaN, infinite, or subnormal"));
            }
            let r = if base == std::f64::consts::E {
                libm::log(x)
            } else if base == 2.0 {
                libm::log2(x)
            } else if base == 10.0 {
                libm::log10(x)
            } else {
                libm::log(x) / libm::log(base)
            };
            if !r.is_finite() {
                return Err(vm.rt(span, "the result is not a real number"));
            }
            Value::Float(r)
        }
        "ln" => {
            let v = al.expect(vm, "value")?;
            let x = num(vm, &v)?;
            if x <= 0.0 {
                return Err(vm.rt(span, "value must be strictly positive"));
            }
            let r = libm::log(x);
            if !r.is_finite() {
                return Err(vm.rt(span, "the result is not a real number"));
            }
            Value::Float(r)
        }
        "fact" => {
            let v = al.expect(vm, "number")?;
            let n = expect_int(vm, &v, span, "number")?;
            if n < 0 {
                return Err(vm.rt(span, "number must be at least zero"));
            }
            let mut acc: i64 = 1;
            for k in 2..=n {
                acc = acc.checked_mul(k).ok_or_else(|| too_large(vm))?;
            }
            Value::Int(acc)
        }
        "perm" | "binom" => {
            let a = al.expect(vm, "n")?;
            let b = al.expect(vm, "k")?;
            let n = expect_int(vm, &a, span, "n")?;
            let k = expect_int(vm, &b, span, "k")?;
            if n < 0 || k < 0 {
                return Err(vm.rt(span, "number must be at least zero"));
            }
            if k > n {
                Value::Int(0)
            } else if name == "perm" {
                let mut acc: i64 = 1;
                for x in (n - k + 1)..=n {
                    acc = acc.checked_mul(x).ok_or_else(|| too_large(vm))?;
                }
                Value::Int(acc)
            } else {
                let k = k.min(n - k);
                let mut acc: i128 = 1;
                for i in 1..=k as i128 {
                    acc = acc * (n as i128 - k as i128 + i) / i;
                    if acc > i64::MAX as i128 {
                        return Err(too_large(vm));
                    }
                }
                Value::Int(acc as i64)
            }
        }
        "gcd" | "lcm" => {
            let a = al.expect(vm, "a")?;
            let b = al.expect(vm, "b")?;
            let x = expect_int(vm, &a, span, "a")?;
            let y = expect_int(vm, &b, span, "b")?;
            let g = gcd(x, y);
            if name == "gcd" {
                Value::Int(g)
            } else if x == 0 || y == 0 {
                Value::Int(0)
            } else {
                Value::Int((x / g).checked_mul(y).and_then(i64::checked_abs).ok_or_else(|| too_large(vm))?)
            }
        }
        "floor" | "ceil" | "trunc" => {
            let v = al.expect(vm, "value")?;
            match v {
                Value::Int(i) => Value::Int(i),
                Value::Float(f) => {
                    let r = match name {
                        "floor" => f.floor(),
                        "ceil" => f.ceil(),
                        _ => f.trunc(),
                    };
                    Value::Int(float_to_int(r).ok_or_else(|| too_large(vm))?)
                }
                other => {
                    return Err(vm.ty(span, format!("expected integer or float, found {}", ops::long_name(&other))));
                }
            }
        }
        "fract" => {
            let v = al.expect(vm, "value")?;
            match v {
                Value::Int(_) => Value::Int(0),
                Value::Float(f) => Value::Float(f.fract()),
                other => {
                    return Err(vm.ty(span, format!("expected integer or float, found {}", ops::long_name(&other))));
                }
            }
        }
        "round" => {
            let v = al.expect(vm, "value")?;
            let digits = match al.named("digits") {
                Some(d) => expect_int(vm, &d, span, "digits")?,
                None => 0,
            };
            let d = digits.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
            match v {
                Value::Int(i) => Value::Int(round_int_with_precision(i, d).ok_or_else(|| too_large(vm))?),
                Value::Float(f) => Value::Float(round_with_precision(f, d)),
                other => {
                    return Err(vm.ty(span, format!("expected integer or float, found {}", ops::long_name(&other))));
                }
            }
        }
        "clamp" => {
            let v = al.expect(vm, "value")?;
            let lo = al.expect(vm, "min")?;
            let hi = al.expect(vm, "max")?;
            match (&v, &lo, &hi) {
                (Value::Int(x), Value::Int(a), Value::Int(b)) => {
                    if b < a {
                        return Err(vm.rt(span, "max must be greater than or equal to min"));
                    }
                    Value::Int((*x).clamp(*a, *b))
                }
                _ => {
                    let (x, a, b) = (num(vm, &v)?, num(vm, &lo)?, num(vm, &hi)?);
                    if b < a {
                        return Err(vm.rt(span, "max must be greater than or equal to min"));
                    }
                    if a.is_nan() || b.is_nan() {
                        return Err(vm.rt(span, "min and max must not be NaN"));
                    }
                    Value::Float(x.clamp(a, b))
                }
            }
        }
        "min" | "max" => {
            let vals = al.rest();
            let mut it = vals.into_iter();
            let Some(mut best) = it.next() else {
                return Err(vm.rt(span, "expected at least one value"));
            };
            for v in it {
                let o = ops::compare(&v, &best).map_err(|m| vm.ty(span, m))?;
                if (name == "min" && o.is_lt()) || (name == "max" && o.is_gt()) {
                    best = v;
                }
            }
            best
        }
        "even" | "odd" => {
            let v = al.expect(vm, "value")?;
            let i = expect_int(vm, &v, span, "value")?;
            Value::Bool((i % 2 == 0) == (name == "even"))
        }
        "rem" | "div-euclid" | "rem-euclid" | "quo" => {
            let a = al.expect(vm, "dividend")?;
            let b = al.expect(vm, "divisor")?;
            match (&a, &b) {
                (_, Value::Int(0)) => return Err(vm.rt(span, "divisor must not be zero")),
                (_, Value::Float(f)) if *f == 0.0 => return Err(vm.rt(span, "divisor must not be zero")),
                (Value::Int(x), Value::Int(y)) => match name {
                    "rem" => Value::Int(x.checked_rem(*y).unwrap_or(0)),
                    "rem-euclid" => Value::Int(x.checked_rem_euclid(*y).unwrap_or(0)),
                    "div-euclid" => Value::Int(x.checked_div_euclid(*y).ok_or_else(|| too_large(vm))?),
                    _ => {
                        let q = x.checked_div(*y).ok_or_else(|| too_large(vm))?;
                        Value::Int(if (*x < 0) != (*y < 0) && x % y != 0 { q - 1 } else { q })
                    }
                },
                _ => {
                    let x = num(vm, &a)?;
                    let y = num(vm, &b)?;
                    match name {
                        "rem" => Value::Float(x % y),
                        "div-euclid" => Value::Float(x.div_euclid(y)),
                        "rem-euclid" => Value::Float(x.rem_euclid(y)),
                        _ => Value::Int(float_to_int((x / y).floor()).ok_or_else(|| too_large(vm))?),
                    }
                }
            }
        }
        "norm" => {
            let p = match al.named("p") {
                Some(p) => num(vm, &p)?,
                None => 2.0,
            };
            let vals = al.rest();
            let mut xs = Vec::with_capacity(vals.len());
            for v in &vals {
                xs.push(num(vm, v)?);
            }
            if p <= 0.0 {
                return Err(vm.rt(span, "p must be greater than zero"));
            }
            if p.is_infinite() {
                Value::Float(xs.iter().fold(0.0f64, |m, x| m.max(x.abs())))
            } else {
                Value::Float(libm::pow(xs.iter().map(|x| libm::pow(x.abs(), p)).sum::<f64>(), 1.0 / p))
            }
        }
        other => return Err(vm.error(codes::E_UNKNOWN_NAME, span, format!("unknown calc function: {other}"))),
    };
    al.finish(vm)?;
    Ok(r)
}

/// typst's `convert_float_to_int` (NaN becomes 0).
fn float_to_int(f: f64) -> Option<i64> {
    if f <= i64::MIN as f64 - 1.0 || f >= i64::MAX as f64 + 1.0 { None } else { Some(f as i64) }
}

/// typst's `round_with_precision`.
fn round_with_precision(value: f64, precision: i16) -> f64 {
    if value.is_infinite()
        || value.is_nan()
        || precision >= 0 && value.abs() >= (1_i64 << f64::MANTISSA_DIGITS) as f64
        || precision >= f64::DIGITS as i16
    {
        return value;
    }
    if precision < -(f64::MAX_10_EXP as i16) {
        return value * 0.0;
    }
    if precision > 0 {
        let offset = libm::exp10(precision.into());
        (value * offset).round() / offset
    } else {
        let offset = libm::exp10(-f64::from(precision));
        (value / offset).round() * offset
    }
}

/// typst's `round_int_with_precision`.
fn round_int_with_precision(value: i64, precision: i16) -> Option<i64> {
    if precision >= 0 {
        return Some(value);
    }
    let digits = -(precision as i32) as u32;
    let Some(ten_to_digits) = 10i64.checked_pow(digits - 1) else { return Some(0) };
    let truncated = value / ten_to_digits;
    if truncated == 0 {
        return Some(0);
    }
    let rounded = if (truncated % 10).abs() >= 5 {
        truncated.checked_add(truncated.signum() * (10 - (truncated % 10).abs()))?
    } else {
        truncated - (truncated % 10)
    };
    rounded.checked_mul(ten_to_digits)
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.min(i64::MAX as u64) as i64
}

// ------------------------------------------------------------------ content

fn content_func(vm: &mut Vm, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let c = |c: Content| Ok(Value::content(c));
    match name {
        "emph" | "strong" | "smallcaps" | "underline" | "strike" | "sub" | "super" | "highlight" | "overline" => {
            ignore_named(
                &mut al,
                &[
                    "delta",
                    "offset",
                    "stroke",
                    "extent",
                    "evade",
                    "background",
                    "fill",
                    "typographic",
                    "baseline",
                    "size",
                    "top-edge",
                    "bottom-edge",
                    "radius",
                    "all",
                ],
            );
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let inl = to_inline(vm, body, span, name)?;
            c(Content::Inline(vec![match name {
                "emph" => Inline::Emph(inl),
                "strong" => Inline::Strong(inl),
                role => Inline::Span { role: Symbol::new(role), attrs: vec![], body: inl },
            }]))
        }
        "lower" | "upper" => {
            let v = al.expect(vm, "text")?;
            al.finish(vm)?;
            let f = |s: &str| if name == "lower" { s.to_lowercase() } else { s.to_uppercase() };
            match v {
                Value::Str(s) => Ok(Value::str(f(&s))),
                Value::None => c(Content::empty()),
                Value::Content(ct) => {
                    use helia_core::content::Walk;
                    let mut ct = (*ct).clone();
                    ct.walk_inlines(&mut |i| {
                        if let Inline::Text(t) = i {
                            *t = Arc::from(f(t));
                        }
                    });
                    c(ct)
                }
                other => Err(vm.ty(span, format!("expected string or content, found {}", ops::long_name(&other)))),
            }
        }
        "text" => {
            // Styling has no meaning here; the body passes through.
            let _ = al.take_named();
            let mut body = Content::empty();
            for v in al.rest() {
                body = crate::content::join_content(body, to_content(vm, v, span)?);
            }
            c(body)
        }
        "heading" => {
            let level = match al.named("level").or_else(|| al.named("depth")) {
                Some(v) => expect_int(vm, &v, span, "level")?.clamp(1, 255) as u8,
                None => 1,
            };
            let numbering = opt_string(vm, al.named("numbering"), span, "numbering")?;
            let outlined = match al.named("outlined") {
                Some(v) => expect_bool(vm, &v, span, "outlined")?,
                None => true,
            };
            ignore_named(&mut al, &["supplement", "bookmarked", "offset", "hanging-indent"]);
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let body = to_inline(vm, body, span, "heading")?;
            c(Content::Block(vec![Block::Heading { level, body, numbering, outlined }]))
        }
        "list" | "list.item" => {
            let marker = opt_string(vm, al.named("marker"), span, "marker")?;
            let tight = match al.named("tight") {
                Some(v) => expect_bool(vm, &v, span, "tight")?,
                None => true,
            };
            ignore_named(&mut al, &["indent", "body-indent", "spacing"]);
            let mut items = Vec::new();
            for v in al.rest() {
                items.push(item_content(vm, v, span)?);
            }
            al.finish(vm)?;
            c(Content::Block(vec![Block::List { marker, tight, items }]))
        }
        "enum" | "enum.item" => {
            if name == "enum.item" {
                let n = al.expect(vm, "number")?;
                let body = al.expect(vm, "body")?;
                al.finish(vm)?;
                let n = expect_int(vm, &n, span, "number")?.max(0) as u64;
                let body = item_content(vm, body, span)?;
                return c(Content::Block(vec![Block::Enum {
                    numbering: None,
                    start: n,
                    tight: true,
                    items: vec![EnumItem { number: Some(n), body }],
                }]));
            }
            let numbering = opt_string(vm, al.named("numbering"), span, "numbering")?;
            let start = match al.named("start") {
                Some(v) => expect_int(vm, &v, span, "start")?.max(0) as u64,
                None => 1,
            };
            let tight = match al.named("tight") {
                Some(v) => expect_bool(vm, &v, span, "tight")?,
                None => true,
            };
            ignore_named(&mut al, &["full", "reversed", "indent", "body-indent", "spacing", "number-align"]);
            let mut items = Vec::new();
            for v in al.rest() {
                match v {
                    Value::Content(ct) => match &*ct {
                        Content::Block(bs) if bs.len() == 1 && matches!(bs[0], Block::Enum { .. }) => {
                            if let Block::Enum { items: its, .. } = &bs[0] {
                                items.extend(its.iter().cloned());
                            }
                        }
                        _ => items.push(EnumItem { number: None, body: item_content(vm, Value::Content(ct), span)? }),
                    },
                    Value::Array(a) if a.len() == 2 => {
                        let n = expect_int(vm, &a[0], span, "number")?.max(0) as u64;
                        items.push(EnumItem { number: Some(n), body: item_content(vm, a[1].clone(), span)? });
                    }
                    other => items.push(EnumItem { number: None, body: item_content(vm, other, span)? }),
                }
            }
            al.finish(vm)?;
            c(Content::Block(vec![Block::Enum { numbering, start, tight, items }]))
        }
        "terms" | "terms.item" => {
            if name == "terms.item" {
                let t = al.expect(vm, "term")?;
                let d = al.expect(vm, "description")?;
                al.finish(vm)?;
                return Ok(Value::array([t, d]));
            }
            let tight = match al.named("tight") {
                Some(v) => expect_bool(vm, &v, span, "tight")?,
                None => true,
            };
            ignore_named(&mut al, &["separator", "indent", "hanging-indent", "spacing"]);
            let mut items = Vec::new();
            for v in al.rest() {
                match v {
                    Value::Array(a) if a.len() == 2 => {
                        let term = to_inline(vm, a[0].clone(), span, "term")?;
                        let description = item_content(vm, a[1].clone(), span)?;
                        items.push(TermItem { term, description });
                    }
                    Value::Content(ct) if matches!(&*ct, Content::Block(b) if b.len() == 1 && matches!(b[0], Block::Terms { .. })) => {
                        if let Content::Block(b) = &*ct
                            && let Block::Terms { items: its, .. } = &b[0]
                        {
                            items.extend(its.iter().cloned());
                        }
                    }
                    other => {
                        return Err(vm.ty(
                            span,
                            format!("expected (term, description) array, found {}", ops::long_name(&other)),
                        ));
                    }
                }
            }
            al.finish(vm)?;
            c(Content::Block(vec![Block::Terms { tight, items }]))
        }
        "quote" => {
            let block = match al.named("block") {
                Some(v) => expect_bool(vm, &v, span, "block")?,
                None => false,
            };
            let attribution = al.named("attribution");
            // typst: `quotes: auto` means quotation marks for inline quotes
            // only.
            let quotes = match al.named("quotes") {
                None | Some(Value::Auto) => !block,
                Some(v) => expect_bool(vm, &v, span, "quotes")?,
            };
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let attribution = match attribution {
                Some(Value::Label(l)) => Some(vec![Inline::LabelRef { label: l, supplement: None }]),
                a => opt_inline(vm, a, span, "quote attribution")?,
            };
            let lang = match vm.st.meta.get(&Symbol::new("lang")) {
                Some((Value::Str(s), _)) => Some(s.to_string()),
                _ => None,
            };
            let quoted = |mut inl: Vec<Inline>| {
                // Nested quotes alternate between double and single marks.
                crate::content::toggle_nested_quotes(&mut inl, lang.as_deref());
                let (_, _, open, close) = crate::content::quote_chars(lang.as_deref());
                let mut v = vec![Inline::text(open)];
                v.extend(inl);
                v.push(Inline::text(close));
                Inline::Span { role: Symbol::new("quote"), attrs: vec![], body: v }
            };
            if block {
                let body = to_content(vm, body, span)?;
                let body = match (quotes, body.as_inlines()) {
                    (true, Some(inl)) => Content::Inline(vec![quoted(inl)]),
                    _ => body,
                };
                c(Content::Block(vec![Block::Quote { attribution, body }]))
            } else {
                let inl = to_inline(vm, body, span, "inline quote")?;
                if quotes {
                    c(Content::Inline(vec![quoted(inl)]))
                } else {
                    c(Content::Inline(vec![Inline::Span { role: Symbol::new("quote"), attrs: vec![], body: inl }]))
                }
            }
        }
        "raw" => {
            let text = al.expect(vm, "text")?;
            let block = match al.named("block") {
                Some(v) => expect_bool(vm, &v, span, "block")?,
                None => false,
            };
            let lang = opt_string(vm, al.named("lang"), span, "lang")?;
            ignore_named(&mut al, &["align", "syntaxes", "theme", "tab-size"]);
            al.finish(vm)?;
            let text = expect_str(vm, &text, span, "text")?;
            c(if block {
                Content::Block(vec![Block::Raw { lang, text }])
            } else {
                Content::Inline(vec![Inline::RawSpan { lang, text }])
            })
        }
        "figure" => {
            let caption = al.named("caption");
            let kind = match al.named("kind") {
                Some(Value::Str(s)) => Some(Symbol::new(&*s)),
                Some(Value::Func(f)) => match &f.repr {
                    FuncRepr::Builtin(n) => Some(n.clone()),
                    _ => None,
                },
                _ => None,
            };
            ignore_named(&mut al, &["placement", "scope", "supplement", "numbering", "gap", "outlined", "alt"]);
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let caption = opt_inline(vm, caption, span, "figure caption")?;
            let body = to_content(vm, body, span)?;
            c(Content::Block(vec![Block::Figure { body, caption, kind }]))
        }
        "table.header" | "table.footer" => {
            let _ = al.take_named();
            let cells = al.rest();
            Ok(Value::record([(Symbol::new("$table-header"), Value::Array(cells.into()))]))
        }
        "table.cell" => {
            // Spans are kept (a `table-cell` group that the table places and
            // the backends print as `colspan`/`rowspan`); position and
            // styling arguments are ignored.
            let mut attrs = Vec::new();
            for key in ["colspan", "rowspan"] {
                match al.named(key) {
                    None | Some(Value::Auto) => {}
                    Some(Value::Int(n)) if n >= 1 => {
                        if n > 1 {
                            attrs.push((Symbol::new(key), n.to_string()));
                        }
                    }
                    Some(other) => {
                        return Err(vm.ty(
                            span,
                            format!("expected a positive integer for {key}, found {}", ops::repr_short(&other)),
                        ));
                    }
                }
            }
            let _ = al.take_named();
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let body = to_content(vm, body, span)?;
            if attrs.is_empty() {
                Ok(Value::content(body))
            } else {
                Ok(Value::content(Content::Block(vec![Block::Group { role: Symbol::new("table-cell"), attrs, body }])))
            }
        }
        "table.hline" | "table.vline" => {
            let _ = al.take_named();
            Ok(Value::None)
        }
        "table" => table(vm, al),
        "image" => {
            let src = al.expect(vm, "source")?;
            let alt = opt_string(vm, al.named("alt"), span, "alt")?;
            ignore_named(&mut al, &["width", "height", "fit", "format", "scaling", "icc", "page"]);
            al.finish(vm)?;
            let src = expect_str(vm, &src, span, "source")?;
            let src = if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
                ImageSrc::Url(src.to_string())
            } else {
                let rec = crate::namespace::resolve_asset(vm, &src, span)?;
                ImageSrc::Asset(rec)
            };
            c(Content::Inline(vec![Inline::Image { src, alt }]))
        }
        "link" => {
            let dest = al.expect(vm, "dest")?;
            let body = al.eat();
            al.finish(vm)?;
            let body = match body {
                Some(b) => Some(to_inline(vm, b, span, "link body")?),
                None => None,
            };
            match dest {
                Value::Str(url) => {
                    if let Some(inl) = crate::links::builtin_link(vm, &url, body.clone(), span)? {
                        return c(Content::Inline(vec![inl]));
                    }
                    c(Content::Inline(vec![Inline::Link { url: url.to_string(), body: body.unwrap_or_default() }]))
                }
                Value::Label(l) => {
                    let inl = crate::markup::reference(vm, l.as_str(), body, span);
                    c(Content::Inline(vec![inl]))
                }
                other => Err(vm.ty(span, format!("expected string or label, found {}", ops::long_name(&other)))),
            }
        }
        "ref" => {
            let target = al.expect(vm, "target")?;
            let supplement = al.named("supplement");
            ignore_named(&mut al, &["form"]);
            al.finish(vm)?;
            let Value::Label(l) = target else {
                return Err(vm.ty(span, format!("expected label, found {}", ops::long_name(&target))));
            };
            let supplement = opt_inline(vm, supplement, span, "reference supplement")?;
            c(Content::Inline(vec![crate::markup::reference(vm, l.as_str(), supplement, span)]))
        }
        "cite" => {
            let key = al.expect(vm, "key")?;
            let supplement = al.named("supplement");
            ignore_named(&mut al, &["form", "style"]);
            al.finish(vm)?;
            let key = match key {
                Value::Label(l) => l.to_string(),
                Value::Str(s) => s.to_string(),
                other => return Err(vm.ty(span, format!("expected label, found {}", ops::long_name(&other)))),
            };
            let supplement = opt_inline(vm, supplement, span, "citation supplement")?;
            Ok(crate::namespace::cite_value(vm, &key, supplement, span))
        }
        "footnote" => {
            ignore_named(&mut al, &["numbering"]);
            let body = al.expect(vm, "body")?;
            al.finish(vm)?;
            let body = to_content(vm, body, span)?;
            c(Content::Inline(vec![Inline::Footnote(body)]))
        }
        "linebreak" => {
            ignore_named(&mut al, &["justify"]);
            al.finish(vm)?;
            c(Content::Inline(vec![Inline::Break]))
        }
        "parbreak" => {
            al.finish(vm)?;
            c(Content::Block(vec![]))
        }
        other => Err(vm.error(codes::E_UNKNOWN_NAME, span, format!("unknown function: {other}"))),
    }
}

fn item_content(vm: &mut Vm, v: Value, span: typst_syntax::Span) -> R<Content> {
    let c = to_content(vm, v, span)?;
    Ok(match c {
        Content::Inline(v) => Content::Inline(crate::content::trim_inlines(v)),
        c => c,
    })
}

fn table(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let columns = match al.named("columns") {
        None | Some(Value::Auto) | Some(Value::None) => 1,
        Some(Value::Int(n)) if n >= 1 => n as usize,
        Some(Value::Array(a)) if !a.is_empty() => a.len(),
        Some(other) => {
            return Err(vm.ty(
                span,
                format!("expected positive integer or array for columns, found {}", ops::repr_short(&other)),
            ));
        }
    };
    let _ = al.take_named();
    let mut header: Option<Vec<Content>> = None;
    let mut cells: Vec<Content> = Vec::new();
    for v in al.rest() {
        if let Value::Record(r) = &v
            && let Some(Value::Array(hs)) = r.get("$table-header")
        {
            let mut h = Vec::new();
            for x in hs.iter() {
                h.push(to_content(vm, x.clone(), span)?);
            }
            if header.is_none() && cells.is_empty() {
                header = Some(h);
            } else {
                cells.extend(h);
            }
            continue;
        }
        if matches!(v, Value::None) {
            continue;
        }
        cells.push(to_content(vm, v, span)?);
    }
    let rows = place_cells(cells, columns);
    let _ = to_blocks;
    Ok(Value::content(Content::Block(vec![Block::Table { columns, header, rows }])))
}

/// The (colspan, rowspan) of a cell: a `table-cell` group made by
/// `table.cell(..)`, else (1, 1).
fn cell_spans(c: &Content, columns: usize) -> (usize, usize) {
    if let Content::Block(bs) = c
        && let [Block::Group { role, attrs, .. }] = bs.as_slice()
        && role.as_str() == "table-cell"
    {
        let get = |k: &str| attrs.iter().find(|(n, _)| n.as_str() == k).and_then(|(_, v)| v.parse().ok()).unwrap_or(1);
        return (get("colspan").clamp(1, columns), get("rowspan").max(1));
    }
    (1, 1)
}

/// Lay cells out row by row as typst's grid does: each cell takes the next
/// free position that fits its colspan; positions covered by an earlier
/// cell's colspan or rowspan are skipped (and not represented in the rows).
/// The last row is padded with empty cells.
fn place_cells(cells: Vec<Content>, columns: usize) -> Vec<Vec<Content>> {
    let mut rows: Vec<Vec<Content>> = Vec::new();
    // occupied[r][c]: position covered by some cell.
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let (mut r, mut col) = (0usize, 0usize);
    let ensure = |occ: &mut Vec<Vec<bool>>, rows: &mut Vec<Vec<Content>>, n: usize| {
        while occ.len() <= n {
            occ.push(vec![false; columns]);
            rows.push(Vec::new());
        }
    };
    for cell in cells {
        let (cs, rs) = cell_spans(&cell, columns);
        // Find the next free position with room for `cs` columns.
        loop {
            ensure(&mut occupied, &mut rows, r);
            if col + cs <= columns && (col..col + cs).all(|c| !occupied[r][c]) {
                break;
            }
            col += 1;
            if col >= columns {
                col = 0;
                r += 1;
            }
        }
        ensure(&mut occupied, &mut rows, r + rs - 1);
        for row in &mut occupied[r..r + rs] {
            row[col..col + cs].fill(true);
        }
        rows[r].push(cell);
        col += cs;
        if col >= columns {
            col = 0;
            r += 1;
        }
    }
    // Pad rows that have free positions left (typst prints empty cells) and
    // drop trailing rows that nothing started in or covered.
    while occupied.last().is_some_and(|row| row.iter().all(|o| !o)) {
        occupied.pop();
        rows.pop();
    }
    for (row, occ) in rows.iter_mut().zip(&occupied) {
        for _ in occ.iter().filter(|o| !**o) {
            row.push(Content::empty());
        }
    }
    rows
}

/// The element function for a content value (`it.func()`).
pub fn element_func(c: &Content) -> Value {
    builtin(crate::content::elem_name(c))
}

/// Dictionary conversion for `.fields()`.
pub fn fields_value(c: &Content) -> Value {
    let d: Dict = crate::content::fields(c);
    Value::Dict(Arc::new(d))
}

/// The alignment `start`/`end` a value stands for, if it is one (only these
/// two alignments exist here, for `str.trim(at:)`).
pub fn alignment(v: &Value) -> Option<&'static str> {
    match v {
        Value::Func(f) => match &f.repr {
            FuncRepr::Bound { method, receiver: Value::Str(s) } if method.as_str() == "alignment" => match &**s {
                "start" => Some("start"),
                "end" => Some("end"),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Split `str.len` into (type, method) if it names a method called through
/// its type.
fn type_method_call(name: &str) -> Option<(TypeTag, &str)> {
    let (t, m) = name.split_once('.')?;
    let tag = match t {
        "str" => TypeTag::Str,
        "array" => TypeTag::Array,
        "dictionary" => TypeTag::Dictionary,
        "int" => TypeTag::Int,
        "float" => TypeTag::Float,
        "content" => TypeTag::Content,
        "datetime" => TypeTag::Datetime,
        "function" => TypeTag::Function,
        _ => return None,
    };
    type_methods(tag).contains(&m).then_some((tag, m))
}
