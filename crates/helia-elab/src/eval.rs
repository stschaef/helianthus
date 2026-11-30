//! The tree-walking evaluator over typst's typed AST.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ecow::EcoString;
use helia_core::{
    Args, Closure, Diagnostic, Dict, EntryId, Func, FuncRepr, Hash, Host, Pass, Span, Symbol, Value, codes,
};
use indexmap::IndexMap;
use typst_syntax::ast::{self, AstNode, Expr};
use typst_syntax::{Span as TSpan, SyntaxKind, SyntaxNode};

use crate::ops;
use crate::source::Parsed;
use crate::state::EntryState;

/// Non-local exits and errors.
#[derive(Debug)]
pub enum Ctrl {
    /// A reported-once error (diagnostic not yet recorded).
    Error(Box<Diagnostic>),
    /// An error that was already reported (poisoned names, step limit).
    Silent,
}

pub type R<T> = Result<T, Ctrl>;

/// Loop and function control flow.
#[derive(Debug, Clone)]
pub enum Flow {
    Break(TSpan),
    Continue(TSpan),
    Return(Option<Value>, TSpan),
}

/// A variable slot.
#[derive(Clone)]
pub enum Slot {
    Val(Value),
    /// A lazily-resolved import: resolved on first use, which also records
    /// the definition-granularity dependency.
    Import(ImportSlot),
    /// The binding failed; uses fail silently.
    Poison,
}

#[derive(Clone)]
pub struct ImportSlot {
    pub entry: EntryId,
    pub name: Symbol,
    pub value: Option<Value>,
    pub used: bool,
    pub span: TSpan,
    /// Named (explicit) import, as opposed to a glob import.
    pub explicit: bool,
    /// Bound by `#export`: also exported from this entry.
    pub export: bool,
}

#[derive(Default)]
pub struct Frame {
    pub vars: Vec<(EcoString, Slot)>,
    /// Captured environment of a closure: read-only.
    pub readonly: bool,
}

#[derive(Default)]
pub struct Scopes {
    pub frames: Vec<Frame>,
}

impl Scopes {
    pub fn new() -> Self {
        Scopes { frames: vec![Frame::default()] }
    }

    pub fn enter(&mut self) {
        self.frames.push(Frame::default());
    }

    pub fn exit(&mut self) {
        if self.frames.len() > 1 {
            self.frames.pop();
        }
    }

    pub fn define_slot(&mut self, name: EcoString, slot: Slot) {
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        let Some(f) = self.frames.last_mut() else { return };
        if let Some(e) = f.vars.iter_mut().rev().find(|(n, _)| *n == name) {
            e.1 = slot;
        } else {
            f.vars.push((name, slot));
        }
    }

    pub fn define(&mut self, name: impl Into<EcoString>, v: Value) {
        self.define_slot(name.into(), Slot::Val(v));
    }

    pub fn find_mut(&mut self, name: &str) -> Option<(&mut Slot, bool)> {
        for f in self.frames.iter_mut().rev() {
            let ro = f.readonly;
            if let Some((_, s)) = f.vars.iter_mut().rev().find(|(n, _)| n == name) {
                return Some((s, ro));
            }
        }
        None
    }

    pub fn contains(&self, name: &str) -> bool {
        self.frames.iter().any(|f| f.vars.iter().any(|(n, _)| n == name))
    }
}

/// Where the currently executing code comes from (for closures it creates).
#[derive(Clone)]
pub struct Origin {
    pub entry: EntryId,
    pub hash: Hash,
}

/// The virtual machine: evaluation state for one entry.
pub struct Vm<'a> {
    pub host: &'a dyn Host,
    pub pass: Pass,
    pub parsed: Arc<Parsed>,
    pub scopes: Scopes,
    pub diags: Vec<Diagnostic>,
    pub steps: u64,
    pub step_limit: u64,
    pub step_exhausted: bool,
    /// Innermost enclosing loop or call, where step-limit errors are reported.
    pub budget_spans: Vec<TSpan>,
    pub call_depth: u32,
    pub flow: Option<Flow>,
    /// Call-site span in this entry while foreign code executes.
    pub fallback: Option<Span>,
    pub origin: Origin,
    pub st: EntryState,
    captures_cache: HashMap<u64, Arc<[EcoString]>>,
    /// Disable the `helia` namespace (pure evaluation for `eval_repr`).
    pub pure: bool,
}

/// Default step budget per entry.
pub const DEFAULT_STEP_LIMIT: u64 = 3_000_000;
const MAX_CALL_DEPTH: u32 = 200;

/// Evaluated call arguments with a consuming cursor.
pub struct ArgList {
    pub pos: Vec<Value>,
    pub idx: usize,
    pub named: IndexMap<Symbol, Value>,
    pub span: TSpan,
}

impl ArgList {
    pub fn new(args: Args, span: TSpan) -> Self {
        ArgList { pos: args.pos, idx: 0, named: args.named, span }
    }

    pub fn eat(&mut self) -> Option<Value> {
        if self.idx < self.pos.len() {
            let v = std::mem::replace(&mut self.pos[self.idx], Value::None);
            self.idx += 1;
            Some(v)
        } else {
            None
        }
    }

    pub fn remaining(&self) -> usize {
        self.pos.len().saturating_sub(self.idx)
    }

    pub fn expect(&mut self, vm: &Vm, what: &str) -> R<Value> {
        match self.eat() {
            Some(v) => Ok(v),
            None => Err(vm.error(codes::E_ARITY, self.span, format!("missing argument: {what}"))),
        }
    }

    pub fn named(&mut self, name: &str) -> Option<Value> {
        self.named.shift_remove(name)
    }

    pub fn rest(&mut self) -> Vec<Value> {
        let v: Vec<Value> = self.pos.drain(self.idx.min(self.pos.len())..).collect();
        self.idx = self.pos.len();
        v
    }

    pub fn take_named(&mut self) -> IndexMap<Symbol, Value> {
        std::mem::take(&mut self.named)
    }

    pub fn finish(self, vm: &Vm) -> R<()> {
        if self.idx < self.pos.len() {
            return Err(vm.error(codes::E_ARITY, self.span, "unexpected argument"));
        }
        if let Some((k, _)) = self.named.first() {
            return Err(vm.error(codes::E_ARITY, self.span, format!("unexpected argument: {k}")));
        }
        Ok(())
    }
}

