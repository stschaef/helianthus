//! Build-time evaluation of chunks, in the style of org-babel
//! (`#chunk(eval: true, results: .., vars: ..)` in `@base/literate`).
//!
//! `helia.chunk-eval(c, evaluators: (..), results: "output", vars: (:),
//! image: "svg")` runs chunk record `c` (from `helia.chunk`) through the
//! extern of its language (`evaluators.<lang>.<text|json|svg|png>`, declared
//! in `@base/literate`), so results are cached in the store by the program
//! (the chunk's noweb expansion plus the variable preamble). It returns a
//! record `(value, content, status, results, error, pass)`.
//!
//! Variables (`vars:`): literals (JSON-representable values), `<name>` (the
//! result of chunk `name`: a dependency edge, fact `chunk-var(entry, chunk,
//! var, ref)`, cycles are `E-CHUNK-CYCLE`), and `(query: program)` (query
//! rows, from `query-var(..)`). A chunk runs in the first pass when
//! everything it needs is known then: its own text has no noweb references,
//! and its variables are literals or results of chunks evaluated earlier in
//! the entry. Otherwise it runs in the second pass (query rows, noweb
//! references, results of chunks in other entries or later in the entry,
//! read from `chunk-result` facts): its result is `none` in the first pass
//! and cannot feed facts; `chunk-result(name)` inside `helia.meta(..)`
//! warns (`W-CHUNK-PASS2`).
//!
//! First-pass results are facts: `chunk-result(entry, name, anchor,
//! results, value-json)` (so other entries read them in their second pass,
//! and editors show them).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use helia_core::{Args, Block, Content, Inline, Pass, Record, Symbol, Term, Value, codes};
use serde_json::Value as J;
use typst_syntax::Span as TSpan;

use crate::eval::{ArgList, Ctrl, R, Vm};
use crate::ops;

pub const E_CHUNK_CYCLE: &str = "E-CHUNK-CYCLE";
pub const E_CHUNK_VAR: &str = "E-CHUNK-VAR";
pub const E_CHUNK_EVAL: &str = "E-CHUNK-EVAL";
pub const W_CHUNK_PASS2: &str = "W-CHUNK-PASS2";

/// Result kinds of `results:`.
pub const RESULTS: &[&str] = &["output", "value", "table", "image", "none"];

/// An evaluated (or deferred) chunk of the current entry.
#[derive(Clone, Debug, Default)]
pub struct Local {
    pub edges: Vec<String>,
    /// `None`: not available in this pass (deferred or failed).
    pub value: Option<Value>,
    /// Deferred to the second pass because of query variables.
    pub query: bool,
}

fn sym(s: &str) -> Symbol {
    Symbol::new(s)
}

