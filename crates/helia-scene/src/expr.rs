//! Reactive expressions: a tiny, total, side-effect-free language that the
//! client runtime evaluates whenever a scene input changes.
//!
//! Authors never write this language directly. They write ordinary helia
//! closures (`p => p.a * 2`, `p => (p.A.at(0), 0)`, `x => calc.sin(x)`), and
//! [`compile_closure`] translates the closure's syntax tree into an [`Expr`]
//! at build time: captured variables become constants, calls of captured
//! closures are inlined, `let` bindings in code blocks are substituted.
//! Anything outside the subset (loops, assignment, content, unknown
//! functions, methods other than `at`/`len`, recursion deeper than a few
//! levels) is rejected with a message naming the construct. There is no
//! way to express a loop or a call of arbitrary code, so evaluation always
//! terminates and costs time linear in the size of the expression.
//!
//! JSON encoding (shared with `base/scene/scene.ts`): numbers and booleans
//! are themselves; `["s", str]` a string; `["list", ..]` a list;
//! `["p", name]` a parameter; `["v", name]` a bound variable (the `x` of a
//! plotted function); `["neg"|"not", e]`; `[op, a, b]` for
//! `+ - * / == != < <= > >= and or`; `["if", c, a, b]`; `["at", list, i]`;
//! `["call", fname, ..args]`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use helia_core::{Func, FuncRepr, Symbol, Value};
use serde_json::{Value as J, json};
use typst_syntax::ast::{self, AstNode};

/// Static type of an expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Num,
    Str,
    Bool,
    List(Box<Ty>),
    /// Heterogeneous list or unknown element type.
    Any,
}

impl Ty {
    pub fn name(&self) -> String {
        match self {
            Ty::Num => "number".into(),
            Ty::Str => "string".into(),
            Ty::Bool => "boolean".into(),
            Ty::List(t) => format!("array of {}", t.name()),
            Ty::Any => "any".into(),
        }
    }
    fn compatible(&self, other: &Ty) -> bool {
        match (self, other) {
            (Ty::Any, _) | (_, Ty::Any) => true,
            (Ty::List(a), Ty::List(b)) => a.compatible(b),
            (a, b) => a == b,
        }
    }
    /// A point `(x, y)`.
    pub fn point() -> Ty {
        Ty::List(Box::new(Ty::Num))
    }
}

/// Binary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Neq,
    Lt,
    Leq,
    Gt,
    Geq,
    And,
    Or,
}

impl Op {
    pub fn sym(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Sub => "-",
            Op::Mul => "*",
            Op::Div => "/",
            Op::Eq => "==",
            Op::Neq => "!=",
            Op::Lt => "<",
            Op::Leq => "<=",
            Op::Gt => ">",
            Op::Geq => ">=",
            Op::And => "and",
            Op::Or => "or",
        }
    }
    fn parse(s: &str) -> Option<Op> {
        Some(match s {
            "+" => Op::Add,
            "-" => Op::Sub,
            "*" => Op::Mul,
            "/" => Op::Div,
            "==" => Op::Eq,
            "!=" => Op::Neq,
            "<" => Op::Lt,
            "<=" => Op::Leq,
            ">" => Op::Gt,
            ">=" => Op::Geq,
            "and" => Op::And,
            "or" => Op::Or,
            _ => return None,
        })
    }
}

/// Built-in functions of the expression language.
pub const FUNCS: &[(&str, usize, usize)] = &[
    // name, min args, max args
    ("sqrt", 1, 1),
    ("abs", 1, 1),
    ("sin", 1, 1),
    ("cos", 1, 1),
    ("tan", 1, 1),
    ("asin", 1, 1),
    ("acos", 1, 1),
    ("atan", 1, 1),
    ("atan2", 2, 2),
    ("exp", 1, 1),
    ("ln", 1, 1),
    ("log", 1, 2),
    ("pow", 2, 2),
    ("floor", 1, 1),
    ("ceil", 1, 1),
    ("round", 1, 2),
    ("trunc", 1, 1),
    ("min", 1, 16),
    ("max", 1, 16),
    ("clamp", 3, 3),
    ("rem", 2, 2),
    ("str", 1, 1),
    ("len", 1, 1),
    ("fixed", 2, 2),
    ("hypot", 2, 2),
];

