//! The stratification check (facts never depend on query results): `helia.meta`, `helia.kind` and
//! `set document(..)` must not depend, by dataflow, on the result of
//! `helia.query`, `helia.backlinks` or `helia.entry`.
//!
//! A static taint analysis over the syntax tree, insensitive to scoping (a
//! name is tainted everywhere once any binding of it is tainted, which errs
//! on the side of reporting):
//!
//! - sources: calls of `helia.query` / `helia.backlinks` / `helia.entry` (also through an
//!   alias such as `let q = helia.query`), and imported functions whose
//!   bodies call them;
//! - propagation: `let x = e` and `x = e` / `x += e` taint `x` if `e` is
//!   tainted or the assignment is control-dependent on a tainted condition
//!   or loop; `let f(..) = body` taints `f` (calls of `f` are tainted) if the
//!   body is tainted; `for p in e` taints the names bound by `p`;
//! - sinks: the arguments of `helia.meta(..)`, `helia.kind(..)` and
//!   `set document(..)`, and those calls when control-dependent on taint.

use std::collections::HashSet;

use helia_core::{Diagnostic, EntryId, FuncRepr, Host, Symbol, Value, codes};
use typst_syntax::ast::{self, AstNode, Expr};
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::source::Parsed;

struct Taint<'a> {
    parsed: &'a Parsed,
    tainted: HashSet<String>,
    /// Functions whose calls produce tainted values.
    tainted_fns: HashSet<String>,
    changed: bool,
    report: bool,
    diags: Vec<Diagnostic>,
}

/// Run the check on a parsed entry.
pub fn check(host: &dyn Host, parsed: &Parsed) -> Vec<Diagnostic> {
    let root = parsed.source.root();
    let mut seeds = HashSet::new();
    if has_imports(root) {
        seed_imports(host, root, &mut seeds);
    }
    // Quick exit: no source, no problem.
    if seeds.is_empty() && !mentions_source(root) {
        return vec![];
    }
    let mut t =
        Taint { parsed, tainted: HashSet::new(), tainted_fns: seeds, changed: true, report: false, diags: vec![] };
    let mut rounds = 0;
    while t.changed && rounds < 50 {
        t.changed = false;
        t.walk(root, false);
        rounds += 1;
    }
    t.report = true;
    t.walk(root, false);
    t.diags
}

fn mentions_source(node: &SyntaxNode) -> bool {
    if node.kind() == SyntaxKind::Ident && matches!(node.leaf_text().as_str(), "query" | "backlinks") {
        return true;
    }
    // `entry` is a common variable name (layouts take one), so only the
    // namespace member counts.
    if let Some(fa) = node.cast::<ast::FieldAccess>()
        && is_namespace_member(Expr::FieldAccess(fa), &["entry"])
    {
        return true;
    }
    node.children().any(mentions_source)
}

/// Whether calling a closure (`node`) may run a query: its body mentions a
/// source outside the closures it only builds (`template(..)` returning
/// layouts that query is not itself a query).
fn calls_source(node: &SyntaxNode) -> bool {
    let body = match node.cast::<ast::Closure>() {
        Some(c) => c.body().to_untyped().clone(),
        None => return mentions_source(node),
    };
    fn eager(n: &SyntaxNode) -> bool {
        if n.cast::<ast::Closure>().is_some() {
            return false;
        }
        if n.kind() == SyntaxKind::Ident && matches!(n.leaf_text().as_str(), "query" | "backlinks") {
            return true;
        }
        if let Some(fa) = n.cast::<ast::FieldAccess>()
            && is_namespace_member(Expr::FieldAccess(fa), &["entry"])
        {
            return true;
        }
        n.children().any(eager)
    }
    eager(&body)
}

fn has_imports(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::ModuleImport
        || node.cast::<ast::FuncCall>().and_then(crate::namespace::export_call).is_some()
        || node.children().any(has_imports)
}

