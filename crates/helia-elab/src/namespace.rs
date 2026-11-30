//! The `helia` namespace, imports and includes.

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::Utf8PathBuf;
use helia_core::value::ModuleValue;
use helia_core::{
    ArgType, AssetRecord, Block, CaptureRequest, CaptureSource, ColumnType, Content, Dict, EntryId, ExternRequest,
    ExternResult, ExternSpec, Func, FuncRepr, Inline, KindSpec, Label, Pass, QueryRequest, Record, ReturnType, RunSpec,
    Selector, Shape, Symbol, Target, Term, TitleOpt, TranscludeOpts, Value, codes,
};
use typst_syntax::Span as TSpan;
use typst_syntax::ast::{self, AstNode};

use crate::builtins::{expect_bool, expect_int, expect_str, to_content, to_inline};
use crate::eval::{ArgList, Ctrl, ImportSlot, R, Slot, Vm};
use crate::ops;
use crate::state::Check;

fn with_span(vm: &Vm, mut d: helia_core::Diagnostic, span: TSpan) -> Ctrl {
    // A span with no entry is relative to something that is not a source
    // file (a Datalog program string, B-10): report at the call and keep
    // the relative range in a note.
    if let Some(s) = d.span.take_if(|s| s.entry.as_str().is_empty()) {
        d.notes.push(format!("at bytes {}..{} of the program", s.range.start, s.range.end));
    }
    if d.span.is_none() {
        d.span = Some(vm.span(span));
    }
    Ctrl::Error(Box::new(d))
}

// ------------------------------------------------------------------ imports

fn import_id(vm: &mut Vm, e: ast::Expr, names: Option<String>) -> R<EntryId> {
    let v = vm.eval(e)?;
    let Value::Str(s) = v else {
        return Err(vm.error(
            codes::E_IMPORT,
            e.span(),
            format!("expected an entry ID string, found {}", ops::long_name(&v)),
        ));
    };
    if s.starts_with('@') && !s.starts_with("@base/") {
        return Err(package_import_error(vm, e.span(), &s, names));
    }
    let id = EntryId::new(&*s);
    if id == vm.st.id {
        return Err(vm.error(codes::E_IMPORT_CYCLE, e.span(), format!("entry {id} imports itself")));
    }
    Ok(id)
}

/// `#import "@preview/pkg:1.0.0": ..` in an entry: typst packages need
/// typst's layout engine (canvases, `context`, measuring), which helia's
/// evaluator does not have. The diagnostic explains the typst-island route.
fn package_import_error(vm: &Vm, span: TSpan, spec: &str, names: Option<String>) -> Ctrl {
    let names = names.unwrap_or_else(|| "*".into());
    let mut d = helia_core::Diagnostic::error(
        codes::E_UNSUPPORTED,
        format!("importing the typst package `{spec}` in an entry is not supported here"),
    )
    .with_span(vm.span(span));
    d.notes.push(
        "entries are evaluated by helia without typst's layout engine, which typst packages rely on; \
         use the package inside a typst island, which the embedded typst compiler renders to SVG"
            .into(),
    );
    d.notes.push(format!(
        "for example:\n  #import \"@base/typst\": typst\n  #typst(```\n  #import \"{spec}\": {names}\n  ...\n  ```)\n\
         or: #typst(imports: (\"{spec}\": \"{names}\"), ```...```)"
    ));
    d.notes.push(format!(
        "packages come from the package cache: run `helia typst fetch` (or `helia typst fetch {spec}`), \
         or set `[externs] allow-network = true` to download on first use"
    ));
    Ctrl::Error(Box::new(d))
}

/// `#import "id": a, b as c` / `*` / bare.
pub fn eval_import(vm: &mut Vm, i: ast::ModuleImport) -> R<()> {
    if vm.pure {
        return Err(vm.unsupported(i.span(), "`import` in pure evaluation"));
    }
    let names = i.imports().map(|im| match im {
        ast::Imports::Wildcard => "*".to_string(),
        ast::Imports::Items(items) => items.to_untyped().full_text().trim().to_string(),
    });
    let id = import_id(vm, i.source(), names)?;
    let s = vm.span(i.source().span());
    vm.st.checks.push(Check::Import { id: id.clone(), span: s });
    match i.imports() {
        None => {
            let name = match i.new_name() {
                Some(n) => n.get().clone(),
                None => match i.bare_name() {
                    Ok(n) => n,
                    Err(_) => {
                        return Err(vm.error(
                            codes::E_IMPORT,
                            i.span(),
                            "cannot determine a name for this import; use `as`",
                        ));
                    }
                },
            };
            let names = vm.host.exports(&id).map_err(|d| with_span(vm, d, i.source().span()))?;
            let mut members = std::collections::BTreeMap::new();
            for n in names {
                let v = vm.host.resolve_import(&id, &n).map_err(|d| with_span(vm, d, i.source().span()))?;
                vm.st.deps.imports.insert((id.clone(), n.clone()));
                members.insert(n, v);
            }
            vm.scopes.define(name, Value::Module(Arc::new(ModuleValue { name: Symbol::new(id.as_str()), members })));
        }
        Some(ast::Imports::Wildcard) => {
            let names = vm.host.exports(&id).map_err(|d| with_span(vm, d, i.source().span()))?;
            for n in names {
                vm.scopes.define_slot(
                    n.as_str().into(),
                    Slot::Import(ImportSlot {
                        entry: id.clone(),
                        name: n.clone(),
                        value: None,
                        used: false,
                        span: i.span(),
                        explicit: false,
                        export: false,
                    }),
                );
            }
        }
        Some(ast::Imports::Items(items)) => {
            for item in items.iter() {
                if item.path().iter().count() > 1 {
                    let e = vm.unsupported(item.path().span(), "nested import paths");
                    vm.record(e);
                    continue;
                }
                let original = item.original_name();
                let bound = item.bound_name();
                let sym = Symbol::new(original.as_str());
                match vm.host.resolve_import(&id, &sym) {
                    Ok(v) => vm.scopes.define_slot(
                        bound.get().clone(),
                        Slot::Import(ImportSlot {
                            entry: id.clone(),
                            name: sym,
                            value: Some(v),
                            used: false,
                            span: item.path().span(),
                            explicit: true,
                            export: false,
                        }),
                    ),
                    Err(d) => {
                        let e = with_span(vm, d, item.path().span());
                        vm.record(e);
                        vm.scopes.define_slot(bound.get().clone(), Slot::Poison);
                    }
                }
            }
        }
    }
    Ok(())
}

/// `#export("id")` / `#export("id", "a", "b")`, with its arguments as string
/// literals: the entry exported from and the names (none: all of them).
/// Used where only the syntax is at hand (the prescan, the checkers).
pub fn export_call(call: ast::FuncCall) -> Option<(String, Vec<String>)> {
    let ast::Expr::Ident(id) = call.callee() else { return None };
    if id.as_str() != "export" {
        return None;
    }
    let mut strs = call.args().items().filter_map(|a| match a {
        ast::Arg::Pos(ast::Expr::Str(s)) => Some(s.get().to_string()),
        _ => None,
    });
    let src = strs.next()?;
    Some((src, strs.collect()))
}

