//! Markup evaluation: typst markup nodes to [`Content`].

use std::sync::Arc;

use helia_core::{Block, Content, EntryId, EnumItem, Inline, Label, TermItem, Value, codes};
use typst_syntax::Span as TSpan;
use typst_syntax::ast::{self, AstNode, Expr};

use crate::content::{Builder, Piece, to_inlines};
use crate::eval::{Ctrl, Flow, R, Vm};
use crate::ops;
use crate::state::Check;

/// Evaluate a markup node sequence into content.
pub fn eval_markup(vm: &mut Vm, m: ast::Markup) -> R<Content> {
    let exprs: Vec<Expr> = m.exprs().collect();
    let mut b = Builder::new();
    eval_exprs(vm, &exprs, &mut b)?;
    Ok(b.finish())
}

/// Evaluate markup expressions into a builder. Show and set rules transform
/// the rest of the sequence.
pub fn eval_exprs(vm: &mut Vm, exprs: &[Expr], b: &mut Builder) -> R<()> {
    let mut i = 0;
    while i < exprs.len() {
        if vm.flow.is_some() {
            break;
        }
        let e = exprs[i];
        match e {
            Expr::ShowRule(s) => {
                let prepared = match crate::rules::prepare_show(vm, s) {
                    Ok(p) => Some(p),
                    Err(err) => {
                        push_error(vm, b, err);
                        None
                    }
                };
                let mut rest = Builder::new();
                eval_exprs(vm, &exprs[i + 1..], &mut rest)?;
                let content = rest.finish();
                match prepared {
                    Some(p) => match crate::rules::finish_show(vm, p, content) {
                        Ok(c) => b.content(c),
                        Err(err) => push_error(vm, b, err),
                    },
                    None => b.content(content),
                }
                return Ok(());
            }
            Expr::SetRule(s) => {
                let rule = match crate::rules::eval_set(vm, s) {
                    Ok(r) => r,
                    Err(err) => {
                        push_error(vm, b, err);
                        None
                    }
                };
                let mut rest = Builder::new();
                eval_exprs(vm, &exprs[i + 1..], &mut rest)?;
                let content = rest.finish();
                match rule {
                    Some(rule) => b.content(crate::rules::apply_set(vm, &rule, content)),
                    None => b.content(content),
                }
                return Ok(());
            }
            _ => {}
        }
        if let Err(err) = eval_one(vm, e, b) {
            if matches!(err, Ctrl::Silent) && vm.step_exhausted {
                return Err(err);
            }
            push_error(vm, b, err);
        }
        i += 1;
    }
    Ok(())
}

fn push_error(vm: &mut Vm, b: &mut Builder, err: Ctrl) {
    if let Some((code, message)) = vm.record(err) {
        b.inline(Inline::Error { code, message });
    }
}