impl<'a> Vm<'a> {
    pub fn new(host: &'a dyn Host, pass: Pass, parsed: Arc<Parsed>) -> Self {
        let origin = Origin { entry: parsed.id.clone(), hash: parsed.hash };
        Vm {
            host,
            pass,
            st: EntryState::new(parsed.id.clone()),
            parsed,
            scopes: Scopes::new(),
            diags: Vec::new(),
            steps: 0,
            step_limit: DEFAULT_STEP_LIMIT,
            step_exhausted: false,
            budget_spans: Vec::new(),
            call_depth: 0,
            flow: None,
            fallback: None,
            origin,
            captures_cache: HashMap::new(),
            pure: false,
        }
    }

    // -------------------------------------------------------------- errors

    pub fn span(&self, s: TSpan) -> Span {
        self.parsed.span(s, &self.fallback)
    }

    pub fn error(&self, code: &'static str, span: TSpan, msg: impl Into<String>) -> Ctrl {
        Ctrl::Error(Box::new(Diagnostic::error(code, msg).with_span(self.span(span))))
    }

    pub fn warn(&mut self, code: &'static str, span: TSpan, msg: impl Into<String>) {
        let d = Diagnostic::warning(code, msg).with_span(self.span(span));
        self.diags.push(d);
    }

    pub fn report(&mut self, code: &'static str, span: TSpan, msg: impl Into<String>) {
        let d = Diagnostic::error(code, msg).with_span(self.span(span));
        self.diags.push(d);
    }

    /// Record an error; returns a diagnostic-bearing placeholder message.
    pub fn record(&mut self, c: Ctrl) -> Option<(String, String)> {
        match c {
            Ctrl::Error(d) => {
                let out = (d.code.to_string(), d.message.clone());
                self.diags.push(*d);
                Some(out)
            }
            Ctrl::Silent => None,
        }
    }

    pub fn rt(&self, span: TSpan, msg: impl Into<String>) -> Ctrl {
        self.error(codes::E_RUNTIME, span, msg)
    }

    pub fn ty(&self, span: TSpan, msg: impl Into<String>) -> Ctrl {
        self.error(codes::E_TYPE, span, msg)
    }

    pub fn unsupported(&self, span: TSpan, what: &str) -> Ctrl {
        self.error(codes::E_UNSUPPORTED, span, format!("{what} is not supported here"))
    }

    /// Count one evaluation step.
    pub fn step(&mut self, span: TSpan) -> R<()> {
        self.charge(1, span)
    }

    pub fn charge(&mut self, n: u64, span: TSpan) -> R<()> {
        self.steps = self.steps.saturating_add(n);
        if self.steps > self.step_limit {
            if self.step_exhausted {
                return Err(Ctrl::Silent);
            }
            self.step_exhausted = true;
            let span = self.budget_spans.last().copied().unwrap_or(span);
            return Err(self.error(
                codes::E_STEP_LIMIT,
                span,
                format!("evaluation step budget of {} exceeded (infinite loop?)", self.step_limit),
            ));
        }
        Ok(())
    }

    // -------------------------------------------------------------- lookup

    /// Look up a variable (not globals).
    pub fn lookup(&mut self, name: &str, span: TSpan) -> R<Option<Value>> {
        let Some((slot, _)) = self.scopes.find_mut(name) else { return Ok(None) };
        match slot {
            Slot::Val(v) => Ok(Some(v.clone())),
            Slot::Poison => Err(Ctrl::Silent),
            Slot::Import(imp) => {
                imp.used = true;
                let entry = imp.entry.clone();
                let sym = imp.name.clone();
                if let Some(v) = &imp.value {
                    let v = v.clone();
                    self.st.deps.imports.insert((entry, sym));
                    return Ok(Some(v));
                }
                let r = self.host.resolve_import(&entry, &sym);
                match r {
                    Ok(v) => {
                        if let Some((Slot::Import(imp), _)) = self.scopes.find_mut(name) {
                            imp.value = Some(v.clone());
                        }
                        self.st.deps.imports.insert((entry, sym));
                        Ok(Some(v))
                    }
                    Err(mut d) => {
                        if let Some((slot, _)) = self.scopes.find_mut(name) {
                            *slot = Slot::Poison;
                        }
                        if d.span.is_none() {
                            d.span = Some(self.span(span));
                        }
                        Err(Ctrl::Error(Box::new(d)))
                    }
                }
            }
        }
    }

    /// Under `--strict`, warn (once per entry) that `project` is the
    /// deprecated name of the `helia` namespace.
    fn deprecated_namespace(&mut self, span: TSpan) {
        if !self.st.strict || self.st.warned_legacy_namespace {
            return;
        }
        self.st.warned_legacy_namespace = true;
        let d = helia_core::Diagnostic::warning(
            codes::W_DEPRECATED_FOREST,
            "`project` is a deprecated name for the `helia` namespace; write `helia.` instead",
        )
        .with_span(self.span(span));
        self.diags.push(d);
    }

    /// Resolve an identifier: variables, then globals.
    pub fn resolve_ident(&mut self, name: &str, span: TSpan) -> R<Value> {
        if let Some(v) = self.lookup(name, span)? {
            return Ok(v);
        }
        if let Some(v) = crate::builtins::global(name, self.pure) {
            if name == helia_core::naming::LEGACY_NAMESPACE {
                self.deprecated_namespace(span);
            }
            return Ok(v);
        }
        if let Some(what) = crate::builtins::rejected(name) {
            // Name the construct (B-03): "`measure` (typst's page and layout ...)".
            if what.contains(&format!("`{name}`")) {
                return Err(self.unsupported(span, what));
            }
            return Err(self.unsupported(span, &format!("`{name}` ({what})")));
        }
        Err(self.error(codes::E_UNKNOWN_NAME, span, format!("unknown variable: {name}")))
    }

    // -------------------------------------------------------------- eval

    /// Evaluate a code expression.
    pub fn eval(&mut self, e: Expr) -> R<Value> {
        crate::stack::guarded(128 * 1024, 2 * 1024 * 1024, |deep| {
            if deep {
                return Err(self.error(codes::E_STEP_LIMIT, e.span(), "expression nested too deeply"));
            }
            self.eval_inner(e)
        })
    }