/// A call to `export` that no binding in scope shadows.
pub fn is_export_call(vm: &mut Vm, call: ast::FuncCall) -> bool {
    matches!(call.callee(), ast::Expr::Ident(id) if id.as_str() == "export") && vm.scopes.find_mut("export").is_none()
}

/// `#export("id", ..names)`: import the names (all of `id`'s exports when none
/// are given) and export them from this entry too, like Forester's `\export`.
pub fn eval_export(vm: &mut Vm, call: ast::FuncCall) -> R<Value> {
    if vm.pure {
        return Err(vm.unsupported(call.span(), "`export` in pure evaluation"));
    }
    if vm.scopes.frames.len() > 1 {
        return Err(vm.error(codes::E_IMPORT, call.span(), "`export` must be at the top level of an entry"));
    }
    let mut args = Vec::new();
    for a in call.args().items() {
        match a {
            ast::Arg::Pos(e) => args.push(e),
            _ => {
                return Err(vm.error(
                    codes::E_IMPORT,
                    a.span(),
                    "`export` takes an entry ID and names, as strings: #export(\"id\", \"a\", \"b\")",
                ));
            }
        }
    }
    let Some((&source, names)) = args.split_first() else {
        return Err(vm.error(codes::E_IMPORT, call.span(), "`export` needs an entry ID: #export(\"id\")"));
    };
    let id = import_id(vm, source, None)?;
    let slot = |name: Symbol, value, span, explicit| {
        Slot::Import(ImportSlot { entry: id.clone(), name, value, used: false, span, explicit, export: true })
    };
    if names.is_empty() {
        let all = vm.host.exports(&id).map_err(|d| with_span(vm, d, source.span()))?;
        for n in all {
            vm.scopes.define_slot(n.as_str().into(), slot(n.clone(), None, call.span(), false));
        }
        return Ok(Value::None);
    }
    for &e in names {
        let v = vm.eval(e)?;
        let name = expect_str(vm, &v, e.span(), "name")?;
        let sym = Symbol::new(&*name);
        match vm.host.resolve_import(&id, &sym) {
            Ok(v) => vm.scopes.define_slot((&*name).into(), slot(sym, Some(v), e.span(), true)),
            Err(d) => {
                let err = with_span(vm, d, e.span());
                vm.record(err);
                vm.scopes.define_slot((&*name).into(), Slot::Poison);
            }
        }
    }
    Ok(Value::None)
}

/// `#include "id"`: transclusion sugar.
pub fn eval_include(vm: &mut Vm, i: ast::ModuleInclude) -> R<Value> {
    if vm.pure {
        return Err(vm.unsupported(i.span(), "`include` in pure evaluation"));
    }
    let v = vm.eval(i.source())?;
    let id = expect_str(vm, &v, i.source().span(), "entry ID")?;
    transclude_block(vm, EntryId::new(&*id), TranscludeOpts::default(), i.span())
}

fn transclude_block(vm: &mut Vm, id: EntryId, opts: TranscludeOpts, span: TSpan) -> R<Value> {
    if id == vm.st.id {
        return Err(vm.error(codes::E_TRANSCLUDE_CYCLE, span, format!("entry {id} transcludes itself")));
    }
    vm.st.deps.transcludes.insert(id.clone());
    let s = vm.span(span);
    vm.st.checks.push(Check::Transclude { id: id.clone(), span: s });
    Ok(Value::content(Content::Block(vec![Block::Transclude { id, opts }])))
}

// ------------------------------------------------------------------ members

/// Members of `helia` computed at access time.
pub fn dynamic_member(vm: &mut Vm, field: &str) -> Option<Value> {
    match field {
        "self" => Some(entry_record(vm)),
        "target" => Some(Value::str(match vm.pass {
            Pass::Render { target } => target.as_str(),
            Pass::Facts => Target::Html.as_str(),
        })),
        _ => None,
    }
}

/// The entry record handed to layouts and bound to `helia.self`.
pub fn entry_record(vm: &mut Vm) -> Value {
    let kind = vm.st.kind.as_ref().map(|(k, _)| k.name.to_string()).unwrap_or_else(|| "note".into());
    let title = match vm.st.meta.get("title") {
        Some((Value::Str(s), _)) => Value::content(Content::text(&**s)),
        Some((v @ Value::Content(_), _)) => v.clone(),
        _ => Value::None,
    };
    let mut meta: Dict = vm.st.meta.iter().map(|(k, (v, _))| (Arc::from(k.as_str()), v.clone())).collect();
    for (k, v) in crate::kind::pending_defaults(vm) {
        meta.insert(Arc::from(k.as_str()), v);
    }
    let mut r = Record::new();
    r.insert(Symbol::new("id"), Value::str(vm.st.id.as_str()));
    r.insert(Symbol::new("kind"), Value::str(kind));
    r.insert(Symbol::new("title"), title);
    r.insert(Symbol::new("meta"), Value::Dict(Arc::new(meta)));
    r.insert(Symbol::new("byline"), vm.st.byline.clone().map(Value::content).unwrap_or(Value::None));
    r.insert(Symbol::new("path"), vm.host.entry_path(&vm.st.id).map(Value::str).unwrap_or(Value::None));
    if let Some(toc) = &vm.st.toc {
        r.insert(Symbol::new("toc"), toc.clone());
    }
    r.insert(Symbol::new("definitions"), vm.st.definitions.clone());
    Value::Record(Arc::new(r))
}

// ------------------------------------------------------------------ dispatch

/// Call `helia.<name>`.
pub fn call(vm: &mut Vm, name: &str, al: ArgList) -> R<Value> {
    match name {
        "helia.meta" => meta(vm, al),
        "helia.link" => link(vm, al),
        "helia.transclude" => transclude(vm, al),
        "helia.query" => query(vm, al),
        "helia.backlinks" => backlinks(vm, al),
        "helia.entry" => entry(vm, al),
        "helia.extern" => declare_extern(vm, al),
        "helia.capture" => capture(vm, al),
        "helia.widget" => widget(vm, al),
        "helia.asset" => {
            let mut al = al;
            let span = al.span;
            let n = al.expect(vm, "name")?;
            al.finish(vm)?;
            let n = expect_str(vm, &n, span, "asset name")?;
            match resolve_asset(vm, &n, span) {
                Ok(rec) => Ok(crate::value::asset_value(&rec)),
                // A missing asset is reported (E-ASSET) but does not abort the
                // enclosing expression: `helia.meta(.., pdf: helia.asset(..))`
                // keeps every other field. The value is a placeholder record
                // with `missing: true` and an empty `url`.
                Err(Ctrl::Error(d)) if d.code == codes::E_ASSET => {
                    vm.diags.push(*d);
                    Ok(crate::value::missing_asset_value(&n))
                }
                Err(e) => Err(e),
            }
        }
        "helia.withheld" => withheld(vm, al),
        "helia.embed-pdf" => embed_pdf(vm, al),
        "helia.html" => html(vm, al),
        "helia.kind" => crate::kind::declare(vm, al),
        "helia.cite" => {
            let mut al = al;
            let span = al.span;
            let key = al.expect(vm, "key")?;
            let supplement = al.named("supplement");
            let _ = al.named("form");
            let _ = al.named("style");
            al.finish(vm)?;
            let key = match key {
                Value::Str(s) => s.to_string(),
                Value::Label(l) => l.to_string(),
                other => return Err(vm.ty(span, format!("expected string, found {}", ops::long_name(&other)))),
            };
            let supplement = match supplement {
                None | Some(Value::None) => None,
                Some(v) => Some(to_inline(vm, v, span, "citation supplement")?),
            };
            Ok(cite_value(vm, &key, supplement, span))
        }
        "helia.references" => references(vm, al),
        "helia.cite-data" => cite_data(vm, al),
        "helia.group" => group(vm, al, false),
        "helia.span" => group(vm, al, true),
        "helia.chunk" => crate::literate::chunk(vm, al),
        "helia.tangle" => crate::literate::tangle(vm, al),
        "helia.chunk-code" => crate::literate::chunk_code(vm, al),
        "helia.link-type" => crate::links::declare(vm, al),
        "helia.chunk-eval" => crate::babel::chunk_eval(vm, al),
        "helia.chunk-result" => crate::babel::chunk_result(vm, al),
        "helia.action" => crate::actions::declare(vm, al),
        "helia.setting" => crate::actions::setting(vm, al),
        "helia.date.today" => {
            al.finish(vm)?;
            vm.st.deps.uses_today = true;
            Ok(Value::Date(vm.host.today()))
        }
        other => Err(vm.error(codes::E_UNKNOWN_NAME, al.span, format!("unknown function: {other}"))),
    }
}

