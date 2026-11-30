//! `#set` and `#show` rules (the supported subset).
//!
//! Both are implemented as transformations of "the rest" of the enclosing
//! markup or code sequence, which is where typst scopes them:
//!
//! - `set` fills unset fields of matching elements (inner rules win because
//!   they are applied first).
//! - `show sel: f` replaces each matching element `it` with `f(it)`, where
//!   `it` is content holding exactly that element (fields via `it.body`,
//!   `it.level`, `it.text`, `it.lang`, `it.dest`, `it.label`, ...).
//! - `show: f` calls `f(rest)`; `show: kind` applies a kind to the entry.

use std::sync::Arc;

use helia_core::{Block, Content, FuncRepr, Inline, Label, Symbol, TermItem, Value, codes};
use typst_syntax::Span as TSpan;
use typst_syntax::ast::{self, AstNode, Expr};

use crate::content::{to_blocks, to_inlines};
use crate::eval::{ArgList, Ctrl, R, Vm};
use crate::ops;

/// A supported set rule.
#[derive(Clone, Debug)]
pub enum SetRule {
    Heading {
        numbering: Option<String>,
    },
    Enum {
        numbering: Option<String>,
    },
    List {
        marker: Option<String>,
    },
    Raw {
        lang: Option<String>,
    },
    /// `set text(lang)`: recorded, no effect on the tree.
    Noop,
}

fn target_name(e: Expr) -> Option<String> {
    match e {
        Expr::Ident(i) => Some(i.as_str().to_string()),
        Expr::FieldAccess(fa) => target_name(fa.target()).map(|t| format!("{t}.{}", fa.field().as_str())),
        _ => None,
    }
}

/// Evaluate a set rule into a transformation (`None`: nothing to apply).
pub fn eval_set(vm: &mut Vm, s: ast::SetRule) -> R<Option<SetRule>> {
    if let Some(cond) = s.condition() {
        let c = vm.eval(cond)?;
        match c {
            Value::Bool(true) => {}
            Value::Bool(false) => return Ok(None),
            other => {
                return Err(vm.ty(cond.span(), format!("expected boolean, found {}", ops::long_name(&other))));
            }
        }
    }
    let target = s.target();
    let Some(name) = target_name(target) else {
        return Err(vm.unsupported(target.span(), "this set rule target"));
    };
    if !matches!(name.as_str(), "heading" | "enum" | "list" | "raw" | "text" | "document") {
        return Err(vm.unsupported(target.span(), &format!("`set {name}`")));
    }
    let args = vm.eval_args(s.args())?;
    let span = s.span();
    let check_only = |vm: &Vm, al: &ArgList, allowed: &[&str]| -> R<()> {
        for k in al.named.keys() {
            if !allowed.contains(&k.as_str()) {
                return Err(vm.unsupported(span, &format!("`set {name}({k})`")));
            }
        }
        if al.remaining() > 0 {
            return Err(vm.unsupported(span, &format!("positional arguments to `set {name}`")));
        }
        Ok(())
    };
    let mut al = ArgList::new(args, span);
    let opt_str = |vm: &Vm, v: Option<Value>, what: &str| -> R<Option<String>> {
        match v {
            None | Some(Value::None) => Ok(None),
            Some(Value::Str(s)) => Ok(Some(s.to_string())),
            Some(Value::Content(c)) => Ok(Some(c.plain_text())),
            Some(other) => Err(vm.unsupported(span, &format!("{what} of type {}", ops::long_name(&other)))),
        }
    };
    Ok(Some(match name.as_str() {
        "heading" => {
            check_only(vm, &al, &["numbering"])?;
            SetRule::Heading { numbering: opt_str(vm, al.named("numbering"), "heading numbering")? }
        }
        "enum" => {
            check_only(vm, &al, &["numbering"])?;
            SetRule::Enum { numbering: opt_str(vm, al.named("numbering"), "enum numbering")? }
        }
        "list" => {
            check_only(vm, &al, &["marker"])?;
            SetRule::List { marker: opt_str(vm, al.named("marker"), "list marker")? }
        }
        "raw" => {
            check_only(vm, &al, &["lang", "block"])?;
            SetRule::Raw { lang: opt_str(vm, al.named("lang"), "raw lang")? }
        }
        "text" => {
            check_only(vm, &al, &["lang"])?;
            if let Some(l) = al.named("lang") {
                let s = vm.span(span);
                vm.st.meta.entry(Symbol::new("lang")).or_insert((l, Some(s)));
            }
            SetRule::Noop
        }
        "document" => {
            check_only(vm, &al, &["title", "author", "date", "keywords", "description"])?;
            let named = al.take_named();
            let mut fields = helia_core::Args::default();
            for (k, v) in named {
                let key = if k.as_str() == "keywords" { Symbol::new("tags") } else { k };
                fields.named.insert(key, v);
            }
            if !vm.pure {
                crate::namespace::meta(vm, ArgList::new(fields, span))?;
            }
            return Ok(None);
        }
        other => return Err(vm.unsupported(target.span(), &format!("`set {other}`"))),
    }))
}