fn rec_str(r: &Record, k: &str) -> String {
    r.get(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Canonical language of an evaluator.
pub fn lang_key(lang: &str) -> Option<&'static str> {
    Some(match lang.to_ascii_lowercase().as_str() {
        "python" | "py" | "python3" => "python",
        "sh" | "bash" | "shell" => "sh",
        "js" | "javascript" | "node" => "js",
        _ => return None,
    })
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn valid_ident(n: &str) -> bool {
    let mut cs = n.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The program to run: variables, the chunk text, and the value wrapper.
pub fn program(lang: &str, mode: &str, vars: &[(String, J)], code: &str) -> String {
    let value = matches!(mode, "value" | "table");
    let mut p = String::new();
    match lang {
        "python" => {
            p.push_str("import json as _helia_json\n");
            for (n, v) in vars {
                p.push_str(&format!("{n} = _helia_json.loads({})\n", json_str(&v.to_string())));
            }
            if value {
                p.push_str(&format!(
                    "import ast as _helia_ast, io as _helia_io, sys as _helia_sys\n\
                     _helia_tree = _helia_ast.parse({src})\n\
                     _helia_last = None\n\
                     if _helia_tree.body and isinstance(_helia_tree.body[-1], _helia_ast.Expr):\n    \
                         _helia_last = _helia_ast.Expression(_helia_tree.body.pop().value)\n\
                     _helia_out, _helia_sys.stdout = _helia_sys.stdout, _helia_io.StringIO()\n\
                     try:\n    \
                         exec(compile(_helia_tree, '<chunk>', 'exec'), globals())\n    \
                         _helia_v = eval(compile(_helia_last, '<chunk>', 'eval'), globals()) if _helia_last is not None else None\n\
                     finally:\n    \
                         _helia_sys.stdout = _helia_out\n\
                     print(_helia_json.dumps(_helia_v, default=lambda o: o.tolist() if hasattr(o, 'tolist') else str(o)))\n",
                    src = json_str(code)
                ));
            } else {
                p.push_str(code);
                p.push('\n');
            }
        }
        "js" => {
            for (n, v) in vars {
                p.push_str(&format!("const {n} = {v};\n"));
            }
            if value {
                p.push_str(&format!(
                    "const _helia_log = console.log;\nconsole.log = () => {{}};\nlet _helia_v;\n\
                     try {{ _helia_v = eval({}); }} finally {{ console.log = _helia_log; }}\n\
                     console.log(JSON.stringify(_helia_v === undefined ? null : _helia_v));\n",
                    json_str(code)
                ));
            } else {
                p.push_str(code);
                p.push('\n');
            }
        }
        _ => {
            for (n, v) in vars {
                let s = match v {
                    J::String(s) => s.clone(),
                    other => other.to_string(),
                };
                p.push_str(&format!("{n}={}\n", sh_quote(&s)));
            }
            p.push_str(code);
            p.push('\n');
        }
    }
    p
}

/// Parse text as a table: JSON, else tab- or comma-separated lines.
pub fn parse_table(s: &str) -> J {
    if let Ok(j) = serde_json::from_str::<J>(s.trim()) {
        return j;
    }
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let tab = lines.iter().any(|l| l.contains('\t'));
    J::Array(
        lines
            .iter()
            .map(|l| {
                let cells: Vec<&str> = if tab { l.split('\t').collect() } else { l.split(',').collect() };
                J::Array(cells.into_iter().map(|c| J::String(c.trim().to_string())).collect())
            })
            .collect(),
    )
}

fn cell(j: &J) -> Content {
    let t = match j {
        J::String(s) => s.clone(),
        J::Null => String::new(),
        other => other.to_string(),
    };
    Content::Inline(vec![Inline::Text(t.into())])
}

/// Render JSON data: a table for arrays of arrays / objects and objects, a
/// paragraph for scalars.
pub fn render_json(j: &J, table: bool) -> Vec<Block> {
    match j {
        J::Array(rows) if rows.iter().all(|r| r.is_array()) && !rows.is_empty() => {
            let rows: Vec<Vec<Content>> =
                rows.iter().map(|r| r.as_array().map(|c| c.iter().map(cell).collect()).unwrap_or_default()).collect();
            let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let rows = rows.into_iter().map(|mut r| {
                r.resize(columns, Content::Inline(vec![]));
                r
            });
            vec![Block::Table { columns, header: None, rows: rows.collect() }]
        }
        J::Array(rows) if rows.iter().all(|r| r.is_object()) && !rows.is_empty() => {
            let mut keys: Vec<String> = Vec::new();
            for r in rows {
                for k in r.as_object().into_iter().flat_map(|o| o.keys()) {
                    if !keys.contains(k) {
                        keys.push(k.clone());
                    }
                }
            }
            let header = Some(keys.iter().map(|k| Content::Inline(vec![Inline::Text(k.as_str().into())])).collect());
            let rows = rows.iter().map(|r| keys.iter().map(|k| cell(r.get(k).unwrap_or(&J::Null))).collect()).collect();
            vec![Block::Table { columns: keys.len().max(1), header, rows }]
        }
        J::Array(items) if table => {
            vec![Block::Table { columns: 1, header: None, rows: items.iter().map(|i| vec![cell(i)]).collect() }]
        }
        J::Object(o) if table || o.values().all(|v| !v.is_array() && !v.is_object()) => vec![Block::Table {
            columns: 2,
            header: None,
            rows: o.iter().map(|(k, v)| vec![cell(&J::String(k.clone())), cell(v)]).collect(),
        }],
        J::Array(_) | J::Object(_) => vec![Block::Raw {
            lang: Some("json".into()),
            text: serde_json::to_string_pretty(j).unwrap_or_default().into(),
        }],
        scalar => vec![Block::Paragraph(match cell(scalar) {
            Content::Inline(i) => i,
            Content::Block(_) => vec![],
        })],
    }
}

fn group(results: &str, status: &str, anchor: &str, body: Vec<Block>) -> Value {
    Value::content(Content::Block(vec![Block::Group {
        role: sym("chunk-results"),
        attrs: vec![
            (sym("results"), results.to_string()),
            (sym("status"), status.to_string()),
            (sym("chunk"), anchor.to_string()),
        ],
        body: Content::Block(body),
    }]))
}

fn out(value: Value, content: Value, status: &str, results: &str, error: Option<String>, pass: i64) -> Value {
    let mut r = Record::new();
    r.insert(sym("value"), value);
    r.insert(sym("content"), content);
    r.insert(sym("status"), Value::str(status));
    r.insert(sym("results"), Value::str(results));
    r.insert(sym("error"), error.map(Value::str).unwrap_or(Value::None));
    r.insert(sym("pass"), Value::Int(pass));
    Value::Record(Arc::new(r))
}

/// All `chunk-var` edges of the project (second pass), plus the local ones.
fn edge_graph(vm: &mut Vm) -> BTreeMap<String, BTreeSet<String>> {
    let mut g: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if matches!(vm.pass, Pass::Render { .. })
        && let Ok(rows) = vm.host.query("?C, ?R -: chunk-var ?E ?C ?V ?R", None)
    {
        for r in &rows.rows {
            if let (Some(c), Some(t)) = (r.first().and_then(Term::as_text), r.get(1).and_then(Term::as_text)) {
                g.entry(c.to_string()).or_default().insert(t.to_string());
            }
        }
    }
    for (n, l) in &vm.st.babel {
        g.entry(n.clone()).or_default().extend(l.edges.iter().cloned());
    }
    g
}

fn find_cycle(g: &BTreeMap<String, BTreeSet<String>>, start: &str) -> Option<Vec<String>> {
    fn go(
        g: &BTreeMap<String, BTreeSet<String>>,
        start: &str,
        n: &str,
        path: &mut Vec<String>,
        seen: &mut BTreeSet<String>,
    ) -> bool {
        for m in g.get(n).into_iter().flatten() {
            if m == start {
                path.push(m.clone());
                return true;
            }
            if seen.insert(m.clone()) {
                path.push(m.clone());
                if go(g, start, m, path, seen) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut path = vec![start.to_string()];
    let mut seen = BTreeSet::new();
    go(g, start, start, &mut path, &mut seen).then_some(path)
}

/// A chunk result from the `chunk-result` facts (second pass).
fn fact_result(vm: &mut Vm, name: &str) -> Option<Value> {
    if !matches!(vm.pass, Pass::Render { .. }) {
        return None;
    }
    let prog = format!(
        "?E, ?V -: chunk-result ?E \"{}\" ?A ?K ?V\norder by ?E",
        name.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let rows = vm.host.query(&prog, None).ok()?;
    let v = rows.rows.first()?.get(1)?.as_text()?.to_string();
    serde_json::from_str::<J>(&v).ok().map(|j| Value::from_json(&j))
}

/// `helia.chunk-eval(c, evaluators:, results:, vars:, image:)`.
pub fn chunk_eval(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let c = al.expect(vm, "chunk")?;
    let evaluators = al.named("evaluators").unwrap_or(Value::None);
    let results = match al.named("results") {
        None | Some(Value::Auto) => "output".to_string(),
        Some(Value::None) => "none".to_string(),
        Some(Value::Str(s)) => s.to_string(),
        Some(o) => return Err(vm.ty(span, format!("`results:` expects a string, found {}", ops::long_name(&o)))),
    };
    let vars = al.named("vars").unwrap_or(Value::None);
    let image = match al.named("image") {
        None | Some(Value::Auto) | Some(Value::None) => "svg".to_string(),
        Some(Value::Str(s)) => s.to_string(),
        Some(o) => return Err(vm.ty(span, format!("`image:` expects a string, found {}", ops::long_name(&o)))),
    };
    al.finish(vm)?;
    if !RESULTS.contains(&results.as_str()) {
        return Err(vm.error(
            codes::E_TYPE,
            span,
            format!("`results: {results:?}`: expected one of {}", RESULTS.join(", ")),
        ));
    }
    if !matches!(image.as_str(), "svg" | "png") {
        return Err(vm.error(codes::E_TYPE, span, format!("`image: {image:?}`: expected \"svg\" or \"png\"")));
    }
    let Value::Record(c) = c else { return Err(vm.ty(span, "helia.chunk-eval expects a chunk record")) };
    let name = rec_str(&c, "name");
    let entry = rec_str(&c, "entry");
    let anchor = rec_str(&c, "anchor");
    let hash = rec_str(&c, "hash");
    let lang_raw = rec_str(&c, "lang");
    let has_refs = matches!(c.get("refs-names"), Some(Value::Array(a)) if !a.is_empty());
    let pass1 = matches!(vm.pass, Pass::Facts);
    let pass_no = if pass1 { 1 } else { 2 };
    let fail = |vm: &mut Vm, code: &'static str, msg: String, name: &str| -> Value {
        vm.report(code, span, msg.clone());
        if !name.is_empty() {
            vm.st.babel.entry(name.to_string()).or_default().value = None;
        }
        group_err(&results, &anchor, &msg, pass_no)
    };
    let Some(lang) = lang_key(&lang_raw) else {
        let m = format!("no evaluator for language `{lang_raw}` (python, sh, js)");
        return Ok(fail(vm, E_CHUNK_EVAL, m, &name));
    };

    // Variables: dependency edges first, so cycles are found before running.
    let vars: Vec<(String, Value)> = match &vars {
        Value::None => vec![],
        Value::Dict(d) => d.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        o => return Err(vm.ty(span, format!("`vars:` expects a dictionary, found {}", ops::long_name(o)))),
    };
    let mut edges = Vec::new();
    for (k, v) in &vars {
        if !valid_ident(k) {
            return Err(vm.error(codes::E_TYPE, span, format!("variable name `{k}` is not an identifier")));
        }
        if let Value::Label(l) = v {
            edges.push(l.to_string());
            if pass1 {
                let e = vm.st.entry_term();
                vm.st.fact("chunk-var", [e, Term::str(&name), Term::str(k), Term::str(l.as_str())]);
            }
        }
    }
    if !name.is_empty() {
        let l = vm.st.babel.entry(name.clone()).or_default();
        l.edges = edges.clone();
        l.value = None;
    }
    if !edges.is_empty() {
        let mut g = edge_graph(vm);
        let key = if name.is_empty() { format!("\u{0}{anchor}") } else { name.clone() };
        g.entry(key.clone()).or_default().extend(edges.iter().cloned());
        if let Some(path) = find_cycle(&g, &key) {
            let shown: Vec<String> =
                path.iter().map(|p| if p.starts_with('\u{0}') { "(this chunk)".into() } else { p.clone() }).collect();
            return Ok(fail(vm, E_CHUNK_CYCLE, format!("chunk variables form a cycle: {}", shown.join(" → ")), &name));
        }
    }
    let mut deferred = has_refs && pass1;
    let mut query = false;
    let mut jvars: Vec<(String, J)> = Vec::new();
    for (k, v) in vars {
        match v {
            Value::Label(l) => {
                let r = l.as_str();
                let local = vm.st.babel.get(r).cloned();
                match local.and_then(|l| l.value) {
                    Some(val) => jvars.push((k, val.to_json())),
                    None if pass1 => deferred = true,
                    None => match fact_result(vm, r) {
                        Some(val) => jvars.push((k, val.to_json())),
                        None => {
                            let m = format!(
                                "variable `{k}`: no result for chunk `{r}` (not evaluated, failed, or second-pass only in another entry)"
                            );
                            return Ok(fail(vm, E_CHUNK_VAR, m, &name));
                        }
                    },
                }
            }
            Value::Dict(d) if d.len() == 1 && d.contains_key("query") => {
                query = true;
                if pass1 {
                    deferred = true;
                    continue;
                }
                let prog = d.get("query").and_then(|p| p.as_str().map(str::to_string)).unwrap_or_default();
                match vm.host.query(&prog, None) {
                    Ok(rows) => jvars.push((k, rows.to_value().to_json())),
                    Err(d) => return Ok(fail(vm, E_CHUNK_VAR, format!("variable `{k}`: {}", d.message), &name)),
                }
            }
            other => {
                if !crate::value::is_jsonable(&other) {
                    return Err(vm.error(
                        codes::E_TYPE,
                        span,
                        format!("variable `{k}`: {} cannot be passed to a program", ops::long_name(&other)),
                    ));
                }
                jvars.push((k, other.to_json()));
            }
        }
    }
    if !name.is_empty() {
        vm.st.babel.entry(name.clone()).or_default().query = query;
    }
    if deferred {
        return Ok(out(Value::None, Value::None, "pending", &results, None, 2));
    }

    // The program: the chunk's expansion (noweb references, second pass).
    let mut code = rec_str(&c, "text");
    if has_refs {
        let Some(ix) = crate::literate::index(vm) else {
            return Ok(out(Value::None, Value::None, "pending", &results, None, 2));
        };
        match ix.find_hash(&entry, &hash) {
            Some(i) => code = ix.expand_piece(i, &Default::default()).text,
            None => return Ok(out(Value::None, Value::None, "pending", &results, None, 2)),
        }
    }
    let prog = program(lang, &results, &jvars, &code);
    let key = match (results.as_str(), lang) {
        ("image", _) => image.as_str(),
        ("value" | "table", "python" | "js") => "json",
        _ => "text",
    };
    let f = evaluators.field(lang).and_then(|e| e.field(key));
    let Some(f) = f else {
        let m = format!("no `{key}` evaluator for `{lang}` chunks");
        return Ok(fail(vm, E_CHUNK_EVAL, m, &name));
    };
    let mut named = indexmap::IndexMap::new();
    named.insert(sym("code"), Value::str(&prog));
    let r = match vm.call_value(f, Args { pos: vec![], named }, span) {
        Ok(v) => v,
        Err(Ctrl::Error(d)) => {
            let msg = d.message.clone();
            vm.diags.push(*d);
            if !name.is_empty() {
                vm.st.babel.entry(name.clone()).or_default().value = None;
            }
            return Ok(group_err(&results, &anchor, &msg, pass_no));
        }
        Err(e) => return Err(e),
    };

    let (value, body): (Value, Vec<Block>) = match results.as_str() {
        "image" => (
            Value::None,
            crate::content::to_blocks(match &r {
                Value::Content(c) => (**c).clone(),
                _ => Content::default(),
            }),
        ),
        "output" => {
            let s = r.as_str().unwrap_or("").trim_end_matches('\n').to_string();
            let body = if s.trim().is_empty() {
                vec![]
            } else {
                vec![Block::Raw { lang: None, text: s.trim_end_matches('\n').to_string().into() }]
            };
            (Value::str(s), body)
        }
        mode => {
            let j = match (&r, lang) {
                (Value::Str(s), _) if mode == "table" => parse_table(s),
                (Value::Str(s), _) => {
                    serde_json::from_str::<J>(s.trim()).unwrap_or_else(|_| J::String(s.trim_end().to_string()))
                }
                (v, _) => v.to_json(),
            };
            (Value::from_json(&j), if mode == "none" { vec![] } else { render_json(&j, mode == "table") })
        }
    };
    let body = if results == "none" { vec![] } else { body };
    if !name.is_empty() {
        vm.st.babel.entry(name.clone()).or_default().value = Some(value.clone());
    }
    if pass1 && results != "image" {
        let e = vm.st.entry_term();
        let j = value.to_json().to_string();
        vm.st.fact("chunk-result", [e, Term::str(&name), Term::str(&anchor), Term::str(&results), Term::str(j)]);
    }
    let content = if results == "none" { Value::None } else { group(&results, "ok", &anchor, body) };
    Ok(out(value, content, "ok", &results, None, pass_no))
}

fn group_err(results: &str, anchor: &str, msg: &str, pass: i64) -> Value {
    let body = vec![Block::Raw { lang: None, text: msg.to_string().into() }];
    out(Value::None, group(results, "error", anchor, body), "error", results, Some(msg.to_string()), pass)
}

/// Whether the call at `span` is lexically inside `helia.meta(..)`.
fn inside_meta(vm: &Vm, span: TSpan) -> bool {
    let src = &vm.parsed.source;
    let root = typst_syntax::LinkedNode::new(src.root());
    let node = match src.find(span) {
        Some(n) => Some(n),
        None => {
            let at = vm.span(span).range.start;
            root.leaf_at(at, typst_syntax::Side::After)
        }
    };
    let mut n = node;
    while let Some(x) = n {
        if x.kind() == typst_syntax::SyntaxKind::FuncCall
            && x.children().next().is_some_and(|c| helia_core::naming::is_namespace_call(&c.get().full_text(), "meta"))
        {
            return true;
        }
        n = x.parent().cloned();
    }
    false
}

/// `helia.chunk-result(name, default: none)`.
pub fn chunk_result(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let name = al.expect(vm, "name")?;
    let default = al.named("default").unwrap_or(Value::None);
    al.finish(vm)?;
    let name = match name {
        Value::Str(s) => s.to_string(),
        Value::Label(l) => l.to_string(),
        o => return Err(vm.ty(span, format!("expected a chunk name, found {}", ops::long_name(&o)))),
    };
    let local = vm.st.babel.get(&name).cloned();
    if let Some(v) = local.as_ref().and_then(|l| l.value.clone()) {
        return Ok(v);
    }
    if matches!(vm.pass, Pass::Facts) {
        if inside_meta(vm, span) {
            let why = match &local {
                Some(l) if l.query => "reads query rows, so it runs in the second pass",
                Some(_) => "runs in the second pass (noweb references or second-pass variables)",
                None => "is not evaluated earlier in this entry (results of other entries are second-pass only)",
            };
            let mut d = helia_core::Diagnostic::warning(
                W_CHUNK_PASS2,
                format!("chunk `{name}` {why}: its result is `none` here and cannot feed facts"),
            )
            .with_span(vm.span(span));
            d.notes.push(
                "export the value from the entry that computes it in the first pass, or move the chunk before this use"
                    .into(),
            );
            vm.diags.push(d);
        }
        return Ok(default);
    }
    if local.is_none()
        && let Some(v) = fact_result(vm, &name)
    {
        return Ok(v);
    }
    if local.is_none() {
        vm.warn(E_CHUNK_VAR, span, format!("no result for chunk `{name}`"));
    }
    Ok(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs() {
        let vars = vec![("n".to_string(), J::from(3)), ("s".to_string(), J::from("it's"))];
        let p = program("python", "output", &vars, "print(n)");
        assert!(p.contains("n = _helia_json.loads(\"3\")") && p.ends_with("print(n)\n"), "{p}");
        let p = program("python", "value", &vars, "n + 1");
        assert!(p.contains("_helia_ast.parse(\"n + 1\")") && p.contains("print(_helia_json.dumps(_helia_v"), "{p}");
        let p = program("sh", "output", &vars, "echo $s");
        assert!(p.starts_with("n='3'\ns='it'\\''s'\n"), "{p}");
        let p = program("js", "value", &vars, "n * 2");
        assert!(p.starts_with("const n = 3;\nconst s = \"it's\";\n") && p.contains("eval(\"n * 2\")"), "{p}");
        assert_eq!(lang_key("Python"), Some("python"));
        assert_eq!(lang_key("bash"), Some("sh"));
        assert_eq!(lang_key("rust"), None);
        assert!(valid_ident("rows_2") && !valid_ident("2x") && !valid_ident("a-b"));
    }

    #[test]
    fn tables() {
        assert_eq!(parse_table("[[1,2]]"), serde_json::json!([[1, 2]]));
        assert_eq!(parse_table("a\tb\nc\td\n"), serde_json::json!([["a", "b"], ["c", "d"]]));
        assert_eq!(parse_table("a, b\n"), serde_json::json!([["a", "b"]]));
        match &render_json(&serde_json::json!([{"x": 1, "y": 2}, {"x": 3, "z": 4}]), false)[0] {
            Block::Table { columns, header, rows } => {
                assert_eq!(*columns, 3);
                assert_eq!(header.as_ref().unwrap().len(), 3);
                assert_eq!(rows.len(), 2);
            }
            b => panic!("{b:?}"),
        }
        match &render_json(&serde_json::json!([[1], [2, 3]]), false)[0] {
            Block::Table { columns: 2, rows, .. } => assert_eq!(rows[0].len(), 2),
            b => panic!("{b:?}"),
        }
        assert!(matches!(&render_json(&serde_json::json!(42), false)[0], Block::Paragraph(_)));
        assert!(matches!(&render_json(&serde_json::json!([1, 2]), true)[0], Block::Table { columns: 1, .. }));
        assert!(matches!(&render_json(&serde_json::json!([[1], {"a": 1}]), false)[0], Block::Raw { .. }));
    }

    #[test]
    fn cycles() {
        let mut g: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        g.entry("a".into()).or_default().insert("b".into());
        g.entry("b".into()).or_default().insert("c".into());
        assert!(find_cycle(&g, "a").is_none());
        g.entry("c".into()).or_default().insert("a".into());
        assert_eq!(find_cycle(&g, "a").unwrap(), vec!["a", "b", "c", "a"]);
        g.entry("d".into()).or_default().insert("d".into());
        assert_eq!(find_cycle(&g, "d").unwrap(), vec!["d", "d"]);
    }
}