// ------------------------------------------------------------------ meta

/// `helia.meta(..fields)`.
pub fn meta(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    if al.remaining() > 0 {
        return Err(vm.error(codes::E_ARITY, span, "helia.meta takes named arguments only"));
    }
    let s = vm.span(span);
    for (k, v) in al.take_named() {
        vm.st.meta.insert(k, (v, Some(s.clone())));
    }
    Ok(Value::None)
}

// ------------------------------------------------------------------ links

fn split_target(s: &str) -> (EntryId, Option<Label>) {
    match s.split_once(':') {
        Some((id, l)) if !id.is_empty() && !l.is_empty() => (EntryId::new(id), Some(Label::new(l))),
        _ => (EntryId::new(s), None),
    }
}

fn link(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let target = al.expect(vm, "id")?;
    let body = al.eat().or_else(|| al.named("body"));
    al.finish(vm)?;
    let (id, label) = match &target {
        Value::Str(s) => split_target(s),
        Value::Label(l) => split_target(l.as_str()),
        other => return Err(vm.ty(span, format!("expected entry ID string, found {}", ops::long_name(other)))),
    };
    let body = match body {
        None | Some(Value::None) => None,
        Some(b) => Some(to_inline(vm, b, span, "link body")?),
    };
    if let Value::Str(t) = &target
        && let Some(inl) = crate::links::helia_link(vm, t, body.clone(), span)?
    {
        return Ok(Value::content(Content::Inline(vec![inl])));
    }
    let s = vm.span(span);
    if id == vm.st.id {
        if let Some(l) = &label {
            vm.st.checks.push(Check::LocalLabel { label: l.clone(), span: s });
        }
    } else {
        vm.st.checks.push(Check::Link { id: id.clone(), label: label.clone(), span: s });
    }
    Ok(Value::content(Content::Inline(vec![Inline::EntryLink { id, label, body }])))
}

fn transclude(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let id = al.expect(vm, "id")?;
    let mut opts = TranscludeOpts::default();
    if let Some(v) = al.named("expanded") {
        opts.expanded = expect_bool(vm, &v, span, "expanded")?;
    }
    if let Some(v) = al.named("numbered") {
        opts.numbered = expect_bool(vm, &v, span, "numbered")?;
    }
    if let Some(v) = al.named("section") {
        opts.section = expect_bool(vm, &v, span, "section")?;
    }
    match al.named("title") {
        None | Some(Value::Auto) => {}
        Some(Value::None) => opts.title = TitleOpt::None,
        Some(v) => opts.title = TitleOpt::Custom(to_inline(vm, v, span, "transclusion title")?),
    }
    match al.named("level") {
        None | Some(Value::Auto) => {}
        Some(v) => opts.level = Some(expect_int(vm, &v, span, "level")?.clamp(1, 255) as u8),
    }
    al.finish(vm)?;
    let id = expect_str(vm, &id, span, "entry ID")?;
    transclude_block(vm, EntryId::new(&*id), opts, span)
}

/// A citation inline, recording the check and citation order.
pub fn cite_value(vm: &mut Vm, key: &str, supplement: Option<Vec<Inline>>, span: TSpan) -> Value {
    let key = EntryId::new(key);
    vm.st.note_cite(&key);
    let s = vm.span(span);
    vm.st.checks.push(Check::Cite { key: key.clone(), span: s });
    Value::content(Content::Inline(vec![Inline::Cite { key, supplement, rendered: None }]))
}

