//! Literate programming builtins (`helia.chunk`, `helia.tangle`,
//! `helia.chunk-code`). The algorithms live in `helia-literate`; this module
//! only converts between language values, facts and content.
//!
//! - `helia.chunk(code, name: none, lang: auto, file: none, order: 0,
//!   after: none)` declares a chunk piece, emits the `chunk`, `chunk-body`
//!   and `chunk-ref` facts, and returns a record describing it. In the second
//!   pass the record also carries the piece's context in the whole project
//!   (other pieces of the chunk, where it is used, the files it lands in,
//!   resolved references, the expanded program) and the tangle diagnostics
//!   about the piece are reported at its source line.
//! - `helia.tangle(file: none, chunk: none)` (second pass) returns the
//!   tangled text of a file or the expansion of a chunk.
//! - `helia.chunk-code(chunk, check: none)` returns the code of a piece as
//!   content: noweb references become links to the referenced chunk, and
//!   when `check` is the output of the Agda helper (`agda-literate`) Agda's
//!   semantic highlighting is used (identifiers link to their definitions,
//!   across chunks and entries) and Agda's messages about the piece are
//!   reported (`E-CHUNK-CHECK`) and attached to its lines.

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_core::{Block, Content, Dict, Inline, Pass, Record, Symbol, Target, Term, Value, codes};
use helia_literate::agda;
use helia_literate::{Index, Piece, TangleOptions};
use typst_syntax::Span as TSpan;

use crate::builtins::expect_str;
use crate::eval::{ArgList, R, Vm};
use crate::ops;

fn sym(s: &str) -> Symbol {
    Symbol::new(s)
}

fn opt_str(vm: &Vm, v: Option<Value>, span: TSpan, what: &str) -> R<Option<String>> {
    match v {
        None | Some(Value::None) | Some(Value::Auto) => Ok(None),
        Some(v) => Ok(Some(expect_str(vm, &v, span, what)?.to_string())),
    }
}

/// Find the single raw element of a content value.
fn find_raw(c: &Content, out: &mut Vec<(Option<String>, Arc<str>)>) {
    fn inl(v: &[Inline], out: &mut Vec<(Option<String>, Arc<str>)>) {
        for i in v {
            match i {
                Inline::RawSpan { lang, text } => out.push((lang.clone(), text.clone())),
                Inline::Span { body, .. } | Inline::Emph(body) | Inline::Strong(body) => inl(body, out),
                _ => {}
            }
        }
    }
    fn blk(v: &[Block], out: &mut Vec<(Option<String>, Arc<str>)>) {
        for b in v {
            match b {
                Block::Raw { lang, text } => out.push((lang.clone(), text.clone())),
                Block::Paragraph(i) => inl(i, out),
                Block::Labelled { body, .. } => blk(std::slice::from_ref(body), out),
                Block::Group { body, .. } => find_raw(body, out),
                _ => {}
            }
        }
    }
    match c {
        Content::Block(b) => blk(b, out),
        Content::Inline(i) => inl(i, out),
    }
}

/// The code argument: a string, raw content, content holding exactly one
/// raw element, or a record with a `text` field (a capture).
fn code_arg(vm: &Vm, v: &Value, span: TSpan) -> R<(Option<String>, String, bool)> {
    match v {
        Value::Str(s) => Ok((None, s.to_string(), false)),
        Value::Content(c) => {
            let mut found = Vec::new();
            find_raw(c, &mut found);
            match found.len() {
                1 => {
                    let (lang, text) = found.pop().expect("one");
                    Ok((lang.filter(|l| !l.is_empty()), text.to_string(), true))
                }
                0 => Err(vm.error(codes::E_CHUNK, span, "a chunk's body must be a raw block (```lang ... ```)")),
                n => Err(vm.error(codes::E_CHUNK, span, format!("a chunk's body must hold one raw block, found {n}"))),
            }
        }
        Value::Record(r) => match r.get(&sym("text")) {
            Some(Value::Str(t)) => {
                let lang = match r.get(&sym("lang")) {
                    Some(Value::Str(l)) if !l.is_empty() => Some(l.to_string()),
                    _ => None,
                };
                Ok((lang, t.to_string(), false))
            }
            _ => Err(vm.error(codes::E_CHUNK, span, "a chunk's code record needs a `text` field")),
        },
        other => {
            Err(vm.ty(span, format!("expected a raw block or string for chunk code, found {}", ops::long_name(other))))
        }
    }
}

