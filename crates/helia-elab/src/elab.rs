//! Entry elaboration: evaluate, validate metadata, extract facts, and (in the
//! second pass) check references, render citations and apply layouts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use helia_core::content::Walk;
use helia_core::{
    Block, Content, Diagnostic, EntryId, Fact, FieldType, Host, Inline, KindSpec, Label, Module, Pass, Symbol, Target,
    Term, TocItem, Value, codes,
};
use typst_syntax::ast::{self, AstNode};
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::eval::{Ctrl, Flow, Slot, Vm};
use crate::source::Parsed;
use crate::state::Check;

/// Options for [`crate::elaborate_with`].
#[derive(Clone, Debug)]
pub struct ElabOptions {
    /// Warn (`W-UNKNOWN-FIELD`) on metadata fields the kind does not declare.
    pub strict: bool,
    /// Evaluation step budget (`E-STEP-LIMIT` when exceeded).
    pub step_limit: u64,
    /// Run type inference and the stratification check.
    pub check_types: bool,
}

impl Default for ElabOptions {
    fn default() -> Self {
        ElabOptions { strict: false, step_limit: crate::eval::DEFAULT_STEP_LIMIT, check_types: true }
    }
}

/// Labels attached in markup anywhere in a syntax tree.
pub fn prescan_labels(node: &SyntaxNode, out: &mut BTreeSet<Label>) {
    // Only labels attached in markup define local labels; a label literal in
    // code (`#let l = <t-0002:sec>`, `#show <x>: ..`) is a value (B-04).
    let in_markup = node.kind() == SyntaxKind::Markup;
    for c in node.children() {
        if c.kind() == SyntaxKind::Label {
            if in_markup {
                let t = c.leaf_text();
                out.insert(Label::new(t.trim_start_matches('<').trim_end_matches('>')));
            }
        } else {
            prescan_labels(c, out);
        }
    }
}

fn toc_value(items: &[TocItem], page: &EntryId) -> Value {
    Value::array(items.iter().map(|t| {
        Value::dict([
            (Arc::from("entry"), Value::str(t.entry.as_str())),
            (Arc::from("label"), t.label.as_ref().map(|l| Value::str(l.as_str())).unwrap_or(Value::None)),
            (Arc::from("level"), Value::Int(t.level as i64)),
            (Arc::from("title"), Value::content(t.title.clone())),
            (Arc::from("anchor"), Value::str(t.anchor(page))),
            (Arc::from("children"), toc_value(&t.children, page)),
        ])
    }))
}

/// Elaborate one entry.
pub fn run(host: &dyn Host, id: &EntryId, src: &str, pass: Pass, opts: &ElabOptions) -> Module {
    let parsed = Parsed::new(id, src);
    run_parsed(host, parsed, pass, opts)
}

