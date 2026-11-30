//! Type inference.
//!
//! A Hindley-Milner style inferencer over typst's AST with:
//!
//! - structural, row-polymorphic records (field access on an unknown value
//!   constrains it to an *open* record),
//! - lists, a content type indexed by category, function types with named
//!   and optional parameters,
//! - let-generalization (level-based) for function definitions,
//! - a `dynamic` type that is compatible with everything.
//!
//! The checker's contract is **no false positives**: whenever typst's
//! permissive semantics make a construct hard to type (runtime dictionary
//! keys, mutated variables, heterogeneous collections, overloaded operators
//! on unknown operands), the type falls back to `dynamic` and nothing is
//! reported. Errors are reported only for definite conflicts between known
//! types: `E-TYPE`, `E-ARITY` (calls), `E-CATEGORY` (block content in an
//! inline-only slot).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use helia_core::{
    ArgType, Category, Content, Diagnostic, EntryId, FuncRepr, Host, Param, ReturnType, Row, Scalar, Symbol, TyVar,
    Type, Value, codes,
};
use typst_syntax::ast::{self, AstNode, Expr};
use typst_syntax::{Span as TSpan, SyntaxNode};

use crate::source::Parsed;

// ------------------------------------------------------------------ types

/// Internal type representation.
#[derive(Clone, Debug)]
pub enum Ty {
    Var(u32),
    Dyn,
    S(Scalar),
    Content(Option<Category>),
    List(Box<Ty>),
    /// Record: known fields, optional row variable (open record).
    Rec(BTreeMap<Symbol, Ty>, Option<u32>),
    Fn(Rc<FnTy>),
    Union(Vec<Ty>),
}

#[derive(Clone, Debug)]
pub struct FnTy {
    pub pos: Vec<Ty>,
    /// Number of required positional parameters.
    pub req: usize,
    pub named: BTreeMap<Symbol, (Ty, bool)>,
    /// Accepts extra positional/named arguments (`..rest`).
    pub sink: bool,
    /// Unknown named arguments are accepted (builtins that ignore styling).
    pub named_open: bool,
    /// Signature inferred from a call site: arity unknown, never checked.
    pub open: bool,
    pub ret: Ty,
}

/// `type(x) == T` / `type(x) != T` (either side order): the variable, the
/// type `T` narrows it to (`Dyn` when `T` has no scalar type here), and
/// whether the test is an equality.
fn type_test(cond: Expr) -> Option<(String, Ty, bool)> {
    let Expr::Binary(b) = cond else { return None };
    let eq = match b.op() {
        ast::BinOp::Eq => true,
        ast::BinOp::Neq => false,
        _ => return None,
    };
    let var_of = |e: Expr| -> Option<String> {
        let Expr::FuncCall(call) = e else { return None };
        let Expr::Ident(f) = call.callee() else { return None };
        if f.as_str() != "type" {
            return None;
        }
        let mut items = call.args().items();
        let (Some(ast::Arg::Pos(Expr::Ident(x))), None) = (items.next(), items.next()) else { return None };
        Some(x.as_str().to_string())
    };
    let ty_of = |e: Expr| -> Option<Ty> {
        let Expr::Ident(t) = e else { return None };
        Some(match t.as_str() {
            "str" => s(Scalar::Str),
            "bool" => s(Scalar::Bool),
            "int" => s(Scalar::Int),
            "float" => s(Scalar::Float),
            "content" => content(),
            _ => Ty::Dyn,
        })
    };
    let (name, ty) = match (var_of(b.lhs()), var_of(b.rhs())) {
        (Some(n), None) => (n, ty_of(b.rhs())?),
        (None, Some(n)) => (n, ty_of(b.lhs())?),
        _ => return None,
    };
    Some((name, ty, eq))
}

fn s(x: Scalar) -> Ty {
    Ty::S(x)
}
fn inl() -> Ty {
    Ty::Content(Some(Category::Inline))
}
fn blk() -> Ty {
    Ty::Content(Some(Category::Block))
}
fn content() -> Ty {
    Ty::Content(None)
}
fn num() -> Ty {
    Ty::Union(vec![s(Scalar::Int), s(Scalar::Float)])
}
fn list(t: Ty) -> Ty {
    Ty::List(Box::new(t))
}

fn func(pos: Vec<Ty>, req: usize, ret: Ty) -> Ty {
    Ty::Fn(Rc::new(FnTy { pos, req, named: BTreeMap::new(), sink: false, named_open: true, open: false, ret }))
}
fn func_sink(pos: Vec<Ty>, req: usize, ret: Ty) -> Ty {
    Ty::Fn(Rc::new(FnTy { pos, req, named: BTreeMap::new(), sink: true, named_open: true, open: false, ret }))
}

#[derive(Clone, Debug)]
enum VarState {
    Unbound(u32),
    Link(Ty),
}

/// A generalized type.
#[derive(Clone, Debug)]
struct Scheme {
    generic: Vec<u32>,
    ty: Ty,
}

impl Scheme {
    fn mono(ty: Ty) -> Self {
        Scheme { generic: vec![], ty }
    }
}

/// Where the checker is inferring (for diagnostics).
struct Engine<'a> {
    host: &'a dyn Host,
    parsed: &'a Parsed,
    vars: Vec<VarState>,
    level: u32,
    scopes: Vec<HashMap<String, Scheme>>,
    diags: Vec<Diagnostic>,
    /// Names mutated anywhere in the entry: typed `dynamic`.
    mutated: HashSet<String>,
    /// Depth of inference inside foreign (imported) closure bodies:
    /// diagnostics are suppressed there.
    quiet: u32,
    /// Return types of enclosing closures.
    returns: Vec<Ty>,
    foreign_cache: HashMap<u64, Ty>,
    steps: u64,
    /// Top-level bindings (name, scheme) in definition order.
    top: Vec<(String, Scheme)>,
}

const STEP_LIMIT: u64 = 2_000_000;

/// Infer an entry; returns top-level binding types and diagnostics.
pub fn check_parsed(host: &dyn Host, parsed: &Parsed) -> (BTreeMap<Symbol, Type>, Vec<Diagnostic>) {
    let mut e = Engine {
        host,
        parsed,
        vars: Vec::new(),
        level: 0,
        scopes: vec![HashMap::new()],
        diags: Vec::new(),
        mutated: HashSet::new(),
        quiet: 0,
        returns: Vec::new(),
        foreign_cache: HashMap::new(),
        steps: 0,
        top: Vec::new(),
    };
    collect_mutated(parsed.source.root(), &mut e.mutated);
    if let Some(m) = parsed.source.root().cast::<ast::Markup>() {
        let exprs: Vec<Expr> = m.exprs().collect();
        e.markup_exprs(&exprs, true);
    }
    let mut out = BTreeMap::new();
    let top = std::mem::take(&mut e.top);
    for (name, sch) in top {
        let t = e.export(&sch);
        out.insert(Symbol::new(&name), t);
    }
    (out, e.diags)
}

/// Names that are assigned or mutated anywhere, or whose type is tested
/// (`type(x)`: the value is meant to take several types, B-16).
fn collect_mutated(node: &SyntaxNode, out: &mut HashSet<String>) {
    if let Some(c) = node.cast::<ast::FuncCall>()
        && let Expr::Ident(f) = c.callee()
        && f.as_str() == "type"
        && let Some(ast::Arg::Pos(Expr::Ident(x))) = c.args().items().next()
    {
        out.insert(x.as_str().to_string());
    }
    if let Some(b) = node.cast::<ast::Binary>() {
        use ast::BinOp::*;
        if matches!(b.op(), Assign | AddAssign | SubAssign | MulAssign | DivAssign)
            && let Some(r) = place_root(b.lhs())
        {
            out.insert(r);
        }
    }
    if let Some(d) = node.cast::<ast::DestructAssignment>() {
        for id in d.pattern().bindings() {
            out.insert(id.as_str().to_string());
        }
        collect_pattern_places(d.pattern(), out);
    }
    if let Some(c) = node.cast::<ast::FuncCall>()
        && let Expr::FieldAccess(fa) = c.callee()
        && matches!(fa.field().as_str(), "push" | "pop" | "insert" | "remove")
        && let Some(r) = place_root(fa.target())
    {
        out.insert(r);
    }
    for c in node.children() {
        collect_mutated(c, out);
    }
}

fn collect_pattern_places(p: ast::Pattern, out: &mut HashSet<String>) {
    match p {
        ast::Pattern::Normal(e) => {
            if let Some(r) = place_root(e) {
                out.insert(r);
            }
        }
        ast::Pattern::Parenthesized(par) => collect_pattern_places(par.pattern(), out),
        ast::Pattern::Destructuring(d) => {
            for it in d.items() {
                match it {
                    ast::DestructuringItem::Pattern(p) => collect_pattern_places(p, out),
                    ast::DestructuringItem::Named(n) => collect_pattern_places(n.pattern(), out),
                    ast::DestructuringItem::Spread(s) => {
                        if let Some(e) = s.sink_expr()
                            && let Some(r) = place_root(e)
                        {
                            out.insert(r);
                        }
                    }
                }
            }
        }
        ast::Pattern::Placeholder(_) => {}
    }
}

fn place_root(e: Expr) -> Option<String> {
    match e {
        Expr::Ident(i) => Some(i.as_str().to_string()),
        Expr::Parenthesized(p) => place_root(p.expr()),
        Expr::FieldAccess(fa) => place_root(fa.target()),
        Expr::FuncCall(c) => match c.callee() {
            Expr::FieldAccess(fa) => place_root(fa.target()),
            _ => None,
        },
        _ => None,
    }
}

/// An argument at a call site.
enum Arg {
    Pos(Ty, TSpan),
    Named(Symbol, Ty, TSpan),
    Spread,
}

impl<'a> Engine<'a> {
    // -------------------------------------------------------------- vars

    fn fresh(&mut self) -> Ty {
        let id = self.vars.len() as u32;
        self.vars.push(VarState::Unbound(self.level));
        Ty::Var(id)
    }

    fn fresh_id(&mut self) -> u32 {
        let id = self.vars.len() as u32;
        self.vars.push(VarState::Unbound(self.level));
        id
    }

    fn resolve(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        let mut guard = 0;
        while let Ty::Var(v) = t {
            match self.vars.get(v as usize) {
                Some(VarState::Link(n)) if guard < 10_000 => {
                    t = n.clone();
                    guard += 1;
                }
                _ => break,
            }
        }
        t
    }

    fn occurs(&self, v: u32, t: &Ty, depth: u32) -> bool {
        if depth > 200 {
            return true;
        }
        match self.resolve(t) {
            Ty::Var(w) => w == v,
            Ty::List(x) => self.occurs(v, &x, depth + 1),
            Ty::Rec(f, r) => {
                f.values().any(|x| self.occurs(v, x, depth + 1))
                    || r.is_some_and(|r| self.occurs(v, &Ty::Var(r), depth + 1))
            }
            Ty::Fn(f) => {
                f.pos.iter().any(|x| self.occurs(v, x, depth + 1))
                    || f.named.values().any(|(x, _)| self.occurs(v, x, depth + 1))
                    || self.occurs(v, &f.ret, depth + 1)
            }
            Ty::Union(xs) => xs.iter().any(|x| self.occurs(v, x, depth + 1)),
            _ => false,
        }
    }