/// `helia.cite-data(entry)` / `helia.cite-data(id, fields)`: how to cite
/// a reference entry, `(key:, bibtex:, hayagriva:, bib-file:, yml-file:)`
/// (hayagriva YAML is `""` when the host has no hayagriva), or `none`.
/// `entry` is an entry record (`id`, `title`, `meta`); `fields` a dictionary
/// of reference fields (`title`, `author`, `year`, ..., `bibtex`).
fn cite_data(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let first = al.expect(vm, "entry")?;
    let second = al.eat();
    al.finish(vm)?;
    let lookup = |v: &Value, k: &str| -> Option<Value> {
        match v {
            Value::Dict(d) => d.get(k).cloned(),
            Value::Record(r) => r.get(&Symbol::new(k)).cloned(),
            _ => None,
        }
    };
    let (key, fields, title) = match (&first, second) {
        (Value::Record(_) | Value::Dict(_), None) => {
            let Some(id) = lookup(&first, "id") else {
                return Err(vm.ty(span, "helia.cite-data: the entry has no `id`".to_string()));
            };
            let id = expect_str(vm, &id, span, "entry id")?;
            (id, lookup(&first, "meta").unwrap_or(Value::None), lookup(&first, "title"))
        }
        (id, Some(fields)) => (expect_str(vm, id, span, "entry id")?, fields, None),
        (other, None) => {
            return Err(vm.ty(span, format!("expected entry record or ID and fields, found {}", ops::long_name(other))));
        }
    };
    // People given by entry ID (the rolodex) are cited by name: their
    // `cite-as` ("Last, First"), else the entry's title.
    let render = !matches!(vm.pass, Pass::Facts);
    let names = |v: Option<Value>| -> Option<Value> {
        let name = |x: &Value| match x {
            Value::Str(id) => {
                let cite_as = render
                    .then(|| vm.host.query(&format!("?v -: meta {} \"cite-as\" ?v", dl_quote(id)), None).ok())
                    .flatten()
                    .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(|t| t.as_text().map(Value::str)));
                match (cite_as, vm.host.entry_info(&EntryId::new(&**id)).and_then(|i| i.title)) {
                    (Some(c), _) => c,
                    (None, Some(t)) => Value::str(t.plain_text().trim()),
                    _ => x.clone(),
                }
            }
            _ => x.clone(),
        };
        match v? {
            Value::Array(a) => Some(Value::array(a.iter().map(name))),
            other => Some(name(&other)),
        }
    };
    let people: Vec<(&str, Option<Value>)> =
        ["author", "editor"].into_iter().map(|k| (k, names(lookup(&fields, k)))).collect();
    let get = |k: &str| -> Option<Value> {
        if let Some((_, v)) = people.iter().find(|(p, _)| *p == k) {
            return v.clone().filter(|v| !matches!(v, Value::None));
        }
        let v = lookup(&fields, k).filter(|v| !matches!(v, Value::None));
        if k == "title" { v.or_else(|| title.clone().filter(|v| !matches!(v, Value::None))) } else { v }
    };
    let Some(c) = vm.host.cite_data(&key, &get) else { return Ok(Value::None) };
    let safe = key.replace('/', "_");
    Ok(Value::dict([
        (Arc::from("key"), Value::str(c.key)),
        (Arc::from("bibtex"), Value::str(c.bibtex)),
        (Arc::from("hayagriva"), Value::str(c.hayagriva)),
        (Arc::from("bib-file"), Value::str(format!("{safe}.bib"))),
        (Arc::from("yml-file"), Value::str(format!("{safe}.yml"))),
    ]))
}
fn references(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let style = match al.named("style") {
        None | Some(Value::Auto) | Some(Value::None) => None,
        Some(v) => Some(expect_str(vm, &v, span, "style")?.to_string()),
    };
    al.finish(vm)?;
    // `none` when there is nothing to list (pass 1, no citations, or no
    // reference the host could format), so layouts can omit the section.
    if matches!(vm.pass, Pass::Facts) || vm.st.cite_order.is_empty() {
        return Ok(Value::None);
    }
    let keys = vm.st.cite_order.clone();
    let f = vm.host.format_citations(&keys, style.as_deref()).map_err(|d| with_span(vm, d, span))?;
    let items: Vec<Block> = f
        .references
        .into_iter()
        .map(|(k, c)| {
            let label = f.labels.get(&k).cloned().unwrap_or_default();
            // Link the item to its reference page (when the key is an entry).
            let c = if vm.host.entry_info(&k).is_some() {
                let l = Inline::EntryLink { id: k.clone(), label: None, body: Some(vec![Inline::text("\u{2197}")]) };
                match c {
                    Content::Inline(mut v) => {
                        v.extend([Inline::text(" "), l]);
                        Content::Inline(v)
                    }
                    Content::Block(mut bs) => {
                        match bs.last_mut() {
                            Some(Block::Paragraph(v)) => v.extend([Inline::text(" "), l]),
                            _ => bs.push(Block::Paragraph(vec![l])),
                        }
                        Content::Block(bs)
                    }
                }
            } else {
                c
            };
            Block::Group {
                role: Symbol::new("reference"),
                attrs: vec![(Symbol::new("key"), k.to_string()), (Symbol::new("label"), label)],
                body: c,
            }
        })
        .collect();
    if items.is_empty() {
        return Ok(Value::None);
    }
    Ok(Value::content(Content::Block(vec![Block::Group {
        role: Symbol::new("references"),
        attrs: vec![],
        body: Content::Block(items),
    }])))
}

fn group(vm: &mut Vm, mut al: ArgList, inline: bool) -> R<Value> {
    let span = al.span;
    let role = al.expect(vm, "role")?;
    let role = expect_str(vm, &role, span, "role")?;
    let body = al.eat().or_else(|| al.named("body")).unwrap_or(Value::None);
    let mut attrs = Vec::new();
    for (k, v) in al.take_named() {
        let s = match &v {
            Value::None => continue,
            Value::Bool(b) => b.to_string(),
            Value::Content(c) => c.plain_text(),
            other => ops::to_str(other).unwrap_or_else(|| ops::repr(other)),
        };
        attrs.push((k, s));
    }
    al.finish(vm)?;
    if inline {
        let body = to_inline(vm, body, span, "helia.span")?;
        Ok(Value::content(Content::Inline(vec![Inline::Span { role: Symbol::new(&*role), attrs, body }])))
    } else {
        let body = to_content(vm, body, span)?;
        let body = match body {
            Content::Inline(v) => Content::Inline(crate::content::trim_inlines(v)),
            c => c,
        };
        Ok(Value::content(Content::Block(vec![Block::Group { role: Symbol::new(&*role), attrs, body }])))
    }
}

// ------------------------------------------------------------------ queries

fn program_text(vm: &Vm, v: &Value, span: TSpan) -> R<Arc<str>> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        Value::Content(c) => Ok(Arc::from(c.plain_text())),
        other => {
            Err(vm.ty(span, format!("expected a Datalog program (string or raw), found {}", ops::long_name(other))))
        }
    }
}

fn parse_shape(vm: &Vm, v: &Value, span: TSpan) -> R<Shape> {
    let pairs: Vec<(String, Value)> = match v {
        Value::Dict(d) => d.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        Value::Record(r) => r.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        other => {
            return Err(vm.error(
                codes::E_QUERY_SHAPE,
                span,
                format!("expected a shape dictionary, found {}", ops::long_name(other)),
            ));
        }
    };
    let mut cols = Vec::new();
    for (k, t) in pairs {
        let ty = match t.as_str() {
            Some("entry-ref" | "entry") => ColumnType::EntryRef,
            Some("string" | "str") => ColumnType::String,
            Some("number" | "int" | "float") => ColumnType::Number,
            Some("date") => ColumnType::Date,
            Some("content") => ColumnType::Content,
            Some("any") => ColumnType::Any,
            _ => return Err(vm.error(codes::E_QUERY_SHAPE, span, format!("unknown column type for `{k}`"))),
        };
        cols.push((Symbol::new(k), ty));
    }
    Ok(Shape(cols))
}

fn term_matches(t: &Term, ty: ColumnType) -> bool {
    match ty {
        ColumnType::Any => true,
        ColumnType::EntryRef | ColumnType::String => matches!(t, Term::Entry(_) | Term::Str(_) | Term::Label(_)),
        ColumnType::Number => matches!(t, Term::Int(_) | Term::Float(_)),
        ColumnType::Date => matches!(t, Term::Date(_) | Term::DateTime(_)),
        ColumnType::Content => matches!(t, Term::Content(_) | Term::Str(_)),
    }
}

fn query(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let prog = al.expect(vm, "program")?;
    let shape = al.eat().or_else(|| al.named("shape"));
    al.finish(vm)?;
    let program = program_text(vm, &prog, span)?;
    let shape = match shape {
        None | Some(Value::None) => None,
        Some(s) => Some(parse_shape(vm, &s, span)?),
    };
    let uses_today = program.split(|c: char| !c.is_alphanumeric() && c != '-').any(|w| w == "today");
    if uses_today {
        vm.st.deps.uses_today = true;
    }
    vm.st.deps.queries.push(QueryRequest {
        program: program.clone(),
        shape: shape.clone(),
        // helia-build computes the relations read (through rules) itself.
        reads: BTreeSet::new(),
        uses_today,
    });
    if matches!(vm.pass, Pass::Facts) {
        return Ok(Value::array([]));
    }
    let rows = vm.host.query(&program, shape.as_ref()).map_err(|d| with_span(vm, d, span))?;
    if let Some(shape) = &shape {
        for (col, ty) in &shape.0 {
            let Some(ci) = rows.columns.iter().position(|c| c == col) else {
                return Err(vm.error(
                    codes::E_QUERY_SHAPE,
                    span,
                    format!("query result has no column `{col}` declared by its shape"),
                ));
            };
            if let Some(bad) = rows.rows.iter().find_map(|r| r.get(ci).filter(|t| !term_matches(t, *ty))) {
                return Err(vm.error(
                    codes::E_QUERY_SHAPE,
                    span,
                    format!("column `{col}` has value {bad}, expected {ty:?}"),
                ));
            }
        }
    }
    Ok(rows.to_value())
}