/// A compiled reactive expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    List(Vec<Expr>),
    Param(String),
    Var(String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    At(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// A runtime value of the expression language.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Num(f64),
    Str(String),
    Bool(bool),
    List(Vec<V>),
}

impl V {
    pub fn num(&self) -> Option<f64> {
        match self {
            V::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn to_json(&self) -> J {
        match self {
            V::Num(n) => num_json(*n),
            V::Str(s) => J::String(s.clone()),
            V::Bool(b) => J::Bool(*b),
            V::List(l) => J::Array(l.iter().map(V::to_json).collect()),
        }
    }
    pub fn from_json(j: &J) -> Option<V> {
        Some(match j {
            J::Number(n) => V::Num(n.as_f64()?),
            J::String(s) => V::Str(s.clone()),
            J::Bool(b) => V::Bool(*b),
            J::Array(a) => V::List(a.iter().map(V::from_json).collect::<Option<_>>()?),
            _ => return None,
        })
    }
    /// Convert a constant helia value.
    pub fn from_value(v: &Value) -> Option<V> {
        Some(match v {
            Value::Int(i) => V::Num(*i as f64),
            Value::Float(f) => V::Num(*f),
            Value::Str(s) => V::Str(s.to_string()),
            Value::Bool(b) => V::Bool(*b),
            Value::Array(a) => V::List(a.iter().map(V::from_value).collect::<Option<_>>()?),
            _ => return None,
        })
    }
    pub fn ty(&self) -> Ty {
        match self {
            V::Num(_) => Ty::Num,
            V::Str(_) => Ty::Str,
            V::Bool(_) => Ty::Bool,
            V::List(l) => {
                let mut t: Option<Ty> = None;
                for x in l {
                    let xt = x.ty();
                    t = match t {
                        None => Some(xt),
                        Some(t) if t == xt => Some(t),
                        _ => return Ty::List(Box::new(Ty::Any)),
                    };
                }
                Ty::List(Box::new(t.unwrap_or(Ty::Any)))
            }
        }
    }
}

/// JSON number, integral values printed without a fraction.
pub fn num_json(n: f64) -> J {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        J::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map(J::Number).unwrap_or(J::Null)
    }
}

/// `str(x)` for numbers: integers without a fraction, otherwise the
/// shortest round-trip representation (what both Rust and JavaScript print).
pub fn fmt_num(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n}");
    s
}

impl Expr {
    pub fn to_json(&self) -> J {
        match self {
            Expr::Num(n) => num_json(*n),
            Expr::Str(s) => json!(["s", s]),
            Expr::Bool(b) => J::Bool(*b),
            Expr::List(l) => {
                let mut v = vec![J::from("list")];
                v.extend(l.iter().map(Expr::to_json));
                J::Array(v)
            }
            Expr::Param(p) => json!(["p", p]),
            Expr::Var(p) => json!(["v", p]),
            Expr::Neg(e) => json!(["neg", e.to_json()]),
            Expr::Not(e) => json!(["not", e.to_json()]),
            Expr::Bin(op, a, b) => json!([op.sym(), a.to_json(), b.to_json()]),
            Expr::If(c, a, b) => json!(["if", c.to_json(), a.to_json(), b.to_json()]),
            Expr::At(l, i) => json!(["at", l.to_json(), i.to_json()]),
            Expr::Call(f, args) => {
                let mut v = vec![J::from("call"), J::from(f.as_str())];
                v.extend(args.iter().map(Expr::to_json));
                J::Array(v)
            }
        }
    }

    pub fn from_json(j: &J) -> Result<Expr, String> {
        Ok(match j {
            J::Number(n) => Expr::Num(n.as_f64().ok_or("bad number")?),
            J::Bool(b) => Expr::Bool(*b),
            J::Array(a) => {
                let head = a.first().and_then(J::as_str).ok_or("expression array without an operator")?;
                let arg = |i: usize| -> Result<Expr, String> {
                    Expr::from_json(a.get(i).ok_or_else(|| format!("`{head}` needs an argument"))?)
                };
                let s = |i: usize| -> Result<String, String> {
                    a.get(i).and_then(J::as_str).map(str::to_string).ok_or_else(|| format!("`{head}` needs a name"))
                };
                match head {
                    "s" => Expr::Str(s(1)?),
                    "list" => Expr::List(a[1..].iter().map(Expr::from_json).collect::<Result<_, _>>()?),
                    "p" => Expr::Param(s(1)?),
                    "v" => Expr::Var(s(1)?),
                    "neg" => Expr::Neg(Box::new(arg(1)?)),
                    "not" => Expr::Not(Box::new(arg(1)?)),
                    "if" => Expr::If(Box::new(arg(1)?), Box::new(arg(2)?), Box::new(arg(3)?)),
                    "at" => Expr::At(Box::new(arg(1)?), Box::new(arg(2)?)),
                    "call" => {
                        let f = s(1)?;
                        if !FUNCS.iter().any(|(n, _, _)| *n == f) {
                            return Err(format!("unknown function `{f}`"));
                        }
                        Expr::Call(f, a[2..].iter().map(Expr::from_json).collect::<Result<_, _>>()?)
                    }
                    op => match Op::parse(op) {
                        Some(o) => Expr::Bin(o, Box::new(arg(1)?), Box::new(arg(2)?)),
                        None => return Err(format!("unknown operator `{op}`")),
                    },
                }
            }
            other => return Err(format!("not an expression: {other}")),
        })
    }

    /// The value if the expression is a constant.
    pub fn as_const(&self) -> Option<V> {
        match self {
            Expr::Num(n) => Some(V::Num(*n)),
            Expr::Str(s) => Some(V::Str(s.clone())),
            Expr::Bool(b) => Some(V::Bool(*b)),
            Expr::List(l) => l.iter().map(Expr::as_const).collect::<Option<Vec<_>>>().map(V::List),
            _ => None,
        }
    }

    pub fn from_const(v: &V) -> Expr {
        match v {
            V::Num(n) => Expr::Num(*n),
            V::Str(s) => Expr::Str(s.clone()),
            V::Bool(b) => Expr::Bool(*b),
            V::List(l) => Expr::List(l.iter().map(Expr::from_const).collect()),
        }
    }

    /// Parameters the expression reads.
    pub fn params(&self, out: &mut Vec<String>) {
        match self {
            Expr::Param(p) => {
                if !out.contains(p) {
                    out.push(p.clone())
                }
            }
            Expr::List(l) | Expr::Call(_, l) => l.iter().for_each(|e| e.params(out)),
            Expr::Neg(e) | Expr::Not(e) => e.params(out),
            Expr::Bin(_, a, b) | Expr::At(a, b) => {
                a.params(out);
                b.params(out)
            }
            Expr::If(c, a, b) => {
                c.params(out);
                a.params(out);
                b.params(out)
            }
            _ => {}
        }
    }

    /// Number of nodes (a size bound for evaluation cost).
    pub fn size(&self) -> usize {
        1 + match self {
            Expr::List(l) | Expr::Call(_, l) => l.iter().map(Expr::size).sum(),
            Expr::Neg(e) | Expr::Not(e) => e.size(),
            Expr::Bin(_, a, b) | Expr::At(a, b) => a.size() + b.size(),
            Expr::If(c, a, b) => c.size() + a.size() + b.size(),
            _ => 0,
        }
    }
}

// ------------------------------------------------------------------ evaluation

/// Evaluation environment: parameter values and bound variables.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub params: HashMap<String, V>,
    pub vars: HashMap<String, V>,
}