/// Imported closures whose bodies call a query are sources.
fn seed_imports(host: &dyn Host, node: &SyntaxNode, out: &mut HashSet<String>) {
    if let Some(i) = node.cast::<ast::ModuleImport>()
        && let Expr::Str(src) = i.source()
        && let Some(ast::Imports::Items(items)) = i.imports()
    {
        let id = EntryId::new(src.get().as_str());
        for item in items.iter() {
            let name = Symbol::new(item.original_name().as_str());
            if let Ok(Value::Func(f)) = host.resolve_import(&id, &name)
                && let FuncRepr::Closure(c) = &f.repr
                && calls_source(&c.node)
            {
                out.insert(item.bound_name().as_str().to_string());
            }
        }
    }
    if let Some((src, names)) = node.cast::<ast::FuncCall>().and_then(crate::namespace::export_call) {
        let id = EntryId::new(src.as_str());
        let names = if names.is_empty() {
            host.exports(&id).map(|ns| ns.into_iter().map(|n| n.as_str().to_string()).collect()).unwrap_or_default()
        } else {
            names
        };
        for n in names {
            if let Ok(Value::Func(f)) = host.resolve_import(&id, &Symbol::new(n.as_str()))
                && let FuncRepr::Closure(c) = &f.repr
                && calls_source(&c.node)
            {
                out.insert(n);
            }
        }
    }
    for c in node.children() {
        seed_imports(host, c, out);
    }
}

fn is_namespace_member(e: Expr, names: &[&str]) -> bool {
    match e {
        Expr::FieldAccess(fa) => {
            matches!(fa.target(), Expr::Ident(id) if helia_core::naming::is_namespace(id.as_str()))
                && names.contains(&fa.field().as_str())
        }
        _ => false,
    }
}