fn dl_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        if c == '"' || c == '\\' {
            o.push('\\');
        }
        o.push(c);
    }
    o.push('"');
    o
}

fn backlinks(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let id = match al.eat() {
        Some(v) => expect_str(vm, &v, span, "entry ID")?.to_string(),
        None => vm.st.id.to_string(),
    };
    al.finish(vm)?;
    let program = format!("?from -: backlink {} ?from\norder by ?from", dl_quote(&id));
    vm.st.deps.queries.push(QueryRequest {
        program: Arc::from(program.as_str()),
        shape: None,
        reads: BTreeSet::new(),
        uses_today: false,
    });
    if matches!(vm.pass, Pass::Facts) {
        return Ok(Value::array([]));
    }
    let rows = vm.host.query(&program, None).map_err(|d| with_span(vm, d, span))?;
    let ci = rows.columns.iter().position(|c| c.as_str() == "from").unwrap_or(0);
    Ok(Value::array(rows.rows.iter().filter_map(|r| r.get(ci)).map(Term::to_value)))
}

/// `helia.entry(id)`: another entry's record, `(id:, kind:, title:, meta:)`, as
/// `helia.self` gives this one's. `meta` holds the entry's `meta` facts (a
/// dictionary; an absent field is absent, so `e.meta.at("venue", default:
/// none)`). `none` when there is no such entry. It reads query results, so it is
/// `none` in the first pass and must not feed `helia.meta`.
fn entry(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let v = al.expect(vm, "id")?;
    al.finish(vm)?;
    let id = expect_str(vm, &v, span, "entry ID")?.to_string();
    let q = dl_quote(&id);
    let programs = [format!("?t -: title {q} ?t"), format!("?k, ?v -: meta {q} ?k ?v\norder by ?k")];
    for p in &programs {
        vm.st.deps.queries.push(QueryRequest {
            program: Arc::from(p.as_str()),
            shape: None,
            reads: BTreeSet::new(),
            uses_today: false,
        });
    }
    if matches!(vm.pass, Pass::Facts) {
        return Ok(Value::None);
    }
    let Some(info) = vm.host.entry_info(&EntryId::new(&id)) else {
        return Ok(Value::None);
    };
    let rows = vm.host.query(&programs[1], None).map_err(|d| with_span(vm, d, span))?;
    let col = |c: &str| rows.columns.iter().position(|x| x.as_str() == c);
    let mut meta = Dict::new();
    if let (Some(k), Some(v)) = (col("k"), col("v")) {
        for r in &rows.rows {
            if let (Some(Term::Str(key)), Some(val)) = (r.get(k), r.get(v)) {
                meta.insert(key.clone(), val.to_value());
            }
        }
    }
    let mut r = Record::new();
    r.insert(Symbol::new("id"), Value::str(id.as_str()));
    r.insert(Symbol::new("kind"), Value::str(info.kind.as_ref().map_or("note", |k| k.as_str())));
    r.insert(Symbol::new("title"), info.title.map(Value::content).unwrap_or(Value::None));
    r.insert(Symbol::new("meta"), Value::Dict(Arc::new(meta)));
    Ok(Value::Record(Arc::new(r)))
}

// ------------------------------------------------------------------ externs

fn declare_extern(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let bad = |vm: &Vm, m: String| vm.error(codes::E_EXTERN, span, m);
    let name = match al.named("name").or_else(|| al.eat()) {
        Some(Value::Str(s)) => s,
        Some(other) => return Err(bad(vm, format!("extern name must be a string, found {}", ops::long_name(&other)))),
        None => return Err(vm.error(codes::E_ARITY, span, "missing argument: name")),
    };
    let mut args = Vec::new();
    match al.named("args") {
        None | Some(Value::None) => {}
        Some(Value::Dict(d)) => {
            for (k, t) in d.iter() {
                let ty = match t {
                    Value::Str(s) => {
                        ArgType::parse(s).ok_or_else(|| bad(vm, format!("unknown argument type `{s}` for `{k}`")))?
                    }
                    Value::Auto | Value::None => ArgType::Any,
                    other => {
                        return Err(bad(
                            vm,
                            format!("argument type must be a string, found {}", ops::long_name(other)),
                        ));
                    }
                };
                args.push((Symbol::new(&**k), ty));
            }
        }
        Some(Value::Array(a)) => {
            for x in a.iter() {
                let s = expect_str(vm, x, span, "argument name")?;
                args.push((Symbol::new(&*s), ArgType::Any));
            }
        }
        Some(other) => {
            return Err(bad(vm, format!("extern args must be a dictionary, found {}", ops::long_name(&other))));
        }
    }
    let returns = match al.named("returns") {
        None => ReturnType::Svg,
        Some(Value::Str(s)) => ReturnType::parse(&s).ok_or_else(|| bad(vm, format!("unknown return type `{s}`")))?,
        Some(other) => return Err(bad(vm, format!("returns must be a string, found {}", ops::long_name(&other)))),
    };
    let mut stdin: Option<Value> = None;
    let run = match al.named("run") {
        Some(Value::Str(s)) => RunSpec::InProcess(Symbol::new(&*s)),
        Some(Value::Dict(d)) => {
            let command = match d.get("command") {
                Some(Value::Str(s)) => vec![s.to_string()],
                Some(Value::Array(a)) => {
                    let mut v = Vec::new();
                    for x in a.iter() {
                        v.push(expect_str(vm, x, span, "command")?.to_string());
                    }
                    v
                }
                _ => return Err(bad(vm, "extern run needs a `command` (string or array of strings)".into())),
            };
            if command.is_empty() {
                return Err(bad(vm, "extern command must not be empty".into()));
            }
            match d.get("stdin") {
                None | Some(Value::None) => {}
                Some(v @ (Value::Func(_) | Value::Str(_))) => stdin = Some(v.clone()),
                Some(other) => {
                    return Err(bad(
                        vm,
                        format!("stdin must be a function or string, found {}", ops::long_name(other)),
                    ));
                }
            }
            let stdout = match d.get("stdout") {
                Some(Value::Str(s)) => s.to_string(),
                None | Some(Value::Auto) => format!("{returns:?}").to_lowercase(),
                Some(other) => {
                    return Err(bad(vm, format!("stdout must be a string, found {}", ops::long_name(other))));
                }
            };
            let timeout_secs = match d.get("timeout") {
                Some(Value::Int(i)) if *i > 0 => *i as u64,
                None => 60,
                Some(other) => {
                    return Err(bad(
                        vm,
                        format!("timeout must be a positive integer, found {}", ops::repr_short(other)),
                    ));
                }
            };
            let network = match d.get("network") {
                Some(Value::Bool(b)) => *b,
                None => false,
                Some(other) => {
                    return Err(bad(vm, format!("network must be a boolean, found {}", ops::long_name(other))));
                }
            };
            let mut read_paths = Vec::new();
            if let Some(Value::Array(a)) = d.get("read").or_else(|| d.get("read-paths")) {
                for x in a.iter() {
                    read_paths.push(Utf8PathBuf::from(&*expect_str(vm, x, span, "read path")?));
                }
            }
            let mut files = std::collections::BTreeMap::new();
            if let Some(Value::Dict(f)) = d.get("files") {
                for (k, v) in f.iter() {
                    files.insert(k.to_string(), Symbol::new(&*expect_str(vm, v, span, "file argument")?));
                }
            }
            for k in d.keys() {
                if !matches!(
                    &**k,
                    "command" | "stdin" | "stdout" | "timeout" | "network" | "read" | "read-paths" | "files"
                ) {
                    return Err(bad(vm, format!("unknown extern run option `{k}`")));
                }
            }
            RunSpec::Command { command, stdout, timeout_secs, network, read_paths, files }
        }
        None => return Err(bad(vm, "extern needs `run`".into())),
        Some(other) => {
            return Err(bad(vm, format!("run must be a dictionary or string, found {}", ops::long_name(&other))));
        }
    };
    let version = match al.named("version") {
        None | Some(Value::None) => String::new(),
        Some(Value::Str(s)) => s.to_string(),
        Some(other) => return Err(bad(vm, format!("version must be a string, found {}", ops::long_name(&other)))),
    };
    let trusted = match al.named("trusted") {
        Some(v) => expect_bool(vm, &v, span, "trusted")?,
        None => false,
    };
    let concurrency = match al.named("concurrency") {
        None | Some(Value::None) => None,
        Some(v) => Some(expect_int(vm, &v, span, "concurrency")?.max(1) as usize),
    };
    al.finish(vm)?;
    let spec = Arc::new(ExternSpec { name: Symbol::new(&*name), args, returns, run, version, trusted, concurrency });
    let base =
        Arc::new(Func { name: Some(Symbol::new(&*name)), repr: FuncRepr::Extern(spec), span: Some(vm.span(span)) });
    Ok(match stdin {
        None => Value::Func(base),
        Some(f) => {
            let mut named = indexmap::IndexMap::new();
            named.insert(Symbol::new(STDIN_KEY), f);
            Value::func(Func {
                name: Some(Symbol::new(&*name)),
                repr: FuncRepr::With { func: base, args: helia_core::Args { pos: vec![], named } },
                span: Some(vm.span(span)),
            })
        }
    })
}