pub fn run_parsed(host: &dyn Host, parsed: Arc<Parsed>, pass: Pass, opts: &ElabOptions) -> Module {
    let id = parsed.id.clone();
    let mut vm = Vm::new(host, pass, parsed.clone());
    vm.step_limit = opts.step_limit;
    vm.st.strict = opts.strict;
    prescan_labels(parsed.source.root(), &mut vm.st.local_labels);

    // Syntax errors.
    for e in parsed.source.root().errors_and_warnings().0 {
        let span = parsed.diag_span(e.span);
        vm.diags.push(Diagnostic::error(codes::E_SYNTAX, e.message.to_string()).with_span(span));
    }

    // Static checks.
    if opts.check_types {
        let (_, tdiags) = crate::infer::check_parsed(host, &parsed);
        vm.diags.extend(tdiags);
        vm.diags.extend(crate::stratify::check(host, &parsed));
    }

    if let Pass::Render { .. } = pass {
        vm.st.toc = Some(toc_value(&host.toc(&id), &id));
    }

    // Evaluate the body.
    let body = match parsed.source.root().cast::<ast::Markup>() {
        Some(m) => match crate::markup::eval_markup(&mut vm, m) {
            Ok(c) => c,
            Err(e) => {
                let mut c = Content::Block(vec![]);
                if let Some((code, message)) = vm.record(e) {
                    c = Content::Block(vec![Block::Error { code, message }]);
                }
                c
            }
        },
        None => Content::empty(),
    };
    if let Some(f) = vm.flow.take() {
        let (s, what) = match f {
            Flow::Break(s) => (s, "cannot break outside of loop"),
            Flow::Continue(s) => (s, "cannot continue outside of loop"),
            Flow::Return(_, s) => (s, "cannot return outside of function"),
        };
        vm.report(codes::E_RUNTIME, s, what);
    }
    let mut body = Content::Block(crate::content::to_blocks(body));

    // Exports and unused imports (root scope).
    let mut exports = BTreeMap::new();
    let mut unused = Vec::new();
    let mut reexports = Vec::new();
    if let Some(root) = vm.scopes.frames.first() {
        for (name, slot) in &root.vars {
            match slot {
                Slot::Val(v) if !name.starts_with('_') => {
                    exports.insert(Symbol::new(name.as_str()), v.clone());
                }
                Slot::Import(imp) if imp.export => reexports.push((name.clone(), imp.clone())),
                Slot::Import(imp) if imp.explicit && !imp.used => unused.push((name.clone(), imp.span)),
                _ => {}
            }
        }
    }
    for (name, span) in unused {
        vm.warn(codes::W_UNUSED_IMPORT, span, format!("unused import `{name}`"));
    }
    // `#export`ed names: their values, depending on the definitions they re-export.
    for (name, imp) in reexports {
        let v = match imp.value {
            Some(v) => Ok(v),
            None => vm.host.resolve_import(&imp.entry, &imp.name),
        };
        match v {
            Ok(v) => {
                vm.st.deps.imports.insert((imp.entry, imp.name));
                exports.insert(Symbol::new(name.as_str()), v);
            }
            Err(mut d) => {
                if d.span.is_none() {
                    d.span = Some(vm.span(imp.span));
                }
                vm.diags.push(d);
            }
        }
    }
    vm.st.definitions = definitions_value(parsed.source.root(), &exports);

    // Metadata and facts.
    let kind = crate::kind::finalize_meta(&mut vm);
    let mut facts = extract_facts(&mut vm, &body, kind.as_deref());
    facts.extend(work_facts(&mut vm, kind.as_deref()));
    facts.sort();
    facts.dedup();
    if let Some(b) = kind.as_ref().and_then(|k| byline(&mut vm, k)) {
        facts.push(Fact::new("byline", vec![Term::Entry(vm.st.id.clone()), Term::Content(Arc::new(b.clone()))]));
        facts.sort();
        vm.st.byline = Some(b);
    }

    let mut page = None;
    let mut transcluded = None;
    if let Pass::Render { target } = pass {
        check_references(&mut vm);
        let labels = render_citations(&mut vm, &mut body);
        let (p, t) = apply_layouts(&mut vm, kind.as_ref(), &body, target);
        let mut p = p;
        let mut t = t;
        if let Some(l) = &labels {
            fill_cites(&mut p, l);
            fill_cites(&mut t, l);
        }
        page = Some(p);
        transcluded = Some(t);
    }

    let meta = vm.st.meta.iter().map(|(k, (v, _))| (k.clone(), v.clone())).collect();
    let mut diagnostics = std::mem::take(&mut vm.diags);
    normalize_diags(&mut diagnostics);
    Module {
        id,
        exports,
        kind: vm.st.kind.as_ref().map(|(k, _)| k.name.clone()),
        kind_spec: kind,
        meta,
        facts,
        deps: std::mem::take(&mut vm.st.deps),
        body,
        page,
        transcluded,
        diagnostics,
    }
}

/// Deduplicate by (code, span) and sort by position.
pub fn normalize_diags(d: &mut Vec<Diagnostic>) {
    let mut seen = BTreeSet::new();
    d.retain(|x| {
        seen.insert((
            x.code.to_string(),
            x.span.clone(),
            if x.span.is_none() { x.message.clone() } else { String::new() },
        ))
    });
    d.sort_by(|a, b| {
        let ka = a.span.as_ref().map(|s| (s.range.start, s.range.end)).unwrap_or((usize::MAX, 0));
        let kb = b.span.as_ref().map(|s| (s.range.start, s.range.end)).unwrap_or((usize::MAX, 0));
        ka.cmp(&kb).then_with(|| a.code.cmp(&b.code))
    });
}

// ------------------------------------------------------------------ visiting