impl Taint<'_> {
    fn taint(&mut self, name: &str) {
        if self.tainted.insert(name.to_string()) {
            self.changed = true;
        }
    }

    fn taint_fn(&mut self, name: &str) {
        if self.tainted_fns.insert(name.to_string()) {
            self.changed = true;
        }
    }

    /// Whether an expression evaluates to a function whose calls are tainted.
    fn tainted_fn_expr(&self, node: &SyntaxNode) -> bool {
        if let Some(fa) = node.cast::<ast::FieldAccess>()
            && is_namespace_member(Expr::FieldAccess(fa), &["query", "backlinks", "entry"])
        {
            return true;
        }
        if let Some(c) = node.cast::<ast::Closure>() {
            return self.tainted_expr(c.body().to_untyped());
        }
        if let Some(p) = node.cast::<ast::Parenthesized>() {
            return self.tainted_fn_expr(p.expr().to_untyped());
        }
        node.kind() == SyntaxKind::Ident && self.tainted_fns.contains(node.leaf_text().as_str())
    }

    /// Whether an expression's value may depend on a source.
    fn tainted_expr(&self, node: &SyntaxNode) -> bool {
        if let Some(c) = node.cast::<ast::FuncCall>() {
            if self.tainted_fn_expr(c.callee().to_untyped()) {
                return true;
            }
            let callee_part = match c.callee() {
                Expr::FieldAccess(fa) => self.tainted_expr(fa.target().to_untyped()),
                Expr::Ident(_) => false,
                other => self.tainted_expr(other.to_untyped()),
            };
            return callee_part || self.tainted_expr(c.args().to_untyped());
        }
        if node.cast::<ast::Closure>().is_some() {
            return false;
        }
        if let Some(fa) = node.cast::<ast::FieldAccess>()
            && is_namespace_member(Expr::FieldAccess(fa), &["query", "backlinks", "entry"])
        {
            return false;
        }
        if node.kind() == SyntaxKind::Ident && self.tainted.contains(node.leaf_text().as_str()) {
            // A field name (`x.name`) is not a variable reference.
            return true;
        }
        if let Some(fa) = node.cast::<ast::FieldAccess>() {
            return self.tainted_expr(fa.target().to_untyped());
        }
        if let Some(n) = node.cast::<ast::Named>() {
            return self.tainted_expr(n.expr().to_untyped());
        }
        node.children().any(|c| self.tainted_expr(c))
    }

    fn walk(&mut self, node: &SyntaxNode, control: bool) {
        crate::stack::guarded(64 * 1024, 1024 * 1024, |deep| {
            if !deep {
                self.walk_inner(node, control)
            }
        })
    }

    fn walk_inner(&mut self, node: &SyntaxNode, control: bool) {
        if let Some(l) = node.cast::<ast::LetBinding>() {
            match l.kind() {
                ast::LetBindingKind::Closure(name) => {
                    if let Some(Expr::Closure(c)) = l.init() {
                        if self.tainted_expr(c.body().to_untyped()) {
                            self.taint_fn(name.as_str());
                        }
                        self.walk(c.body().to_untyped(), control);
                    }
                }
                ast::LetBindingKind::Normal(p) => {
                    if let Some(init) = l.init() {
                        if self.tainted_expr(init.to_untyped()) || control {
                            for id in p.bindings() {
                                self.taint(id.as_str());
                            }
                        }
                        if self.tainted_fn_expr(init.to_untyped()) {
                            for id in p.bindings() {
                                self.taint_fn(id.as_str());
                            }
                        }
                        self.walk(init.to_untyped(), control);
                    }
                }
            }
            return;
        }
        if let Some(b) = node.cast::<ast::Binary>() {
            use ast::BinOp::*;
            if matches!(b.op(), Assign | AddAssign | SubAssign | MulAssign | DivAssign)
                && (self.tainted_expr(b.rhs().to_untyped()) || control)
                && let Some(root) = place_root(b.lhs())
            {
                self.taint(&root);
            }
        }
        if let Some(c) = node.cast::<ast::FuncCall>()
            && let Expr::FieldAccess(fa) = c.callee()
            && matches!(fa.field().as_str(), "push" | "insert")
            && (self.tainted_expr(c.args().to_untyped()) || control)
            && let Some(root) = place_root(fa.target())
        {
            self.taint(&root);
        }
        if let Some(f) = node.cast::<ast::ForLoop>() {
            let dep = self.tainted_expr(f.iterable().to_untyped()) || control;
            if dep {
                for id in f.pattern().bindings() {
                    self.taint(id.as_str());
                }
            }
            self.walk(f.iterable().to_untyped(), control);
            self.walk(f.body().to_untyped(), dep);
            return;
        }
        if let Some(w) = node.cast::<ast::WhileLoop>() {
            let dep = self.tainted_expr(w.condition().to_untyped()) || control;
            self.walk(w.condition().to_untyped(), control);
            self.walk(w.body().to_untyped(), dep);
            return;
        }
        if let Some(c) = node.cast::<ast::Conditional>() {
            let dep = self.tainted_expr(c.condition().to_untyped()) || control;
            self.walk(c.condition().to_untyped(), control);
            self.walk(c.if_body().to_untyped(), dep);
            if let Some(e) = c.else_body() {
                self.walk(e.to_untyped(), dep);
            }
            return;
        }
        // Sinks.
        if self.report {
            if let Some(c) = node.cast::<ast::FuncCall>()
                && is_namespace_member(c.callee(), &["meta", "kind"])
            {
                self.sink(c.args(), control, c.span());
            }
            if let Some(sr) = node.cast::<ast::SetRule>()
                && matches!(sr.target(), Expr::Ident(id) if id.as_str() == "document")
            {
                self.sink(sr.args(), control, sr.span());
            }
        }
        for c in node.children() {
            self.walk(c, control);
        }
    }

    fn sink(&mut self, args: ast::Args, control: bool, call_span: typst_syntax::Span) {
        let mut reported = false;
        for a in args.items() {
            let (node, what) = match a {
                ast::Arg::Named(n) => (n.expr().to_untyped(), format!("field `{}`", n.name().as_str())),
                ast::Arg::Pos(e) => (e.to_untyped(), "an argument".to_string()),
                ast::Arg::Spread(s) => (s.expr().to_untyped(), "spread arguments".to_string()),
            };
            if self.tainted_expr(node)
                && let Some(r) = self.parsed.range(node.span())
            {
                reported = true;
                self.diags.push(
                    Diagnostic::error(
                        codes::E_STRATIFY,
                        format!("metadata {what} depends on a query result; facts must not depend on queries"),
                    )
                    .with_span(helia_core::Span::new(self.parsed.id.clone(), r)),
                );
            }
        }
        if control
            && !reported
            && let Some(r) = self.parsed.range(call_span)
        {
            self.diags.push(
                Diagnostic::error(
                    codes::E_STRATIFY,
                    "metadata is declared under a condition or loop that depends on a query result",
                )
                .with_span(helia_core::Span::new(self.parsed.id.clone(), r)),
            );
        }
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