    fn eval_inner(&mut self, e: Expr) -> R<Value> {
        self.step(e.span())?;
        match e {
            Expr::None(_) => Ok(Value::None),
            Expr::Auto(_) => Ok(Value::Auto),
            Expr::Bool(b) => Ok(Value::Bool(b.get())),
            Expr::Int(i) => self.eval_int(i),
            Expr::Float(f) => Ok(Value::Float(f.get())),
            Expr::Numeric(n) => Err(self.error(
                codes::E_UNSUPPORTED,
                n.span(),
                format!(
                    "numeric value with unit `{}` is not supported here (content has no dimensions)",
                    n.to_untyped().leaf_text()
                ),
            )),
            Expr::Str(s) => Ok(Value::Str(Arc::from(s.get().as_str()))),
            Expr::Ident(id) => self.resolve_ident(id.as_str(), id.span()),
            Expr::CodeBlock(b) => {
                self.scopes.enter();
                let r = self.eval_code(b.body().exprs().collect::<Vec<_>>().as_slice());
                self.scopes.exit();
                r
            }
            Expr::ContentBlock(b) => {
                self.scopes.enter();
                let r = self.eval_markup(b.body());
                self.scopes.exit();
                r.map(Value::content)
            }
            Expr::Parenthesized(p) => self.eval(p.expr()),
            Expr::Array(a) => self.eval_array(a),
            Expr::Dict(d) => self.eval_dict(d),
            Expr::Unary(u) => self.eval_unary(u),
            Expr::Binary(b) => self.eval_binary(b),
            Expr::FieldAccess(f) => self.eval_field_access(f),
            Expr::FuncCall(c) => self.eval_call(c),
            Expr::Closure(c) => Ok(self.make_closure(c, None)),
            Expr::LetBinding(l) => {
                self.eval_let(l)?;
                Ok(Value::None)
            }
            Expr::DestructAssignment(d) => {
                let v = self.eval(d.value())?;
                self.destructure(d.pattern(), v, false)?;
                Ok(Value::None)
            }
            Expr::SetRule(s) => {
                // A set rule outside a sequence applies to nothing.
                crate::rules::check_set(self, s)?;
                Ok(Value::None)
            }
            Expr::ShowRule(s) => {
                crate::rules::check_show(self, s)?;
                Ok(Value::None)
            }
            Expr::Contextual(c) => Err(self.unsupported(c.span(), "`context`")),
            Expr::Conditional(c) => self.eval_if(c),
            Expr::WhileLoop(w) => self.eval_while(w),
            Expr::ForLoop(f) => self.eval_for(f),
            Expr::ModuleImport(i) => {
                crate::namespace::eval_import(self, i)?;
                Ok(Value::None)
            }
            Expr::ModuleInclude(i) => crate::namespace::eval_include(self, i),
            Expr::LoopBreak(b) => {
                self.flow = Some(Flow::Break(b.span()));
                Ok(Value::None)
            }
            Expr::LoopContinue(c) => {
                self.flow = Some(Flow::Continue(c.span()));
                Ok(Value::None)
            }
            Expr::FuncReturn(r) => {
                let v = match r.body() {
                    Some(b) => Some(self.eval(b)?),
                    None => None,
                };
                self.flow = Some(Flow::Return(v, r.span()));
                Ok(Value::None)
            }
            Expr::Label(l) => Ok(Value::Label(helia_core::Label::new(l.get()))),
            Expr::Raw(r) => Ok(Value::content(crate::markup::raw_content(self, r))),
            Expr::Equation(eq) => Ok(Value::content(crate::markup::equation_content(self, eq)?)),
            // Markup-only nodes (can only appear through malformed trees).
            other => {
                let c = crate::markup::eval_markup_node(self, other)?;
                Ok(Value::content(c))
            }
        }
    }

    fn eval_int(&mut self, i: ast::Int) -> R<Value> {
        let text = i.to_untyped().leaf_text();
        let parsed = if let Some(r) = text.strip_prefix("0x") {
            i64::from_str_radix(r, 16)
        } else if let Some(r) = text.strip_prefix("0o") {
            i64::from_str_radix(r, 8)
        } else if let Some(r) = text.strip_prefix("0b") {
            i64::from_str_radix(r, 2)
        } else {
            text.parse()
        };
        match parsed {
            Ok(v) => Ok(Value::Int(v)),
            Err(_) => Err(self.rt(i.span(), "integer literal is too large")),
        }
    }

    /// Evaluate a sequence of code expressions, joining their values.
    /// Show and set rules transform the rest of the sequence.
    pub fn eval_code(&mut self, exprs: &[Expr]) -> R<Value> {
        let mut out = Value::None;
        let mut i = 0;
        while i < exprs.len() {
            let e = exprs[i];
            match e {
                Expr::ShowRule(s) => {
                    let p = crate::rules::prepare_show(self, s)?;
                    let rest = self.eval_code(&exprs[i + 1..])?;
                    let c = crate::markup::value_to_content(self, rest, s.span())?;
                    let t = crate::rules::finish_show(self, p, c)?;
                    let joined = ops::join(out, Value::content(t)).map_err(|m| self.ty(s.span(), m))?;
                    return Ok(joined);
                }
                Expr::SetRule(s) => {
                    let rest = self.eval_code(&exprs[i + 1..])?;
                    let v = match crate::rules::eval_set(self, s)? {
                        Some(rule) => {
                            let c = crate::markup::value_to_content(self, rest, s.span())?;
                            Value::content(crate::rules::apply_set(self, &rule, c))
                        }
                        None => rest,
                    };
                    return ops::join(out, v).map_err(|m| self.ty(s.span(), m));
                }
                _ => {}
            }
            let v = self.eval(e)?;
            if let Some(Flow::Return(Some(_), _)) = &self.flow {
                return Ok(Value::None);
            }
            out = ops::join(out, v).map_err(|m| self.ty(e.span(), m))?;
            if self.flow.is_some() {
                break;
            }
            i += 1;
        }
        Ok(out)
    }

    fn eval_array(&mut self, a: ast::Array) -> R<Value> {
        let mut v = Vec::new();
        for item in a.items() {
            match item {
                ast::ArrayItem::Pos(e) => v.push(self.eval(e)?),
                ast::ArrayItem::Spread(s) => {
                    let x = self.eval(s.expr())?;
                    match x {
                        Value::None => {}
                        Value::Array(a) => v.extend(a.iter().cloned()),
                        other => {
                            return Err(
                                self.ty(s.span(), format!("cannot spread {} into array", ops::long_name(&other)))
                            );
                        }
                    }
                }
            }
            if v.len() > ops::MAX_LEN {
                return Err(self.rt(a.span(), "array is too large"));
            }
        }
        Ok(Value::Array(v.into()))
    }

    fn eval_dict(&mut self, d: ast::Dict) -> R<Value> {
        let mut m = Dict::new();
        for item in d.items() {
            match item {
                ast::DictItem::Named(n) => {
                    let v = self.eval(n.expr())?;
                    m.insert(Arc::from(n.name().as_str()), v);
                }
                ast::DictItem::Keyed(k) => {
                    let key = self.eval(k.key())?;
                    let Value::Str(s) = key else {
                        return Err(self.ty(k.key().span(), format!("expected string, found {}", ops::long_name(&key))));
                    };
                    let v = self.eval(k.expr())?;
                    m.insert(s, v);
                }
                ast::DictItem::Spread(s) => {
                    let x = self.eval(s.expr())?;
                    match x {
                        Value::None => {}
                        Value::Dict(o) => {
                            for (k, v) in o.iter() {
                                m.insert(k.clone(), v.clone());
                            }
                        }
                        Value::Record(r) if !crate::value::is_args(&Value::Record(r.clone())) => {
                            for (k, v) in r.iter() {
                                m.insert(Arc::from(k.as_str()), v.clone());
                            }
                        }
                        other => {
                            return Err(
                                self.ty(s.span(), format!("cannot spread {} into dictionary", ops::long_name(&other)))
                            );
                        }
                    }
                }
            }
        }
        Ok(Value::Dict(Arc::new(m)))
    }