/// A set rule in a position where it has nothing to apply to.
pub fn check_set(vm: &mut Vm, s: ast::SetRule) -> R<()> {
    eval_set(vm, s).map(|_| ())
}

/// A show rule in a position where it has nothing to apply to.
pub fn check_show(vm: &mut Vm, s: ast::ShowRule) -> R<()> {
    apply_show(vm, s, Content::empty()).map(|_| ())
}

/// Apply a set rule to content.
pub fn apply_set(_vm: &mut Vm, rule: &SetRule, mut c: Content) -> Content {
    use helia_core::content::Walk;
    match rule {
        SetRule::Heading { numbering: Some(n) } => c.walk_blocks(&mut |b| {
            if let Block::Heading { numbering, .. } = b
                && numbering.is_none()
            {
                *numbering = Some(n.clone());
            }
        }),
        SetRule::Enum { numbering: Some(n) } => c.walk_blocks(&mut |b| {
            if let Block::Enum { numbering, .. } = b
                && numbering.is_none()
            {
                *numbering = Some(n.clone());
            }
        }),
        SetRule::List { marker: Some(m) } => c.walk_blocks(&mut |b| {
            if let Block::List { marker, .. } = b
                && marker.is_none()
            {
                *marker = Some(m.clone());
            }
        }),
        SetRule::Raw { lang: Some(l) } => {
            c.walk_blocks(&mut |b| {
                if let Block::Raw { lang, .. } = b
                    && lang.is_none()
                {
                    *lang = Some(l.clone());
                }
            });
            c.walk_inlines(&mut |i| {
                if let Inline::RawSpan { lang, .. } = i
                    && lang.is_none()
                {
                    *lang = Some(l.clone());
                }
            });
        }
        _ => {}
    }
    c
}

// ------------------------------------------------------------------ show

/// What a show rule selects.
#[derive(Clone, Debug)]
pub enum Selector {
    Heading { level: Option<u8> },
    Raw { lang: Option<String> },
    Link,
    Emph,
    Strong,
    Label(Label),
}

/// What a show rule does with a match.
#[derive(Clone)]
enum Transform {
    Func(Arc<helia_core::Func>),
    Replace(Content),
}

/// A show rule whose selector and transform have been evaluated.
pub enum Prepared {
    /// `show: kind` (already applied to the entry).
    Kind,
    /// `show: set ..`.
    Set(Option<SetRule>),
    /// `show: f`.
    Call(Arc<helia_core::Func>, TSpan),
    /// `show: [content]`.
    Replace(Content),
    /// `show sel: f`.
    Rule(Box<ShowCx>),
}