/// Reserved named argument carrying an extern's `stdin` builder. User code
/// cannot spell it (`$` is not an identifier character).
pub const STDIN_KEY: &str = "$stdin";

fn arg_ok(ty: ArgType, v: &Value) -> bool {
    match ty {
        ArgType::String => matches!(v, Value::Str(_)),
        ArgType::Content => matches!(v, Value::Content(_) | Value::Str(_)),
        ArgType::Int => matches!(v, Value::Int(_)),
        ArgType::Float | ArgType::Number => matches!(v, Value::Int(_) | Value::Float(_)),
        ArgType::Bool => matches!(v, Value::Bool(_)),
        ArgType::Json => crate::value::is_jsonable(v),
        ArgType::Capture => crate::value::is_capture(v),
        ArgType::Asset => crate::value::is_asset(v),
        ArgType::Any => true,
    }
}

/// Call an extern.
pub fn call_extern(vm: &mut Vm, spec: Arc<ExternSpec>, _stdin: Option<Value>, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let stdin_fn = al.named(STDIN_KEY);
    let bad = |vm: &Vm, m: String| vm.error(codes::E_EXTERN_ARGS, span, m);
    let mut vals: Vec<Option<Value>> = vec![None; spec.args.len()];
    let mut next = 0;
    while let Some(v) = al.eat() {
        if next >= spec.args.len() {
            return Err(bad(vm, format!("too many arguments to extern `{}` (expects {})", spec.name, spec.args.len())));
        }
        vals[next] = Some(v);
        next += 1;
    }
    for (k, v) in al.take_named() {
        let Some(i) = spec.args.iter().position(|(n, _)| *n == k) else {
            return Err(bad(vm, format!("extern `{}` has no argument `{k}`", spec.name)));
        };
        if vals[i].is_some() {
            return Err(bad(vm, format!("argument `{k}` given twice")));
        }
        vals[i] = Some(v);
    }
    let mut args = Vec::with_capacity(spec.args.len());
    for ((n, ty), v) in spec.args.iter().zip(vals) {
        let Some(v) = v else {
            return Err(bad(vm, format!("missing argument `{n}` to extern `{}`", spec.name)));
        };
        if !arg_ok(*ty, &v) {
            return Err(bad(
                vm,
                format!(
                    "argument `{n}` of extern `{}` expects {}, found {}",
                    spec.name,
                    format!("{ty:?}").to_lowercase(),
                    ops::long_name(&v)
                ),
            ));
        }
        args.push((n.clone(), v));
    }
    let stdin: Option<Arc<str>> = match stdin_fn {
        None => None,
        Some(Value::Str(s)) => Some(s),
        Some(Value::Func(f)) => {
            let pos = args.iter().map(|(_, v)| v.clone()).collect();
            let r = vm.call_func(&f, helia_core::Args { pos, named: Default::default() }, span)?;
            match r {
                Value::Str(s) => Some(s),
                Value::Content(c) => Some(Arc::from(c.plain_text())),
                other => {
                    return Err(vm.error(
                        codes::E_EXTERN,
                        span,
                        format!("extern stdin builder must return a string, found {}", ops::long_name(&other)),
                    ));
                }
            }
        }
        Some(other) => {
            return Err(vm.error(codes::E_EXTERN, span, format!("malformed stdin ({})", ops::long_name(&other))));
        }
    };
    let req = ExternRequest::new(spec.clone(), args, stdin);
    vm.st.deps.externs.push(req.clone());
    let e = vm.st.entry_term();
    vm.st.fact("uses-extern", [e, Term::str(spec.name.as_str())]);
    if spec.returns.is_data() {
        let r = vm.host.call_extern(&req).map_err(|d| with_span(vm, d, span))?;
        return match r {
            ExternResult::Json(v) => Ok(v),
            ExternResult::Text(s) => Ok(Value::Str(s)),
            other => Err(vm.error(
                codes::E_EXTERN_OUTPUT,
                span,
                format!("extern `{}` declared `{:?}` but produced {}", spec.name, spec.returns, result_kind(&other)),
            )),
        };
    }
    Ok(Value::content(Content::Inline(vec![Inline::Island(req)])))
}

fn result_kind(r: &ExternResult) -> &'static str {
    match r {
        ExternResult::Svg(_) => "svg",
        ExternResult::Html(_) => "html",
        ExternResult::Text(_) => "text",
        ExternResult::Json(_) => "json",
        ExternResult::Png(_) => "png",
        ExternResult::Asset(_) => "asset",
    }
}

// ------------------------------------------------------------------ kinds