/// A read-only visit over every block and inline.
pub fn visit(c: &Content, f: &mut dyn FnMut(Node)) {
    match c {
        Content::Block(bs) => bs.iter().for_each(|b| visit_block(b, f)),
        Content::Inline(is) => is.iter().for_each(|i| visit_inline(i, f)),
    }
}

pub enum Node<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
}

fn visit_inlines(v: &[Inline], f: &mut dyn FnMut(Node)) {
    v.iter().for_each(|i| visit_inline(i, f));
}

fn visit_block(b: &Block, f: &mut dyn FnMut(Node)) {
    f(Node::Block(b));
    match b {
        Block::Paragraph(v) | Block::Heading { body: v, .. } => visit_inlines(v, f),
        Block::List { items, .. } => items.iter().for_each(|c| visit(c, f)),
        Block::Enum { items, .. } => items.iter().for_each(|i| visit(&i.body, f)),
        Block::Terms { items, .. } => items.iter().for_each(|t| {
            visit_inlines(&t.term, f);
            visit(&t.description, f)
        }),
        Block::Quote { attribution, body } => {
            if let Some(a) = attribution {
                visit_inlines(a, f)
            }
            visit(body, f)
        }
        Block::Figure { body, caption, .. } => {
            visit(body, f);
            if let Some(c) = caption {
                visit_inlines(c, f)
            }
        }
        Block::Table { header, rows, .. } => {
            header.iter().flatten().for_each(|c| visit(c, f));
            rows.iter().flatten().for_each(|c| visit(c, f));
        }
        Block::Transcluded { title, body, .. } => {
            if let Some(t) = title {
                visit_inlines(t, f)
            }
            visit(body, f)
        }
        Block::Widget { slot: Some(c), .. } => visit(c, f),
        Block::Html { body, .. } | Block::Group { body, .. } | Block::FootnoteDef { body, .. } => visit(body, f),
        Block::Labelled { body, .. } => visit_block(body, f),
        _ => {}
    }
}

fn visit_inline(i: &Inline, f: &mut dyn FnMut(Node)) {
    f(Node::Inline(i));
    match i {
        Inline::Emph(v) | Inline::Strong(v) | Inline::Span { body: v, .. } | Inline::Html { body: v, .. } => {
            visit_inlines(v, f)
        }
        Inline::Link { body, .. } => visit_inlines(body, f),
        Inline::EntryLink { body: Some(v), .. }
        | Inline::LabelRef { supplement: Some(v), .. }
        | Inline::Cite { supplement: Some(v), .. }
        | Inline::Widget { slot: Some(v), .. } => visit_inlines(v, f),
        Inline::Footnote(c) => visit(c, f),
        _ => {}
    }
}

// ------------------------------------------------------------------ facts

fn scalar_term(v: &Value) -> Option<Term> {
    match v {
        Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Date(_) | Value::DateTime(_) => {
            Term::from_value(v)
        }
        _ => None,
    }
}

fn texts(v: &Value) -> Vec<String> {
    match v {
        Value::Str(s) => vec![s.to_string()],
        Value::Content(c) => vec![c.plain_text()],
        Value::Array(a) => a.iter().flat_map(texts).collect(),
        _ => vec![],
    }
}