    fn adjust_levels(&mut self, t: &Ty, lvl: u32, depth: u32) {
        if depth > 200 {
            return;
        }
        match self.resolve(t) {
            Ty::Var(w) => {
                if let Some(VarState::Unbound(l)) = self.vars.get_mut(w as usize)
                    && *l > lvl
                {
                    *l = lvl;
                }
            }
            Ty::List(x) => self.adjust_levels(&x, lvl, depth + 1),
            Ty::Rec(f, r) => {
                for x in f.values() {
                    self.adjust_levels(x, lvl, depth + 1);
                }
                if let Some(r) = r {
                    self.adjust_levels(&Ty::Var(r), lvl, depth + 1);
                }
            }
            Ty::Fn(f) => {
                for x in &f.pos {
                    self.adjust_levels(x, lvl, depth + 1);
                }
                for (x, _) in f.named.values() {
                    self.adjust_levels(x, lvl, depth + 1);
                }
                self.adjust_levels(&f.ret, lvl, depth + 1);
            }
            Ty::Union(xs) => {
                for x in &xs {
                    self.adjust_levels(x, lvl, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn bind(&mut self, v: u32, t: Ty) {
        if let Ty::Var(w) = self.resolve(&t)
            && w == v
        {
            return;
        }
        let Some(VarState::Unbound(lvl)) = self.vars.get(v as usize).cloned() else { return };
        if self.occurs(v, &t, 0) {
            self.vars[v as usize] = VarState::Link(Ty::Dyn);
            return;
        }
        self.adjust_levels(&t, lvl, 0);
        self.vars[v as usize] = VarState::Link(t);
    }

    // -------------------------------------------------------------- schemes

    fn generalize(&mut self, t: Ty) -> Scheme {
        let mut generic = Vec::new();
        self.collect_generic(&t, &mut generic, 0);
        generic.sort();
        generic.dedup();
        Scheme { generic, ty: t }
    }

    fn collect_generic(&self, t: &Ty, out: &mut Vec<u32>, depth: u32) {
        if depth > 200 {
            return;
        }
        match self.resolve(t) {
            Ty::Var(w) => {
                if let Some(VarState::Unbound(l)) = self.vars.get(w as usize)
                    && *l > self.level
                {
                    out.push(w);
                }
            }
            Ty::List(x) => self.collect_generic(&x, out, depth + 1),
            Ty::Rec(f, r) => {
                for x in f.values() {
                    self.collect_generic(x, out, depth + 1);
                }
                if let Some(r) = r {
                    self.collect_generic(&Ty::Var(r), out, depth + 1);
                }
            }
            Ty::Fn(f) => {
                for x in &f.pos {
                    self.collect_generic(x, out, depth + 1);
                }
                for (x, _) in f.named.values() {
                    self.collect_generic(x, out, depth + 1);
                }
                self.collect_generic(&f.ret, out, depth + 1);
            }
            Ty::Union(xs) => {
                for x in &xs {
                    self.collect_generic(x, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn instantiate(&mut self, sch: &Scheme) -> Ty {
        if sch.generic.is_empty() {
            return sch.ty.clone();
        }
        let mut map = HashMap::new();
        for g in &sch.generic {
            let f = self.fresh_id();
            map.insert(*g, f);
        }
        self.subst(&sch.ty, &map, 0)
    }

    fn subst(&self, t: &Ty, map: &HashMap<u32, u32>, depth: u32) -> Ty {
        if depth > 200 {
            return Ty::Dyn;
        }
        match self.resolve(t) {
            Ty::Var(w) => Ty::Var(*map.get(&w).unwrap_or(&w)),
            Ty::List(x) => list(self.subst(&x, map, depth + 1)),
            Ty::Rec(f, r) => {
                let r2 = r.map(|r| match self.resolve(&Ty::Var(r)) {
                    Ty::Var(w) => *map.get(&w).unwrap_or(&w),
                    _ => r,
                });
                // A bound row variable is flattened into the fields.
                let (fields, rest) = self.flatten(&f, r);
                let _ = r2;
                let fields = fields.iter().map(|(k, v)| (k.clone(), self.subst(v, map, depth + 1))).collect();
                let rest = match rest {
                    Rest::Closed => None,
                    Rest::Open(w) => Some(*map.get(&w).unwrap_or(&w)),
                    Rest::Dyn => return Ty::Dyn,
                };
                Ty::Rec(fields, rest)
            }
            Ty::Fn(f) => Ty::Fn(Rc::new(FnTy {
                pos: f.pos.iter().map(|x| self.subst(x, map, depth + 1)).collect(),
                req: f.req,
                named: f.named.iter().map(|(k, (x, d))| (k.clone(), (self.subst(x, map, depth + 1), *d))).collect(),
                sink: f.sink,
                named_open: f.named_open,
                open: f.open,
                ret: self.subst(&f.ret, map, depth + 1),
            })),
            Ty::Union(xs) => Ty::Union(xs.iter().map(|x| self.subst(x, map, depth + 1)).collect()),
            other => other,
        }
    }

    // -------------------------------------------------------------- records

    fn flatten(&self, fields: &BTreeMap<Symbol, Ty>, rest: Option<u32>) -> (BTreeMap<Symbol, Ty>, Rest) {
        let mut out = fields.clone();
        let mut r = rest;
        let mut guard = 0;
        loop {
            let Some(v) = r else { return (out, Rest::Closed) };
            guard += 1;
            if guard > 1000 {
                return (out, Rest::Dyn);
            }
            match self.resolve(&Ty::Var(v)) {
                Ty::Var(w) => return (out, Rest::Open(w)),
                Ty::Rec(f2, r2) => {
                    for (k, t) in f2 {
                        out.entry(k).or_insert(t);
                    }
                    r = r2;
                }
                _ => return (out, Rest::Dyn),
            }
        }
    }

    // -------------------------------------------------------------- errors

    fn span(&self, sp: TSpan) -> Option<helia_core::Span> {
        self.parsed.range(sp).map(|r| helia_core::Span::new(self.parsed.id.clone(), r))
    }

    fn err(&mut self, code: &'static str, sp: TSpan, msg: String) {
        if self.quiet > 0 {
            return;
        }
        let Some(span) = self.span(sp) else { return };
        self.diags.push(Diagnostic::error(code, msg).with_span(span));
    }

    fn show(&self, t: &Ty) -> String {
        let t = self.to_core(t, &mut HashMap::new(), 0);
        t.to_string()
    }

    // -------------------------------------------------------------- subtyping

    /// Check that a value of type `a` may be used where `b` is expected,
    /// binding type variables. Reports and returns false on a definite
    /// conflict.
    fn sub(&mut self, a: &Ty, b: &Ty, sp: TSpan) -> bool {
        self.sub_d(a, b, sp, 0)
    }

    fn sub_d(&mut self, a: &Ty, b: &Ty, sp: TSpan, depth: u32) -> bool {
        if depth > 64 {
            return true;
        }
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Ty::Var(x), Ty::Var(y)) if x == y => true,
            (Ty::Var(x), Ty::Dyn) | (Ty::Dyn, Ty::Var(x)) => {
                self.bind(*x, Ty::Dyn);
                true
            }
            (Ty::Dyn, _) | (_, Ty::Dyn) => true,
            (Ty::Var(x), _) => {
                self.bind(*x, b.clone());
                true
            }
            (_, Ty::Var(y)) => {
                self.bind(*y, a.clone());
                true
            }
            (Ty::Union(_), _) => true,
            (_, Ty::Union(ys)) => {
                if ys.iter().any(|y| self.compatible(&a, y, 0)) {
                    true
                } else {
                    self.mismatch(&a, &b, sp);
                    false
                }
            }
            (Ty::S(p), Ty::S(q)) => {
                if scalar_ok(*p, *q) {
                    true
                } else {
                    self.mismatch(&a, &b, sp);
                    false
                }
            }
            (Ty::Content(x), Ty::Content(y)) => {
                if matches!((x, y), (Some(Category::Block), Some(Category::Inline))) {
                    self.err(codes::E_CATEGORY, sp, "block content cannot appear in an inline-only slot".into());
                    false
                } else {
                    true
                }
            }
            (Ty::S(_), Ty::Content(_)) | (Ty::List(_), Ty::Content(_)) => true,
            (Ty::Rec(_, Some(_)), Ty::Content(_) | Ty::Fn(_) | Ty::S(Scalar::Type)) => true,
            (Ty::Content(_) | Ty::Fn(_) | Ty::S(Scalar::Type), Ty::Rec(_, Some(_))) => true,
            (Ty::Rec(_, None), Ty::Content(_)) => true,
            (Ty::S(Scalar::Type), Ty::Fn(_)) => true,
            (Ty::List(x), Ty::List(y)) => self.sub_d(x, y, sp, depth + 1),
            (Ty::Rec(fa, ra), Ty::Rec(fb, rb)) => self.rec_sub(fa, *ra, fb, *rb, sp, depth),
            (Ty::Fn(f), Ty::Fn(g)) => self.fn_sub(f, g, sp, depth),
            _ => {
                self.mismatch(&a, &b, sp);
                false
            }
        }
    }

    fn mismatch(&mut self, a: &Ty, b: &Ty, sp: TSpan) {
        let msg = format!("expected {}, found {}", self.show(b), self.show(a));
        self.err(codes::E_TYPE, sp, msg);
    }

    /// Structural compatibility without binding (for unions).
    fn compatible(&self, a: &Ty, b: &Ty, depth: u32) -> bool {
        if depth > 32 {
            return true;
        }
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Ty::Dyn, _) | (_, Ty::Dyn) | (Ty::Var(_), _) | (_, Ty::Var(_)) | (Ty::Union(_), _) => true,
            (_, Ty::Union(ys)) => ys.iter().any(|y| self.compatible(&a, y, depth + 1)),
            (Ty::S(p), Ty::S(q)) => scalar_ok(*p, *q),
            (Ty::Content(x), Ty::Content(y)) => !matches!((x, y), (Some(Category::Block), Some(Category::Inline))),
            (Ty::S(_), Ty::Content(_)) | (Ty::List(_), Ty::Content(_)) => true,
            (Ty::List(x), Ty::List(y)) => self.compatible(x, y, depth + 1),
            (Ty::Rec(..), Ty::Rec(..)) => true,
            (Ty::Rec(_, Some(_)), _) | (_, Ty::Rec(_, Some(_))) => true,
            (Ty::Fn(_), Ty::Fn(_)) | (Ty::S(Scalar::Type), Ty::Fn(_)) => true,
            (Ty::Rec(_, None), Ty::Content(_)) => true,
            _ => false,
        }
    }

    fn rec_sub(
        &mut self,
        fa: &BTreeMap<Symbol, Ty>,
        ra: Option<u32>,
        fb: &BTreeMap<Symbol, Ty>,
        rb: Option<u32>,
        sp: TSpan,
        depth: u32,
    ) -> bool {
        let (fa, ra) = self.flatten(fa, ra);
        let (fb, rb) = self.flatten(fb, rb);
        if matches!(ra, Rest::Dyn) || matches!(rb, Rest::Dyn) {
            return true;
        }
        let mut ok = true;
        let mut only_a = BTreeMap::new();
        let mut only_b = BTreeMap::new();
        for (k, ta) in &fa {
            match fb.get(k) {
                Some(tb) => ok &= self.sub_d(ta, tb, sp, depth + 1),
                None => {
                    only_a.insert(k.clone(), ta.clone());
                }
            }
        }
        for (k, tb) in &fb {
            if !fa.contains_key(k) {
                only_b.insert(k.clone(), tb.clone());
            }
        }
        match (ra, rb) {
            (Rest::Closed, Rest::Closed) | (Rest::Closed, Rest::Open(_)) if !only_b.is_empty() => {
                let names: Vec<String> = only_b.keys().map(|k| k.to_string()).collect();
                self.err(codes::E_TYPE, sp, format!("dictionary is missing field(s) {}", names.join(", ")));
                false
            }
            (Rest::Closed, Rest::Closed) => ok,
            (Rest::Closed, Rest::Open(y)) => {
                self.bind(y, Ty::Rec(only_a, None));
                ok
            }
            (Rest::Open(x), Rest::Closed) => {
                let z = self.fresh_id();
                self.bind(x, Ty::Rec(only_b, Some(z)));
                ok
            }
            (Rest::Open(x), Rest::Open(y)) => {
                if x == y {
                    return ok;
                }
                let z = self.fresh_id();
                self.bind(x, Ty::Rec(only_b, Some(z)));
                self.bind(y, Ty::Rec(only_a, Some(z)));
                ok
            }
            _ => ok,
        }
    }

    fn fn_sub(&mut self, f: &Rc<FnTy>, g: &Rc<FnTy>, sp: TSpan, depth: u32) -> bool {
        let mut ok = true;
        if !f.open && !g.open {
            let n = g.pos.len();
            if n < f.req || (n > f.pos.len() && !f.sink) {
                self.err(
                    codes::E_ARITY,
                    sp,
                    format!("function takes {} positional argument(s) but will be called with {n}", arity_desc(f)),
                );
                return false;
            }
        }
        for (x, y) in f.pos.iter().zip(g.pos.iter()) {
            ok &= self.sub_d(y, x, sp, depth + 1);
        }
        ok &= self.sub_d(&f.ret, &g.ret, sp, depth + 1);
        ok
    }

    // -------------------------------------------------------------- join

    /// Least upper bound for branches and sequences (never an error).
    fn join(&mut self, a: &Ty, b: &Ty) -> Ty {
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Ty::S(Scalar::None), _) => b,
            (_, Ty::S(Scalar::None)) => match &a {
                Ty::Content(_) | Ty::Dyn => a,
                _ => Ty::Union(vec![a.clone(), s(Scalar::None)]),
            },
            (Ty::Var(x), Ty::Var(y)) if x == y => a,
            (Ty::Content(x), Ty::Content(y)) => Ty::Content(if x == y { *x } else { None }),
            (Ty::S(p), Ty::S(q)) if p == q => a,
            (Ty::List(x), Ty::List(y)) => {
                let j = self.join(x, y);
                list(j)
            }
            (Ty::Union(xs), _) if xs.iter().any(|x| self.same(x, &b)) => a,
            _ => Ty::Dyn,
        }
    }

    fn same(&self, a: &Ty, b: &Ty) -> bool {
        match (self.resolve(a), self.resolve(b)) {
            (Ty::S(p), Ty::S(q)) => p == q,
            (Ty::Content(_), Ty::Content(_)) => true,
            _ => false,
        }
    }

    /// typst's join of sequence values (code blocks, loops).
    fn seq_join(&mut self, a: &Ty, b: &Ty, sp: TSpan) -> Ty {
        let ra = self.resolve(a);
        let rb = self.resolve(b);
        match (&ra, &rb) {
            (Ty::S(Scalar::None), _) => rb,
            (_, Ty::S(Scalar::None)) => ra,
            (Ty::Dyn | Ty::Var(_) | Ty::Union(_), _) | (_, Ty::Dyn | Ty::Var(_) | Ty::Union(_)) => Ty::Dyn,
            (Ty::S(Scalar::Str), Ty::S(Scalar::Str)) => s(Scalar::Str),
            (Ty::List(x), Ty::List(y)) => {
                let j = self.join(x, y);
                list(j)
            }
            (Ty::Rec(..), Ty::Rec(..)) => Ty::Dyn,
            (Ty::Content(x), Ty::Content(y)) => Ty::Content(join_cat(*x, *y)),
            (Ty::Content(x), other) | (other, Ty::Content(x)) => {
                let c = match other {
                    Ty::Fn(_) => {
                        self.err(codes::E_TYPE, sp, "cannot join content with a function".into());
                        None
                    }
                    _ => Some(Category::Inline),
                };
                Ty::Content(join_cat(*x, c))
            }
            (x, y) => {
                let m = format!("cannot join {} with {}", self.show(x), self.show(y));
                self.err(codes::E_TYPE, sp, m);
                Ty::Dyn
            }
        }
    }

    // -------------------------------------------------------------- scopes

    fn enter(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn exit(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn define(&mut self, name: &str, sch: Scheme) {
        let sch = if self.mutated.contains(name) { Scheme::mono(Ty::Dyn) } else { sch };
        if self.scopes.len() == 1 && self.quiet == 0 {
            self.top.retain(|(n, _)| n != name);
            self.top.push((name.to_string(), sch.clone()));
        }
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name.to_string(), sch);
        }
    }

    fn lookup(&mut self, name: &str) -> Option<Ty> {
        let sch = self.scopes.iter().rev().find_map(|s| s.get(name)).cloned()?;
        Some(self.instantiate(&sch))
    }

    // -------------------------------------------------------------- markup

    /// Infer a markup sequence; returns the content category.
    fn markup_exprs(&mut self, exprs: &[Expr], top: bool) -> Option<Category> {
        let _ = top;
        let mut block = false;
        let mut unknown = false;
        let mut any = false;
        for e in exprs.iter().copied() {
            if !self.tick() {
                return None;
            }
            match e {
                Expr::Text(_)
                | Expr::Space(_)
                | Expr::Escape(_)
                | Expr::Shorthand(_)
                | Expr::SmartQuote(_)
                | Expr::Link(_) => {
                    if !matches!(e, Expr::Space(_)) {
                        any = true;
                    }
                }
                Expr::Linebreak(_) => any = true,
                Expr::Parbreak(_) | Expr::Label(_) => block = true,
                Expr::Strong(x) => {
                    self.inline_body(x.body(), x.span());
                    any = true;
                }
                Expr::Emph(x) => {
                    self.inline_body(x.body(), x.span());
                    any = true;
                }
                Expr::Raw(r) => {
                    if r.block() {
                        block = true
                    } else {
                        any = true
                    }
                }
                Expr::Ref(r) => {
                    if let Some(cb) = r.supplement() {
                        self.inline_body(cb.body(), cb.span());
                    }
                    any = true;
                }
                Expr::Heading(h) => {
                    self.inline_body_label(h.body(), h.span());
                    block = true;
                }
                Expr::ListItem(li) => {
                    self.enter();
                    let ex: Vec<Expr> = li.body().exprs().collect();
                    self.markup_exprs(&ex, false);
                    self.exit();
                    block = true;
                }
                Expr::EnumItem(li) => {
                    self.enter();
                    let ex: Vec<Expr> = li.body().exprs().collect();
                    self.markup_exprs(&ex, false);
                    self.exit();
                    block = true;
                }
                Expr::TermItem(ti) => {
                    self.inline_body(ti.term(), ti.span());
                    self.enter();
                    let ex: Vec<Expr> = ti.description().exprs().collect();
                    self.markup_exprs(&ex, false);
                    self.exit();
                    block = true;
                }
                Expr::Equation(eq) => {
                    if eq.block() {
                        block = true
                    } else {
                        any = true
                    }
                }
                Expr::ShowRule(_) | Expr::SetRule(_) => {
                    self.expr(e);
                    unknown = true;
                }
                other => {
                    let t = self.expr(other);
                    match self.resolve(&t) {
                        Ty::Content(Some(Category::Block)) => block = true,
                        Ty::Content(Some(Category::Inline)) => any = true,
                        Ty::S(Scalar::None) => {}
                        Ty::S(_) | Ty::List(_) | Ty::Rec(_, None) => any = true,
                        _ => unknown = true,
                    }
                }
            }
        }
        if block {
            Some(Category::Block)
        } else if unknown {
            None
        } else {
            let _ = any;
            Some(Category::Inline)
        }
    }

    fn inline_body(&mut self, m: ast::Markup, sp: TSpan) {
        let ex: Vec<Expr> = m.exprs().collect();
        self.inline_exprs(&ex, sp);
    }

    fn inline_body_label(&mut self, m: ast::Markup, sp: TSpan) {
        let mut ex: Vec<Expr> = m.exprs().collect();
        while matches!(ex.last(), Some(Expr::Space(_))) {
            ex.pop();
        }
        if matches!(ex.last(), Some(Expr::Label(_))) {
            ex.pop();
        }
        self.inline_exprs(&ex, sp);
    }

    fn inline_exprs(&mut self, ex: &[Expr], sp: TSpan) {
        self.enter();
        let c = self.markup_exprs(ex, false);
        self.exit();
        if c == Some(Category::Block) {
            self.err(codes::E_CATEGORY, sp, "block content cannot appear in an inline-only slot".into());
        }
    }

    fn tick(&mut self) -> bool {
        self.steps += 1;
        self.steps < STEP_LIMIT
    }

    // -------------------------------------------------------------- code

    fn expr(&mut self, e: Expr) -> Ty {
        crate::stack::guarded(128 * 1024, 2 * 1024 * 1024, |deep| if deep { Ty::Dyn } else { self.expr_inner(e) })
    }

    fn expr_inner(&mut self, e: Expr) -> Ty {
        if !self.tick() {
            return Ty::Dyn;
        }
        match e {
            Expr::None(_) => s(Scalar::None),
            Expr::Auto(_) => s(Scalar::Auto),
            Expr::Bool(_) => s(Scalar::Bool),
            Expr::Int(_) => s(Scalar::Int),
            Expr::Float(_) => s(Scalar::Float),
            Expr::Str(_) => s(Scalar::Str),
            Expr::Label(_) => s(Scalar::Label),
            Expr::Numeric(_) => Ty::Dyn,
            Expr::Ident(id) => self.ident(id.as_str()),
            Expr::CodeBlock(b) => {
                self.enter();
                let ex: Vec<Expr> = b.body().exprs().collect();
                let t = self.code(&ex);
                self.exit();
                t
            }
            Expr::ContentBlock(b) => {
                self.enter();
                let ex: Vec<Expr> = b.body().exprs().collect();
                let c = self.markup_exprs(&ex, false);
                self.exit();
                Ty::Content(c)
            }
            Expr::Parenthesized(p) => self.expr(p.expr()),
            Expr::Array(a) => {
                let mut elem: Option<Ty> = None;
                let mut dynamic = false;
                for it in a.items() {
                    match it {
                        ast::ArrayItem::Pos(x) => {
                            let t = self.expr(x);
                            elem = Some(match elem {
                                None => t,
                                Some(p) => self.join(&p, &t),
                            });
                        }
                        ast::ArrayItem::Spread(sp) => {
                            let t = self.expr(sp.expr());
                            match self.resolve(&t) {
                                Ty::List(x) => {
                                    elem = Some(match elem {
                                        None => *x,
                                        Some(p) => self.join(&p, &x),
                                    })
                                }
                                Ty::S(Scalar::None) => {}
                                _ => dynamic = true,
                            }
                        }
                    }
                }
                if dynamic { list(Ty::Dyn) } else { list(elem.unwrap_or(Ty::Dyn)) }
            }
            Expr::Dict(d) => {
                let mut fields = BTreeMap::new();
                let mut dynamic = false;
                for it in d.items() {
                    match it {
                        ast::DictItem::Named(n) => {
                            let t = self.expr(n.expr());
                            fields.insert(Symbol::new(n.name().as_str()), t);
                        }
                        ast::DictItem::Keyed(k) => {
                            let v = self.expr(k.expr());
                            match k.key() {
                                Expr::Str(st) => {
                                    fields.insert(Symbol::new(st.get().as_str()), v);
                                }
                                other => {
                                    let kt = self.expr(other);
                                    self.sub(&kt, &s(Scalar::Str), other.span());
                                    dynamic = true;
                                }
                            }
                        }
                        ast::DictItem::Spread(sp) => {
                            let t = self.expr(sp.expr());
                            match self.resolve(&t) {
                                Ty::Rec(f, r) => {
                                    let (f, rest) = self.flatten(&f, r);
                                    for (k, v) in f {
                                        fields.insert(k, v);
                                    }
                                    if !matches!(rest, Rest::Closed) {
                                        dynamic = true;
                                    }
                                }
                                Ty::S(Scalar::None) => {}
                                _ => dynamic = true,
                            }
                        }
                    }
                }
                if dynamic { Ty::Dyn } else { Ty::Rec(fields, None) }
            }
            Expr::Unary(u) => {
                let t = self.expr(u.expr());
                let r = self.resolve(&t);
                match u.op() {
                    ast::UnOp::Not => {
                        self.sub(&t, &s(Scalar::Bool), u.span());
                        s(Scalar::Bool)
                    }
                    _ => match r {
                        Ty::S(Scalar::Int) => s(Scalar::Int),
                        Ty::S(Scalar::Float) => s(Scalar::Float),
                        Ty::S(_) | Ty::List(_) | Ty::Rec(_, None) | Ty::Content(_) | Ty::Fn(_) => {
                            let m = format!("cannot apply unary '{}' to {}", u.op().as_str(), self.show(&r));
                            self.err(codes::E_TYPE, u.span(), m);
                            Ty::Dyn
                        }
                        _ => Ty::Dyn,
                    },
                }
            }
            Expr::Binary(b) => self.binary(b),
            Expr::FieldAccess(fa) => self.field_access(fa),
            Expr::FuncCall(c) => self.call(c),
            Expr::Closure(c) => self.closure(c, None),
            Expr::LetBinding(l) => {
                self.let_binding(l);
                s(Scalar::None)
            }
            Expr::DestructAssignment(d) => {
                self.expr(d.value());
                s(Scalar::None)
            }
            Expr::SetRule(sr) => {
                if let Some(c) = sr.condition() {
                    let t = self.expr(c);
                    self.sub(&t, &s(Scalar::Bool), c.span());
                }
                self.args_only(sr.args());
                s(Scalar::None)
            }
            Expr::ShowRule(sr) => {
                if let Some(sel) = sr.selector() {
                    self.expr(sel);
                }
                let t = self.expr(sr.transform());
                if let Ty::Fn(f) = self.resolve(&t)
                    && !f.open
                    && (f.req > 1 || (f.pos.is_empty() && !f.sink))
                {
                    self.err(
                        codes::E_ARITY,
                        sr.transform().span(),
                        "a show rule transform must take one argument".into(),
                    );
                }
                s(Scalar::None)
            }
            Expr::Contextual(_) => Ty::Dyn,
            Expr::Conditional(c) => {
                let ct = self.expr(c.condition());
                self.sub(&ct, &s(Scalar::Bool), c.condition().span());
                // `if type(x) == str { .. } else { .. }` narrows `x`: to the
                // tested type in the matching branch and to `Dyn` in the
                // other, so the test does not constrain `x` itself (B-16).
                let test = type_test(c.condition());
                let branch = |this: &mut Self, e: Expr, positive: bool| match &test {
                    Some((name, ty, eq)) => {
                        this.enter();
                        let t = if positive == *eq { ty.clone() } else { Ty::Dyn };
                        this.scopes.last_mut().expect("scope").insert(name.clone(), Scheme::mono(t));
                        let r = this.expr(e);
                        this.exit();
                        r
                    }
                    None => this.expr(e),
                };
                let a = branch(self, c.if_body(), true);
                let b = match c.else_body() {
                    Some(e) => branch(self, e, false),
                    None => s(Scalar::None),
                };
                self.join(&a, &b)
            }
            Expr::WhileLoop(w) => {
                let ct = self.expr(w.condition());
                self.sub(&ct, &s(Scalar::Bool), w.condition().span());
                let b = self.expr(w.body());
                self.join(&b, &s(Scalar::None))
            }
            Expr::ForLoop(f) => {
                let it = self.expr(f.iterable());
                let elem = match self.resolve(&it) {
                    Ty::List(x) => *x,
                    Ty::S(Scalar::Str) => s(Scalar::Str),
                    Ty::Rec(f, r) => {
                        let _ = (f, r);
                        list(Ty::Dyn)
                    }
                    Ty::S(Scalar::None) => Ty::Dyn,
                    Ty::S(_) | Ty::Content(_) | Ty::Fn(_) => {
                        let m = format!("cannot loop over {}", self.show(&it));
                        self.err(codes::E_TYPE, f.iterable().span(), m);
                        Ty::Dyn
                    }
                    _ => Ty::Dyn,
                };
                self.enter();
                self.bind_pattern(f.pattern(), elem);
                let b = self.expr(f.body());
                self.exit();
                self.join(&b, &s(Scalar::None))
            }
            Expr::ModuleImport(i) => {
                self.import(i);
                s(Scalar::None)
            }
            Expr::ModuleInclude(_) => blk(),
            Expr::LoopBreak(_) | Expr::LoopContinue(_) => s(Scalar::None),
            Expr::FuncReturn(r) => {
                let t = match r.body() {
                    Some(b) => self.expr(b),
                    None => Ty::Dyn,
                };
                if let Some(slot) = self.returns.last().cloned() {
                    let j = self.join(&slot, &t);
                    if let Some(l) = self.returns.last_mut() {
                        *l = j;
                    }
                }
                s(Scalar::None)
            }
            Expr::Raw(r) => {
                if r.block() {
                    blk()
                } else {
                    inl()
                }
            }
            Expr::Equation(eq) => {
                if eq.block() {
                    blk()
                } else {
                    inl()
                }
            }
            other => {
                let c = self.markup_exprs(&[other], false);
                Ty::Content(c)
            }
        }
    }

    /// A code sequence (joined).
    fn code(&mut self, exprs: &[Expr]) -> Ty {
        let mut acc = s(Scalar::None);
        for e in exprs.iter().copied() {
            let t = self.expr(e);
            if matches!(e, Expr::ShowRule(_) | Expr::SetRule(_)) {
                acc = Ty::Dyn;
                continue;
            }
            if matches!(e, Expr::FuncReturn(_) | Expr::LoopBreak(_) | Expr::LoopContinue(_)) {
                acc = Ty::Dyn;
                continue;
            }
            acc = self.seq_join(&acc, &t, e.span());
        }
        acc
    }

    fn args_only(&mut self, args: ast::Args) {
        for a in args.items() {
            match a {
                ast::Arg::Pos(e) => {
                    self.expr(e);
                }
                ast::Arg::Named(n) => {
                    self.expr(n.expr());
                }
                ast::Arg::Spread(sp) => {
                    self.expr(sp.expr());
                }
            }
        }
    }

    fn ident(&mut self, name: &str) -> Ty {
        if let Some(t) = self.lookup(name) {
            return t;
        }
        match name {
            "int" | "float" | "str" | "bool" | "array" | "dictionary" | "content" | "function" | "datetime"
            | "type" | "label" | "module" => s(Scalar::Type),
            _ => builtin_sig(name).unwrap_or(Ty::Dyn),
        }
    }

    fn binary(&mut self, b: ast::Binary) -> Ty {
        use ast::BinOp::*;
        let op = b.op();
        match op {
            Assign | AddAssign | SubAssign | MulAssign | DivAssign => {
                self.expr(b.rhs());
                if !matches!(b.lhs(), Expr::Ident(_)) {
                    self.expr(b.lhs());
                }
                return s(Scalar::None);
            }
            And | Or => {
                let l = self.expr(b.lhs());
                self.sub(&l, &s(Scalar::Bool), b.lhs().span());
                let r = self.expr(b.rhs());
                self.sub(&r, &s(Scalar::Bool), b.rhs().span());
                return s(Scalar::Bool);
            }
            _ => {}
        }
        let l = self.expr(b.lhs());
        let r = self.expr(b.rhs());
        let lr = self.resolve(&l);
        let rr = self.resolve(&r);
        let known = |t: &Ty| !matches!(t, Ty::Var(_) | Ty::Dyn | Ty::Union(_) | Ty::Rec(_, Some(_)));
        let fail = |this: &mut Self, verb: &str| -> Ty {
            let m = format!("cannot {verb} {} and {}", this.show(&lr), this.show(&rr));
            this.err(codes::E_TYPE, b.span(), m);
            Ty::Dyn
        };
        use Scalar::{Bool, Date, DateTime, Float, Int, Str};
        match op {
            Eq | Neq => s(Bool),
            In | NotIn => {
                if known(&rr) && !matches!(rr, Ty::S(Str) | Ty::List(_) | Ty::Rec(..)) {
                    let m = format!("cannot apply 'in' to {} and {}", self.show(&lr), self.show(&rr));
                    self.err(codes::E_TYPE, b.span(), m);
                }
                s(Bool)
            }
            Lt | Leq | Gt | Geq => {
                if known(&lr) && known(&rr) {
                    let ok = match (&lr, &rr) {
                        (Ty::S(p), Ty::S(q)) => {
                            let n = |x: &Scalar| matches!(x, Int | Float);
                            let d = |x: &Scalar| matches!(x, Date | DateTime);
                            (n(p) && n(q)) || (p == q && matches!(p, Str | Bool)) || (d(p) && d(q))
                        }
                        (Ty::List(_), Ty::List(_)) => true,
                        _ => false,
                    };
                    if !ok {
                        let m = format!("cannot compare {} and {}", self.show(&lr), self.show(&rr));
                        self.err(codes::E_TYPE, b.span(), m);
                    }
                }
                s(Bool)
            }
            Add => match (&lr, &rr) {
                (Ty::S(Scalar::None), _) => rr.clone(),
                (_, Ty::S(Scalar::None)) => lr.clone(),
                (Ty::S(Int), Ty::S(Int)) => s(Int),
                (Ty::S(Int | Float), Ty::S(Int | Float)) => s(Float),
                (Ty::S(Str), Ty::S(Str)) => s(Str),
                (Ty::Content(x), Ty::Content(y)) => Ty::Content(join_cat(*x, *y)),
                (Ty::Content(x), Ty::S(Str)) | (Ty::S(Str), Ty::Content(x)) => {
                    Ty::Content(join_cat(*x, Some(Category::Inline)))
                }
                (Ty::List(x), Ty::List(y)) => {
                    let j = self.join(x, y);
                    list(j)
                }
                (Ty::Rec(fa, None), Ty::Rec(fb, None)) => {
                    let mut f = fa.clone();
                    for (k, v) in fb {
                        f.insert(k.clone(), v.clone());
                    }
                    Ty::Rec(f, None)
                }
                _ if known(&lr) && known(&rr) => fail(self, "add"),
                _ => Ty::Dyn,
            },
            Sub => match (&lr, &rr) {
                (Ty::S(Int), Ty::S(Int)) => s(Int),
                (Ty::S(Int | Float), Ty::S(Int | Float)) => s(Float),
                _ if known(&lr) && known(&rr) => fail(self, "subtract"),
                _ => Ty::Dyn,
            },
            Mul => match (&lr, &rr) {
                (Ty::S(Int), Ty::S(Int)) => s(Int),
                (Ty::S(Int | Float), Ty::S(Int | Float)) => s(Float),
                (Ty::S(Str), Ty::S(Int)) | (Ty::S(Int), Ty::S(Str)) => s(Str),
                (Ty::List(x), Ty::S(Int)) | (Ty::S(Int), Ty::List(x)) => list((**x).clone()),
                (Ty::Content(x), Ty::S(Int)) | (Ty::S(Int), Ty::Content(x)) => Ty::Content(*x),
                _ if known(&lr) && known(&rr) => fail(self, "multiply"),
                _ => Ty::Dyn,
            },
            Div => match (&lr, &rr) {
                (Ty::S(Int | Float), Ty::S(Int | Float)) => s(Float),
                _ if known(&lr) && known(&rr) => fail(self, "divide"),
                _ => Ty::Dyn,
            },
            _ => Ty::Dyn,
        }
    }

    fn field_access(&mut self, fa: ast::FieldAccess) -> Ty {
        let field = fa.field().as_str();
        if let Expr::Ident(id) = fa.target()
            && self.lookup(id.as_str()).is_none()
            && (id.as_str() == "calc" || helia_core::naming::is_namespace(id.as_str()))
        {
            // `project` is the deprecated alias of `helia`.
            let m = if id.as_str() == "calc" { "calc" } else { "helia" };
            return match (m, field) {
                ("helia", "self") => entry_record_ty(),
                ("helia", "target") => s(Scalar::Str),
                ("helia", "date") => Ty::Dyn,
                (m, f) => builtin_sig(&format!("{m}.{f}")).unwrap_or(Ty::Dyn),
            };
        }
        let t = self.expr(fa.target());
        self.get_field(&t, field, fa.span())
    }

    fn get_field(&mut self, t: &Ty, field: &str, sp: TSpan) -> Ty {
        let r = self.resolve(t);
        match &r {
            Ty::Var(v) => {
                let ft = self.fresh();
                let rest = self.fresh_id();
                let mut f = BTreeMap::new();
                f.insert(Symbol::new(field), ft.clone());
                self.bind(*v, Ty::Rec(f, Some(rest)));
                ft
            }
            Ty::Rec(f, rest) => {
                let (f, rest) = self.flatten(f, *rest);
                if let Some(t) = f.get(field) {
                    return t.clone();
                }
                match rest {
                    Rest::Open(v) => {
                        let ft = self.fresh();
                        let rest2 = self.fresh_id();
                        let mut nf = BTreeMap::new();
                        nf.insert(Symbol::new(field), ft.clone());
                        self.bind(v, Ty::Rec(nf, Some(rest2)));
                        ft
                    }
                    Rest::Dyn => Ty::Dyn,
                    Rest::Closed => {
                        let m = format!("dictionary does not contain field `{field}` (it has {})", field_list(&f));
                        self.err(codes::E_TYPE, sp, m);
                        Ty::Dyn
                    }
                }
            }
            Ty::S(Scalar::Type) | Ty::Fn(_) | Ty::Content(_) | Ty::Dyn | Ty::Union(_) => Ty::Dyn,
            Ty::S(Scalar::Date | Scalar::DateTime) | Ty::S(_) | Ty::List(_) => {
                let m = format!("{} does not have field `{field}`", self.show(&r));
                self.err(codes::E_TYPE, sp, m);
                Ty::Dyn
            }
        }
    }

    /// Expected parameter types of closure-literal callbacks of a method.
    fn callback_expect(&mut self, recv: &Ty, name: &str) -> Vec<(Result<usize, &'static str>, Vec<Ty>)> {
        let Ty::List(elem) = self.resolve(recv) else { return vec![] };
        let e = (*elem).clone();
        match name {
            "map" | "filter" | "find" | "position" | "any" | "all" => vec![(Ok(0), vec![e])],
            "fold" => {
                let acc = self.fresh();
                vec![(Ok(1), vec![acc, e])]
            }
            "reduce" => {
                let acc = self.fresh();
                vec![(Ok(0), vec![acc, e])]
            }
            "sorted" => vec![(Err("key"), vec![e.clone()]), (Err("by"), vec![e.clone(), e])],
            "dedup" => vec![(Err("key"), vec![e])],
            _ => vec![],
        }
    }

    fn collect_args_expect(&mut self, args: ast::Args, expect: &[(Result<usize, &'static str>, Vec<Ty>)]) -> Vec<Arg> {
        if expect.is_empty() {
            return self.collect_args(args);
        }
        let mut out = Vec::new();
        let mut i = 0;
        for a in args.items() {
            match a {
                ast::Arg::Pos(e) => {
                    let exp = expect.iter().find(|(k, _)| *k == Ok(i)).map(|(_, t)| t.clone());
                    let t = match (e, exp) {
                        (Expr::Closure(c), Some(tys)) => self.closure_expect(c, None, &tys),
                        _ => self.expr(e),
                    };
                    out.push(Arg::Pos(t, e.span()));
                    i += 1;
                }
                ast::Arg::Named(n) => {
                    let exp = expect.iter().find(|(k, _)| *k == Err(n.name().as_str())).map(|(_, t)| t.clone());
                    let t = match (n.expr(), exp) {
                        (Expr::Closure(c), Some(tys)) => self.closure_expect(c, None, &tys),
                        (e, _) => self.expr(e),
                    };
                    out.push(Arg::Named(Symbol::new(n.name().as_str()), t, n.expr().span()));
                }
                ast::Arg::Spread(sp) => {
                    self.expr(sp.expr());
                    out.push(Arg::Spread);
                }
            }
        }
        out
    }

    fn collect_args(&mut self, args: ast::Args) -> Vec<Arg> {
        let mut out = Vec::new();
        for a in args.items() {
            match a {
                ast::Arg::Pos(e) => {
                    let t = self.expr(e);
                    out.push(Arg::Pos(t, e.span()));
                }
                ast::Arg::Named(n) => {
                    let t = self.expr(n.expr());
                    out.push(Arg::Named(Symbol::new(n.name().as_str()), t, n.expr().span()));
                }
                ast::Arg::Spread(sp) => {
                    let t = self.expr(sp.expr());
                    let _ = t;
                    out.push(Arg::Spread);
                }
            }
        }
        out
    }

    fn call(&mut self, c: ast::FuncCall) -> Ty {
        if let Expr::FieldAccess(fa) = c.callee() {
            // Module members are plain calls.
            let ns = |id: &str| id == "calc" || helia_core::naming::is_namespace(id);
            let is_module = matches!(fa.target(), Expr::Ident(id) if self.lookup(id.as_str()).is_none() && ns(id.as_str()))
                || matches!(fa.target(), Expr::FieldAccess(inner) if matches!(inner.target(), Expr::Ident(id) if helia_core::naming::is_namespace(id.as_str()) && self.lookup(id.as_str()).is_none()));
            if !is_module {
                let recv = self.expr(fa.target());
                let expect = self.callback_expect(&recv, fa.field().as_str());
                let args = self.collect_args_expect(c.args(), &expect);
                return self.method(&recv, fa.field().as_str(), args, c.span(), fa.target());
            }
            if let Expr::Ident(id) = fa.target() {
                let m = if id.as_str() == "calc" { "calc" } else { "helia" };
                let name = format!("{m}.{}", fa.field().as_str());
                return self.special_call(&name, c);
            }
            if let Expr::FieldAccess(inner) = fa.target() {
                let name = format!("helia.{}.{}", inner.field().as_str(), fa.field().as_str());
                return self.special_call(&name, c);
            }
        }
        if let Expr::Ident(id) = c.callee()
            && self.lookup(id.as_str()).is_none()
        {
            if id.as_str() == "export" {
                self.bind_export(c);
                return s(Scalar::None);
            }
            let name = id.as_str().to_string();
            return self.special_call(&name, c);
        }
        let f = self.expr(c.callee());
        let args = self.collect_args(c.args());
        self.apply(&f, args, c.span())
    }

    /// Calls to globals with special typing.
    fn special_call(&mut self, name: &str, c: ast::FuncCall) -> Ty {
        match name {
            "helia.query" => {
                let args: Vec<ast::Arg> = c.args().items().collect();
                let mut shape: Option<Ty> = None;
                for a in &args {
                    let (e, is_shape) = match a {
                        ast::Arg::Pos(e) => (*e, !std::ptr::eq(a, &args[0])),
                        ast::Arg::Named(n) => (n.expr(), n.name().as_str() == "shape"),
                        ast::Arg::Spread(sp) => (sp.expr(), false),
                    };
                    let t = self.expr(e);
                    if is_shape {
                        shape = Some(shape_ty(e).unwrap_or(Ty::Dyn));
                        let _ = t;
                    }
                }
                return list(shape.unwrap_or(Ty::Dyn));
            }
            "helia.extern" => {
                let args: Vec<ast::Arg> = c.args().items().collect();
                let mut arg_tys: Option<Vec<Ty>> = None;
                let mut ret = content();
                for a in &args {
                    if let ast::Arg::Named(n) = a {
                        match n.name().as_str() {
                            "args" => {
                                if let Expr::Dict(d) = n.expr() {
                                    let mut v = Vec::new();
                                    for it in d.items() {
                                        if let ast::DictItem::Named(nn) = it {
                                            let ty = match nn.expr() {
                                                Expr::Str(st) => {
                                                    ArgType::parse(st.get().as_str()).map(arg_ty).unwrap_or(Ty::Dyn)
                                                }
                                                _ => Ty::Dyn,
                                            };
                                            v.push(ty);
                                        }
                                    }
                                    arg_tys = Some(v);
                                }
                            }
                            "returns" => {
                                if let Expr::Str(st) = n.expr() {
                                    ret = ReturnType::parse(st.get().as_str()).map(ret_ty).unwrap_or(Ty::Dyn);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                self.args_only(c.args());
                let pos = arg_tys.unwrap_or_default();
                return Ty::Fn(Rc::new(FnTy {
                    req: pos.len(),
                    pos,
                    named: BTreeMap::new(),
                    sink: false,
                    named_open: true,
                    open: true,
                    ret,
                }));
            }
            "helia.meta" | "helia.kind" => {
                self.args_only(c.args());
                return if name == "helia.meta" { s(Scalar::None) } else { func(vec![content()], 1, content()) };
            }
            _ => {}
        }
        let f = match name.split_once('.') {
            Some(_) => builtin_sig(name).unwrap_or(Ty::Dyn),
            None => self.ident(name),
        };
        let args = self.collect_args(c.args());
        // Constructors and type-directed builtins.
        match name {
            "int" => return s(Scalar::Int),
            "float" => return s(Scalar::Float),
            "str" => return s(Scalar::Str),
            "label" => return s(Scalar::Label),
            "type" => return s(Scalar::Type),
            "array" => return list(Ty::Dyn),
            "datetime" => return s(Scalar::Date),
            "dictionary" => return Ty::Dyn,
            _ => {}
        }
        self.apply(&f, args, c.span())
    }

    /// Apply a function type to arguments.
    fn apply(&mut self, f: &Ty, args: Vec<Arg>, sp: TSpan) -> Ty {
        match self.resolve(f) {
            Ty::Fn(ft) => {
                let has_spread = args.iter().any(|a| matches!(a, Arg::Spread));
                let npos = args.iter().filter(|a| matches!(a, Arg::Pos(..))).count();
                if !ft.open && !has_spread {
                    if npos < ft.req {
                        self.err(
                            codes::E_ARITY,
                            sp,
                            format!(
                                "missing argument: expected {} positional argument(s), found {npos}",
                                arity_desc(&ft)
                            ),
                        );
                    } else if npos > ft.pos.len() && !ft.sink {
                        self.err(
                            codes::E_ARITY,
                            sp,
                            format!(
                                "unexpected argument: expected {} positional argument(s), found {npos}",
                                arity_desc(&ft)
                            ),
                        );
                    }
                    if !ft.sink && !ft.named_open {
                        for a in &args {
                            if let Arg::Named(n, _, _) = a
                                && !ft.named.contains_key(n)
                            {
                                self.err(codes::E_ARITY, sp, format!("unexpected argument: {n}"));
                            }
                        }
                    }
                }
                let mut i = 0;
                for a in &args {
                    match a {
                        Arg::Pos(t, asp) => {
                            if let Some(p) = ft.pos.get(i) {
                                self.sub(t, p, *asp);
                            }
                            i += 1;
                        }
                        Arg::Named(n, t, asp) => {
                            if let Some((p, _)) = ft.named.get(n) {
                                self.sub(t, p, *asp);
                            }
                        }
                        Arg::Spread => {}
                    }
                }
                ft.ret.clone()
            }
            Ty::Var(v) => {
                let ret = self.fresh();
                let mut pos = Vec::new();
                let mut named = BTreeMap::new();
                for a in args {
                    match a {
                        Arg::Pos(t, _) => pos.push(t),
                        Arg::Named(n, t, _) => {
                            named.insert(n, (t, true));
                        }
                        Arg::Spread => {}
                    }
                }
                let req = pos.len();
                self.bind(
                    v,
                    Ty::Fn(Rc::new(FnTy {
                        pos,
                        req,
                        named,
                        sink: false,
                        named_open: true,
                        open: true,
                        ret: ret.clone(),
                    })),
                );
                ret
            }
            Ty::Dyn | Ty::S(Scalar::Type) | Ty::Union(_) | Ty::Rec(_, Some(_)) => Ty::Dyn,
            other => {
                let m = format!("expected function, found {}", self.show(&other));
                self.err(codes::E_TYPE, sp, m);
                Ty::Dyn
            }
        }
    }

    // -------------------------------------------------------------- methods

    fn method(&mut self, recv: &Ty, name: &str, args: Vec<Arg>, sp: TSpan, target: Expr) -> Ty {
        let _ = target;
        let r = self.resolve(recv);
        use Scalar::{Auto, Bool, Date, DateTime, Float, Int, Label, Str};
        let pos: Vec<Ty> =
            args.iter().filter_map(|a| if let Arg::Pos(t, _) = a { Some(t.clone()) } else { None }).collect();
        let has_named = |n: &str| args.iter().any(|a| matches!(a, Arg::Named(k, _, _) if k.as_str() == n));
        match &r {
            Ty::S(Str) => match name {
                "len" => s(Int),
                "first" | "last" | "at" if has_named("default") => Ty::Dyn,
                "first" | "last" | "at" | "slice" | "replace" | "rev" | "trim" => s(Str),
                "clusters" | "codepoints" | "split" => list(s(Str)),
                "contains" | "starts-with" | "ends-with" => s(Bool),
                "find" => Ty::Union(vec![s(Str), s(Scalar::None)]),
                "position" => Ty::Union(vec![s(Int), s(Scalar::None)]),
                "match" => Ty::Dyn,
                "matches" => list(Ty::Dyn),
                _ => self.no_method(&r, name, sp),
            },
            Ty::List(elem) => {
                let elem = (**elem).clone();
                match name {
                    "len" => s(Int),
                    "first" | "last" | "at" if has_named("default") => Ty::Dyn,
                    "first" | "last" | "at" | "pop" => elem,
                    "slice" | "rev" | "sorted" | "dedup" => list(elem),
                    "contains" | "any" | "all" => {
                        if matches!(name, "any" | "all")
                            && let Some(f) = pos.first()
                        {
                            self.callback(f, vec![elem], s(Bool), sp);
                        }
                        s(Bool)
                    }
                    "find" => {
                        if let Some(f) = pos.first() {
                            self.callback(f, vec![elem.clone()], s(Bool), sp);
                        }
                        Ty::Union(vec![elem, s(Scalar::None)])
                    }
                    "position" => {
                        if let Some(f) = pos.first() {
                            self.callback(f, vec![elem], s(Bool), sp);
                        }
                        Ty::Union(vec![s(Int), s(Scalar::None)])
                    }
                    "filter" => {
                        if let Some(f) = pos.first() {
                            self.callback(f, vec![elem.clone()], s(Bool), sp);
                        }
                        list(elem)
                    }
                    "map" => {
                        let ret = self.fresh();
                        if let Some(f) = pos.first() {
                            self.callback(f, vec![elem], ret.clone(), sp);
                        }
                        list(ret)
                    }
                    "fold" => {
                        if let (Some(init), Some(f)) = (pos.first(), pos.get(1)) {
                            let acc = self.fresh();
                            self.callback(f, vec![acc.clone(), elem], acc.clone(), sp);
                            let _ = init;
                        }
                        Ty::Dyn
                    }
                    "reduce" => {
                        if let Some(f) = pos.first() {
                            let acc = self.fresh();
                            self.callback(f, vec![acc.clone(), elem], acc, sp);
                        }
                        Ty::Dyn
                    }
                    "enumerate" | "zip" | "flatten" | "intersperse" => list(Ty::Dyn),
                    "split" | "chunks" | "windows" => list(list(elem)),
                    "sum" | "product" | "join" | "to-dict" => Ty::Dyn,
                    "push" | "insert" => s(Scalar::None),
                    "remove" => Ty::Dyn,
                    _ => self.no_method(&r, name, sp),
                }
            }
            Ty::Rec(fields, rest) => {
                let (fields, rest) = self.flatten(fields, *rest);
                if let Some(ft) = fields.get(name) {
                    let ft = ft.clone();
                    return self.apply(&ft, args, sp);
                }
                match name {
                    "len" => s(Int),
                    "keys" => list(s(Str)),
                    "values" | "pairs" => list(Ty::Dyn),
                    "at" => Ty::Dyn,
                    "insert" => s(Scalar::None),
                    "remove" => Ty::Dyn,
                    _ if matches!(rest, Rest::Closed) => self.no_method(&r, name, sp),
                    _ => Ty::Dyn,
                }
            }
            Ty::Content(_) => match name {
                "func" | "fields" | "at" => Ty::Dyn,
                "has" => s(Bool),
                _ => Ty::Dyn,
            },
            Ty::S(Int) => match name {
                "signum" | "bit-not" | "bit-and" | "bit-or" | "bit-xor" | "bit-lshift" | "bit-rshift" => s(Int),
                _ => self.no_method(&r, name, sp),
            },
            Ty::S(Float) => match name {
                "is-nan" | "is-infinite" => s(Bool),
                "signum" => s(Float),
                _ => self.no_method(&r, name, sp),
            },
            Ty::S(Date | DateTime) => match name {
                "year" | "month" | "day" | "weekday" | "ordinal" => s(Int),
                "hour" | "minute" | "second" => Ty::Union(vec![s(Int), s(Scalar::None)]),
                "display" => s(Str),
                _ => self.no_method(&r, name, sp),
            },
            Ty::S(Bool | Scalar::None | Auto | Label) => self.no_method(&r, name, sp),
            Ty::Fn(f) => match name {
                "with" => {
                    let f = f.clone();
                    let npos = pos.len();
                    Ty::Fn(Rc::new(FnTy {
                        pos: f.pos.iter().skip(npos).cloned().collect(),
                        req: f.req.saturating_sub(npos),
                        named: f.named.iter().map(|(k, (t, _))| (k.clone(), (t.clone(), true))).collect(),
                        sink: f.sink,
                        named_open: f.named_open,
                        open: f.open,
                        ret: f.ret.clone(),
                    }))
                }
                _ => Ty::Dyn,
            },
            _ => Ty::Dyn,
        }
    }

    fn no_method(&mut self, r: &Ty, name: &str, sp: TSpan) -> Ty {
        let m = format!("{} does not have a method `{name}`", self.show(r));
        self.err(codes::E_TYPE, sp, m);
        Ty::Dyn
    }

    /// Check a callback argument against an expected signature.
    fn callback(&mut self, f: &Ty, params: Vec<Ty>, ret: Ty, sp: TSpan) {
        let n = params.len();
        let expected = Ty::Fn(Rc::new(FnTy {
            req: n,
            pos: params,
            named: BTreeMap::new(),
            sink: false,
            named_open: true,
            open: false,
            ret,
        }));
        let r = self.resolve(f);
        if let Ty::Fn(_) | Ty::Var(_) = r {
            self.sub(&r, &expected, sp);
        }
    }

    // -------------------------------------------------------------- let / closures

    fn let_binding(&mut self, l: ast::LetBinding) {
        match l.kind() {
            ast::LetBindingKind::Closure(name) => {
                let Some(Expr::Closure(c)) = l.init() else { return };
                self.level += 1;
                let t = self.closure(c, Some(name.as_str()));
                self.level -= 1;
                let sch = self.generalize(t);
                self.define(name.as_str(), sch);
            }
            ast::LetBindingKind::Normal(p) => {
                let t = match l.init() {
                    Some(e) => {
                        self.level += 1;
                        let t = self.expr(e);
                        self.level -= 1;
                        t
                    }
                    None => s(Scalar::None),
                };
                if let ast::Pattern::Normal(Expr::Ident(id)) = p {
                    let is_fn = matches!(l.init(), Some(Expr::Closure(_)));
                    let sch = if is_fn { self.generalize(t) } else { self.monomorphize(t) };
                    self.define(id.as_str(), sch);
                } else {
                    let t = self.monomorphize(t).ty;
                    self.bind_pattern(p, t);
                }
            }
        }
    }

    /// A non-generalized binding: lower the levels of its variables.
    fn monomorphize(&mut self, t: Ty) -> Scheme {
        let lvl = self.level;
        self.adjust_levels(&t, lvl, 0);
        Scheme::mono(t)
    }

    fn bind_pattern(&mut self, p: ast::Pattern, t: Ty) {
        match p {
            ast::Pattern::Normal(Expr::Ident(id)) => self.define(id.as_str(), Scheme::mono(t)),
            ast::Pattern::Normal(_) | ast::Pattern::Placeholder(_) => {}
            ast::Pattern::Parenthesized(par) => self.bind_pattern(par.pattern(), t),
            ast::Pattern::Destructuring(d) => {
                let r = self.resolve(&t);
                for it in d.items() {
                    match it {
                        ast::DestructuringItem::Pattern(pp) => {
                            let et = match (&r, pp) {
                                (Ty::List(x), _) => (**x).clone(),
                                (Ty::Rec(f, rest), ast::Pattern::Normal(Expr::Ident(id))) => {
                                    let (f, _) = self.flatten(f, *rest);
                                    f.get(id.as_str()).cloned().unwrap_or(Ty::Dyn)
                                }
                                _ => Ty::Dyn,
                            };
                            self.bind_pattern(pp, et);
                        }
                        ast::DestructuringItem::Named(n) => {
                            let et = match &r {
                                Ty::Rec(f, rest) => {
                                    let (f, _) = self.flatten(f, *rest);
                                    f.get(n.name().as_str()).cloned().unwrap_or(Ty::Dyn)
                                }
                                _ => Ty::Dyn,
                            };
                            self.bind_pattern(n.pattern(), et);
                        }
                        ast::DestructuringItem::Spread(sp) => {
                            if let Some(id) = sp.sink_ident() {
                                let et = match &r {
                                    Ty::List(x) => list((**x).clone()),
                                    _ => Ty::Dyn,
                                };
                                self.define(id.as_str(), Scheme::mono(et));
                            }
                        }
                    }
                }
            }
        }
    }

    fn closure(&mut self, c: ast::Closure, name: Option<&str>) -> Ty {
        self.closure_expect(c, name, &[])
    }

    /// Infer a closure, pre-typing its first positional parameters
    /// (bidirectional inference for callbacks).
    fn closure_expect(&mut self, c: ast::Closure, name: Option<&str>, expect: &[Ty]) -> Ty {
        let self_ty = self.fresh();
        self.enter();
        if let Some(n) = name
            && let Some(s) = self.scopes.last_mut()
        {
            s.insert(n.to_string(), Scheme::mono(self_ty.clone()));
        }
        let mut pos = Vec::new();
        let mut req = 0;
        let mut named = BTreeMap::new();
        let mut sink = false;
        for p in c.params().children() {
            match p {
                ast::Param::Pos(pat) => {
                    let dynamic =
                        matches!(pat, ast::Pattern::Normal(Expr::Ident(id)) if self.mutated.contains(id.as_str()));
                    let t = match expect.get(pos.len()) {
                        _ if dynamic => Ty::Dyn,
                        Some(t) => t.clone(),
                        None => self.fresh(),
                    };
                    self.bind_pattern(pat, t.clone());
                    pos.push(t);
                    req += 1;
                }
                ast::Param::Named(n) => {
                    let d = self.expr(n.expr());
                    let t = self.fresh();
                    self.sub(&d, &t, n.expr().span());
                    // Keep defaults permissive: `none` defaults widen.
                    let t = match self.resolve(&d) {
                        Ty::S(Scalar::None) | Ty::S(Scalar::Auto) => Ty::Dyn,
                        _ if self.mutated.contains(n.name().as_str()) => Ty::Dyn,
                        _ => t,
                    };
                    self.define(n.name().as_str(), Scheme::mono(t.clone()));
                    named.insert(Symbol::new(n.name().as_str()), (t, true));
                }
                ast::Param::Spread(sp) => {
                    sink = true;
                    if let Some(id) = sp.sink_ident() {
                        self.define(id.as_str(), Scheme::mono(Ty::Dyn));
                    }
                }
            }
        }
        self.returns.push(s(Scalar::None));
        let body = self.expr(c.body());
        let rets = self.returns.pop().unwrap_or(s(Scalar::None));
        let ret = match self.resolve(&rets) {
            Ty::S(Scalar::None) => body,
            _ => Ty::Dyn,
        };
        self.exit();
        let ft = Ty::Fn(Rc::new(FnTy { pos, req, named, sink, named_open: false, open: false, ret }));
        self.sub(&ft, &self_ty, c.span());
        ft
    }

    // -------------------------------------------------------------- imports

    /// `#export("id", ..names)` binds like an import.
    fn bind_export(&mut self, c: ast::FuncCall) {
        let Some((src, names)) = crate::namespace::export_call(c) else { return };
        let id = EntryId::new(src.as_str());
        let names = if names.is_empty() {
            self.host.exports(&id).map(|ns| ns.into_iter().collect()).unwrap_or_default()
        } else {
            names.iter().map(|n| Symbol::new(n.as_str())).collect::<Vec<_>>()
        };
        for n in names {
            let t = match self.host.resolve_import(&id, &n) {
                Ok(v) => self.value_ty(&v, 0),
                Err(_) => Ty::Dyn,
            };
            let sch = self.generalize_foreign(t);
            self.define(n.as_str(), sch);
        }
    }

    fn import(&mut self, i: ast::ModuleImport) {
        let Expr::Str(src) = i.source() else { return };
        let id = EntryId::new(src.get().as_str());
        match i.imports() {
            Some(ast::Imports::Items(items)) => {
                for item in items.iter() {
                    let orig = Symbol::new(item.original_name().as_str());
                    let t = match self.host.resolve_import(&id, &orig) {
                        Ok(v) => self.value_ty(&v, 0),
                        Err(_) => Ty::Dyn,
                    };
                    let sch = self.generalize_foreign(t);
                    self.define(item.bound_name().as_str(), sch);
                }
            }
            Some(ast::Imports::Wildcard) => {
                if let Ok(names) = self.host.exports(&id) {
                    for n in names {
                        let t = match self.host.resolve_import(&id, &n) {
                            Ok(v) => self.value_ty(&v, 0),
                            Err(_) => Ty::Dyn,
                        };
                        let sch = self.generalize_foreign(t);
                        self.define(n.as_str(), sch);
                    }
                }
            }
            None => {
                let name = match i.new_name() {
                    Some(n) => n.as_str().to_string(),
                    None => match i.bare_name() {
                        Ok(n) => n.to_string(),
                        Err(_) => return,
                    },
                };
                self.define(&name, Scheme::mono(Ty::Dyn));
            }
        }
    }

    fn generalize_foreign(&mut self, t: Ty) -> Scheme {
        // Foreign types are closed terms: every variable is generic.
        let mut vars = Vec::new();
        self.all_vars(&t, &mut vars, 0);
        vars.sort();
        vars.dedup();
        Scheme { generic: vars, ty: t }
    }

    fn all_vars(&self, t: &Ty, out: &mut Vec<u32>, depth: u32) {
        if depth > 200 {
            return;
        }
        match self.resolve(t) {
            Ty::Var(w) => out.push(w),
            Ty::List(x) => self.all_vars(&x, out, depth + 1),
            Ty::Rec(f, r) => {
                for x in f.values() {
                    self.all_vars(x, out, depth + 1);
                }
                if let Some(r) = r {
                    self.all_vars(&Ty::Var(r), out, depth + 1);
                }
            }
            Ty::Fn(f) => {
                for x in &f.pos {
                    self.all_vars(x, out, depth + 1);
                }
                for (x, _) in f.named.values() {
                    self.all_vars(x, out, depth + 1);
                }
                self.all_vars(&f.ret, out, depth + 1);
            }
            Ty::Union(xs) => {
                for x in &xs {
                    self.all_vars(x, out, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// The type of a runtime value (imports, captured environments).
    fn value_ty(&mut self, v: &Value, depth: u32) -> Ty {
        if depth > 32 {
            return Ty::Dyn;
        }
        match v {
            Value::None => s(Scalar::None),
            Value::Auto => s(Scalar::Auto),
            Value::Bool(_) => s(Scalar::Bool),
            Value::Int(_) => s(Scalar::Int),
            Value::Float(_) => s(Scalar::Float),
            Value::Str(_) => s(Scalar::Str),
            Value::Date(_) => s(Scalar::Date),
            Value::DateTime(_) => s(Scalar::DateTime),
            Value::Label(_) => s(Scalar::Label),
            Value::Type(_) => s(Scalar::Type),
            Value::Content(c) => Ty::Content(Some(c.category())).pipe(|t| match &**c {
                Content::Block(b) if b.is_empty() => Ty::Content(None),
                _ => t,
            }),
            Value::Array(a) => {
                let mut elem: Option<Ty> = None;
                for x in a.iter().take(64) {
                    let t = self.value_ty(x, depth + 1);
                    elem = Some(match elem {
                        None => t,
                        Some(p) => self.join(&p, &t),
                    });
                }
                list(elem.unwrap_or(Ty::Dyn))
            }
            Value::Dict(d) => {
                Ty::Rec(d.iter().map(|(k, x)| (Symbol::new(&**k), self.value_ty(x, depth + 1))).collect(), None)
            }
            Value::Record(r) if crate::value::is_args(v) => {
                let _ = r;
                Ty::Dyn
            }
            Value::Record(r) => {
                Ty::Rec(r.iter().map(|(k, x)| (k.clone(), self.value_ty(x, depth + 1))).collect(), None)
            }
            Value::Module(m) => {
                Ty::Rec(m.members.iter().map(|(k, x)| (k.clone(), self.value_ty(x, depth + 1))).collect(), None)
            }
            Value::Func(f) => match &f.repr {
                FuncRepr::Builtin(n) => builtin_sig(n.as_str()).unwrap_or(Ty::Dyn),
                FuncRepr::Kind(_) => func(vec![content()], 1, content()),
                FuncRepr::Extern(spec) => extern_ty(spec),
                FuncRepr::With { func: inner, .. } => match &inner.repr {
                    FuncRepr::Extern(spec) => extern_ty(spec),
                    _ => Ty::Dyn,
                },
                FuncRepr::Bound { .. } => Ty::Dyn,
                FuncRepr::Closure(c) => self.foreign_closure(c, depth),
            },
        }
    }

    /// Infer the type of a closure defined elsewhere, from its syntax and
    /// captured environment. Diagnostics inside it are suppressed.
    fn foreign_closure(&mut self, c: &helia_core::Closure, depth: u32) -> Ty {
        let key = c.node.span().into_raw().get() ^ (c.source_hash.as_bytes()[0] as u64) << 56;
        if let Some(t) = self.foreign_cache.get(&key) {
            return t.clone();
        }
        let Some(node) = c.node.cast::<ast::Closure>() else { return Ty::Dyn };
        self.foreign_cache.insert(key, Ty::Dyn);
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
        let saved_mut = std::mem::take(&mut self.mutated);
        collect_mutated(&c.node, &mut self.mutated);
        self.quiet += 1;
        self.enter();
        for (k, v) in c.env.iter() {
            let t = self.value_ty(v, depth + 1);
            let sch = self.generalize_foreign(t);
            if let Some(sc) = self.scopes.last_mut() {
                sc.insert(k.to_string(), sch);
            }
        }
        self.level += 1;
        let t = self.closure(node, c.name.as_ref().map(|n| n.as_str()));
        self.level -= 1;
        self.exit();
        self.quiet -= 1;
        self.scopes = saved_scopes;
        self.mutated = saved_mut;
        self.foreign_cache.insert(key, t.clone());
        t
    }

    // -------------------------------------------------------------- export

    fn export(&mut self, sch: &Scheme) -> Type {
        let mut names = HashMap::new();
        self.to_core(&sch.ty, &mut names, 0)
    }

    fn to_core(&self, t: &Ty, names: &mut HashMap<u32, u32>, depth: u32) -> Type {
        if depth > 64 {
            return Type::Dynamic;
        }
        let name = |v: u32, names: &mut HashMap<u32, u32>| {
            let n = names.len() as u32;
            TyVar(*names.entry(v).or_insert(n))
        };
        match self.resolve(t) {
            Ty::Var(v) => Type::Var(name(v, names)),
            Ty::Dyn => Type::Dynamic,
            Ty::S(x) => Type::Scalar(x),
            Ty::Content(c) => Type::Content(c),
            Ty::List(x) => Type::List(Box::new(self.to_core(&x, names, depth + 1))),
            Ty::Rec(f, r) => {
                let (f, rest) = self.flatten(&f, r);
                let _ = r;
                let fields = f.iter().map(|(k, v)| (k.clone(), self.to_core(v, names, depth + 1))).collect();
                let rest = match rest {
                    Rest::Closed => None,
                    Rest::Open(w) => Some(name(w, names)),
                    Rest::Dyn => Some(TyVar(u32::MAX)),
                };
                Type::Record(Row { fields, rest })
            }
            Ty::Fn(f) => {
                let mut ps = Vec::new();
                for (i, p) in f.pos.iter().enumerate() {
                    let t = self.to_core(p, names, depth + 1);
                    ps.push(if i < f.req {
                        Param::Pos(t)
                    } else {
                        Param::Named(Symbol::new(format!("_{i}")), t, true)
                    });
                }
                for (k, (t, d)) in &f.named {
                    ps.push(Param::Named(k.clone(), self.to_core(t, names, depth + 1), *d));
                }
                if f.sink {
                    ps.push(Param::Sink(Type::Dynamic));
                }
                Type::Func(ps, Box::new(self.to_core(&f.ret, names, depth + 1)))
            }
            Ty::Union(xs) => Type::Union(xs.iter().map(|x| self.to_core(x, names, depth + 1)).collect()),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Rest {
    Closed,
    Open(u32),
    Dyn,
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

fn scalar_ok(p: Scalar, q: Scalar) -> bool {
    use Scalar::{Date, DateTime, EntryRef, Float, Int, Str};
    p == q || matches!((p, q), (Int, Float) | (Date, DateTime) | (DateTime, Date) | (EntryRef, Str) | (Str, EntryRef))
}

fn join_cat(a: Option<Category>, b: Option<Category>) -> Option<Category> {
    match (a, b) {
        (Some(Category::Block), _) | (_, Some(Category::Block)) => Some(Category::Block),
        (Some(Category::Inline), Some(Category::Inline)) => Some(Category::Inline),
        _ => None,
    }
}

fn arity_desc(f: &FnTy) -> String {
    if f.sink {
        format!("at least {}", f.req)
    } else if f.req == f.pos.len() {
        f.req.to_string()
    } else {
        format!("{} to {}", f.req, f.pos.len())
    }
}

fn field_list(f: &BTreeMap<Symbol, Ty>) -> String {
    if f.is_empty() {
        return "no fields".into();
    }
    f.keys().map(|k| k.to_string()).collect::<Vec<_>>().join(", ")
}

fn arg_ty(a: ArgType) -> Ty {
    match a {
        ArgType::String => s(Scalar::Str),
        ArgType::Content => content(),
        ArgType::Int => s(Scalar::Int),
        ArgType::Float | ArgType::Number => num(),
        ArgType::Bool => s(Scalar::Bool),
        ArgType::Json | ArgType::Capture | ArgType::Asset | ArgType::Any => Ty::Dyn,
    }
}

fn ret_ty(r: ReturnType) -> Ty {
    match r {
        ReturnType::Text => s(Scalar::Str),
        ReturnType::Json => Ty::Dyn,
        _ => content(),
    }
}

fn extern_ty(spec: &helia_core::ExternSpec) -> Ty {
    Ty::Fn(Rc::new(FnTy {
        pos: spec.args.iter().map(|(_, t)| arg_ty(*t)).collect(),
        req: spec.args.len(),
        named: spec.args.iter().map(|(n, t)| (n.clone(), (arg_ty(*t), true))).collect(),
        sink: false,
        named_open: false,
        open: true,
        ret: ret_ty(spec.returns),
    }))
}

fn entry_record_ty() -> Ty {
    let mut f = BTreeMap::new();
    f.insert(Symbol::new("id"), s(Scalar::Str));
    f.insert(Symbol::new("kind"), s(Scalar::Str));
    f.insert(Symbol::new("title"), Ty::Dyn);
    f.insert(Symbol::new("meta"), Ty::Dyn);
    f.insert(Symbol::new("byline"), Ty::Dyn);
    f.insert(Symbol::new("path"), Ty::Dyn);
    f.insert(Symbol::new("toc"), Ty::Dyn);
    f.insert(Symbol::new("definitions"), Ty::Dyn);
    Ty::Rec(f, None)
}

/// The static type of a `helia.query` shape literal.
fn shape_ty(e: Expr) -> Option<Ty> {
    let Expr::Dict(d) = e else { return None };
    let mut f = BTreeMap::new();
    for it in d.items() {
        let ast::DictItem::Named(n) = it else { return None };
        let Expr::Str(st) = n.expr() else { return None };
        let t = match st.get().as_str() {
            "entry-ref" | "entry" | "string" | "str" => s(Scalar::Str),
            "number" | "int" | "float" => num(),
            "date" => Ty::Union(vec![s(Scalar::Date), s(Scalar::DateTime)]),
            "content" => content(),
            _ => Ty::Dyn,
        };
        f.insert(Symbol::new(n.name().as_str()), t);
    }
    Some(Ty::Rec(f, None))
}

/// Signatures of builtins by fully qualified name.
fn builtin_sig(name: &str) -> Option<Ty> {
    use Scalar::{Bool, Date, Float, Int, Str};
    let any = Ty::Dyn;
    Some(match name {
        "repr" => func(vec![any], 1, s(Str)),
        "range" => func(vec![s(Int), s(Int)], 1, list(s(Int))),
        "panic" => func_sink(vec![], 0, Ty::Dyn),
        "assert" => func(vec![s(Bool)], 1, s(Scalar::None)),
        "assert.eq" | "assert.ne" => func(vec![any.clone(), any], 2, s(Scalar::None)),
        "emph" | "strong" | "smallcaps" | "underline" | "strike" | "sub" | "super" | "highlight" | "overline" => {
            func(vec![inl()], 1, inl())
        }
        "heading" => func(vec![inl()], 1, blk()),
        "list" | "enum" | "terms" | "table" => func_sink(vec![], 0, blk()),
        "list.item" | "table.cell" => func(vec![content()], 1, content()),
        "enum.item" => func(vec![s(Int), content()], 2, blk()),
        "terms.item" => func(vec![inl(), content()], 2, list(Ty::Dyn)),
        "table.header" | "table.footer" => func_sink(vec![], 0, Ty::Dyn),
        "quote" => func(vec![content()], 1, content()),
        "raw" => func(vec![s(Str)], 1, content()),
        "figure" => func(vec![content()], 1, blk()),
        "image" => func(vec![s(Str)], 1, content()),
        "link" => func(vec![any, inl()], 1, inl()),
        "ref" | "cite" => func(vec![any], 1, inl()),
        "footnote" => func(vec![content()], 1, inl()),
        "linebreak" => func(vec![], 0, inl()),
        "parbreak" => func(vec![], 0, blk()),
        "text" => func_sink(vec![], 0, content()),
        "lower" | "upper" => func(vec![any], 1, Ty::Dyn),
        "json" | "yaml" | "toml" | "json.decode" | "yaml.decode" | "toml.decode" => func(vec![any], 1, Ty::Dyn),
        "json.encode" | "yaml.encode" | "toml.encode" => func(vec![any], 1, s(Str)),
        "regex" => func(vec![s(Str)], 1, Ty::Dyn),
        "str.from-unicode" => func(vec![s(Int)], 1, s(Str)),
        "str.to-unicode" => func(vec![s(Str)], 1, s(Int)),
        "calc.abs" | "calc.round" => func(vec![num()], 1, Ty::Dyn),
        "calc.pow" => func(vec![num(), num()], 2, Ty::Dyn),
        "calc.exp" | "calc.sqrt" | "calc.sin" | "calc.cos" | "calc.tan" | "calc.asin" | "calc.acos" | "calc.atan"
        | "calc.sinh" | "calc.cosh" | "calc.tanh" | "calc.ln" | "calc.log" => func(vec![num()], 1, s(Float)),
        "calc.root" => func(vec![num(), s(Int)], 2, s(Float)),
        "calc.atan2" => func(vec![num(), num()], 2, s(Float)),
        "calc.fact" => func(vec![s(Int)], 1, s(Int)),
        "calc.perm" | "calc.binom" | "calc.gcd" | "calc.lcm" => func(vec![s(Int), s(Int)], 2, s(Int)),
        "calc.floor" | "calc.ceil" | "calc.trunc" => func(vec![num()], 1, s(Int)),
        "calc.fract" => func(vec![num()], 1, Ty::Dyn),
        "calc.clamp" => func(vec![num(), num(), num()], 3, Ty::Dyn),
        "calc.min" | "calc.max" => func_sink(vec![], 0, Ty::Dyn),
        "calc.even" | "calc.odd" => func(vec![s(Int)], 1, s(Bool)),
        "calc.rem" | "calc.div-euclid" | "calc.rem-euclid" => func(vec![num(), num()], 2, Ty::Dyn),
        "calc.quo" => func(vec![num(), num()], 2, s(Int)),
        "calc.norm" => func_sink(vec![], 0, s(Float)),
        "helia.link" => func(vec![any, inl()], 1, inl()), // str or label (B-02)
        "helia.transclude" => func(vec![s(Str)], 1, blk()),
        "helia.backlinks" => func(vec![s(Str)], 0, list(s(Str))),
        // An entry record, or `none` when there is no such entry.
        "helia.entry" => func(vec![s(Str)], 1, Ty::Dyn),
        "helia.capture" => func(vec![s(Str), s(Str)], 2, capture_ty()),
        "helia.widget" => func(vec![s(Str), Ty::Dyn, content()], 1, content()),
        "helia.asset" => func(vec![s(Str)], 1, asset_ty()),
        "helia.withheld" => func(vec![Ty::Dyn], 1, s(Bool)),
        "helia.embed-pdf" => func(vec![Ty::Dyn], 1, blk()),
        "helia.html" => func(vec![s(Str), Ty::Dyn, content()], 1, content()),
        "helia.cite" => func(vec![Ty::Dyn], 1, inl()),
        // Block content, or `none` when there is nothing to list.
        "helia.references" => func(vec![], 0, Ty::Dyn),
        // A dictionary, or `none` when the host gives no citation data.
        "helia.cite-data" => func(vec![Ty::Dyn, Ty::Dyn], 1, Ty::Dyn),
        "helia.group" => func(vec![s(Str), content()], 1, blk()),
        "helia.span" => func(vec![s(Str), inl()], 1, inl()),
        "helia.date.today" => func(vec![], 0, s(Date)),
        _ => return None,
    })
}

fn capture_ty() -> Ty {
    let mut f = BTreeMap::new();
    for k in ["path", "source", "hash", "text"] {
        f.insert(Symbol::new(k), s(Scalar::Str));
    }
    for k in ["rev", "commit", "url", "lang", "stale"] {
        f.insert(Symbol::new(k), Ty::Dyn);
    }
    f.insert(Symbol::new("start-line"), s(Scalar::Int));
    f.insert(
        Symbol::new("code"),
        Ty::Fn(Rc::new(FnTy {
            pos: vec![],
            req: 0,
            named: BTreeMap::new(),
            sink: false,
            named_open: true,
            open: false,
            ret: blk(),
        })),
    );
    Ty::Rec(f, None)
}

fn asset_ty() -> Ty {
    let mut f = BTreeMap::new();
    for k in ["name", "url", "hash", "mime"] {
        f.insert(Symbol::new(k), s(Scalar::Str));
    }
    f.insert(Symbol::new("size"), s(Scalar::Int));
    Ty::Rec(f, None)
}