/// Apply a kind to the entry (`#show: kind`).
pub fn apply_kind(vm: &mut Vm, k: Arc<KindSpec>, span: TSpan) -> R<()> {
    if let Some((existing, _)) = &vm.st.kind
        && existing.name != k.name
    {
        return Err(vm.rt(span, format!("kind `{}` is already applied to this entry", existing.name)));
    }
    let s = vm.span(span);
    vm.st.kind = Some((k, Some(s)));
    Ok(())
}

/// Calling a kind value on content applies it and returns the content.
pub fn call_kind(vm: &mut Vm, k: Arc<KindSpec>, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let body = al.expect(vm, "body")?;
    al.finish(vm)?;
    if !vm.pure {
        apply_kind(vm, k, span)?;
    }
    Ok(body)
}

// ------------------------------------------------------------------ captures

fn opt_pair_ints(vm: &Vm, v: Option<Value>, span: TSpan, what: &str) -> R<Option<(u32, u32)>> {
    match v {
        None | Some(Value::None) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            let x = expect_int(vm, &a[0], span, what)?;
            let y = expect_int(vm, &a[1], span, what)?;
            if x < 1 || y < x {
                return Err(vm.error(codes::E_CAPTURE, span, format!("invalid line range ({x}, {y})")));
            }
            Ok(Some((x.min(u32::MAX as i64) as u32, y.min(u32::MAX as i64) as u32)))
        }
        Some(other) => {
            Err(vm.ty(span, format!("expected a pair of integers for {what}, found {}", ops::repr_short(&other))))
        }
    }
}

fn opt_pair_strs(vm: &Vm, v: Option<Value>, span: TSpan, what: &str) -> R<Option<(String, String)>> {
    match v {
        None | Some(Value::None) => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            let x = expect_str(vm, &a[0], span, what)?;
            let y = expect_str(vm, &a[1], span, what)?;
            Ok(Some((x.to_string(), y.to_string())))
        }
        Some(other) => {
            Err(vm.ty(span, format!("expected a pair of strings for {what}, found {}", ops::repr_short(&other))))
        }
    }
}

fn opt_str_val(v: &Option<String>) -> Value {
    v.as_ref().map(Value::str).unwrap_or(Value::None)
}

fn capture(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let source = al.expect(vm, "source")?;
    let path = al.expect(vm, "path")?;
    let rev = al.named("rev");
    let lines = al.named("lines");
    let symbol = al.named("symbol");
    let between = al.named("between");
    let lang = al.named("lang");
    al.finish(vm)?;
    let source = expect_str(vm, &source, span, "source")?;
    let path = expect_str(vm, &path, span, "path")?;
    let rev = match rev {
        None | Some(Value::None) => None,
        Some(v) => Some(expect_str(vm, &v, span, "rev")?.to_string()),
    };
    let lang = match lang {
        None | Some(Value::Auto) | Some(Value::None) => None,
        Some(v) => Some(expect_str(vm, &v, span, "lang")?.to_string()),
    };
    let symbol = match symbol {
        None | Some(Value::None) => None,
        Some(v) => Some(expect_str(vm, &v, span, "symbol")?.to_string()),
    };
    let selector = Selector {
        lines: opt_pair_ints(vm, lines, span, "lines")?,
        between: opt_pair_strs(vm, between, span, "between")?,
        symbol,
    };
    let req = CaptureRequest {
        source: CaptureSource(source.to_string()),
        path: Utf8PathBuf::from(&*path),
        rev: rev.clone(),
        selector,
        lang,
    };
    vm.st.deps.captures.push(req.clone());
    let rec = vm.host.capture(&req).map_err(|d| with_span(vm, d, span))?;
    let e = vm.st.entry_term();
    vm.st.fact(
        "capture",
        [
            e.clone(),
            Term::str(&rec.source.0),
            Term::str(rec.path.as_str()),
            Term::str(rec.rev.as_deref().unwrap_or("")),
            Term::str(rec.hash.to_hex()),
        ],
    );
    if rec.stale == Some(true) {
        vm.st.fact("capture-stale", [e, Term::str(rec.path.as_str())]);
        vm.warn(codes::W_STALE_CAPTURE, span, format!("captured file {} differs from its stored snapshot", rec.path));
    }
    let mut r = Record::new();
    r.insert(Symbol::new("path"), Value::str(rec.path.as_str()));
    r.insert(Symbol::new("source"), Value::str(&rec.source.0));
    r.insert(Symbol::new("rev"), opt_str_val(&rec.rev));
    r.insert(Symbol::new("commit"), opt_str_val(&rec.commit));
    r.insert(Symbol::new("hash"), Value::str(rec.hash.to_hex()));
    r.insert(Symbol::new("text"), Value::Str(rec.text.clone()));
    r.insert(Symbol::new("url"), opt_str_val(&rec.url));
    r.insert(Symbol::new("lang"), opt_str_val(&rec.lang));
    r.insert(Symbol::new("stale"), rec.stale.map(Value::Bool).unwrap_or(Value::None));
    r.insert(Symbol::new("start-line"), Value::Int(rec.start_line as i64));
    let receiver = Value::Record(Arc::new(r.clone()));
    r.insert(Symbol::new("code"), Value::func(Func::bound("capture.code", receiver)));
    Ok(Value::Record(Arc::new(r)))
}

/// `capture.code(lines:, between:, symbol:)`.
pub fn capture_code(vm: &mut Vm, receiver: Value, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let lines = opt_pair_ints(vm, al.named("lines"), span, "lines")?;
    let between = opt_pair_strs(vm, al.named("between"), span, "between")?;
    let lang_override = al.named("lang");
    if let Some(Value::Str(_)) = al.named("symbol") {
        return Err(vm.error(codes::E_CAPTURE, span, "symbol selectors are not supported yet (v2)"));
    }
    al.finish(vm)?;
    let Value::Record(r) = &receiver else { return Err(vm.rt(span, "malformed capture record")) };
    let get = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let text = get("text").unwrap_or_default();
    let start = match r.get("start-line") {
        Some(Value::Int(i)) => (*i).max(1) as u32,
        _ => 1,
    };
    let all: Vec<&str> = text.lines().collect();
    let (mut first, mut sel): (u32, Vec<&str>) = (start, all.clone());
    if let Some((a, b)) = lines {
        // Lines are relative to the record's text (line 1 = its first line).
        let lo = (a - 1) as usize;
        let hi = (b as usize).min(all.len());
        if lo >= all.len() || lo >= hi {
            return Err(vm.error(
                codes::E_CAPTURE,
                span,
                format!("lines ({a}, {b}) are outside the captured text ({} lines)", all.len()),
            ));
        }
        first = start + a - 1;
        sel = all[lo..hi].to_vec();
    }
    if let Some((re1, re2)) = between {
        let r1 =
            regex::Regex::new(&re1).map_err(|e| vm.error(codes::E_CAPTURE, span, format!("invalid regex: {e}")))?;
        let r2 =
            regex::Regex::new(&re2).map_err(|e| vm.error(codes::E_CAPTURE, span, format!("invalid regex: {e}")))?;
        let Some(i) = sel.iter().position(|l| r1.is_match(l)) else {
            return Err(vm.error(codes::E_CAPTURE, span, format!("no line matches {re1:?}")));
        };
        let j = sel[i + 1..].iter().position(|l| r2.is_match(l)).map(|j| i + 1 + j).unwrap_or(sel.len());
        first += (i + 1) as u32;
        sel = sel[i + 1..j].to_vec();
    }
    let last = first + (sel.len() as u32).saturating_sub(1);
    let lang = match lang_override {
        Some(Value::Str(s)) => Some(s.to_string()),
        _ => get("lang"),
    };
    let body = Block::Raw { lang, text: Arc::from(sel.join("\n")) };
    let attrs = vec![
        (Symbol::new("path"), get("path").unwrap_or_default()),
        (Symbol::new("rev"), get("rev").unwrap_or_default()),
        (Symbol::new("commit"), get("commit").unwrap_or_default()),
        (Symbol::new("lines"), format!("{first}-{last}")),
    ];
    Ok(Value::content(Content::Block(vec![Block::Group {
        role: Symbol::new("capture"),
        attrs,
        body: Content::Block(vec![body]),
    }])))
}