fn extract_facts(vm: &mut Vm, body: &Content, kind: Option<&KindSpec>) -> Vec<Fact> {
    let id = vm.st.id.clone();
    let e = Term::Entry(id.clone());
    let mut facts: Vec<Fact> = std::mem::take(&mut vm.st.facts);
    let mut push = |rel: &str, args: Vec<Term>| facts.push(Fact::new(rel, args));
    push("entry", vec![e.clone()]);
    push("kind", vec![e.clone(), Term::str(vm.st.kind.as_ref().map(|(k, _)| k.name.as_str()).unwrap_or("note"))]);
    if let Some(p) = vm.host.entry_path(&id) {
        push("path", vec![e.clone(), Term::str(p)]);
    }
    let meta: Vec<(Symbol, Value)> = vm.st.meta.iter().map(|(k, (v, _))| (k.clone(), v.clone())).collect();
    let get = |k: &str| meta.iter().find(|(n, _)| n.as_str() == k).map(|(_, v)| v.clone());
    if let Some(t) = get("title") {
        let c = match t {
            Value::Content(c) => Some(c),
            Value::Str(s) => Some(Arc::new(Content::text(&*s))),
            _ => None,
        };
        if let Some(c) = c {
            push("title", vec![e.clone(), Term::Content(c.clone())]);
            visit_refs(&c, &id, &mut push);
        }
    }
    if let Some(a) = get("author") {
        for s in texts(&a) {
            push("author", vec![e.clone(), Term::str(s)]);
        }
    }
    if let Some(d) = get("date") {
        match d {
            Value::Date(d) => push("date", vec![e.clone(), Term::Date(d)]),
            Value::DateTime(d) => push("date", vec![e.clone(), Term::DateTime(d)]),
            _ => {}
        }
    }
    for k in ["tags", "tag"] {
        if let Some(t) = get(k) {
            for s in texts(&t) {
                push("tag", vec![e.clone(), Term::str(s)]);
            }
        }
    }
    let vis = get("visibility")
        .and_then(|v| v.as_str().map(str::to_string))
        .or_else(|| vm.host.setting("default-visibility").and_then(|v| v.as_str().map(str::to_string)));
    if let Some(v) = vis {
        push("visibility", vec![e.clone(), Term::str(v)]);
    }
    // Links and citations inside content-valued metadata (other than the
    // title, visited above) are links of the entry, as in Forester:
    // `helia.meta(institution: [#helia.link("ucam")])`.
    for (k, v) in &meta {
        if k.as_str() == "title" {
            continue;
        }
        let items: Vec<&Value> = match v {
            Value::Array(a) => a.iter().collect(),
            v => vec![v],
        };
        for x in items {
            if let Value::Content(c) = x {
                visit_refs(c, &id, &mut push);
            }
        }
    }
    for (k, v) in &meta {
        let known =
            kind.is_some_and(|kd| kd.field(k.as_str()).is_some()) || crate::kind::BUILTIN_FIELDS.contains(&k.as_str());
        if let Some(t) = scalar_term(v) {
            push("meta", vec![e.clone(), Term::str(k.as_str()), t]);
        } else if !known {
            match v {
                Value::Array(a) => {
                    for x in a.iter() {
                        if let Some(t) = scalar_term(x).or_else(|| match x {
                            Value::Content(c) => Some(Term::Content(c.clone())),
                            _ => None,
                        }) {
                            push("meta", vec![e.clone(), Term::str(k.as_str()), t]);
                        }
                    }
                }
                Value::Content(c) => push("meta", vec![e.clone(), Term::str(k.as_str()), Term::Content(c.clone())]),
                _ => {}
            }
        }
    }
    if let (Some(Value::Str(w)), Some(src)) = (get("widget"), get("source"))
        && let Some(rec) = crate::value::asset_from_value(&src)
    {
        push("widget-source", vec![Term::str(&*w), Term::str(rec.hash.to_hex())]);
    }
    if let Some(kd) = kind {
        for rel in &kd.relations {
            let mut rows: Vec<Vec<Term>> = vec![vec![e.clone()]];
            for f in &rel.fields {
                let (fname, key) = match f.as_str().split_once('.') {
                    Some((b, k)) => (b, Some(k)),
                    None => (f.as_str(), None),
                };
                let vals: Vec<Term> = match (get(fname), key) {
                    // `field.key`: `key` of each element of a list (or of a dict).
                    (Some(Value::Array(a)), Some(k)) => {
                        a.iter().filter_map(|x| project(x, k)).map(|x| relation_term(&x)).collect()
                    }
                    (Some(v), Some(k)) => project(&v, k).map(|x| relation_term(&x)).into_iter().collect(),
                    (None, Some(_)) => vec![],
                    (v, None) => match v {
                        Some(Value::Array(a))
                            if matches!(kd.field(f.as_str()).map(|x| &x.ty), Some(FieldType::List(_))) =>
                        {
                            a.iter().map(relation_term).collect()
                        }
                        Some(v) => vec![relation_term(&v)],
                        None => vec![Term::str("")],
                    },
                };
                let vals = if vals.is_empty() { vec![Term::str("")] } else { vals };
                let mut next = Vec::new();
                for r in &rows {
                    for t in &vals {
                        let mut r2 = r.clone();
                        r2.push(t.clone());
                        next.push(r2);
                    }
                }
                rows = next;
            }
            for r in rows {
                push(rel.name.as_str(), r);
            }
        }
    }
    let imports: Vec<(EntryId, Symbol)> = vm.st.deps.imports.iter().cloned().collect();
    for (to, name) in imports {
        push("import", vec![e.clone(), Term::Entry(to), Term::str(name.as_str())]);
    }
    visit_refs(body, &id, &mut push);
    let mut labelled_heading: *const Block = std::ptr::null();
    visit(body, &mut |n| {
        if let Node::Block(b) = n {
            match b {
                Block::Labelled { label, body } => {
                    push("label", vec![e.clone(), Term::Label(label.clone())]);
                    if let Block::Heading { level, body: hb, .. } = &**body {
                        labelled_heading = &**body as *const Block;
                        let body = hb;
                        push(
                            "heading",
                            vec![
                                e.clone(),
                                Term::Label(label.clone()),
                                Term::Int(*level as i64),
                                Term::Content(Arc::new(Content::Inline(body.clone()))),
                            ],
                        );
                    }
                }
                Block::Heading { level, body, .. } if !std::ptr::eq(b, labelled_heading) => push(
                    "heading",
                    vec![
                        e.clone(),
                        Term::str(""),
                        Term::Int(*level as i64),
                        Term::Content(Arc::new(Content::Inline(body.clone()))),
                    ],
                ),
                _ => {}
            }
        }
    });
    facts.sort();
    facts.dedup();
    facts
}