/// Evaluate an expression. Errors (type mismatches the checker could not
/// rule out, unknown parameters, out-of-range indices) are reported, never
/// panics.
pub fn eval(e: &Expr, env: &Env) -> Result<V, String> {
    Ok(match e {
        Expr::Num(n) => V::Num(*n),
        Expr::Str(s) => V::Str(s.clone()),
        Expr::Bool(b) => V::Bool(*b),
        Expr::List(l) => V::List(l.iter().map(|x| eval(x, env)).collect::<Result<_, _>>()?),
        Expr::Param(p) => env.params.get(p).cloned().ok_or_else(|| format!("unknown parameter `{p}`"))?,
        Expr::Var(p) => env.vars.get(p).cloned().ok_or_else(|| format!("unbound variable `{p}`"))?,
        Expr::Neg(x) => match eval(x, env)? {
            V::Num(n) => V::Num(-n),
            V::List(l) => V::List(
                l.into_iter()
                    .map(|v| v.num().map(|n| V::Num(-n)).ok_or("cannot negate a non-number"))
                    .collect::<Result<_, _>>()?,
            ),
            _ => return Err("cannot negate a non-number".into()),
        },
        Expr::Not(x) => match eval(x, env)? {
            V::Bool(b) => V::Bool(!b),
            _ => return Err("`not` needs a boolean".into()),
        },
        Expr::Bin(Op::And, a, b) => match eval(a, env)? {
            V::Bool(false) => V::Bool(false),
            V::Bool(true) => match eval(b, env)? {
                V::Bool(b) => V::Bool(b),
                _ => return Err("`and` needs booleans".into()),
            },
            _ => return Err("`and` needs booleans".into()),
        },
        Expr::Bin(Op::Or, a, b) => match eval(a, env)? {
            V::Bool(true) => V::Bool(true),
            V::Bool(false) => match eval(b, env)? {
                V::Bool(b) => V::Bool(b),
                _ => return Err("`or` needs booleans".into()),
            },
            _ => return Err("`or` needs booleans".into()),
        },
        Expr::Bin(op, a, b) => binop(*op, eval(a, env)?, eval(b, env)?)?,
        Expr::If(c, a, b) => match eval(c, env)? {
            V::Bool(true) => eval(a, env)?,
            V::Bool(false) => eval(b, env)?,
            _ => return Err("`if` needs a boolean condition".into()),
        },
        Expr::At(l, i) => {
            let i = eval(i, env)?.num().ok_or("index must be a number")?;
            match eval(l, env)? {
                V::List(l) => {
                    let n = l.len() as i64;
                    let mut k = i.trunc() as i64;
                    if k < 0 {
                        k += n;
                    }
                    l.get(k as usize).cloned().filter(|_| k >= 0).ok_or_else(|| format!("index {i} out of bounds"))?
                }
                V::Str(s) => {
                    let cs: Vec<char> = s.chars().collect();
                    let k = i.trunc() as usize;
                    V::Str(cs.get(k).map(|c| c.to_string()).ok_or_else(|| format!("index {i} out of bounds"))?)
                }
                _ => return Err("`at` needs an array".into()),
            }
        }
        Expr::Call(f, args) => {
            let vs = args.iter().map(|x| eval(x, env)).collect::<Result<Vec<_>, _>>()?;
            call(f, &vs)?
        }
    })
}

fn binop(op: Op, a: V, b: V) -> Result<V, String> {
    use V::*;
    Ok(match (op, a, b) {
        (Op::Add, Num(x), Num(y)) => Num(x + y),
        (Op::Sub, Num(x), Num(y)) => Num(x - y),
        (Op::Mul, Num(x), Num(y)) => Num(x * y),
        (Op::Div, Num(x), Num(y)) => {
            if y == 0.0 {
                return Err("division by zero".into());
            }
            Num(x / y)
        }
        (Op::Add, Str(x), Str(y)) => Str(x + &y),
        (Op::Add, List(x), List(y)) => List(x.into_iter().chain(y).collect()),
        // Pointwise arithmetic on points (a convenience over typst).
        (Op::Mul, Num(k), List(l)) | (Op::Mul, List(l), Num(k)) => List(
            l.into_iter()
                .map(|v| v.num().map(|n| Num(n * k)).ok_or("scaling a non-numeric array"))
                .collect::<Result<_, _>>()?,
        ),
        (Op::Div, List(l), Num(k)) => List(
            l.into_iter()
                .map(|v| v.num().map(|n| Num(n / k)).ok_or("dividing a non-numeric array"))
                .collect::<Result<_, _>>()?,
        ),
        (Op::Eq, x, y) => Bool(x == y),
        (Op::Neq, x, y) => Bool(x != y),
        (Op::Lt, Num(x), Num(y)) => Bool(x < y),
        (Op::Leq, Num(x), Num(y)) => Bool(x <= y),
        (Op::Gt, Num(x), Num(y)) => Bool(x > y),
        (Op::Geq, Num(x), Num(y)) => Bool(x >= y),
        (Op::Lt, Str(x), Str(y)) => Bool(x < y),
        (Op::Leq, Str(x), Str(y)) => Bool(x <= y),
        (Op::Gt, Str(x), Str(y)) => Bool(x > y),
        (Op::Geq, Str(x), Str(y)) => Bool(x >= y),
        (op, x, y) => return Err(format!("cannot apply `{}` to {} and {}", op.sym(), x.ty().name(), y.ty().name())),
    })
}