/// Evaluate a show rule's selector and transform (before the rest of the
/// sequence is evaluated, as in typst). `show: kind` applies the kind here.
pub fn prepare_show(vm: &mut Vm, s: ast::ShowRule) -> R<Prepared> {
    let transform = s.transform();
    let Some(sel_expr) = s.selector() else {
        if let Expr::SetRule(set) = transform {
            return Ok(Prepared::Set(eval_set(vm, set)?));
        }
        let f = vm.eval(transform)?;
        return match f {
            Value::Func(func) => {
                if let FuncRepr::Kind(k) = &func.repr {
                    if !vm.pure {
                        crate::namespace::apply_kind(vm, k.clone(), transform.span())?;
                    }
                    return Ok(Prepared::Kind);
                }
                Ok(Prepared::Call(func, s.span()))
            }
            Value::Content(c) => Ok(Prepared::Replace((*c).clone())),
            Value::Str(t) => Ok(Prepared::Replace(Content::text(&*t))),
            Value::None => Ok(Prepared::Replace(Content::empty())),
            other => {
                Err(vm.ty(transform.span(), format!("expected function or content, found {}", ops::long_name(&other))))
            }
        };
    };
    let selector = eval_selector(vm, sel_expr)?;
    if let Expr::SetRule(set) = transform {
        return Err(vm.unsupported(set.span(), "a show-set rule (`show sel: set ..`)"));
    }
    let t = match vm.eval(transform)? {
        Value::Func(f) => Transform::Func(f),
        Value::Content(c) => Transform::Replace((*c).clone()),
        Value::Str(t) => Transform::Replace(Content::text(&*t)),
        Value::None => Transform::Replace(Content::empty()),
        other => {
            return Err(
                vm.ty(transform.span(), format!("expected function or content, found {}", ops::long_name(&other)))
            );
        }
    };
    Ok(Prepared::Rule(Box::new(ShowCx { selector, transform: t, span: s.span() })))
}

/// Apply a prepared show rule to the rest of the sequence.
pub fn finish_show(vm: &mut Vm, p: Prepared, rest: Content) -> R<Content> {
    match p {
        Prepared::Kind => Ok(rest),
        Prepared::Set(Some(rule)) => Ok(apply_set(vm, &rule, rest)),
        Prepared::Set(None) => Ok(rest),
        Prepared::Call(func, span) => {
            let args = helia_core::Args { pos: vec![Value::content(rest)], named: Default::default() };
            let v = vm.call_func(&func, args, span)?;
            crate::markup::value_to_content(vm, v, span)
        }
        Prepared::Replace(c) => Ok(c),
        Prepared::Rule(mut cx) => Ok(cx.content(vm, rest)),
    }
}

/// Apply a show rule to the rest of a sequence.
pub fn apply_show(vm: &mut Vm, s: ast::ShowRule, rest: Content) -> R<Content> {
    let p = prepare_show(vm, s)?;
    finish_show(vm, p, rest)
}

/// Parse a show-rule selector expression.
fn eval_selector(vm: &mut Vm, e: Expr) -> R<Selector> {
    if let Expr::Label(l) = e {
        return Ok(Selector::Label(Label::new(l.get())));
    }
    if let Expr::Str(_) = e {
        return Err(vm.unsupported(e.span(), "a text show rule (`show \"..\": ..`)"));
    }
    let v = vm.eval(e)?;
    selector_of(vm, &v, e.span())
}

fn selector_of(vm: &mut Vm, v: &Value, span: TSpan) -> R<Selector> {
    match v {
        Value::Label(l) => Ok(Selector::Label(l.clone())),
        Value::Func(f) => match &f.repr {
            FuncRepr::Builtin(n) => match n.as_str() {
                "heading" => Ok(Selector::Heading { level: None }),
                "raw" => Ok(Selector::Raw { lang: None }),
                "link" => Ok(Selector::Link),
                "emph" => Ok(Selector::Emph),
                "strong" => Ok(Selector::Strong),
                other => Err(vm.unsupported(span, &format!("`show {other}` rules"))),
            },
            FuncRepr::Bound { method, receiver } if method.as_str() == "selector.where" => {
                let Value::Array(parts) = receiver else { return Err(vm.rt(span, "malformed selector")) };
                let (Some(base), Some(Value::Dict(fields))) = (parts.first(), parts.get(1)) else {
                    return Err(vm.rt(span, "malformed selector"));
                };
                let mut sel = selector_of(vm, base, span)?;
                for (k, fv) in fields.iter() {
                    match (&mut sel, &**k, fv) {
                        (Selector::Heading { level }, "level" | "depth", Value::Int(n)) => {
                            *level = Some((*n).clamp(0, 255) as u8)
                        }
                        (Selector::Raw { lang }, "lang", Value::Str(s)) => *lang = Some(s.to_string()),
                        _ => return Err(vm.unsupported(span, &format!("selector field `{k}`"))),
                    }
                }
                Ok(sel)
            }
            _ => Err(vm.unsupported(span, "this show rule selector")),
        },
        _ => Err(vm.unsupported(span, &format!("a {} as show rule selector", ops::long_name(v)))),
    }
}