fn relation_term(v: &Value) -> Term {
    match v {
        Value::Content(c) => Term::Content(c.clone()),
        v => scalar_term(v).unwrap_or_else(|| {
            crate::value::asset_from_value(v).map(|a| Term::str(a.hash.to_hex())).unwrap_or_else(|| Term::str(""))
        }),
    }
}

/// Emit link / link-label / transclude / cites facts for content.
fn visit_refs(c: &Content, id: &EntryId, push: &mut dyn FnMut(&str, Vec<Term>)) {
    let e = Term::Entry(id.clone());
    visit(c, &mut |n| match n {
        Node::Inline(Inline::EntryLink { id: to, label, .. }) => {
            if to != id {
                push("link", vec![e.clone(), Term::Entry(to.clone())]);
            }
            if let Some(l) = label {
                push("link-label", vec![e.clone(), Term::Entry(to.clone()), Term::Label(l.clone())]);
            }
        }
        Node::Inline(Inline::Cite { key, .. }) => push("cites", vec![e.clone(), Term::Entry(key.clone())]),
        Node::Block(Block::Transclude { id: child, .. }) => {
            push("transclude", vec![e.clone(), Term::Entry(child.clone())])
        }
        _ => {}
    });
}

// ------------------------------------------------------------------ pass 2

fn check_references(vm: &mut Vm) {
    let checks = std::mem::take(&mut vm.st.checks);
    let mut seen = BTreeSet::new();
    let own = own_visibility(vm);
    check_level(vm, &own);
    for c in checks {
        match &c {
            Check::Link { id, span, .. }
            | Check::Transclude { id, span }
            | Check::Cite { key: id, span }
            | Check::Import { id, span }
                if *id != vm.st.id =>
            {
                check_visibility(vm, &own, &c, id, span)
            }
            _ => {}
        }
        let c = match c {
            Check::Transclude { id, span } => Check::Link { id, label: None, span },
            c => c,
        };
        match c {
            Check::Import { .. } | Check::Transclude { .. } => {}
            Check::Link { id, label, span } => {
                if !seen.insert((id.to_string(), label.as_ref().map(|l| l.to_string()), span.range.start)) {
                    continue;
                }
                if id == vm.st.id {
                    if let Some(l) = label
                        && !vm.st.local_labels.contains(&l)
                    {
                        vm.diags.push(
                            Diagnostic::error(codes::E_UNRESOLVED_LABEL, format!("no label <{l}> in this entry"))
                                .with_span(span),
                        );
                    }
                    continue;
                }
                vm.st.deps.entry_infos.insert(id.clone());
                match vm.host.entry_info(&id) {
                    None => {
                        let mut d = Diagnostic::error(codes::E_DANGLING_LINK, format!("link to unknown entry `{id}`"))
                            .with_span(span);
                        // `<source>--<page>` is the ID of a wrapped external page
                        // (@base/external), which exists only once the page is
                        // fetched and wrapped.
                        if id.as_str().contains("--") {
                            d = d.with_note(
                                "IDs `<source>--<page>` name wrapped external pages: they exist once the page is \
                                 wrapped (`source.page(..)` or a source with `wrap: true`) and fetched \
                                 (`helia external refresh`)",
                            );
                        }
                        vm.diags.push(d)
                    }
                    Some(info) => {
                        if let Some(l) = label
                            && !info.labels.contains(&l)
                        {
                            vm.diags.push(
                                Diagnostic::error(
                                    codes::E_UNRESOLVED_LABEL,
                                    format!("entry `{id}` has no label <{l}>"),
                                )
                                .with_span(span),
                            );
                        }
                    }
                }
            }
            Check::LocalLabel { label, span } => {
                if !vm.st.local_labels.contains(&label) {
                    vm.diags.push(
                        Diagnostic::error(codes::E_UNRESOLVED_LABEL, format!("no label <{label}> in this entry"))
                            .with_span(span),
                    );
                }
            }
            Check::Cite { key, span } => {
                vm.st.deps.entry_infos.insert(key.clone());
                match vm.host.entry_info(&key) {
                    None => vm.diags.push(
                        Diagnostic::error(codes::E_CITE, format!("unknown citation key `{key}`")).with_span(span),
                    ),
                    Some(info) if info.kind.as_ref().is_none_or(|k| k.as_str() != "reference") => vm.diags.push(
                        Diagnostic::error(codes::E_CITE, format!("`{key}` is not a reference entry")).with_span(span),
                    ),
                    Some(_) => {}
                }
            }
        }
    }
}