    fn eval_unary(&mut self, u: ast::Unary) -> R<Value> {
        let v = self.eval(u.expr())?;
        let r = match u.op() {
            ast::UnOp::Pos => ops::pos(v),
            ast::UnOp::Neg => ops::neg(v),
            ast::UnOp::Not => ops::not(v),
        };
        r.map_err(|m| self.ty(u.span(), m))
    }

    fn eval_binary(&mut self, b: ast::Binary) -> R<Value> {
        use ast::BinOp::*;
        let op = b.op();
        match op {
            And | Or => {
                let l = self.eval(b.lhs())?;
                let Value::Bool(lb) = l else {
                    return Err(self.ty(b.lhs().span(), format!("expected boolean, found {}", ops::long_name(&l))));
                };
                if (op == And && !lb) || (op == Or && lb) {
                    return Ok(Value::Bool(lb));
                }
                let r = self.eval(b.rhs())?;
                let Value::Bool(rb) = r else {
                    return Err(self.ty(b.rhs().span(), format!("expected boolean, found {}", ops::long_name(&r))));
                };
                Ok(Value::Bool(rb))
            }
            Assign => {
                let v = self.eval(b.rhs())?;
                if let Expr::Ident(id) = b.lhs()
                    && id.as_str() == "_"
                {
                    return Ok(Value::None);
                }
                self.mutate(b.lhs(), move |slot| {
                    *slot = v;
                    Ok(())
                })?;
                Ok(Value::None)
            }
            AddAssign | SubAssign | MulAssign | DivAssign => {
                let rhs = self.eval(b.rhs())?;
                let span = b.span();
                self.mutate(b.lhs(), move |slot| {
                    let cur = std::mem::replace(slot, Value::None);
                    let backup = cur.clone();
                    let r = match op {
                        AddAssign => ops::add(cur, rhs),
                        SubAssign => ops::sub(cur, rhs),
                        MulAssign => ops::mul(cur, rhs),
                        _ => ops::div(cur, rhs),
                    };
                    match r {
                        Ok(v) => {
                            *slot = v;
                            Ok(())
                        }
                        Err(m) => {
                            *slot = backup;
                            Err((codes::E_TYPE, m))
                        }
                    }
                })
                .map_err(|c| match c {
                    Ctrl::Error(mut d) => {
                        d.span = Some(self.span(span));
                        Ctrl::Error(d)
                    }
                    c => c,
                })?;
                Ok(Value::None)
            }
            _ => {
                let l = self.eval(b.lhs())?;
                let r = self.eval(b.rhs())?;
                self.binop(op, l, r, b.span())
            }
        }
    }

    pub fn binop(&mut self, op: ast::BinOp, l: Value, r: Value, span: TSpan) -> R<Value> {
        use ast::BinOp::*;
        let res = match op {
            Add => {
                let n = size_hint(&l) + size_hint(&r);
                if n > 64 {
                    self.charge(n / 64, span)?;
                }
                ops::add(l, r)
            }
            Sub => ops::sub(l, r),
            Mul => {
                // Charge repetition by the size of the result.
                let n = match (&l, &r) {
                    (Value::Int(k), x) | (x, Value::Int(k)) if *k > 0 => {
                        (*k as u64).saturating_mul(size_hint(x).max(1))
                    }
                    _ => 0,
                };
                if n > 64 {
                    self.charge(n / 4, span)?;
                }
                ops::mul(l, r)
            }
            Div => ops::div(l, r),
            Eq => Ok(Value::Bool(ops::equal(&l, &r))),
            Neq => Ok(Value::Bool(!ops::equal(&l, &r))),
            Lt | Leq | Gt | Geq => ops::compare(&l, &r).map(|o| {
                Value::Bool(match op {
                    Lt => o.is_lt(),
                    Leq => o.is_le(),
                    Gt => o.is_gt(),
                    _ => o.is_ge(),
                })
            }),
            In => ops::contains(&l, &r).map(Value::Bool),
            NotIn => ops::contains(&l, &r).map(|b| Value::Bool(!b)),
            _ => Err("invalid operator".into()),
        };
        res.map_err(|m| {
            let code = if m.contains("too large") || m.contains("divide by zero") || m.contains("at least zero") {
                codes::E_RUNTIME
            } else {
                codes::E_TYPE
            };
            self.error(code, span, m)
        })
    }

    // -------------------------------------------------------------- places

