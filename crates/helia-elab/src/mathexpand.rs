//! Math macros: an entry's functions and values used inside `$..$`.
//!
//! Math is typst source compiled by the `typst-math` extern, which knows
//! nothing of the entry's bindings. As in Forester's TeX mode, a formula is
//! expanded here first, during elaboration: a call `name(..)` or a bare
//! `name` that resolves to a binding in scope (a user closure or value, never
//! a builtin), and embedded code `#expr` headed by such a binding, is
//! evaluated and its result spliced back as typst math source. Everything
//! else is left verbatim, so the extern still receives one plain formula and
//! its cache is keyed by the expanded text.
//!
//! Arguments of a macro call are math content (`Inline::Math`), except an
//! argument that is exactly one embedded expression (`#12pt`), which keeps
//! its value. A macro's result must be math, text or a number.

use std::sync::Arc;

use helia_core::{Args, Block, Content, Inline, Symbol, Value};
use typst_syntax::ast::Expr;
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::eval::{R, Vm};

/// The expanded typst source of an equation body.
pub fn expand(vm: &mut Vm, body: &SyntaxNode) -> R<String> {
    let mut out = String::with_capacity(body.len());
    let kids: Vec<&SyntaxNode> = body.children().collect();
    seq(vm, &kids, SyntaxKind::Math, &mut out)?;
    Ok(out)
}

/// Expand a run of sibling nodes (pairing each `#` with its expression).
fn seq(vm: &mut Vm, kids: &[&SyntaxNode], parent: SyntaxKind, out: &mut String) -> R<()> {
    let mut i = 0;
    while i < kids.len() {
        let k = kids[i];
        // The first child of an attachment is its base.
        let base = i == 0 && parent == SyntaxKind::MathAttach;
        if k.kind() == SyntaxKind::Hash
            && let Some(e) = kids.get(i + 1)
        {
            if bound(vm, code_head(e))
                || (!matches!(e.kind(), SyntaxKind::FuncCall | SyntaxKind::FieldAccess) && any_bound(vm, e))
            {
                let v = eval_code(vm, e)?;
                splice(vm, v, parent, base, e, out)?;
            } else {
                out.push_str(k.leaf_text());
                out.push_str(&e.full_text());
            }
            i += 2;
            continue;
        }
        node(vm, k, parent, base, out)?;
        i += 1;
    }
    Ok(())
}

fn node(vm: &mut Vm, n: &SyntaxNode, parent: SyntaxKind, base: bool, out: &mut String) -> R<()> {
    match n.kind() {
        SyntaxKind::MathCall => {
            let callee = n.children().next();
            if let Some(c) = callee.filter(|c| c.kind() == SyntaxKind::MathIdent)
                && bound(vm, Some(c.leaf_text().as_str()))
                && let Some(Value::Func(f)) = vm.lookup(c.leaf_text(), c.span())?
            {
                let args = match n.children().last() {
                    Some(a) if a.kind() == SyntaxKind::MathArgs => math_args(vm, a)?,
                    _ => Args::default(),
                };
                let v = vm.call_func(&f, args, n.span())?;
                return splice(vm, v, parent, base, n, out);
            }
        }
        SyntaxKind::MathIdent => {
            if bound(vm, Some(n.leaf_text().as_str()))
                && let Some(v) = vm.lookup(n.leaf_text(), n.span())?
                && !matches!(v, Value::Func(_))
            {
                return splice(vm, v, parent, base, n, out);
            }
        }
        // `arrow.r`, `sym.star`: typst's own names.
        SyntaxKind::MathFieldAccess => {
            out.push_str(&n.full_text());
            return Ok(());
        }
        _ => {}
    }
    if n.children().len() == 0 {
        out.push_str(n.leaf_text());
        return Ok(());
    }
    let kids: Vec<&SyntaxNode> = n.children().collect();
    seq(vm, &kids, n.kind(), out)
}

/// Arguments of a macro call: `(a, b, name: c)`.
fn math_args(vm: &mut Vm, a: &SyntaxNode) -> R<Args> {
    let mut args = Args::default();
    let mut group: Vec<&SyntaxNode> = Vec::new();
    let kids: Vec<&SyntaxNode> = a.children().collect();
    for k in kids {
        match k.kind() {
            SyntaxKind::LeftParen => {}
            SyntaxKind::Comma | SyntaxKind::RightParen => {
                push_arg(vm, &group, &mut args)?;
                group.clear();
            }
            SyntaxKind::Semicolon => {
                return Err(vm.ty(k.span(), "two-dimensional arguments are not supported in a math macro call"));
            }
            _ => group.push(k),
        }
    }
    if !group.is_empty() {
        push_arg(vm, &group, &mut args)?;
    }
    Ok(args)
}

fn push_arg(vm: &mut Vm, group: &[&SyntaxNode], args: &mut Args) -> R<()> {
    let group = trim(group);
    if let [n] = group {
        match n.kind() {
            SyntaxKind::Named => {
                let kids: Vec<&SyntaxNode> = n.children().collect();
                let name = kids.first().map(|k| k.leaf_text().clone()).unwrap_or_default();
                let rest =
                    kids.iter().position(|k| k.kind() == SyntaxKind::Colon).map_or(&kids[..0], |p| &kids[p + 1..]);
                let v = arg_value(vm, trim(rest))?;
                args.named.insert(Symbol::new(name.as_str()), v);
                return Ok(());
            }
            SyntaxKind::Spread => {
                return Err(vm.ty(n.span(), "spread arguments are not supported in a math macro call"));
            }
            // A single node may itself be a `Math` run: use its children.
            SyntaxKind::Math => {
                let kids: Vec<&SyntaxNode> = n.children().collect();
                let v = arg_value(vm, trim(&kids))?;
                args.pos.push(v);
                return Ok(());
            }
            _ => {}
        }
    }
    if group.is_empty() && args.pos.is_empty() && args.named.is_empty() {
        return Ok(()); // `f()`
    }
    let v = arg_value(vm, group)?;
    args.pos.push(v);
    Ok(())
}