fn nums(f: &str, vs: &[V]) -> Result<Vec<f64>, String> {
    vs.iter().map(|v| v.num().ok_or_else(|| format!("`{f}` needs numbers"))).collect()
}

/// Round half away from zero, as typst's `calc.round`.
fn round_digits(x: f64, d: i32) -> f64 {
    if d <= 0 {
        return x.round();
    }
    let m = 10f64.powi(d);
    (x * m).round() / m
}

fn call(f: &str, vs: &[V]) -> Result<V, String> {
    use V::Num;
    if f == "str" {
        return Ok(V::Str(match &vs[0] {
            V::Num(n) => fmt_num(*n),
            V::Str(s) => s.clone(),
            V::Bool(b) => b.to_string(),
            V::List(_) => return Err("`str` of an array".into()),
        }));
    }
    if f == "len" {
        return Ok(Num(match &vs[0] {
            V::Str(s) => s.chars().count() as f64,
            V::List(l) => l.len() as f64,
            _ => return Err("`len` needs a string or an array".into()),
        }));
    }
    if f == "fixed" {
        // Fixed decimal places: fixed(x, digits) -> string.
        let n = nums(f, vs)?;
        let d = n[1].clamp(0.0, 12.0) as usize;
        return Ok(V::Str(format!("{:.*}", d, round_digits(n[0], d as i32))));
    }
    let n = nums(f, vs)?;
    Ok(Num(match f {
        "sqrt" => n[0].sqrt(),
        "abs" => n[0].abs(),
        "sin" => n[0].sin(),
        "cos" => n[0].cos(),
        "tan" => n[0].tan(),
        "asin" => n[0].asin(),
        "acos" => n[0].acos(),
        "atan" => n[0].atan(),
        "atan2" => n[0].atan2(n[1]),
        "exp" => n[0].exp(),
        "ln" => n[0].ln(),
        "log" => {
            if n.len() > 1 {
                n[0].ln() / n[1].ln()
            } else {
                n[0].log10()
            }
        }
        "pow" => n[0].powf(n[1]),
        "floor" => n[0].floor(),
        "ceil" => n[0].ceil(),
        "trunc" => n[0].trunc(),
        "round" => round_digits(n[0], n.get(1).copied().unwrap_or(0.0) as i32),
        "min" => n.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => n.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "clamp" => n[0].max(n[1]).min(n[2]),
        "rem" => n[0] % n[1],
        "hypot" => n[0].hypot(n[1]),
        other => return Err(format!("unknown function `{other}`")),
    }))
}

// ------------------------------------------------------------------ type checking

/// Check an expression against parameter types, returning its type.
pub fn check(e: &Expr, params: &BTreeMap<String, Ty>, vars: &HashMap<String, Ty>) -> Result<Ty, String> {
    Ok(match e {
        Expr::Num(_) => Ty::Num,
        Expr::Str(_) => Ty::Str,
        Expr::Bool(_) => Ty::Bool,
        Expr::List(l) => {
            let mut t: Option<Ty> = None;
            for x in l {
                let xt = check(x, params, vars)?;
                t = match t {
                    None => Some(xt),
                    Some(t) if t == xt => Some(t),
                    _ => Some(Ty::Any),
                };
            }
            Ty::List(Box::new(t.unwrap_or(Ty::Any)))
        }
        Expr::Param(p) => params.get(p).cloned().ok_or_else(|| format!("unknown parameter `{p}`"))?,
        Expr::Var(v) => vars.get(v).cloned().ok_or_else(|| format!("unbound variable `{v}`"))?,
        Expr::Neg(x) => match check(x, params, vars)? {
            Ty::Num => Ty::Num,
            t @ Ty::List(_) => t,
            Ty::Any => Ty::Any,
            t => return Err(format!("cannot negate {}", t.name())),
        },
        Expr::Not(x) => expect(check(x, params, vars)?, Ty::Bool, "`not`")?,
        Expr::Bin(op, a, b) => {
            let ta = check(a, params, vars)?;
            let tb = check(b, params, vars)?;
            bin_ty(*op, &ta, &tb)?
        }
        Expr::If(c, a, b) => {
            expect(check(c, params, vars)?, Ty::Bool, "an `if` condition")?;
            let ta = check(a, params, vars)?;
            let tb = check(b, params, vars)?;
            if !ta.compatible(&tb) {
                return Err(format!("the branches of `if` have different types ({} and {})", ta.name(), tb.name()));
            }
            if ta == Ty::Any { tb } else { ta }
        }
        Expr::At(l, i) => {
            expect(check(i, params, vars)?, Ty::Num, "an index")?;
            match check(l, params, vars)? {
                Ty::List(t) => *t,
                Ty::Str => Ty::Str,
                Ty::Any => Ty::Any,
                t => return Err(format!("`at` on {}", t.name())),
            }
        }
        Expr::Call(f, args) => {
            let Some((_, lo, hi)) = FUNCS.iter().find(|(n, _, _)| n == f) else {
                return Err(format!("unknown function `{f}`"));
            };
            if args.len() < *lo || args.len() > *hi {
                return Err(format!("`{f}` takes {lo}..{hi} arguments, got {}", args.len()));
            }
            let ts = args.iter().map(|a| check(a, params, vars)).collect::<Result<Vec<_>, _>>()?;
            match f.as_str() {
                "str" => {
                    if matches!(ts[0], Ty::List(_)) {
                        return Err("`str` of an array".into());
                    }
                    Ty::Str
                }
                "len" => {
                    if !matches!(ts[0], Ty::Str | Ty::List(_) | Ty::Any) {
                        return Err(format!("`len` of {}", ts[0].name()));
                    }
                    Ty::Num
                }
                "fixed" => {
                    for t in &ts {
                        expect(t.clone(), Ty::Num, "`fixed`")?;
                    }
                    Ty::Str
                }
                _ => {
                    for t in &ts {
                        expect(t.clone(), Ty::Num, &format!("`{f}`"))?;
                    }
                    Ty::Num
                }
            }
        }
    })
}