    /// Mutate the value stored at a place expression (`x`, `x.f`,
    /// `x.at(i)`, nested).
    pub fn mutate<T>(&mut self, place: Expr, f: impl FnOnce(&mut Value) -> Result<T, (&'static str, String)>) -> R<T> {
        let (root, path) = self.place_path(place)?;
        let span = place.span();
        let Some((slot, ro)) = self.scopes.find_mut(root.as_str()) else {
            if crate::builtins::global(root.as_str(), self.pure).is_some() {
                return Err(self.rt(span, format!("cannot mutate a constant: {}", root.as_str())));
            }
            return Err(self.error(codes::E_UNKNOWN_NAME, root.span(), format!("unknown variable: {}", root.as_str())));
        };
        if ro {
            return Err(self.rt(span, "variables from outside the function are read-only and cannot be modified"));
        }
        let v = match slot {
            Slot::Val(v) => v,
            Slot::Poison => return Err(Ctrl::Silent),
            Slot::Import(_) => return Err(self.rt(span, "cannot mutate an imported definition")),
        };
        let mut cur: &mut Value = v;
        for (step, sspan) in &path {
            cur = match walk_mut(cur, step) {
                Ok(c) => c,
                Err(m) => {
                    let e = self.rt(*sspan, m);
                    return Err(e);
                }
            };
        }
        match f(cur) {
            Ok(t) => Ok(t),
            Err((code, m)) => Err(self.error(code, span, m)),
        }
    }

    fn place_path(&mut self, e: Expr) -> R<(StaticIdent, Vec<(PathStep, TSpan)>)> {
        // SAFETY-free lifetime trick avoided: we copy the ident text instead.
        let mut steps = Vec::new();
        let mut cur = e;
        loop {
            match cur {
                Expr::Ident(id) => {
                    steps.reverse();
                    return Ok((static_ident(id), steps));
                }
                Expr::Parenthesized(p) => cur = p.expr(),
                Expr::FieldAccess(fa) => {
                    steps.push((PathStep::Field(fa.field().get().clone()), fa.span()));
                    cur = fa.target();
                }
                Expr::FuncCall(call) => {
                    let Expr::FieldAccess(fa) = call.callee() else {
                        return Err(self.rt(cur.span(), "cannot mutate a temporary value"));
                    };
                    let args = self.eval_args(call.args())?;
                    let mut al = ArgList::new(args, call.span());
                    let step = match fa.field().as_str() {
                        "at" => {
                            let key = al.expect(self, "index")?;
                            PathStep::At(key)
                        }
                        "first" => PathStep::At(Value::Int(0)),
                        "last" => PathStep::At(Value::Int(-1)),
                        _ => return Err(self.rt(cur.span(), "cannot mutate a temporary value")),
                    };
                    al.finish(self)?;
                    steps.push((step, call.span()));
                    cur = fa.target();
                }
                _ => return Err(self.rt(cur.span(), "cannot mutate a temporary value")),
            }
        }
    }

    // -------------------------------------------------------------- fields

    fn eval_field_access(&mut self, fa: ast::FieldAccess) -> R<Value> {
        let target = self.eval(fa.target())?;
        let field = fa.field();
        self.field(&target, field.as_str(), fa.span())
    }

    /// `target.field`.
    pub fn field(&mut self, target: &Value, field: &str, span: TSpan) -> R<Value> {
        match target {
            Value::Module(m) if m.name.as_str() == "helia" && !self.pure => {
                if let Some(v) = crate::namespace::dynamic_member(self, field) {
                    return Ok(v);
                }
                m.members.get(field).cloned().ok_or_else(|| {
                    self.error(codes::E_UNKNOWN_NAME, span, format!("module helia does not contain `{field}`"))
                })
            }
            Value::Module(m) => m.members.get(field).cloned().ok_or_else(|| {
                if m.name.as_str() == "calc" || m.name.as_str() == "helia.date" {
                    self.error(codes::E_UNKNOWN_NAME, span, format!("module {} does not contain `{field}`", m.name))
                } else {
                    self.rt(span, format!("module {} does not contain `{field}`", m.name))
                }
            }),
            Value::Dict(d) => d
                .get(field)
                .cloned()
                .ok_or_else(|| self.rt(span, format!("dictionary does not contain key {}", ops::repr_str(field)))),
            Value::Record(r) if crate::value::is_args(target) => {
                Err(self.ty(span, format!("arguments do not have field `{field}`; use .pos() or .named()")))
            }
            Value::Record(r) => r
                .get(field)
                .cloned()
                .ok_or_else(|| self.rt(span, format!("dictionary does not contain key {}", ops::repr_str(field)))),
            Value::Content(c) => crate::content::field(c, field)
                .ok_or_else(|| self.rt(span, format!("content does not contain field {}", ops::repr_str(field)))),
            Value::Type(t) => crate::builtins::type_member(*t, field)
                .ok_or_else(|| self.rt(span, format!("type {} does not contain field `{field}`", t.name()))),
            Value::Func(f) => crate::builtins::func_member(f, field)
                .ok_or_else(|| self.rt(span, format!("function does not contain field `{field}`"))),
            Value::Date(d) => crate::builtins::date_field(&Value::Date(*d), field)
                .ok_or_else(|| self.ty(span, format!("datetime does not have field `{field}`"))),
            Value::DateTime(d) => crate::builtins::date_field(&Value::DateTime(*d), field)
                .ok_or_else(|| self.ty(span, format!("datetime does not have field `{field}`"))),
            other => Err(self.ty(span, format!("{} does not have field `{field}`", ops::long_name(other)))),
        }
    }

    // -------------------------------------------------------------- calls

    /// Evaluate call arguments (spreading).
    pub fn eval_args(&mut self, args: ast::Args) -> R<Args> {
        let mut out = Args::default();
        for a in args.items() {
            match a {
                ast::Arg::Pos(e) => out.pos.push(self.eval(e)?),
                ast::Arg::Named(n) => {
                    let v = self.eval(n.expr())?;
                    let name = Symbol::new(n.name().as_str());
                    if out.named.contains_key(&name) {
                        return Err(self.error(codes::E_ARITY, n.span(), format!("duplicate argument: {name}")));
                    }
                    out.named.insert(name, v);
                }
                ast::Arg::Spread(s) => {
                    let v = self.eval(s.expr())?;
                    self.spread_into(&mut out, v, s.span())?;
                }
            }
        }
        Ok(out)
    }

    pub fn spread_into(&mut self, out: &mut Args, v: Value, span: TSpan) -> R<()> {
        if let Some((pos, named)) = crate::value::args_parts(&v) {
            out.pos.extend(pos.iter().cloned());
            for (k, v) in named.iter() {
                out.named.insert(Symbol::new(&**k), v.clone());
            }
            return Ok(());
        }
        match v {
            Value::None => {}
            Value::Array(a) => out.pos.extend(a.iter().cloned()),
            Value::Dict(d) => {
                for (k, v) in d.iter() {
                    out.named.insert(Symbol::new(&**k), v.clone());
                }
            }
            other => return Err(self.ty(span, format!("cannot spread {}", ops::long_name(&other)))),
        }
        Ok(())
    }

    fn eval_call(&mut self, call: ast::FuncCall) -> R<Value> {
        let span = call.span();
        if let Expr::FieldAccess(fa) = call.callee() {
            let name = fa.field();
            let method = name.as_str();
            // Mutating methods act on places.
            if crate::methods::is_mutating(method) && is_place(fa.target()) {
                let target = self.eval(fa.target())?;
                if matches!(target, Value::Array(_) | Value::Dict(_)) {
                    // Drop this second reference first, so the mutation
                    // below edits the variable's value in place instead of
                    // copying it (`Arc::make_mut`).
                    drop(target);
                    let args = self.eval_args(call.args())?;
                    let al = ArgList::new(args, span);
                    return crate::methods::call_mutating(self, fa.target(), method, al);
                }
                let args = self.eval_args(call.args())?;
                return self.call_method(target, method, args, span, name.span());
            }
            let target = self.eval(fa.target())?;
            let args = self.eval_args(call.args())?;
            return self.call_method(target, method, args, span, name.span());
        }
        if crate::namespace::is_export_call(self, call) {
            return crate::namespace::eval_export(self, call);
        }
        let callee = self.eval(call.callee())?;
        let args = self.eval_args(call.args())?;
        self.call_value(callee, args, span)
    }

    /// `target.name(args)`.
    pub fn call_method(&mut self, target: Value, name: &str, args: Args, span: TSpan, name_span: TSpan) -> R<Value> {
        match &target {
            Value::Module(_) | Value::Type(_) => {
                let f = self.field(&target, name, name_span)?;
                return self.call_value(f, args, span);
            }
            Value::Dict(d) => {
                if let Some(v @ Value::Func(_)) = d.get(name) {
                    let v = v.clone();
                    return self.call_value(v, args, span);
                }
            }
            Value::Record(r) if !crate::value::is_args(&target) => {
                if let Some(v @ Value::Func(_)) = r.get(name) {
                    let v = v.clone();
                    return self.call_value(v, args, span);
                }
            }
            _ => {}
        }
        crate::methods::call(self, target, name, ArgList::new(args, span), name_span)
    }

    /// Call a callable value.
    pub fn call_value(&mut self, callee: Value, args: Args, span: TSpan) -> R<Value> {
        match callee {
            Value::Func(f) => self.call_func(&f, args, span),
            Value::Type(t) => crate::builtins::construct(self, t, ArgList::new(args, span)),
            other => Err(self.ty(span, format!("expected function, found {}", ops::long_name(&other)))),
        }
    }

    pub fn call_func(&mut self, f: &Arc<Func>, args: Args, span: TSpan) -> R<Value> {
        self.step(span)?;
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(self.error(codes::E_STEP_LIMIT, span, "maximum function call depth exceeded"));
        }
        self.call_depth += 1;
        let r = crate::stack::guarded(128 * 1024, 2 * 1024 * 1024, |_| match &f.repr {
            FuncRepr::Closure(c) => self.call_closure(f, c, args, span),
            FuncRepr::Builtin(name) => crate::builtins::call(self, name.as_str(), ArgList::new(args, span)),
            FuncRepr::Bound { method, receiver } => {
                crate::methods::call_bound(self, method.as_str(), receiver.clone(), ArgList::new(args, span))
            }
            FuncRepr::With { func, args: pre } => {
                let mut merged = pre.clone();
                merged.pos.extend(args.pos);
                for (k, v) in args.named {
                    merged.named.insert(k, v);
                }
                self.call_func(func, merged, span)
            }
            FuncRepr::Kind(k) => crate::namespace::call_kind(self, k.clone(), ArgList::new(args, span)),
            FuncRepr::Extern(spec) => crate::namespace::call_extern(self, spec.clone(), None, ArgList::new(args, span)),
        });
        self.call_depth -= 1;
        r
    }