/// One argument: an embedded expression keeps its value, anything else is
/// (expanded) math content.
fn arg_value(vm: &mut Vm, nodes: &[&SyntaxNode]) -> R<Value> {
    if let [h, e] = nodes
        && h.kind() == SyntaxKind::Hash
    {
        return eval_code(vm, e);
    }
    let mut src = String::new();
    seq(vm, nodes, SyntaxKind::Math, &mut src)?;
    Ok(math_value(src))
}

fn math_value(src: String) -> Value {
    Value::content(Content::Inline(vec![Inline::Math { src: Arc::from(src) }]))
}

fn trim<'a, 'b>(nodes: &'b [&'a SyntaxNode]) -> &'b [&'a SyntaxNode] {
    let triv = |n: &&SyntaxNode| n.kind().is_trivia() || n.kind() == SyntaxKind::Space;
    let s = nodes.iter().position(|n| !triv(n)).unwrap_or(nodes.len());
    let e = nodes.iter().rposition(|n| !triv(n)).map_or(s, |p| p + 1);
    &nodes[s..e]
}

fn eval_code(vm: &mut Vm, e: &SyntaxNode) -> R<Value> {
    match e.cast::<Expr>() {
        Some(x) => vm.eval(x),
        None => Err(vm.ty(e.span(), "expected an expression")),
    }
}

/// Is `name` bound in the entry's scopes (a user binding, not a builtin)?
fn bound(vm: &Vm, name: Option<&str>) -> bool {
    name.is_some_and(|n| vm.scopes.contains(n))
}

/// Does a compound expression (`#(x * n)`, `#{ .. }`) mention a user binding?
fn any_bound(vm: &Vm, e: &SyntaxNode) -> bool {
    if e.kind() == SyntaxKind::Ident {
        return vm.scopes.contains(e.leaf_text());
    }
    e.children().any(|c| any_bound(vm, c))
}

/// The identifier an embedded expression starts from: `c`, `f(..)`, `m.x`.
fn code_head(e: &SyntaxNode) -> Option<&str> {
    match e.kind() {
        SyntaxKind::Ident => Some(e.leaf_text().as_str()),
        SyntaxKind::FuncCall | SyntaxKind::FieldAccess => e.children().next().and_then(code_head),
        _ => None,
    }
}

/// Append a macro's result as math source; operands of scripts, fractions
/// and roots are parenthesized unless atomic (typst drops those parens).
/// The base of an attachment keeps its parens in typst, so a base that is
/// one syntactic unit (`class(..)`, `"Day"`) is spliced bare instead.
fn splice(vm: &mut Vm, v: Value, parent: SyntaxKind, base: bool, at: &SyntaxNode, out: &mut String) -> R<()> {
    let Some(src) = to_math(&v) else {
        return Err(vm.ty(
            at.span(),
            format!("a math macro must produce math, text or a number, not {}", crate::ops::long_name(&v)),
        ));
    };
    if base && single_unit(&src) {
        out.push_str(src.trim());
        return Ok(());
    }
    let wrap = matches!(parent, SyntaxKind::MathAttach | SyntaxKind::MathFrac | SyntaxKind::MathRoot)
        && !src.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '_');
    if wrap {
        out.push('(');
        out.push_str(&src);
        out.push(')');
    } else {
        out.push_str(&src);
    }
    Ok(())
}

/// Does `src` parse as one math node that a following `_`/`^` attaches to
/// as a whole?
fn single_unit(src: &str) -> bool {
    let root = typst_syntax::parse_math(src.trim());
    if root.diagnosis().errors {
        return false;
    }
    let mut kids = root.children().filter(|k| !k.kind().is_trivia() && k.kind() != SyntaxKind::Space);
    match (kids.next(), kids.next()) {
        (Some(k), None) => !matches!(
            k.kind(),
            SyntaxKind::MathAttach | SyntaxKind::MathPrimes | SyntaxKind::MathFrac | SyntaxKind::MathRoot
        ),
        _ => false,
    }
}

fn to_math(v: &Value) -> Option<String> {
    match v {
        Value::None => Some(String::new()),
        Value::Int(i) => Some(i.to_string()),
        Value::Float(f) => Some(f.to_string()),
        Value::Str(s) => Some(quote(s)),
        Value::Content(c) => {
            let mut s = String::new();
            match &**c {
                Content::Inline(xs) => {
                    for x in xs {
                        inline(x, &mut s)?;
                    }
                }
                Content::Block(bs) => {
                    for b in bs {
                        match b {
                            Block::Math { src } => s.push_str(src),
                            Block::Paragraph(xs) => {
                                for x in xs {
                                    inline(x, &mut s)?;
                                }
                            }
                            _ => return None,
                        }
                    }
                }
            }
            Some(s)
        }
        _ => None,
    }
}

fn inline(x: &Inline, s: &mut String) -> Option<()> {
    match x {
        Inline::Math { src } => s.push_str(src),
        Inline::Text(t) if t.trim().is_empty() => s.push(' '),
        Inline::Text(t) => s.push_str(&quote(t)),
        _ => return None,
    }
    Some(())
}

fn quote(t: &str) -> String {
    let mut q = String::with_capacity(t.len() + 2);
    q.push('"');
    for c in t.chars() {
        if c == '"' || c == '\\' {
            q.push('\\');
        }
        q.push(c);
    }
    q.push('"');
    q
}