/// The entry's declared visibility (`helia.meta(visibility:)`, else the
/// project's `default-visibility`).
fn own_visibility(vm: &Vm) -> Option<String> {
    match vm.st.meta.get("visibility") {
        Some((Value::Str(v), _)) => Some(v.to_string()),
        _ => vm.host.setting("default-visibility").and_then(|v| v.as_str().map(str::to_string)),
    }
}

/// The entry's visibility is a level of the project: a built-in one or one
/// declared in `[visibilities]` (`E-VISIBILITY`). No profile writes an entry
/// of an unknown level, so a misspelt one is never published by accident.
fn check_level(vm: &mut Vm, own: &Option<String>) {
    let Some(own) = own else { return };
    let Some(Value::Array(levels)) = vm.host.setting("visibility-levels") else { return };
    if levels.iter().any(|l| l.as_str() == Some(own.as_str())) {
        return;
    }
    let names: Vec<String> = levels.iter().filter_map(|l| l.as_str().map(|l| format!("`{l}`"))).collect();
    let mut d = Diagnostic::error(
        codes::E_VISIBILITY,
        format!("unknown visibility `{own}` (levels: {}); no profile writes this entry", names.join(", ")),
    )
    .with_note("declare a level of the project's own in helia.toml: `[visibilities.<name>]` with `above = [..]`");
    if let Some((_, Some(span))) = vm.st.meta.get("visibility") {
        d = d.with_span(span.clone());
    }
    vm.diags.push(d);
}

/// Private is infective: whatever an entry links to, transcludes, cites or
/// imports must be published by every profile that publishes the entry
/// (`E-VISIBILITY`, checked against all profiles, so a private build
/// already reports what would break the public one).
///
/// Only references the entry's source names (`@id`, `helia.link("id")`, an
/// import, metadata such as `advisor: "id"`): an ID computed from a query is
/// evaluated per profile, and a profile's queries never return an entry it
/// does not write, so such a link cannot reach one.
fn check_visibility(vm: &mut Vm, own: &Option<String>, c: &Check, id: &EntryId, span: &helia_core::Span) {
    let Some(own) = own else { return };
    if !names_id(vm.parsed.source.text(), id.as_str()) {
        return;
    }
    let Some((profile, theirs)) = vm.host.visibility_conflict(own, id) else { return };
    vm.st.deps.entry_infos.insert(id.clone());
    let what = match c {
        Check::Cite { .. } => "cites",
        Check::Import { .. } => "imports",
        Check::Transclude { .. } => "transcludes",
        _ => "links to",
    };
    vm.diags.push(
        Diagnostic::error(
            codes::E_VISIBILITY,
            format!("this {own} entry {what} `{id}`, which is {theirs}: profile `{profile}` would publish one but not the other"),
        )
        .with_span(span.clone())
        .with_note(format!(
            "private is infective: make `{id}` {own}, or this entry {theirs}; what a published entry links to, \
             transcludes, cites or imports must be published with it"
        )),
    );
}