pub struct ShowCx {
    selector: Selector,
    transform: Transform,
    span: TSpan,
}

impl ShowCx {
    fn apply(&mut self, vm: &mut Vm, it: Content) -> R<Content> {
        match &self.transform {
            Transform::Replace(c) => Ok(c.clone()),
            Transform::Func(f) => {
                let f = f.clone();
                let args = helia_core::Args { pos: vec![Value::content(it)], named: Default::default() };
                let v = vm.call_func(&f, args, self.span)?;
                crate::markup::value_to_content(vm, v, self.span)
            }
        }
    }

    fn content(&mut self, vm: &mut Vm, c: Content) -> Content {
        match c {
            Content::Block(bs) => Content::Block(self.blocks(vm, bs)),
            Content::Inline(is) => Content::Inline(self.inlines(vm, is)),
        }
    }

    fn blocks(&mut self, vm: &mut Vm, bs: Vec<Block>) -> Vec<Block> {
        let mut out = Vec::with_capacity(bs.len());
        for b in bs {
            let b = self.block_children(vm, b);
            if self.matches_block(&b) {
                match self.apply(vm, Content::Block(vec![b])) {
                    Ok(c) => out.extend(to_blocks(c)),
                    Err(e) => out.push(error_block(vm, e)),
                }
            } else {
                out.push(b);
            }
        }
        out
    }

    fn matches_block(&self, b: &Block) -> bool {
        match (&self.selector, b) {
            (Selector::Heading { level }, Block::Heading { level: l, .. }) => level.is_none_or(|x| x == *l),
            (Selector::Raw { lang }, Block::Raw { lang: l, .. }) => lang.is_none() || lang == l,
            (Selector::Label(sel), Block::Labelled { label, .. }) => sel == label,
            _ => false,
        }
    }

    fn matches_inline(&self, i: &Inline) -> bool {
        match (&self.selector, i) {
            (Selector::Raw { lang }, Inline::RawSpan { lang: l, .. }) => lang.is_none() || lang == l,
            (Selector::Link, Inline::Link { .. } | Inline::EntryLink { .. }) => true,
            (Selector::Emph, Inline::Emph(_)) => true,
            (Selector::Strong, Inline::Strong(_)) => true,
            _ => false,
        }
    }