// ------------------------------------------------------------------ widgets, assets, html

fn widget(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let name = al.expect(vm, "name")?;
    let props = al.eat().or_else(|| al.named("props")).unwrap_or(Value::None);
    let body = al.eat().or_else(|| al.named("body"));
    al.finish(vm)?;
    let name = expect_str(vm, &name, span, "widget name")?;
    if !crate::value::is_jsonable(&props) {
        return Err(vm.error(codes::E_WIDGET, span, "widget props must be JSON-representable (no functions)"));
    }
    let props = match props {
        Value::None => Value::dict([]),
        p => p,
    };
    let e = vm.st.entry_term();
    vm.st.fact("uses-widget", [e, Term::str(&*name)]);
    let name = Symbol::new(&*name);
    match body {
        None | Some(Value::None) => {
            Ok(Value::content(Content::Inline(vec![Inline::Widget { name, props, slot: None }])))
        }
        Some(b) => {
            let c = to_content(vm, b, span)?;
            match crate::content::to_inlines(c) {
                Ok(v) => Ok(Value::content(Content::Inline(vec![Inline::Widget {
                    name,
                    props,
                    slot: Some(crate::content::trim_inlines(v)),
                }]))),
                Err(c) => Ok(Value::content(Content::Block(vec![Block::Widget { name, props, slot: Some(c) }]))),
            }
        }
    }
}

/// Resolve an asset through the host, recording the dependency and fact.
pub fn resolve_asset(vm: &mut Vm, name: &str, span: TSpan) -> R<AssetRecord> {
    vm.st.deps.assets.insert(Arc::from(name));
    let rec = vm.host.asset(name).map_err(|d| with_span(vm, d, span))?;
    let e = vm.st.entry_term();
    vm.st.fact("asset-ref", [e, Term::str(rec.hash.to_hex())]);
    Ok(rec)
}

/// `helia.withheld(asset)`: whether the profile being rendered withholds the
/// asset (`[profiles.NAME] withhold-assets`, minus `publish-assets`), so a layout can leave out its
/// link. Takes an asset record (matched by name) or an asset hash (as the
/// `reference-pdf` relation gives it). Always false in the first pass.
fn withheld(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let a = al.expect(vm, "asset")?;
    al.finish(vm)?;
    let yes = match &a {
        Value::Record(r) => match r.get("name").and_then(Value::as_str) {
            Some(name) => {
                // `withhold-assets`, minus the `publish-assets` exceptions.
                let matches = |key: &str| match vm.host.setting(key) {
                    Some(Value::Array(ps)) => ps
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|p| helia_core::glob_match(p.trim_start_matches('/'), name.trim_start_matches('/'))),
                    _ => false,
                };
                matches("withhold-assets") && !matches("publish-assets")
            }
            None => false,
        },
        Value::Str(h) => match vm.host.setting("withheld-assets") {
            Some(Value::Array(hs)) => hs.iter().any(|x| x.as_str() == Some(&**h)),
            _ => false,
        },
        Value::None => false,
        v => {
            return Err(
                vm.ty(span, format!("helia.withheld: expected an asset or a hash, found {}", crate::ops::long_name(v)))
            );
        }
    };
    Ok(Value::Bool(yes))
}

fn embed_pdf(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let asset = al.expect(vm, "asset")?;
    let page = al.named("page");
    al.finish(vm)?;
    let rec = match &asset {
        Value::Str(s) => resolve_asset(vm, s, span)?,
        v if crate::value::is_missing_asset(v) => {
            let name = match v {
                Value::Record(r) => r.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                _ => String::new(),
            };
            return Err(vm.error(codes::E_ASSET, span, format!("cannot embed missing asset `{name}`")));
        }
        v => crate::value::asset_from_value(v)
            .ok_or_else(|| vm.ty(span, format!("expected an asset record, found {}", ops::long_name(v))))?,
    };
    let page = match page {
        None | Some(Value::None) => None,
        Some(v) => Some(expect_int(vm, &v, span, "page")?.clamp(1, u32::MAX as i64) as u32),
    };
    Ok(Value::content(Content::Block(vec![Block::Pdf { asset: rec, page }])))
}

const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "cite", "code", "data", "dfn", "em", "i", "img", "kbd", "mark", "q", "s",
    "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr", "del", "ins", "svg",
];

fn html(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let tag = al.expect(vm, "tag")?;
    let attrs = al.eat().or_else(|| al.named("attrs")).unwrap_or(Value::None);
    let body = al.eat().or_else(|| al.named("body")).unwrap_or(Value::None);
    al.finish(vm)?;
    if let Some(Value::Bool(false)) = vm.host.setting("allow-html") {
        return Err(vm.error(codes::E_HTML_DISALLOWED, span, "helia.html is disallowed under this profile"));
    }
    let tag = expect_str(vm, &tag, span, "tag")?;
    if tag.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(vm.rt(span, format!("invalid HTML tag name {tag:?}")));
    }
    let mut out_attrs = Vec::new();
    let pairs: Vec<(String, Value)> = match &attrs {
        Value::None => vec![],
        Value::Dict(d) => d.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        Value::Record(r) => r.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        other => return Err(vm.ty(span, format!("expected attribute dictionary, found {}", ops::long_name(other)))),
    };
    for (k, v) in pairs {
        let s = match &v {
            Value::None | Value::Bool(false) => continue,
            Value::Bool(true) => String::new(),
            Value::Content(c) => c.plain_text(),
            other => ops::to_str(other).unwrap_or_else(|| ops::repr(other)),
        };
        out_attrs.push((Symbol::new(k), s));
    }
    let body = to_content(vm, body, span)?;
    let tag = Symbol::new(&*tag);
    if INLINE_TAGS.contains(&tag.as_str()) {
        match crate::content::to_inlines(body) {
            Ok(v) => return Ok(Value::content(Content::Inline(vec![Inline::Html { tag, attrs: out_attrs, body: v }]))),
            Err(c) => return Ok(Value::content(Content::Block(vec![Block::Html { tag, attrs: out_attrs, body: c }]))),
        }
    }
    let body = match body {
        Content::Inline(v) => Content::Inline(crate::content::trim_inlines(v)),
        c => c,
    };
    Ok(Value::content(Content::Block(vec![Block::Html { tag, attrs: out_attrs, body }])))
}