/// Whether `src` mentions `id` as a whole ID (not inside a longer one).
fn names_id(src: &str, id: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '/');
    src.match_indices(id).any(|(i, _)| {
        !src[..i].chars().next_back().is_some_and(part) && !src[i + id.len()..].chars().next().is_some_and(part)
    })
}

fn render_citations(vm: &mut Vm, body: &mut Content) -> Option<BTreeMap<EntryId, String>> {
    if vm.st.cite_order.is_empty() {
        return None;
    }
    let keys = vm.st.cite_order.clone();
    let style = vm.st.meta.get("citation-style").and_then(|(v, _)| v.as_str().map(str::to_string));
    match vm.host.format_citations(&keys, style.as_deref()) {
        Ok(f) => {
            fill_cites(body, &f.labels);
            Some(f.labels)
        }
        Err(d) => {
            vm.diags.push(d);
            None
        }
    }
}

fn fill_cites(c: &mut Content, labels: &BTreeMap<EntryId, String>) {
    c.walk_inlines(&mut |i| {
        if let Inline::Cite { key, rendered, .. } = i
            && rendered.is_none()
        {
            *rendered = labels.get(key).cloned();
        }
    });
}

/// Identity keys of scholarly works (`helia_core::works`): `work-key(entry,
/// key)` for each identifier of a reference (a `reference` kind or one
/// extending it: its DOI, arXiv ID and title, with and without its year).
/// What a reference cites comes from its bibliography file (`<id>.bib`, read
/// by the build: `cites-key`); base/rules.dl joins the two into `cites`.
fn work_facts(vm: &mut Vm, kind: Option<&KindSpec>) -> Vec<Fact> {
    use helia_core::works;
    let e = Term::Entry(vm.st.id.clone());
    let get = |k: &str| vm.st.meta.get(&Symbol::new(k)).map(|(v, _)| v.clone());
    let text = |v: &Value| -> Option<String> {
        match v {
            Value::Str(s) => Some(s.to_string()),
            Value::Content(c) => Some(c.plain_text()),
            _ => None,
        }
    };
    let year_of = |v: &Value| -> Option<i64> {
        match v {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            Value::Date(d) => Some(d.year as i64),
            Value::DateTime(d) => Some(d.date.year as i64),
            Value::Str(s) => s.get(..4).and_then(|y| y.parse().ok()),
            _ => None,
        }
    };
    let mut out = Vec::new();
    let is_reference = kind.is_some_and(|k| {
        k.name.as_str() == "reference" || k.extends.as_ref().is_some_and(|p| p.as_str() == "reference")
    });
    if is_reference {
        let year = get("year").as_ref().and_then(year_of).or_else(|| get("date").as_ref().and_then(year_of));
        let (doi, eprint, title) = (get("doi"), get("eprint"), get("title"));
        let keys = works::work_keys(
            doi.as_ref().and_then(text).as_deref(),
            eprint.as_ref().and_then(text).as_deref(),
            title.as_ref().and_then(text).as_deref(),
            year,
        );
        for k in keys {
            out.push(Fact::new("work-key", vec![e.clone(), Term::str(k)]));
        }
    }
    out
}

/// The kind's `byline` applied to the entry record; `None` when the kind has
/// none or it gives nothing.
fn byline(vm: &mut Vm, kind: &Arc<KindSpec>) -> Option<Content> {
    let Some(Value::Func(f)) = &kind.layouts.byline else { return None };
    let record = crate::namespace::entry_record(vm);
    let span = vm.parsed.source.root().span();
    let args = helia_core::Args { pos: vec![record], named: Default::default() };
    match vm.call_func(f, args, span) {
        Ok(Value::None) => None,
        Ok(v) => match crate::markup::value_to_content(vm, v, span) {
            Ok(c) if !c.plain_text().trim().is_empty() => Some(c),
            Ok(_) => None,
            Err(Ctrl::Error(d)) => {
                vm.diags.push(*d);
                None
            }
            Err(Ctrl::Silent) => None,
        },
        Err(Ctrl::Error(mut d)) => {
            d.message = format!("in byline of kind `{}`: {}", kind.name, d.message);
            vm.diags.push(*d);
            None
        }
        Err(Ctrl::Silent) => None,
    }
}