/// Evaluate one markup expression into the builder.
fn eval_one(vm: &mut Vm, e: Expr, b: &mut Builder) -> R<()> {
    match e {
        Expr::Text(t) => b.inline(Inline::Text(Arc::from(t.get().as_str()))),
        Expr::Space(_) => b.space(),
        Expr::Linebreak(_) => b.inline(Inline::Break),
        Expr::Parbreak(_) => b.push(Piece::Parbreak),
        Expr::Escape(esc) => b.inline(Inline::text(esc.get().to_string())),
        Expr::Shorthand(s) => b.inline(Inline::text(s.get().to_string())),
        Expr::SmartQuote(q) => {
            let lang = match vm.st.meta.get(&helia_core::Symbol::new("lang")) {
                Some((Value::Str(s), _)) => Some(s.to_string()),
                _ => None,
            };
            let c = b.smart_quote(q.double(), lang.as_deref());
            b.inline(Inline::text(c));
        }
        Expr::Strong(s) => {
            vm.step(s.span())?;
            let inl = eval_inline_body(vm, s.body(), s.span(), "strong")?;
            b.inline(Inline::Strong(inl));
        }
        Expr::Emph(s) => {
            vm.step(s.span())?;
            let inl = eval_inline_body(vm, s.body(), s.span(), "emph")?;
            b.inline(Inline::Emph(inl));
        }
        Expr::Raw(r) => b.content(raw_content(vm, r)),
        Expr::Link(l) => b.inline(Inline::Link { url: l.get().to_string(), body: vec![] }),
        Expr::Label(l) => b.push(Piece::Label(Label::new(l.get()))),
        Expr::Ref(r) => {
            vm.step(r.span())?;
            let supplement = match r.supplement() {
                Some(cb) => Some(eval_inline_body(vm, cb.body(), cb.span(), "reference supplement")?),
                None => None,
            };
            let inl = reference(vm, r.target(), supplement, r.span());
            b.inline(inl);
        }
        Expr::Heading(h) => {
            vm.step(h.span())?;
            let (body, label) = eval_inline_with_label(vm, h.body(), h.span(), "heading")?;
            let level = h.depth().get().min(u8::MAX as usize) as u8;
            let blk = Block::Heading { level, body, numbering: None, outlined: true };
            b.push(Piece::Block(blk));
            if let Some(l) = label {
                b.push(Piece::Label(l));
            }
        }
        Expr::ListItem(li) => {
            vm.step(li.span())?;
            let body = item_body(vm, li.body())?;
            b.push(Piece::Block(Block::List { marker: None, tight: true, items: vec![body] }));
        }
        Expr::EnumItem(ei) => {
            vm.step(ei.span())?;
            let body = item_body(vm, ei.body())?;
            let number = ei.number();
            b.push(Piece::Block(Block::Enum {
                numbering: None,
                start: number.unwrap_or(1),
                tight: true,
                items: vec![EnumItem { number, body }],
            }));
        }
        Expr::TermItem(ti) => {
            vm.step(ti.span())?;
            let term = eval_inline_body(vm, ti.term(), ti.span(), "term")?;
            let description = item_body(vm, ti.description())?;
            b.push(Piece::Block(Block::Terms { tight: true, items: vec![TermItem { term, description }] }));
        }
        Expr::Equation(eq) => b.content(equation_content(vm, eq)?),
        // Embedded code.
        other => {
            let v = vm.eval(other)?;
            if let Some(Flow::Return(..)) = vm.flow
                && vm.call_depth == 0
            {
                let s = match vm.flow.take() {
                    Some(Flow::Return(_, s)) => s,
                    _ => other.span(),
                };
                return Err(vm.rt(s, "cannot return outside of function"));
            }
            splice_value(vm, v, b, other.span())?;
        }
    }
    Ok(())
}

/// Splice a value into markup (typst's display rules).
pub fn splice_value(vm: &mut Vm, v: Value, b: &mut Builder, span: TSpan) -> R<()> {
    match v {
        Value::Content(c) => {
            vm.charge(crate::content::size(&c), span)?;
            b.content(ops::unwrap_arc(c));
        }
        Value::Label(l) => b.push(Piece::Label(l)),
        // Kind and extern declarations are zero-width meta: a
        // bare `#helia.kind(..)` / `#helia.extern(..)` renders nothing.
        Value::Func(f) if matches!(f.repr, helia_core::FuncRepr::Kind(_) | helia_core::FuncRepr::Extern(_)) => {}
        other => b.content(ops::display(&other)),
    }
    Ok(())
}

/// Convert an arbitrary value to content.
pub fn value_to_content(vm: &mut Vm, v: Value, span: TSpan) -> R<Content> {
    let mut b = Builder::new();
    splice_value(vm, v, &mut b, span)?;
    Ok(b.finish())
}

/// Evaluate a single markup-only node (fallback for malformed trees).
pub fn eval_markup_node(vm: &mut Vm, e: Expr) -> R<Content> {
    let mut b = Builder::new();
    eval_one(vm, e, &mut b)?;
    Ok(b.finish())
}

/// Evaluate markup that must be inline (emphasis body, heading body, ...).
pub fn eval_inline_body(vm: &mut Vm, m: ast::Markup, span: TSpan, what: &str) -> R<Vec<Inline>> {
    let (v, label) = eval_inline_with_label(vm, m, span, what)?;
    if let Some(l) = label {
        // A label at the end of inline markup has no block to attach to.
        let _ = l;
    }
    Ok(v)
}