fn expect(t: Ty, want: Ty, what: &str) -> Result<Ty, String> {
    if t.compatible(&want) { Ok(want) } else { Err(format!("{what} needs a {}, found {}", want.name(), t.name())) }
}

fn bin_ty(op: Op, a: &Ty, b: &Ty) -> Result<Ty, String> {
    use Ty::*;
    let err = || Err(format!("cannot apply `{}` to {} and {}", op.sym(), a.name(), b.name()));
    Ok(match op {
        Op::And | Op::Or => {
            if a.compatible(&Bool) && b.compatible(&Bool) {
                Bool
            } else {
                return err();
            }
        }
        Op::Eq | Op::Neq => Bool,
        Op::Lt | Op::Leq | Op::Gt | Op::Geq => match (a, b) {
            (Num | Any, Num | Any) | (Str, Str) | (Str, Any) | (Any, Str) => Bool,
            _ => return err(),
        },
        Op::Add => match (a, b) {
            (Num, Num) => Num,
            (Str, Str) => Str,
            (List(x), List(y)) => {
                if x == y {
                    List(x.clone())
                } else {
                    List(Box::new(Any))
                }
            }
            (Any, t) | (t, Any) => t.clone(),
            _ => return err(),
        },
        Op::Sub => match (a, b) {
            (Num, Num) => Num,
            (Any, Num) | (Num, Any) | (Any, Any) => Num,
            _ => return err(),
        },
        Op::Mul => match (a, b) {
            (Num, Num) => Num,
            (Num, List(t)) | (List(t), Num) if t.compatible(&Num) => List(Box::new(Num)),
            (Any, t) | (t, Any) if matches!(t, Num | Any) => Num,
            _ => return err(),
        },
        Op::Div => match (a, b) {
            (Num, Num) => Num,
            (List(t), Num) if t.compatible(&Num) => List(Box::new(Num)),
            (Any, Num) | (Num, Any) | (Any, Any) => Num,
            _ => return err(),
        },
    })
}

// ------------------------------------------------------------------ compiling closures

/// What a closure parameter stands for.
#[derive(Clone, Debug)]
pub enum Role {
    /// The record of scene inputs (`p` in `p => p.a * 2`).
    Params,
    /// A numeric variable (`x` in `plot(x => x * x)`).
    Var(String),
}

/// Compile-time values: an expression, the params record, a closure to
/// inline, the `calc` module, or a constant dictionary.
#[derive(Clone)]
enum Cv {
    E(Expr),
    Params,
    Closure(Arc<Func>),
    Calc,
    Dict(Value),
}

struct Compiler<'a> {
    params: &'a BTreeMap<String, Ty>,
    scopes: Vec<HashMap<String, Cv>>,
    envs: Vec<Arc<BTreeMap<Symbol, Value>>>,
    depth: usize,
}

const MAX_INLINE: usize = 8;

/// Is this value a user closure (possibly under `.with`)?
pub fn is_closure(v: &Value) -> bool {
    matches!(v, Value::Func(f) if matches!(f.repr, FuncRepr::Closure(_)))
}