    fn call_closure(&mut self, f: &Arc<Func>, c: &Closure, args: Args, span: TSpan) -> R<Value> {
        let Some(node) = c.node.cast::<ast::Closure>() else {
            return Err(self.rt(span, "malformed closure"));
        };
        // Foreign code: map its spans to the call site.
        let foreign = self.parsed.range(node.span()).is_none();
        let saved_fallback = self.fallback.clone();
        if foreign && self.fallback.is_none() {
            self.fallback = Some(self.span(span));
        }
        let saved_origin = std::mem::replace(&mut self.origin, Origin { entry: c.entry.clone(), hash: c.source_hash });
        // Fresh scopes: captured environment (read-only), then parameters.
        let mut env_frame = Frame { vars: Vec::with_capacity(c.env.len() + 1), readonly: true };
        for (k, v) in c.env.iter() {
            env_frame.vars.push((EcoString::from(k.as_str()), Slot::Val(v.clone())));
        }
        if let Some(n) = &c.name {
            env_frame.vars.push((EcoString::from(n.as_str()), Slot::Val(Value::Func(f.clone()))));
        }
        let saved_scopes = std::mem::replace(&mut self.scopes, Scopes { frames: vec![env_frame, Frame::default()] });
        let saved_flow = self.flow.take();

        let r = (|| -> R<Value> {
            self.bind_params(node, args, span)?;
            let v = self.eval(node.body())?;
            match self.flow.take() {
                Some(Flow::Return(Some(rv), _)) => Ok(rv),
                Some(Flow::Return(None, _)) | None => Ok(v),
                Some(Flow::Break(s)) => Err(self.rt(s, "cannot break outside of loop")),
                Some(Flow::Continue(s)) => Err(self.rt(s, "cannot continue outside of loop")),
            }
        })();

        self.scopes = saved_scopes;
        self.flow = saved_flow;
        self.origin = saved_origin;
        self.fallback = saved_fallback;
        r
    }

    fn bind_params(&mut self, node: ast::Closure, args: Args, span: TSpan) -> R<()> {
        let mut al = ArgList::new(args, span);
        let params: Vec<ast::Param> = node.params().children().collect();
        // Positional params after a sink take from the end.
        let sink_idx = params.iter().position(|p| matches!(p, ast::Param::Spread(_)));
        let n_pos_after = match sink_idx {
            Some(i) => params[i + 1..].iter().filter(|p| matches!(p, ast::Param::Pos(_))).count(),
            None => 0,
        };
        for (pi, p) in params.iter().enumerate() {
            match *p {
                ast::Param::Pos(pat) => {
                    let v = match al.eat() {
                        Some(v) => v,
                        None => {
                            let what = pattern_name(pat);
                            return Err(self.error(codes::E_ARITY, span, format!("missing argument: {what}")));
                        }
                    };
                    self.destructure(pat, v, true)?;
                }
                ast::Param::Named(n) => {
                    let name = n.name();
                    let v = match al.named(name.as_str()) {
                        Some(v) => v,
                        None => self.eval(n.expr())?,
                    };
                    self.scopes.define(name.get().clone(), v);
                }
                ast::Param::Spread(s) => {
                    let _ = pi;
                    let avail = al.remaining().saturating_sub(n_pos_after);
                    let mut pos = Vec::with_capacity(avail);
                    for _ in 0..avail {
                        if let Some(v) = al.eat() {
                            pos.push(v);
                        }
                    }
                    let named: Dict = al.take_named().into_iter().map(|(k, v)| (Arc::from(k.as_str()), v)).collect();
                    if let Some(id) = s.sink_ident() {
                        self.scopes.define(id.get().clone(), crate::value::make_args(pos, named));
                    }
                }
            }
        }
        al.finish(self)
    }

    // -------------------------------------------------------------- closures

    /// Free identifiers of a closure node (over-approximated), cached.
    fn free_idents(&mut self, node: &SyntaxNode) -> Arc<[EcoString]> {
        let key = node.span().into_raw().get();
        if let Some(v) = self.captures_cache.get(&key) {
            return v.clone();
        }
        let mut names: Vec<EcoString> = Vec::new();
        collect_idents(node, &mut names);
        names.sort();
        names.dedup();
        let arc: Arc<[EcoString]> = names.into();
        self.captures_cache.insert(key, arc.clone());
        arc
    }