/// 1-based line of the first code line in the entry source, from the call
/// span (the call site in this entry when the call comes from an imported
/// function).
fn code_line(vm: &Vm, span: TSpan, text: &str, is_raw: bool) -> u32 {
    let s = vm.span(span);
    if s.entry != vm.st.id {
        return 0;
    }
    let src = vm.parsed.source.text();
    let range = s.range.start.min(src.len())..s.range.end.min(src.len());
    let line_of = |byte: usize| src[..byte].matches('\n').count() as u32 + 1;
    let first = text.lines().next().unwrap_or("").trim();
    if is_raw {
        let seg = &src[range.clone()];
        // The first line after an opening fence whose trimmed text is the first code line.
        let mut off = 0;
        while let Some(i) = seg[off..].find("```") {
            let at = off + i;
            if let Some(nl) = seg[at..].find('\n') {
                let line_start = range.start + at + nl + 1;
                let next = src[line_start..].lines().next().unwrap_or("").trim();
                if next == first || first.is_empty() {
                    return line_of(line_start);
                }
            }
            off = at + 3;
        }
    }
    if !first.is_empty()
        && let Some(i) = src[range.clone()].find(first)
    {
        return line_of(range.start + i);
    }
    line_of(range.start)
}

/// `helia.chunk(code, name:, lang:, file:, order:, after:)`.
pub fn chunk(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let code = al
        .eat()
        .or_else(|| al.named("code"))
        .ok_or_else(|| vm.error(codes::E_ARITY, span, "missing argument: code"))?;
    let name = opt_str(vm, al.named("name"), span, "chunk name")?;
    let lang = opt_str(vm, al.named("lang"), span, "chunk lang")?;
    let file = opt_str(vm, al.named("file"), span, "chunk file")?;
    let after = opt_str(vm, al.named("after"), span, "chunk after")?;
    let order = match al.named("order") {
        None | Some(Value::None) | Some(Value::Auto) => 0,
        Some(Value::Int(i)) => i,
        Some(other) => {
            return Err(vm.ty(span, format!("expected integer for chunk order, found {}", ops::long_name(&other))));
        }
    };
    al.finish(vm)?;
    let (raw_lang, mut text, is_raw) = code_arg(vm, &code, span)?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if let Some(n) = &name
        && (n.contains("<<") || n.contains(">>") || n.contains('\n') || n.trim().is_empty())
    {
        return Err(vm.error(codes::E_CHUNK, span, format!("invalid chunk name {n:?}")));
    }
    let name = name.map(|n| n.trim().to_string()).or_else(|| file.clone()).unwrap_or_default();
    let lang = lang
        .or(raw_lang)
        .or_else(|| file.as_deref().and_then(helia_literate::lang_from_file).map(str::to_string))
        .unwrap_or_default();
    let entry = vm.st.id.to_string();
    let seq = vm.st.facts.iter().filter(|f| f.relation.as_str() == helia_literate::REL_CHUNK).count() as u32 + 1;
    let before = vm
        .st
        .facts
        .iter()
        .filter(|f| {
            f.relation.as_str() == helia_literate::REL_CHUNK
                && !name.is_empty()
                && f.args.get(1).and_then(Term::as_text) == Some(name.as_str())
        })
        .count() as u32;
    let line = code_line(vm, span, &text, is_raw);
    let piece = Piece {
        entry: entry.clone(),
        hash: Piece::compute_hash(&entry, seq, &name, &text),
        anchor: helia_literate::anchor_for(&entry, &name, seq, before),
        name,
        lang,
        file: file.unwrap_or_default(),
        order,
        seq,
        line,
        after: after.unwrap_or_default(),
        text,
    };
    for f in piece.facts() {
        vm.st.facts.push(f);
    }

    let mut r = Record::new();
    r.insert(sym("name"), Value::str(&piece.name));
    r.insert(sym("lang"), Value::str(&piece.lang));
    r.insert(sym("file"), if piece.file.is_empty() { Value::None } else { Value::str(&piece.file) });
    r.insert(sym("text"), Value::str(&piece.text));
    r.insert(sym("anchor"), Value::str(&piece.anchor));
    r.insert(sym("seq"), Value::Int(seq as i64));
    r.insert(sym("line"), Value::Int(line as i64));
    r.insert(sym("hash"), Value::str(&piece.hash));
    r.insert(sym("entry"), Value::str(&entry));
    r.insert(
        sym("refs-names"),
        Value::array(helia_literate::refs(&piece.text).into_iter().map(|x| Value::str(x.name))),
    );
    // Second-pass context (empty in the first pass).
    let mut ctx = Context::default();
    if matches!(vm.pass, Pass::Render { .. })
        && let Some(ix) = index(vm)
        && let Some(i) = ix.find_hash(&entry, &piece.hash)
    {
        ctx = context(vm, &ix, i);
        for d in ix.diagnostics_for(&entry, &piece.anchor) {
            let mut diag = d.to_diagnostic();
            let src = vm.parsed.source.text();
            diag = match d.span_in(src) {
                Some(range) => diag.with_span(helia_core::Span::new(vm.st.id.clone(), range)),
                None => diag.with_span(vm.span(span)),
            };
            vm.diags.push(diag);
        }
    } else if piece.name.is_empty() {
        ctx.program = piece.text.clone();
    }
    r.insert(sym("pieces"), Value::array(ctx.pieces));
    r.insert(sym("index"), Value::Int(ctx.index as i64));
    r.insert(sym("prev"), ctx.prev.unwrap_or(Value::None));
    r.insert(sym("next"), ctx.next.unwrap_or(Value::None));
    r.insert(sym("used-in"), Value::array(ctx.used_in));
    r.insert(sym("files"), Value::array(ctx.files.into_iter().map(Value::str)));
    r.insert(sym("refs"), Value::array(ctx.refs));
    r.insert(sym("program"), Value::str(ctx.program));
    r.insert(sym("diagnostics"), Value::array(ctx.diagnostics));
    Ok(Value::Record(Arc::new(r)))
}