fn apply_layouts(vm: &mut Vm, kind: Option<&Arc<KindSpec>>, body: &Content, target: Target) -> (Content, Content) {
    let Some(kind) = kind else { return (body.clone(), body.clone()) };
    let page_layout = match target {
        Target::Pdf => kind.layouts.pdf.clone().unwrap_or_else(|| kind.layouts.page.clone()),
        Target::Html => kind.layouts.page.clone(),
    };
    let record = crate::namespace::entry_record(vm);
    let apply = |vm: &mut Vm, layout: &Value| -> Content {
        let Value::Func(f) = layout else { return body.clone() };
        let args =
            helia_core::Args { pos: vec![record.clone(), Value::content(body.clone())], named: Default::default() };
        let span = vm.parsed.source.root().span();
        let r = vm.call_func(f, args, span).and_then(|v| crate::markup::value_to_content(vm, v, span));
        match r {
            Ok(c) => Content::Block(crate::content::to_blocks(c)),
            Err(e) => {
                let mut blocks = Vec::new();
                match e {
                    Ctrl::Error(mut d) => {
                        d.message = format!("in layout of kind `{}`: {}", kind.name, d.message);
                        blocks.push(Block::Error { code: d.code.to_string(), message: d.message.clone() });
                        vm.diags.push(*d);
                    }
                    Ctrl::Silent => {}
                }
                blocks.extend(crate::content::to_blocks(body.clone()));
                Content::Block(blocks)
            }
        }
    };
    let page = apply(vm, &page_layout);
    let transcluded = match &kind.layouts.transcluded {
        Some(l) => apply(vm, l),
        None => body.clone(),
    };
    (page, transcluded)
}

// ------------------------------------------------------------------ definitions

/// The entry's exported top-level `let` bindings, in source order, as the
/// `definitions` field of the entry record: an array of dictionaries
/// `(name, kind, signature, source)`. `kind` is `"kind"`, `"extern"`,
/// `"function"` or `"value"` (from the evaluated export); `signature` is
/// `name(params)` for functions defined with parameters (else `none`);
/// `source` is the binding's text, `#let …`. A destructuring `let` gives one
/// dictionary per exported name, each with the whole binding as source.
pub fn definitions_value(root: &SyntaxNode, exports: &BTreeMap<Symbol, Value>) -> Value {
    let mut out = Vec::new();
    for node in root.children() {
        let Some(l) = node.cast::<ast::LetBinding>() else { continue };
        let (names, closure): (Vec<String>, Option<ast::Closure>) = match l.kind() {
            ast::LetBindingKind::Closure(name) => {
                (vec![name.as_str().to_string()], l.init().and_then(|e| e.to_untyped().cast::<ast::Closure>()))
            }
            ast::LetBindingKind::Normal(p) => (
                p.bindings().iter().map(|i| i.as_str().to_string()).collect(),
                l.init().and_then(|e| e.to_untyped().cast::<ast::Closure>()),
            ),
        };
        let source = format!("#{}", node.full_text());
        for name in names {
            let Some(v) = exports.get(name.as_str()) else { continue };
            let kind = definition_kind(v);
            let signature = match (&closure, kind) {
                (Some(c), "function") => {
                    let p = c.params().to_untyped().full_text();
                    Value::str(if p.starts_with('(') { format!("{name}{p}") } else { format!("{name}({p})") })
                }
                _ => Value::None,
            };
            out.push(Value::dict([
                (Arc::from("name"), Value::str(name.as_str())),
                (Arc::from("kind"), Value::str(kind)),
                (Arc::from("signature"), signature),
                (Arc::from("source"), Value::str(source.as_str())),
            ]));
        }
    }
    Value::array(out)
}

fn definition_kind(v: &Value) -> &'static str {
    use helia_core::FuncRepr;
    match v {
        Value::Func(f) => match &f.repr {
            FuncRepr::Kind(_) => "kind",
            FuncRepr::Extern(_) => "extern",
            FuncRepr::With { func, .. } if matches!(&func.repr, FuncRepr::Extern(_)) => "extern",
            _ => "function",
        },
        _ => "value",
    }
}

/// `key` of a dictionary, or index `key` of an array (relation projections).
fn project(v: &Value, key: &str) -> Option<Value> {
    match v {
        Value::Dict(d) => d.get(key).cloned(),
        Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i).cloned()),
        _ => None,
    }
}