/// Evaluate inline markup, stripping a trailing label.
pub fn eval_inline_with_label(vm: &mut Vm, m: ast::Markup, span: TSpan, what: &str) -> R<(Vec<Inline>, Option<Label>)> {
    let mut exprs: Vec<Expr> = m.exprs().collect();
    while matches!(exprs.last(), Some(Expr::Space(_))) {
        exprs.pop();
    }
    let mut label = None;
    if let Some(Expr::Label(l)) = exprs.last() {
        label = Some(Label::new(l.get()));
        exprs.pop();
    }
    let mut b = Builder::new();
    eval_exprs(vm, &exprs, &mut b)?;
    let c = b.finish();
    match to_inlines(c) {
        Ok(v) => Ok((crate::content::trim_inlines(v), label)),
        Err(_) => {
            Err(vm.error(codes::E_CATEGORY, span, format!("block content cannot appear in {what} (inline-only)")))
        }
    }
}

/// A list/enum/term item body: inline when it is a single run, else blocks.
fn item_body(vm: &mut Vm, m: ast::Markup) -> R<Content> {
    let c = eval_markup(vm, m)?;
    Ok(match c {
        Content::Inline(v) => Content::Inline(crate::content::trim_inlines(v)),
        c => c,
    })
}

/// A reference `@target[supplement]`.
pub fn reference(vm: &mut Vm, target: &str, supplement: Option<Vec<Inline>>, span: TSpan) -> Inline {
    let helia_span = vm.span(span);
    let label = Label::new(target);
    if vm.st.local_labels.contains(&label) {
        vm.st.checks.push(Check::LocalLabel { label: label.clone(), span: helia_span });
        return Inline::LabelRef { label, supplement };
    }
    if let Some((id, lbl)) = target.split_once(':')
        && !id.is_empty()
        && !lbl.is_empty()
    {
        let id = EntryId::new(id);
        let lbl = Label::new(lbl);
        vm.st.checks.push(Check::Link { id: id.clone(), label: Some(lbl.clone()), span: helia_span });
        return Inline::EntryLink { id, label: Some(lbl), body: supplement };
    }
    let id = EntryId::new(target);
    if is_reference_entry(vm, &id) {
        vm.st.note_cite(&id);
        vm.st.checks.push(Check::Cite { key: id.clone(), span: helia_span });
        return Inline::Cite { key: id, supplement, rendered: None };
    }
    vm.st.checks.push(Check::Link { id: id.clone(), label: None, span: helia_span });
    Inline::EntryLink { id, label: None, body: supplement }
}

/// Whether an entry exists and has kind `reference`.
pub fn is_reference_entry(vm: &mut Vm, id: &EntryId) -> bool {
    vm.st.deps.entry_infos.insert(id.clone());
    vm.host.entry_info(id).is_some_and(|i| i.kind.as_ref().is_some_and(|k| k.as_str() == "reference"))
}

/// Raw text of a raw node.
pub fn raw_text(r: ast::Raw) -> String {
    let mut s = String::new();
    for (i, line) in r.lines().enumerate() {
        if i > 0 {
            s.push('\n');
        }
        s.push_str(line.get());
    }
    s
}

/// Content of a raw node.
pub fn raw_content(_vm: &mut Vm, r: ast::Raw) -> Content {
    let text: Arc<str> = raw_text(r).into();
    let lang = r.lang().map(|l| l.get().to_string());
    if r.block() {
        Content::Block(vec![Block::Raw { lang, text }])
    } else {
        Content::Inline(vec![Inline::RawSpan { lang, text }])
    }
}

/// Content of an equation: its math source, with the entry's math macros
/// expanded (see [`crate::mathexpand`]).
pub fn equation_content(vm: &mut Vm, eq: ast::Equation) -> R<Content> {
    let src: Arc<str> = Arc::from(crate::mathexpand::expand(vm, eq.body().to_untyped())?);
    Ok(if eq.block() { Content::Block(vec![Block::Math { src }]) } else { Content::Inline(vec![Inline::Math { src }]) })
}