#[derive(Default)]
struct Context {
    pieces: Vec<Value>,
    index: usize,
    prev: Option<Value>,
    next: Option<Value>,
    used_in: Vec<Value>,
    files: Vec<String>,
    refs: Vec<Value>,
    program: String,
    diagnostics: Vec<Value>,
}

/// The literate index of the project (as the current profile sees it). The
/// query is memoized by the host; the index built from its rows is cached
/// here by the rows' hash (every chunk of every page asks for it).
pub(crate) fn index(vm: &mut Vm) -> Option<Arc<Index>> {
    use std::hash::{Hash, Hasher};
    static CACHE: std::sync::Mutex<Vec<(u64, Arc<Index>)>> = std::sync::Mutex::new(Vec::new());
    match vm.host.query(helia_literate::PIECES_QUERY, None) {
        Ok(rows) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            rows.hash(&mut h);
            let key = h.finish();
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, ix)) = cache.iter().find(|(k, _)| *k == key) {
                return Some(ix.clone());
            }
            let ix = Arc::new(Index::new(helia_literate::pieces_from_rows(&rows)));
            if cache.len() >= 8 {
                cache.remove(0);
            }
            cache.push((key, ix.clone()));
            Some(ix)
        }
        Err(d) => {
            vm.diags.push(d);
            None
        }
    }
}

fn pretty(vm: &Vm) -> bool {
    matches!(vm.host.setting("pretty-urls"), Some(Value::Bool(true)))
}

/// URL of `#frag` on `entry`'s page, relative to the current page.
fn url_to(vm: &Vm, entry: &str, frag: &str) -> String {
    if entry == vm.st.id.as_str() {
        format!("#{frag}")
    } else if pretty(vm) {
        format!("/{entry}/#{frag}")
    } else {
        format!("{entry}.html#{frag}")
    }
}

fn piece_value(vm: &Vm, ix: &Index, i: usize, extra: &[(&str, Value)]) -> Value {
    let p = &ix.pieces[i];
    let mut d: Dict = Dict::new();
    d.insert(Arc::from("entry"), Value::str(&p.entry));
    d.insert(Arc::from("anchor"), Value::str(&p.anchor));
    d.insert(Arc::from("name"), Value::str(&p.name));
    d.insert(Arc::from("url"), Value::str(url_to(vm, &p.entry, &p.anchor)));
    d.insert(Arc::from("line"), Value::Int(p.line as i64));
    for (k, v) in extra {
        d.insert(Arc::from(*k), v.clone());
    }
    Value::Dict(Arc::new(d))
}