/// Compile a closure value into an expression and check it. `roles` gives
/// the meaning of each positional parameter in order; the closure may
/// declare fewer parameters than roles only when `roles` has a single
/// entry. Returns the expression and its type.
pub fn compile_closure(f: &Value, roles: &[Role], params: &BTreeMap<String, Ty>) -> Result<(Expr, Ty), String> {
    let Value::Func(func) = f else { return Err("expected a function".into()) };
    let FuncRepr::Closure(c) = &func.repr else {
        return Err(format!(
            "`{}` is not a closure; reactive values must be written as `p => ...`",
            func.display_name()
        ));
    };
    let Some(cl) = c.node.cast::<ast::Closure>() else { return Err("malformed closure".into()) };
    let names = closure_params(cl)?;
    if names.len() != roles.len() {
        return Err(format!(
            "this closure takes {} parameter(s), expected {} ({})",
            names.len(),
            roles.len(),
            roles
                .iter()
                .map(|r| match r {
                    Role::Params => "p".to_string(),
                    Role::Var(v) => v.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let mut scope = HashMap::new();
    let mut vars = HashMap::new();
    for (n, r) in names.iter().zip(roles) {
        match r {
            Role::Params => {
                scope.insert(n.clone(), Cv::Params);
            }
            Role::Var(v) => {
                scope.insert(n.clone(), Cv::E(Expr::Var(v.clone())));
                vars.insert(v.clone(), Ty::Num);
            }
        }
    }
    let mut comp = Compiler { params, scopes: vec![scope], envs: vec![c.env.clone()], depth: 0 };
    let e = comp.expr(cl.body())?;
    let e = match e {
        Cv::E(e) => e,
        Cv::Params => return Err("a reactive value cannot be the whole input record; use `p.name`".into()),
        _ => return Err("a reactive value must be a number, string, boolean or array".into()),
    };
    let e = fold(e);
    let t = check(&e, params, &vars).map_err(|m| format!("{m} in `{}`", text(cl.body().to_untyped())))?;
    Ok((e, t))
}

fn text(n: &typst_syntax::SyntaxNode) -> String {
    let s = n.full_text().to_string();
    if s.len() > 80 { format!("{}…", &s[..s.char_indices().nth(77).map(|(i, _)| i).unwrap_or(s.len())]) } else { s }
}

fn closure_params(cl: ast::Closure) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for p in cl.params().children() {
        match p {
            ast::Param::Pos(ast::Pattern::Normal(ast::Expr::Ident(id))) => v.push(id.get().to_string()),
            ast::Param::Pos(ast::Pattern::Placeholder(_)) => v.push("_".into()),
            _ => return Err("reactive closures take plain positional parameters only".into()),
        }
    }
    Ok(v)
}

fn unsupported(what: &str, n: &typst_syntax::SyntaxNode) -> String {
    format!("{what} is not supported in a reactive expression: `{}`", text(n))
}

impl Compiler<'_> {
    fn lookup(&self, name: &str) -> Option<Cv> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v.clone());
            }
        }
        if name == "calc" {
            return Some(Cv::Calc);
        }
        let env = self.envs.last()?;
        let v = env.get(name)?;
        value_cv(v)
    }

    fn expr(&mut self, e: ast::Expr) -> Result<Cv, String> {
        let node = e.to_untyped();
        Ok(match e {
            ast::Expr::Int(i) => Cv::E(Expr::Num(i.get() as f64)),
            ast::Expr::Float(f) => Cv::E(Expr::Num(f.get())),
            ast::Expr::Str(s) => Cv::E(Expr::Str(s.get().to_string())),
            ast::Expr::Bool(b) => Cv::E(Expr::Bool(b.get())),
            ast::Expr::Ident(id) => {
                let name = id.get().as_str();
                match self.lookup(name) {
                    Some(v) => v,
                    None => {
                        let captured = self.envs.last().and_then(|env| env.get(name)).is_some();
                        return Err(if captured {
                            format!(
                                "`{name}` is not a number, string, boolean, array or closure (in a reactive expression)"
                            )
                        } else {
                            format!("unknown name `{name}` in a reactive expression")
                        });
                    }
                }
            }
            ast::Expr::Parenthesized(p) => self.expr(p.expr())?,
            ast::Expr::Array(a) => {
                let mut items = Vec::new();
                for it in a.items() {
                    match it {
                        ast::ArrayItem::Pos(x) => items.push(self.value(x)?),
                        ast::ArrayItem::Spread(_) => return Err(unsupported("spreading", node)),
                    }
                }
                Cv::E(Expr::List(items))
            }
            ast::Expr::Unary(u) => {
                let x = self.value(u.expr())?;
                Cv::E(match u.op() {
                    ast::UnOp::Pos => x,
                    ast::UnOp::Neg => Expr::Neg(Box::new(x)),
                    ast::UnOp::Not => Expr::Not(Box::new(x)),
                })
            }
            ast::Expr::Binary(b) => {
                let op = match b.op() {
                    ast::BinOp::Add => Op::Add,
                    ast::BinOp::Sub => Op::Sub,
                    ast::BinOp::Mul => Op::Mul,
                    ast::BinOp::Div => Op::Div,
                    ast::BinOp::And => Op::And,
                    ast::BinOp::Or => Op::Or,
                    ast::BinOp::Eq => Op::Eq,
                    ast::BinOp::Neq => Op::Neq,
                    ast::BinOp::Lt => Op::Lt,
                    ast::BinOp::Leq => Op::Leq,
                    ast::BinOp::Gt => Op::Gt,
                    ast::BinOp::Geq => Op::Geq,
                    _ => return Err(unsupported("assignment and `in`", node)),
                };
                let l = self.value(b.lhs())?;
                let r = self.value(b.rhs())?;
                Cv::E(Expr::Bin(op, Box::new(l), Box::new(r)))
            }
            ast::Expr::Conditional(c) => {
                let cond = self.value(c.condition())?;
                let a = self.value(c.if_body())?;
                let Some(eb) = c.else_body() else {
                    return Err(format!("an `if` in a reactive expression needs an `else`: `{}`", text(node)));
                };
                let b = self.value(eb)?;
                Cv::E(Expr::If(Box::new(cond), Box::new(a), Box::new(b)))
            }
            ast::Expr::CodeBlock(cb) => {
                self.scopes.push(HashMap::new());
                let r = self.block(cb.body(), node);
                self.scopes.pop();
                r?
            }
            ast::Expr::FieldAccess(fa) => {
                let field = fa.field().get().to_string();
                match self.expr(fa.target())? {
                    Cv::Params => {
                        if !self.params.contains_key(&field) {
                            return Err(format!(
                                "no input named `{field}` (inputs: {})",
                                self.params.keys().cloned().collect::<Vec<_>>().join(", ")
                            ));
                        }
                        Cv::E(Expr::Param(field))
                    }
                    Cv::Calc => match field.as_str() {
                        "pi" => Cv::E(Expr::Num(std::f64::consts::PI)),
                        "e" => Cv::E(Expr::Num(std::f64::consts::E)),
                        "tau" => Cv::E(Expr::Num(std::f64::consts::TAU)),
                        "inf" => Cv::E(Expr::Num(f64::INFINITY)),
                        _ => return Err(unsupported(&format!("`calc.{field}` as a value"), node)),
                    },
                    Cv::Dict(d) => match d.field(&field) {
                        Some(v) => value_cv(&v).ok_or_else(|| unsupported("this field value", node))?,
                        None => return Err(format!("no field `{field}` in `{}`", text(node))),
                    },
                    Cv::E(_) | Cv::Closure(_) => return Err(unsupported("field access", node)),
                }
            }
            ast::Expr::FuncCall(fc) => self.call(fc, node)?,
            ast::Expr::None(_) | ast::Expr::Auto(_) => return Err(unsupported("`none`/`auto`", node)),
            ast::Expr::Closure(_) => return Err(unsupported("a nested closure", node)),
            ast::Expr::ForLoop(_) | ast::Expr::WhileLoop(_) => return Err(unsupported("a loop", node)),
            ast::Expr::ContentBlock(_) | ast::Expr::Equation(_) => return Err(unsupported("content", node)),
            ast::Expr::Dict(_) => return Err(unsupported("a dictionary", node)),
            _ => return Err(unsupported("this construct", node)),
        })
    }

    fn value(&mut self, e: ast::Expr) -> Result<Expr, String> {
        let node = e.to_untyped().clone();
        match self.expr(e)? {
            Cv::E(x) => Ok(x),
            Cv::Params => Err(unsupported("the input record as a value", &node)),
            Cv::Closure(_) => Err(unsupported("a function as a value", &node)),
            Cv::Calc => Err(unsupported("`calc` as a value", &node)),
            Cv::Dict(_) => Err(unsupported("a dictionary as a value", &node)),
        }
    }

    fn block(&mut self, code: ast::Code, node: &typst_syntax::SyntaxNode) -> Result<Cv, String> {
        let exprs: Vec<ast::Expr> = code.exprs().collect();
        let mut last = None;
        for (i, x) in exprs.iter().enumerate() {
            match x {
                ast::Expr::LetBinding(lb) => {
                    let name = match lb.kind() {
                        ast::LetBindingKind::Normal(ast::Pattern::Normal(ast::Expr::Ident(id))) => id.get().to_string(),
                        _ => return Err(unsupported("this `let` pattern", lb.to_untyped())),
                    };
                    let init = lb.init().ok_or_else(|| unsupported("`let` without a value", lb.to_untyped()))?;
                    let v = self.expr(init)?;
                    self.scopes.last_mut().expect("scope").insert(name, v);
                }
                other => {
                    if i + 1 != exprs.len() {
                        return Err(unsupported("more than one result expression in a block", node));
                    }
                    last = Some(self.expr(*other)?);
                }
            }
        }
        last.ok_or_else(|| unsupported("an empty block", node))
    }

    fn call(&mut self, fc: ast::FuncCall, node: &typst_syntax::SyntaxNode) -> Result<Cv, String> {
        let mut pos: Vec<ast::Expr> = Vec::new();
        let mut named: Vec<(String, ast::Expr)> = Vec::new();
        for a in fc.args().items() {
            match a {
                ast::Arg::Pos(x) => pos.push(x),
                ast::Arg::Named(n) => named.push((n.name().get().to_string(), n.expr())),
                ast::Arg::Spread(_) => return Err(unsupported("spreading", node)),
            }
        }
        // Methods: `x.at(i)`, `x.len()`.
        if let ast::Expr::FieldAccess(fa) = fc.callee() {
            let m = fa.field().get().to_string();
            let target = self.expr(fa.target())?;
            match target {
                Cv::Calc => {
                    let f = match m.as_str() {
                        "sqrt" | "abs" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "atan2" | "exp" | "ln"
                        | "pow" | "floor" | "ceil" | "trunc" | "min" | "max" | "clamp" | "rem" | "round" | "log" => {
                            m.clone()
                        }
                        "norm" => "hypot".into(),
                        _ => return Err(unsupported(&format!("`calc.{m}`"), node)),
                    };
                    let mut args = pos.into_iter().map(|x| self.value(x)).collect::<Result<Vec<_>, _>>()?;
                    for (k, v) in named {
                        match (f.as_str(), k.as_str()) {
                            ("round", "digits") | ("log", "base") => args.push(self.value(v)?),
                            _ => return Err(unsupported(&format!("argument `{k}` of `calc.{m}`"), node)),
                        }
                    }
                    if f == "hypot" && args.len() != 2 {
                        return Err(unsupported("`calc.norm` with other than two numbers", node));
                    }
                    return Ok(Cv::E(Expr::Call(f, args)));
                }
                Cv::E(recv) => {
                    return Ok(Cv::E(match (m.as_str(), pos.len(), named.is_empty()) {
                        ("at", 1, true) => {
                            let i = self.value(pos[0])?;
                            Expr::At(Box::new(recv), Box::new(i))
                        }
                        ("len", 0, true) => Expr::Call("len".into(), vec![recv]),
                        ("first", 0, true) => Expr::At(Box::new(recv), Box::new(Expr::Num(0.0))),
                        ("last", 0, true) => Expr::At(Box::new(recv), Box::new(Expr::Num(-1.0))),
                        _ => return Err(unsupported(&format!("the method `.{m}`"), node)),
                    }));
                }
                Cv::Params => {
                    if m == "at"
                        && pos.len() == 1
                        && named.is_empty()
                        && let ast::Expr::Str(s) = pos[0]
                    {
                        let field = s.get().to_string();
                        if !self.params.contains_key(&field) {
                            return Err(format!("no input named `{field}`"));
                        }
                        return Ok(Cv::E(Expr::Param(field)));
                    }
                    return Err(unsupported("this use of the input record", node));
                }
                Cv::Dict(d) => {
                    if m == "at"
                        && pos.len() == 1
                        && let ast::Expr::Str(s) = pos[0]
                        && let Some(v) = d.field(s.get().as_str())
                    {
                        return value_cv(&v).ok_or_else(|| unsupported("this field value", node));
                    }
                    return Err(unsupported("this dictionary method", node));
                }
                Cv::Closure(_) => return Err(unsupported("a method on a function", node)),
            }
        }
        // Global builtins: `str(x)`, `int(x)`, `float(x)`, unless shadowed.
        if let ast::Expr::Ident(id) = fc.callee() {
            let name = id.get().as_str();
            if matches!(name, "str" | "int" | "float")
                && self.lookup(name).is_none()
                && named.is_empty()
                && pos.len() == 1
            {
                let x = self.value(pos[0])?;
                return Ok(Cv::E(match name {
                    "str" => Expr::Call("str".into(), vec![x]),
                    "int" => Expr::Call("trunc".into(), vec![x]),
                    _ => x,
                }));
            }
        }
        if let ast::Expr::Ident(id) = fc.callee()
            && self.lookup(id.get().as_str()).is_none()
        {
            return Err(format!(
                "the function call `{}` is not supported in a reactive expression \
                 (use arithmetic, `str`, `int`, `float`, `calc.*`, or a closure defined in the entry)",
                text(node)
            ));
        }
        let callee = self.expr(fc.callee())?;
        match callee {
            Cv::Closure(f) => {
                if !named.is_empty() {
                    return Err(unsupported("named arguments to an inlined function", node));
                }
                let args = pos.into_iter().map(|x| self.expr(x)).collect::<Result<Vec<_>, _>>()?;
                self.inline(&f, args, node)
            }
            _ => Err(unsupported("this function call", node)),
        }
    }

    fn inline(&mut self, f: &Arc<Func>, args: Vec<Cv>, node: &typst_syntax::SyntaxNode) -> Result<Cv, String> {
        // `f.with(a, b)`: prefix arguments.
        let (func, mut given) = match &f.repr {
            FuncRepr::With { func, args: w } => {
                if !w.named.is_empty() {
                    return Err(unsupported("`.with` with named arguments", node));
                }
                let mut pre: Vec<Cv> = Vec::new();
                for v in &w.pos {
                    pre.push(value_cv(v).ok_or_else(|| unsupported("this `.with` argument", node))?);
                }
                (func.clone(), pre)
            }
            _ => (f.clone(), vec![]),
        };
        given.extend(args);
        let FuncRepr::Closure(c) = &func.repr else {
            return Err(unsupported(&format!("calling `{}`", func.display_name()), node));
        };
        let Some(cl) = c.node.cast::<ast::Closure>() else { return Err("malformed closure".into()) };
        let names = closure_params(cl)?;
        if self.depth >= MAX_INLINE {
            return Err(unsupported("recursion (or nesting deeper than 8 calls)", node));
        }
        if names.len() != given.len() {
            return Err(format!("`{}` takes {} argument(s), got {}", func.display_name(), names.len(), given.len()));
        }
        let mut scope = HashMap::new();
        if let Some(name) = &c.name {
            scope.insert(name.to_string(), Cv::Closure(func.clone()));
        }
        for (n, v) in names.iter().zip(given) {
            scope.insert(n.clone(), v);
        }
        let saved = std::mem::replace(&mut self.scopes, vec![scope]);
        self.envs.push(c.env.clone());
        self.depth += 1;
        let r = self.expr(cl.body());
        self.depth -= 1;
        self.envs.pop();
        self.scopes = saved;
        r
    }
}
fn value_cv(v: &Value) -> Option<Cv> {
    match v {
        Value::Func(f) => match &f.repr {
            FuncRepr::Closure(_) | FuncRepr::With { .. } => Some(Cv::Closure(f.clone())),
            _ => None,
        },
        Value::Dict(_) | Value::Record(_) => Some(Cv::Dict(v.clone())),
        other => V::from_value(other).map(|c| Cv::E(Expr::from_const(&c))),
    }
}