    pub fn make_closure(&mut self, c: ast::Closure, name: Option<EcoString>) -> Value {
        let names = self.free_idents(c.to_untyped());
        let mut env = BTreeMap::new();
        for n in names.iter() {
            if Some(n) == name.as_ref() {
                continue;
            }
            if self.scopes.contains(n)
                && let Ok(Some(v)) = self.lookup(n, c.span())
            {
                env.insert(Symbol::new(n.as_str()), v);
            }
        }
        let closure = Closure {
            entry: self.origin.entry.clone(),
            node: c.to_untyped().clone(),
            source_hash: self.origin.hash,
            env: Arc::new(env),
            name: name.as_ref().map(|n| Symbol::new(n.as_str())),
        };
        let span = self.parsed.range(c.span()).map(|r| Span::new(self.parsed.id.clone(), r));
        Value::func(Func { name: name.map(|n| Symbol::new(n.as_str())), repr: FuncRepr::Closure(closure), span })
    }

    // -------------------------------------------------------------- let

    fn eval_let(&mut self, l: ast::LetBinding) -> R<()> {
        match l.kind() {
            ast::LetBindingKind::Closure(name) => {
                let Some(init) = l.init() else { return Ok(()) };
                let Expr::Closure(c) = init else {
                    return Err(self.rt(l.span(), "malformed function definition"));
                };
                let v = self.make_closure(c, Some(name.get().clone()));
                self.scopes.define(name.get().clone(), v);
                Ok(())
            }
            ast::LetBindingKind::Normal(pat) => {
                let v = match l.init() {
                    Some(e) => match self.eval(e) {
                        Ok(v) => v,
                        Err(err) => {
                            for id in pat.bindings() {
                                self.scopes.define_slot(id.get().clone(), Slot::Poison);
                            }
                            return Err(err);
                        }
                    },
                    None => Value::None,
                };
                if let Err(err) = self.destructure(pat, v, true) {
                    for id in pat.bindings() {
                        self.scopes.define_slot(id.get().clone(), Slot::Poison);
                    }
                    return Err(err);
                }
                Ok(())
            }
        }
    }

    /// Bind (`define = true`) or assign a pattern.
    pub fn destructure(&mut self, p: ast::Pattern, v: Value, define: bool) -> R<()> {
        match p {
            ast::Pattern::Normal(Expr::Ident(id)) => {
                if define {
                    self.scopes.define(id.get().clone(), v);
                    Ok(())
                } else {
                    self.mutate(Expr::Ident(id), move |s| {
                        *s = v;
                        Ok(())
                    })
                }
            }
            ast::Pattern::Normal(e) => {
                if define {
                    Err(self.rt(e.span(), "cannot bind to this expression"))
                } else {
                    self.mutate(e, move |s| {
                        *s = v;
                        Ok(())
                    })
                }
            }
            ast::Pattern::Placeholder(_) => Ok(()),
            ast::Pattern::Parenthesized(par) => self.destructure(par.pattern(), v, define),
            ast::Pattern::Destructuring(d) => self.destructure_items(d, v, define),
        }
    }

    fn destructure_items(&mut self, d: ast::Destructuring, v: Value, define: bool) -> R<()> {
        let items: Vec<ast::DestructuringItem> = d.items().collect();
        match &v {
            Value::Array(arr) => {
                let n_fixed = items.iter().filter(|i| matches!(i, ast::DestructuringItem::Pattern(_))).count();
                let has_sink = items.iter().any(|i| matches!(i, ast::DestructuringItem::Spread(_)));
                if arr.len() < n_fixed {
                    return Err(self.rt(d.span(), "not enough elements to destructure"));
                }
                if !has_sink && arr.len() > n_fixed {
                    return Err(self.rt(d.span(), "too many elements to destructure"));
                }
                let mut i = 0;
                let sink_len = arr.len() - n_fixed;
                for item in items {
                    match item {
                        ast::DestructuringItem::Pattern(p) => {
                            let x = arr[i].clone();
                            i += 1;
                            self.destructure(p, x, define)?;
                        }
                        ast::DestructuringItem::Spread(s) => {
                            let part: Vec<Value> = arr[i..i + sink_len].to_vec();
                            i += sink_len;
                            if let Some(e) = s.sink_expr() {
                                let pat = ast::Pattern::Normal(e);
                                self.destructure(pat, Value::Array(part.into()), define)?;
                            }
                        }
                        ast::DestructuringItem::Named(n) => {
                            return Err(self.rt(n.span(), "cannot destructure named pattern from an array"));
                        }
                    }
                }
                Ok(())
            }
            Value::Dict(_) | Value::Record(_) => {
                let mut used: Vec<EcoString> = Vec::new();
                let get = |k: &str| -> Option<Value> { v.field(k) };
                for item in items.iter().copied() {
                    match item {
                        ast::DestructuringItem::Pattern(ast::Pattern::Normal(Expr::Ident(id))) => {
                            let Some(x) = get(id.as_str()) else {
                                return Err(self.rt(
                                    id.span(),
                                    format!("dictionary does not contain key {}", ops::repr_str(id.as_str())),
                                ));
                            };
                            used.push(id.get().clone());
                            self.destructure(ast::Pattern::Normal(Expr::Ident(id)), x, define)?;
                        }
                        ast::DestructuringItem::Named(n) => {
                            let k = n.name();
                            let Some(x) = get(k.as_str()) else {
                                return Err(self.rt(
                                    k.span(),
                                    format!("dictionary does not contain key {}", ops::repr_str(k.as_str())),
                                ));
                            };
                            used.push(k.get().clone());
                            self.destructure(n.pattern(), x, define)?;
                        }
                        ast::DestructuringItem::Spread(s) => {
                            let mut rest = Dict::new();
                            let pairs: Vec<(Arc<str>, Value)> = match &v {
                                Value::Dict(d) => d.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                                Value::Record(r) => r.iter().map(|(k, v)| (Arc::from(k.as_str()), v.clone())).collect(),
                                _ => vec![],
                            };
                            for (k, x) in pairs {
                                if !used.iter().any(|u| u.as_str() == &*k) {
                                    rest.insert(k, x);
                                }
                            }
                            if let Some(e) = s.sink_expr() {
                                self.destructure(ast::Pattern::Normal(e), Value::Dict(Arc::new(rest)), define)?;
                            }
                        }
                        ast::DestructuringItem::Pattern(p) => {
                            return Err(self.rt(p.span(), "cannot destructure unnamed pattern from dictionary"));
                        }
                    }
                }
                Ok(())
            }
            other => Err(self.ty(d.span(), format!("cannot destructure {}", ops::long_name(other)))),
        }
    }