    fn block_children(&mut self, vm: &mut Vm, b: Block) -> Block {
        match b {
            Block::Paragraph(v) => Block::Paragraph(self.inlines(vm, v)),
            Block::Heading { level, body, numbering, outlined } => {
                Block::Heading { level, body: self.inlines(vm, body), numbering, outlined }
            }
            Block::List { marker, tight, items } => {
                Block::List { marker, tight, items: items.into_iter().map(|c| self.content(vm, c)).collect() }
            }
            Block::Enum { numbering, start, tight, items } => Block::Enum {
                numbering,
                start,
                tight,
                items: items
                    .into_iter()
                    .map(|i| helia_core::EnumItem { number: i.number, body: self.content(vm, i.body) })
                    .collect(),
            },
            Block::Terms { tight, items } => Block::Terms {
                tight,
                items: items
                    .into_iter()
                    .map(|t| TermItem { term: self.inlines(vm, t.term), description: self.content(vm, t.description) })
                    .collect(),
            },
            Block::Quote { attribution, body } => {
                Block::Quote { attribution: attribution.map(|a| self.inlines(vm, a)), body: self.content(vm, body) }
            }
            Block::Figure { body, caption, kind } => {
                Block::Figure { body: self.content(vm, body), caption: caption.map(|c| self.inlines(vm, c)), kind }
            }
            Block::Table { columns, header, rows } => Block::Table {
                columns,
                header: header.map(|h| h.into_iter().map(|c| self.content(vm, c)).collect()),
                rows: rows.into_iter().map(|r| r.into_iter().map(|c| self.content(vm, c)).collect()).collect(),
            },
            Block::Group { role, attrs, body } => Block::Group { role, attrs, body: self.content(vm, body) },
            Block::Html { tag, attrs, body } => Block::Html { tag, attrs, body: self.content(vm, body) },
            Block::Widget { name, props, slot } => {
                Block::Widget { name, props, slot: slot.map(|s| self.content(vm, s)) }
            }
            Block::Labelled { label, body } => {
                let inner = self.block_children(vm, *body);
                if !matches!(self.selector, Selector::Label(_)) && self.matches_block(&inner) {
                    match self.apply(vm, Content::Block(vec![inner])) {
                        Ok(c) => {
                            let mut bs = to_blocks(c);
                            if bs.len() == 1 {
                                let Some(b) = bs.pop() else { return Block::Rule };
                                return crate::content::label_block(b, label);
                            }
                            return Block::Labelled {
                                label,
                                body: Box::new(Block::Group {
                                    role: Symbol::new("show"),
                                    attrs: vec![],
                                    body: Content::Block(bs),
                                }),
                            };
                        }
                        Err(e) => return error_block(vm, e),
                    }
                }
                Block::Labelled { label, body: Box::new(inner) }
            }
            other => other,
        }
    }

    fn inlines(&mut self, vm: &mut Vm, is: Vec<Inline>) -> Vec<Inline> {
        let mut out = Vec::with_capacity(is.len());
        for i in is {
            let i = self.inline_children(vm, i);
            if self.matches_inline(&i) {
                match self.apply(vm, Content::Inline(vec![i])) {
                    Ok(c) => match to_inlines(c) {
                        Ok(v) => {
                            for x in v {
                                crate::content::push_inline(&mut out, x);
                            }
                        }
                        Err(_) => {
                            let e = vm.error(
                                codes::E_CATEGORY,
                                self.span,
                                "show rule produced block content for an inline element",
                            );
                            out.push(error_inline(vm, e));
                        }
                    },
                    Err(e) => out.push(error_inline(vm, e)),
                }
            } else {
                out.push(i);
            }
        }
        out
    }

    fn inline_children(&mut self, vm: &mut Vm, i: Inline) -> Inline {
        match i {
            Inline::Emph(v) => Inline::Emph(self.inlines(vm, v)),
            Inline::Strong(v) => Inline::Strong(self.inlines(vm, v)),
            Inline::Link { url, body } => Inline::Link { url, body: self.inlines(vm, body) },
            Inline::EntryLink { id, label, body } => {
                Inline::EntryLink { id, label, body: body.map(|b| self.inlines(vm, b)) }
            }
            Inline::Span { role, attrs, body } => Inline::Span { role, attrs, body: self.inlines(vm, body) },
            Inline::Html { tag, attrs, body } => Inline::Html { tag, attrs, body: self.inlines(vm, body) },
            Inline::Footnote(c) => Inline::Footnote(self.content(vm, c)),
            other => other,
        }
    }
}

fn error_block(vm: &mut Vm, e: Ctrl) -> Block {
    match vm.record(e) {
        Some((code, message)) => Block::Error { code, message },
        None => Block::Error { code: codes::E_RUNTIME.into(), message: "error".into() },
    }
}

fn error_inline(vm: &mut Vm, e: Ctrl) -> Inline {
    match vm.record(e) {
        Some((code, message)) => Inline::Error { code, message },
        None => Inline::Error { code: codes::E_RUNTIME.into(), message: "error".into() },
    }
}