/// Constant folding: subtrees without parameters or variables are
/// evaluated at build time.
pub fn fold(e: Expr) -> Expr {
    fn has_free(e: &Expr) -> bool {
        match e {
            Expr::Param(_) | Expr::Var(_) => true,
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) => false,
            Expr::List(l) | Expr::Call(_, l) => l.iter().any(has_free),
            Expr::Neg(x) | Expr::Not(x) => has_free(x),
            Expr::Bin(_, a, b) | Expr::At(a, b) => has_free(a) || has_free(b),
            Expr::If(c, a, b) => has_free(c) || has_free(a) || has_free(b),
        }
    }
    let e = match e {
        Expr::List(l) => Expr::List(l.into_iter().map(fold).collect()),
        Expr::Call(f, l) => Expr::Call(f, l.into_iter().map(fold).collect()),
        Expr::Neg(x) => Expr::Neg(Box::new(fold(*x))),
        Expr::Not(x) => Expr::Not(Box::new(fold(*x))),
        Expr::Bin(o, a, b) => Expr::Bin(o, Box::new(fold(*a)), Box::new(fold(*b))),
        Expr::At(a, b) => Expr::At(Box::new(fold(*a)), Box::new(fold(*b))),
        Expr::If(c, a, b) => {
            let c = fold(*c);
            match c {
                Expr::Bool(true) => return fold(*a),
                Expr::Bool(false) => return fold(*b),
                c => Expr::If(Box::new(c), Box::new(fold(*a)), Box::new(fold(*b))),
            }
        }
        other => other,
    };
    if !has_free(&e)
        && !matches!(e, Expr::Num(_) | Expr::Str(_) | Expr::Bool(_))
        && let Ok(v) = eval(&e, &Env::default())
    {
        return Expr::from_const(&v);
    }
    e
}