    // -------------------------------------------------------------- control

    fn eval_if(&mut self, c: ast::Conditional) -> R<Value> {
        let cond = self.eval(c.condition())?;
        let Value::Bool(b) = cond else {
            return Err(self.ty(c.condition().span(), format!("expected boolean, found {}", ops::long_name(&cond))));
        };
        if b {
            self.eval(c.if_body())
        } else if let Some(e) = c.else_body() {
            self.eval(e)
        } else {
            Ok(Value::None)
        }
    }

    fn eval_while(&mut self, w: ast::WhileLoop) -> R<Value> {
        self.budget_spans.push(w.span());
        let r = self.eval_while_inner(w);
        self.budget_spans.pop();
        r
    }

    fn eval_while_inner(&mut self, w: ast::WhileLoop) -> R<Value> {
        let mut out = Value::None;
        loop {
            self.step(w.span())?;
            let cond = self.eval(w.condition())?;
            let Value::Bool(b) = cond else {
                return Err(self.ty(w.condition().span(), format!("expected boolean, found {}", ops::long_name(&cond))));
            };
            if !b {
                break;
            }
            let v = self.eval(w.body())?;
            out = ops::join(out, v).map_err(|m| self.ty(w.body().span(), m))?;
            match self.flow.take() {
                Some(Flow::Break(_)) => break,
                Some(Flow::Continue(_)) | None => {}
                Some(f @ Flow::Return(..)) => {
                    self.flow = Some(f);
                    break;
                }
            }
        }
        Ok(out)
    }

    fn eval_for(&mut self, f: ast::ForLoop) -> R<Value> {
        self.budget_spans.push(f.span());
        let r = self.eval_for_inner(f);
        self.budget_spans.pop();
        r
    }

    fn eval_for_inner(&mut self, f: ast::ForLoop) -> R<Value> {
        let iter = self.eval(f.iterable())?;
        let items: Vec<Value> = match &iter {
            Value::Array(a) => a.to_vec(),
            Value::Dict(d) => d.iter().map(|(k, v)| Value::array([Value::Str(k.clone()), v.clone()])).collect(),
            Value::Record(r) if !crate::value::is_args(&iter) => {
                r.iter().map(|(k, v)| Value::array([Value::str(k.as_str()), v.clone()])).collect()
            }
            Value::Str(s) => crate::methods::clusters(s).into_iter().map(Value::str).collect(),
            Value::None => vec![],
            other => {
                return Err(self.ty(f.iterable().span(), format!("cannot loop over {}", ops::long_name(other))));
            }
        };
        let mut out = Value::None;
        let pat = f.pattern();
        for item in items {
            self.step(f.span())?;
            self.scopes.enter();
            let r = self.destructure(pat, item, true).and_then(|_| self.eval(f.body()));
            self.scopes.exit();
            let v = r?;
            out = ops::join(out, v).map_err(|m| self.ty(f.body().span(), m))?;
            match self.flow.take() {
                Some(Flow::Break(_)) => break,
                Some(Flow::Continue(_)) | None => {}
                Some(fl @ Flow::Return(..)) => {
                    self.flow = Some(fl);
                    break;
                }
            }
        }
        Ok(out)
    }

    // -------------------------------------------------------------- markup

    /// Evaluate markup into content.
    pub fn eval_markup(&mut self, m: ast::Markup) -> R<Content> {
        crate::markup::eval_markup(self, m)
    }
}

use helia_core::Content;

/// A step in a place path.
pub enum PathStep {
    Field(EcoString),
    At(Value),
}

fn walk_mut<'v>(v: &'v mut Value, step: &PathStep) -> Result<&'v mut Value, String> {
    match (v, step) {
        (Value::Dict(d), PathStep::Field(k)) => {
            // Field assignment inserts a missing key (typst semantics).
            let d = Arc::make_mut(d);
            Ok(d.entry(Arc::from(k.as_str())).or_insert(Value::None))
        }
        (Value::Dict(d), PathStep::At(Value::Str(k))) => {
            let d = Arc::make_mut(d);
            d.get_mut(&**k).ok_or_else(|| format!("dictionary does not contain key {}", ops::repr_str(k)))
        }
        (Value::Array(a), PathStep::At(Value::Int(i))) => {
            let len = a.len();
            let idx = crate::methods::index(*i, len)
                .ok_or_else(|| format!("array index out of bounds (index: {i}, len: {len})"))?;
            let a = Arc::make_mut(a);
            Ok(&mut a[idx])
        }
        (v, PathStep::Field(k)) => Err(format!("cannot mutate field `{k}` of {}", ops::long_name(v))),
        (v, PathStep::At(k)) => Err(format!("cannot index {} with {}", ops::long_name(v), ops::long_name(k))),
    }
}

fn is_place(e: Expr) -> bool {
    match e {
        Expr::Ident(_) => true,
        Expr::Parenthesized(p) => is_place(p.expr()),
        Expr::FieldAccess(fa) => is_place(fa.target()),
        Expr::FuncCall(c) => match c.callee() {
            Expr::FieldAccess(fa) if matches!(fa.field().as_str(), "at" | "first" | "last") => is_place(fa.target()),
            _ => false,
        },
        _ => false,
    }
}

fn size_hint(v: &Value) -> u64 {
    match v {
        Value::Str(s) => s.len() as u64 / 16,
        Value::Array(a) => a.len() as u64,
        Value::Content(c) => crate::content::size(c),
        _ => 0,
    }
}

fn pattern_name(p: ast::Pattern) -> String {
    match p {
        ast::Pattern::Normal(Expr::Ident(id)) => id.as_str().to_string(),
        _ => "pattern".into(),
    }
}

fn collect_idents(node: &SyntaxNode, out: &mut Vec<EcoString>) {
    // Math identifiers too: a closure whose body is math may call math macros.
    if matches!(node.kind(), SyntaxKind::Ident | SyntaxKind::MathIdent) {
        out.push(node.leaf_text().clone());
        return;
    }
    for c in node.children() {
        collect_idents(c, out);
    }
}

/// An owned identifier (text + span), detached from the tree lifetime.
pub struct StaticIdent {
    text: EcoString,
    span: TSpan,
}

impl StaticIdent {
    pub fn as_str(&self) -> &str {
        &self.text
    }
    pub fn span(&self) -> TSpan {
        self.span
    }
}

fn static_ident(id: ast::Ident) -> StaticIdent {
    StaticIdent { text: id.get().clone(), span: id.span() }
}