fn context(vm: &Vm, ix: &Index, i: usize) -> Context {
    let p = &ix.pieces[i];
    let mut c = Context::default();
    if !p.name.is_empty() {
        let list = ix.chunk(&p.name);
        for (k, &j) in list.iter().enumerate() {
            c.pieces.push(piece_value(
                vm,
                ix,
                j,
                &[("index", Value::Int(k as i64 + 1)), ("current", Value::Bool(j == i))],
            ));
            if j == i {
                c.index = k + 1;
                c.prev = k.checked_sub(1).map(|q| piece_value(vm, ix, list[q], &[]));
                c.next = list.get(k + 1).map(|&q| piece_value(vm, ix, q, &[]));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for &j in ix.used_in(&p.name) {
            if seen.insert(j) {
                c.used_in.push(piece_value(vm, ix, j, &[]));
            }
        }
        c.files = ix.files_of(i);
        c.program = ix.expand_chunk(&p.name, &TangleOptions::default()).text;
    } else {
        c.program = ix.expand_piece(i, &TangleOptions::default()).text;
    }
    for r in helia_literate::refs(&p.text) {
        let mut d: Dict = Dict::new();
        d.insert(Arc::from("name"), Value::str(r.name));
        match ix.chunk(r.name).first() {
            Some(&j) => {
                let q = &ix.pieces[j];
                d.insert(Arc::from("entry"), Value::str(&q.entry));
                d.insert(Arc::from("anchor"), Value::str(&q.anchor));
                d.insert(Arc::from("url"), Value::str(url_to(vm, &q.entry, &q.anchor)));
            }
            None => {
                d.insert(Arc::from("url"), Value::None);
            }
        }
        c.refs.push(Value::Dict(Arc::new(d)));
    }
    for d in ix.diagnostics_for(&p.entry, &p.anchor) {
        let mut x: Dict = Dict::new();
        x.insert(Arc::from("code"), Value::str(d.code));
        x.insert(Arc::from("message"), Value::str(&d.message));
        x.insert(Arc::from("error"), Value::Bool(d.error));
        c.diagnostics.push(Value::Dict(Arc::new(x)));
    }
    c
}

/// `helia.tangle(file: none, chunk: none)`.
pub fn tangle(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let file = opt_str(vm, al.named("file").or_else(|| al.eat()), span, "file")?;
    let chunk = opt_str(vm, al.named("chunk"), span, "chunk")?;
    al.finish(vm)?;
    let mut r = Record::new();
    let mut text = String::new();
    let mut lang = String::new();
    let mut root = String::new();
    let mut pieces = Vec::new();
    let mut module = Value::None;
    let mut bundle = Value::None;
    let mut diags = Vec::new();
    if matches!(vm.pass, Pass::Render { .. })
        && let Some(ix) = index(vm)
    {
        let ex = match (&file, &chunk) {
            (Some(f), _) => ix.file(f).map(|fr| {
                lang = fr.lang.clone();
                root = fr.chunk.clone();
                ix.expand_chunk(&fr.chunk, &TangleOptions::default())
            }),
            (None, Some(c)) => {
                root = c.clone();
                if let Some(&j) = ix.chunk(c).first() {
                    lang = ix.pieces[j].lang.clone();
                }
                Some(ix.expand_chunk(c, &TangleOptions::default()))
            }
            (None, None) => return Err(vm.error(codes::E_ARITY, span, "helia.tangle needs `file:` or `chunk:`")),
        };
        if let Some(ex) = ex {
            for &j in &ex.pieces {
                pieces.push(piece_value(vm, &ix, j, &[]));
                for d in ix.diagnostics_for(&ix.pieces[j].entry, &ix.pieces[j].anchor) {
                    let mut x: Dict = Dict::new();
                    x.insert(Arc::from("code"), Value::str(d.code));
                    x.insert(Arc::from("message"), Value::str(&d.message));
                    x.insert(Arc::from("entry"), Value::str(&d.entry));
                    x.insert(Arc::from("line"), Value::Int(d.line as i64));
                    diags.push(Value::Dict(Arc::new(x)));
                }
            }
            if lang == "agda" || file.as_deref().is_some_and(|f| f.ends_with(".agda")) {
                if let Some(m) = agda::module_name(&ex.text) {
                    module = Value::str(m);
                }
                if let Some(f) = &file {
                    bundle = ix.agda_bundle(f).map(Value::str).unwrap_or(Value::None);
                }
            }
            text = ex.text;
        }
    }
    r.insert(sym("text"), Value::str(text));
    r.insert(sym("lang"), Value::str(lang));
    r.insert(sym("file"), file.map(Value::str).unwrap_or(Value::None));
    r.insert(sym("chunk"), Value::str(root));
    r.insert(sym("pieces"), Value::array(pieces));
    r.insert(sym("module"), module);
    r.insert(sym("bundle"), bundle);
    r.insert(sym("diagnostics"), Value::array(diags));
    Ok(Value::Record(Arc::new(r)))
}

fn rec_str(r: &Record, k: &str) -> String {
    match r.get(&sym(k)) {
        Some(Value::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn span_inl(role: &str, attrs: Vec<(Symbol, String)>, body: Vec<Inline>) -> Inline {
    Inline::Span { role: sym(role), attrs, body }
}

/// `helia.chunk-code(chunk, check: none)`.
pub fn chunk_code(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let c = al.expect(vm, "chunk")?;
    let check = al.named("check");
    al.finish(vm)?;
    let Value::Record(c) = c else {
        return Err(vm.ty(span, format!("expected a chunk record (from helia.chunk), found {}", ops::long_name(&c))));
    };
    let text = rec_str(&c, "text");
    let lang = rec_str(&c, "lang");
    let anchor = rec_str(&c, "anchor");
    let entry = vm.st.id.to_string();
    let check = match check {
        Some(Value::Str(s)) => Some(agda::parse_check(&s)),
        _ => None,
    };
    let raw = || Block::Raw { lang: (!lang.is_empty()).then(|| lang.clone()), text: Arc::from(text.as_str()) };
    let pdf = matches!(vm.pass, Pass::Render { target: Target::Pdf });
    let mut status = if check.is_some() { "ok" } else { "unchecked" }.to_string();
    let mut messages: Vec<Value> = Vec::new();
    let result = |code: Content, status: String, messages: Vec<Value>| {
        let mut r = Record::new();
        r.insert(sym("code"), Value::content(code));
        r.insert(sym("status"), Value::str(status));
        r.insert(sym("messages"), Value::array(messages));
        Value::Record(Arc::new(r))
    };
    if !matches!(vm.pass, Pass::Render { .. }) || pdf {
        return Ok(result(Content::Block(vec![raw()]), status, messages));
    }
    let Some(ix) = index(vm) else { return Ok(result(Content::Block(vec![raw()]), status, messages)) };
    let Some(i) = ix.find(&entry, &anchor) else { return Ok(result(Content::Block(vec![raw()]), status, messages)) };
    let p = ix.pieces[i].clone();
    let n_lines = p.text.lines().count();

    // Semantic segments and messages from the Agda helper's output.
    let mut segs: Vec<Option<Vec<agda::Seg>>> = vec![None; n_lines];
    let mut line_msgs: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    if let Some(chk) = &check {
        status = match chk.status.as_str() {
            "ok" | "fake" => "ok".into(),
            "missing" => "missing".into(),
            _ => "error".into(),
        };
        let modules = ix.agda_modules(); // module -> file
        let mut tangled: BTreeMap<String, (helia_literate::Expansion, Vec<agda::Token>)> = BTreeMap::new();
        for (m, f) in &modules {
            if let Some(ex) = ix.tangle(f, &TangleOptions::default()) {
                let toks = chk.html.get(m).map(|h| agda::tokens(h)).unwrap_or_default();
                tangled.insert(m.clone(), (ex, toks));
            }
        }
        for (m, (ex, toks)) in &tangled {
            if !ex.pieces.contains(&i) {
                continue;
            }
            if !toks.is_empty() && segs.iter().all(Option::is_none) {
                segs = agda::piece_segments(&ix, i, m, ex, toks, &tangled);
            }
            for (pi, pl, msg) in agda::map_messages(ex, m, &chk.messages) {
                if pi != i {
                    continue;
                }
                line_msgs.entry(pl).or_default().push(msg.text.clone());
                let line = if p.line > 0 { p.line + pl as u32 } else { 0 };
                let mut x: Dict = Dict::new();
                x.insert(Arc::from("line"), Value::Int(pl as i64 + 1));
                x.insert(Arc::from("source-line"), Value::Int(line as i64));
                x.insert(Arc::from("text"), Value::str(&msg.text));
                x.insert(Arc::from("error"), Value::Bool(msg.error));
                messages.push(Value::Dict(Arc::new(x)));
                let first = msg.text.lines().next().unwrap_or("").to_string();
                let d = if msg.error {
                    helia_core::Diagnostic::error(codes::E_CHUNK_CHECK, format!("agda: {first}"))
                } else {
                    helia_core::Diagnostic::warning(codes::E_CHUNK_CHECK, format!("agda: {first}"))
                };
                let d = d.with_note(msg.text.clone());
                let src = vm.parsed.source.text();
                let d = match helia_literate::line_range(src, line) {
                    Some(r) => d.with_span(helia_core::Span::new(vm.st.id.clone(), r)),
                    None => d.with_span(vm.span(span)),
                };
                vm.diags.push(d);
            }
        }
        if status == "ok"
            && messages.iter().any(|m| matches!(m, Value::Dict(d) if d.get("error") == Some(&Value::Bool(true))))
        {
            status = "error".into();
        }
    }

    // Build the code content line by line.
    let semantic = segs.iter().any(Option::is_some);
    let mut body: Vec<Inline> = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, body: &mut Vec<Inline>| {
        if !run.is_empty() {
            body.push(Inline::RawSpan {
                lang: (!lang.is_empty()).then(|| lang.clone()),
                text: Arc::from(run.as_str()),
            });
            run.clear();
        }
    };
    for (k, line) in p.text.lines().enumerate() {
        let mut line_inl: Vec<Inline> = Vec::new();
        let is_ref = helia_literate::ref_line(line);
        if let Some((indent, name)) = is_ref {
            flush(&mut run, &mut body);
            let target = ix.chunk(name).first().map(|&j| url_to(vm, &ix.pieces[j].entry, &ix.pieces[j].anchor));
            if !indent.is_empty() {
                line_inl.push(Inline::Text(Arc::from(indent)));
            }
            let label = vec![Inline::Text(Arc::from(format!("⟨{name}⟩")))];
            let (role, inner) = match target {
                Some(url) => ("noweb-ref", vec![Inline::Link { url, body: label }]),
                None => ("noweb-ref-missing", label),
            };
            line_inl.push(span_inl(role, vec![(sym("chunk"), name.to_string())], inner));
        } else if semantic {
            match segs.get(k).and_then(Option::as_ref) {
                Some(ss) => {
                    for s in ss {
                        let t = Inline::Text(Arc::from(s.text.as_str()));
                        if s.class.is_empty() && s.id.is_none() {
                            line_inl.push(t);
                            continue;
                        }
                        let inner = match &s.link {
                            Some((e, id)) => vec![Inline::Link { url: url_to(vm, e, id), body: vec![t] }],
                            None => vec![t],
                        };
                        let mut attrs = vec![(sym("class"), agda::hl_classes(&s.class))];
                        if let Some(id) = &s.id {
                            attrs.push((sym("id"), id.clone()));
                        }
                        line_inl.push(span_inl("tok", attrs, inner));
                    }
                }
                None => line_inl.push(Inline::RawSpan { lang: Some(lang.clone()), text: Arc::from(line) }),
            }
        } else {
            // Lexical: accumulate literal lines into one highlighted run.
            if !line_msgs.contains_key(&k) {
                run.push_str(line);
                run.push('\n');
                continue;
            }
            flush(&mut run, &mut body);
            line_inl.push(Inline::RawSpan { lang: (!lang.is_empty()).then(|| lang.clone()), text: Arc::from(line) });
        }
        let line_inl = match line_msgs.get(&k) {
            Some(ms) => vec![span_inl("chunk-error-line", vec![(sym("title"), ms.join("\n\n"))], line_inl)],
            None => line_inl,
        };
        body.extend(line_inl);
        body.push(Inline::Text(Arc::from("\n")));
    }
    flush(&mut run, &mut body);
    // Drop the final newline (the block ends there).
    if let Some(Inline::Text(t)) = body.last()
        && &**t == "\n"
    {
        body.pop();
    }
    if let Some(Inline::RawSpan { text, lang: l }) = body.last().cloned()
        && text.ends_with('\n')
    {
        body.pop();
        body.push(Inline::RawSpan { lang: l, text: Arc::from(text.trim_end_matches('\n')) });
    }
    let code = Block::Group {
        role: sym("chunk-code"),
        attrs: vec![
            (sym("lang"), lang.clone()),
            (sym("semantic"), semantic.to_string()),
            (sym("class"), format!("language-{}", if lang.is_empty() { "text" } else { &lang })),
        ],
        body: Content::Inline(body),
    };
    Ok(result(Content::Block(vec![code]), status, messages))
}
