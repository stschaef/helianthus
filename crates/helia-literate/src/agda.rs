//! Agda support: module names and imports of tangled files, the output
//! format of the `agda-literate` helper (base/bin/agda-literate), Agda's
//! `--html --html-highlight=code` token stream, Agda error messages, and
//! slicing a module's semantic highlighting into per-piece segments.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::{Expansion, Index, Origin};

/// The name in the first top-level `module NAME ... where` line.
pub fn module_name(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("module") {
            if !rest.starts_with(char::is_whitespace) {
                continue;
            }
            let name = rest.split_whitespace().next()?;
            if name == "_" {
                return None;
            }
            return Some(name.to_string());
        }
    }
    None
}

/// Module names imported by `import M` / `open import M` lines.
pub fn imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut w = line.split_whitespace();
        let mut first = w.next();
        if first == Some("open") {
            first = w.next();
        }
        if first == Some("import")
            && let Some(m) = w.next()
        {
            out.push(m.to_string());
        }
    }
    out
}

/// Relative path of a module's source: `A.B` -> `A/B.agda`.
pub fn module_path(module: &str) -> String {
    format!("{}.agda", module.replace('.', "/"))
}

// ------------------------------------------------------------------ helper output

/// Parsed output of the `agda-literate` helper.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    /// `ok`, `error`, `missing` (Agda not installed) or `fake`.
    pub status: String,
    /// Module -> highlighted HTML (Agda's `--html-highlight=code` output).
    pub html: BTreeMap<String, String>,
    /// Agda's messages.
    pub output: String,
    pub messages: Vec<Message>,
}

/// Parse the helper's output:
///
/// ```text
/// @@fx-status ok|error|missing|fake
/// @@fx-html <Module>
/// ...html...
/// @@fx-output
/// ...agda's stdout and stderr...
/// ```
pub fn parse_check(text: &str) -> CheckResult {
    let mut r = CheckResult::default();
    enum Sec {
        None,
        Html(String),
        Output,
    }
    let mut sec = Sec::None;
    let mut buf = String::new();
    let flush = |sec: &Sec, buf: &mut String, r: &mut CheckResult| match sec {
        Sec::Html(m) => {
            r.html.insert(m.clone(), std::mem::take(buf));
        }
        Sec::Output => r.output = std::mem::take(buf),
        Sec::None => buf.clear(),
    };
    for line in text.split_inclusive('\n') {
        let l = line.trim_end_matches('\n');
        if let Some(s) = l.strip_prefix("@@fx-status ") {
            flush(&sec, &mut buf, &mut r);
            r.status = s.trim().to_string();
            sec = Sec::None;
        } else if let Some(m) = l.strip_prefix("@@fx-html ") {
            flush(&sec, &mut buf, &mut r);
            sec = Sec::Html(m.trim().to_string());
        } else if l == "@@fx-output" {
            flush(&sec, &mut buf, &mut r);
            sec = Sec::Output;
        } else {
            buf.push_str(line);
        }
    }
    flush(&sec, &mut buf, &mut r);
    r.messages = parse_messages(&r.output);
    r
}

/// One Agda error or warning.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Message {
    /// Module the position refers to (from the path `A/B.agda`).
    pub module: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub error: bool,
    pub text: String,
}

fn parse_header(line: &str) -> Option<(String, usize, usize, usize, usize, bool, String)> {
    // PATH.agda:L.C[-[L.]C]: (error|warning): rest
    let idx = line.find(".agda:")?;
    let path = &line[..idx + 5];
    if path.contains(char::is_whitespace) {
        return None;
    }
    let rest = &line[idx + 6..];
    let (pos, tail) = rest.split_once(':')?;
    let (start, end) = match pos.split_once('-') {
        Some((a, b)) => (a, Some(b)),
        None => (pos, None),
    };
    let sep = |s: &str| -> Option<(usize, usize)> {
        let (l, c) = s.split_once(['.', ','])?;
        Some((l.trim().parse().ok()?, c.trim().parse().ok()?))
    };
    let (l1, c1) = sep(start)?;
    let (l2, c2) = match end {
        Some(e) => match sep(e) {
            Some(p) => p,
            None => (l1, e.trim().parse().ok()?),
        },
        None => (l1, c1),
    };
    let tail = tail.trim_start();
    let (error, rest) = if let Some(t) = tail.strip_prefix("error:") {
        (true, t)
    } else if let Some(t) = tail.strip_prefix("warning:") {
        (false, t)
    } else {
        (true, tail)
    };
    Some((path.to_string(), l1, c1, l2, c2, error, rest.trim().to_string()))
}

/// Parse Agda's messages (`Path/To/M.agda:L.C-C: error: ...` headers,
/// each followed by message lines). A header's module is the one Agda's
/// `Checking M (PATH).` line gave for its path (Agda 2.9 prints absolute
/// paths), else the path relative to the include root read as a module.
pub fn parse_messages(output: &str) -> Vec<Message> {
    let checked: HashMap<&str, &str> = output
        .lines()
        .filter_map(|l| l.strip_prefix("Checking ")?.strip_suffix(").")?.split_once(" ("))
        .map(|(m, p)| (p, m))
        .collect();
    let mut out: Vec<Message> = Vec::new();
    for line in output.lines() {
        if let Some((path, line_, col, end_line, end_col, error, rest)) = parse_header(line) {
            let module = match checked.get(path.as_str()) {
                Some(m) => m.to_string(),
                None => path.trim_start_matches("./").trim_end_matches(".agda").replace('/', "."),
            };
            out.push(Message { module, line: line_, col, end_line, end_col, error, text: rest });
        } else if let Some(m) = out.last_mut() {
            if !m.text.is_empty() {
                m.text.push('\n');
            }
            m.text.push_str(line);
        }
    }
    for m in &mut out {
        m.text = m.text.trim().to_string();
    }
    out
}

// ------------------------------------------------------------------ html tokens

/// One token of Agda's highlighted HTML.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Token {
    /// 1-based character offset in the module source.
    pub start: usize,
    pub text: String,
    /// Agda's classes, e.g. `Function`, `Primitive Operator`.
    pub class: String,
    /// Definition site: `(module, offset)`, from `href="M.html#N"`.
    pub target: Option<(String, usize)>,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!("{name}=\"");
    let mut from = 0;
    while let Some(i) = tag[from..].find(&pat) {
        let at = from + i;
        let ok = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
        let start = at + pat.len();
        if ok {
            let end = tag[start..].find('"')? + start;
            return Some(&tag[start..end]);
        }
        from = start;
    }
    None
}

/// Undo HTML escaping of text and attribute values.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => {
                u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32)
            }
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Tokens of an `--html-highlight=code` module (anchors with a numeric
/// `id`; empty name anchors like `<a id="main"></a>` are skipped).
pub fn tokens(html: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<a ") {
        rest = &rest[i + 3..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];
        let Some(close) = rest.find("</a>") else { break };
        let body = &rest[..close];
        rest = &rest[close + 4..];
        let Some(start) = attr(tag, "id").and_then(|s| s.parse::<usize>().ok()) else { continue };
        if body.is_empty() {
            continue;
        }
        let class = attr(tag, "class").unwrap_or("").to_string();
        let target = attr(tag, "href").and_then(|h| {
            let h = unescape(h);
            let (file, frag) = h.split_once('#')?;
            let module = file.strip_suffix(".html")?.to_string();
            Some((module, frag.parse().ok()?))
        });
        out.push(Token { start, text: unescape(body), class, target });
    }
    out
}

// ------------------------------------------------------------------ slicing

/// A run of characters of one displayed line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Seg {
    pub text: String,
    /// Agda classes of the token (empty for whitespace between tokens).
    pub class: String,
    /// `id` to give this token (it is the target of some reference):
    /// `agda-<Module>-<offset>`.
    pub id: Option<String>,
    /// Where a reference points: `(entry, id)` of the definition site in
    /// the project, or `None` (not a project definition).
    pub link: Option<(String, String)>,
}

/// The HTML id of a definition site.
pub fn def_id(module: &str, offset: usize) -> String {
    format!("agda-{}-{offset}", crate::slug(module))
}

/// Character offsets (1-based) of the start of every line of `text`.
fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![1usize];
    let mut n = 1usize;
    for c in text.chars() {
        n += 1;
        if c == '\n' {
            v.push(n);
        }
    }
    v
}

/// Per-character token index for a module text.
fn char_tokens(text: &str, toks: &[Token]) -> Vec<Option<u32>> {
    let len = text.chars().count();
    let mut v = vec![None; len + 2];
    for (ti, t) in toks.iter().enumerate() {
        let n = t.text.chars().count();
        for off in t.start..t.start + n {
            if off < v.len() {
                v[off] = Some(ti as u32);
            }
        }
    }
    v
}

/// Semantic segments for every line of piece `piece`, from the highlighted
/// module of the tangled file `ex` (tangled without markers). `modules`
/// gives, for every project module, its tangled expansion and tokens (for
/// resolving references across files). Lines that are noweb references
/// (not present in `ex`) are `None`.
pub fn piece_segments(
    ix: &Index,
    piece: usize,
    module: &str,
    ex: &Expansion,
    toks: &[Token],
    modules: &BTreeMap<String, (Expansion, Vec<Token>)>,
) -> Vec<Option<Vec<Seg>>> {
    let text = &ex.text;
    let starts = line_starts(text);
    let chars: Vec<char> = text.chars().collect();
    let ct = char_tokens(text, toks);
    // Referenced definition sites in this module.
    let mut targets: std::collections::BTreeSet<usize> = Default::default();
    for (_e, ts) in modules.values() {
        for t in ts {
            if let Some((m, off)) = &t.target
                && m == module
            {
                targets.insert(*off);
            }
        }
    }
    for t in toks {
        if let Some((m, off)) = &t.target
            && m == module
        {
            targets.insert(*off);
        }
    }
    let n_lines = ix.pieces[piece].text.lines().count();
    let mut out: Vec<Option<Vec<Seg>>> = vec![None; n_lines];
    for (li, o) in ex.lines.iter().enumerate() {
        let Origin::Piece { piece: p, line, indent } = *o else { continue };
        if p != piece || line >= n_lines || out[line].is_some() {
            continue;
        }
        let Some(&ls) = starts.get(li) else { continue };
        let le = starts.get(li + 1).map(|s| s - 1).unwrap_or(chars.len() + 1); // offset of '\n'
        // Skip the indentation added by references (bytes == chars for whitespace).
        let from = ls + indent.min(le.saturating_sub(ls));
        let mut segs: Vec<Seg> = Vec::new();
        let mut off = from;
        while off < le {
            let tok = ct.get(off).copied().flatten();
            let mut end = off + 1;
            while end < le && ct.get(end).copied().flatten() == tok {
                end += 1;
            }
            let s: String = chars[off - 1..end - 1].iter().collect();
            let seg = match tok {
                None => Seg { text: s, class: String::new(), id: None, link: None },
                Some(ti) => {
                    let t = &toks[ti as usize];
                    let id = (t.start == off && targets.contains(&t.start)).then(|| def_id(module, t.start));
                    let link = t.target.as_ref().and_then(|(m, o)| {
                        if m == module && *o == t.start {
                            return None; // the definition itself
                        }
                        resolve_def(ix, m, *o, modules, module, ex)
                    });
                    Seg { text: s, class: t.class.clone(), id, link }
                }
            };
            segs.push(seg);
            off = end;
        }
        out[line] = Some(segs);
    }
    out
}

/// The `(entry, id)` of a definition at `offset` of project module `m`.
fn resolve_def(
    ix: &Index,
    m: &str,
    offset: usize,
    modules: &BTreeMap<String, (Expansion, Vec<Token>)>,
    cur_module: &str,
    cur_ex: &Expansion,
) -> Option<(String, String)> {
    let ex = if m == cur_module { cur_ex } else { &modules.get(m)?.0 };
    let starts = line_starts(&ex.text);
    let li = match starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.checked_sub(1)?,
    };
    match ex.lines.get(li)? {
        Origin::Piece { piece, .. } => Some((ix.pieces[*piece].entry.clone(), def_id(m, offset))),
        Origin::Marker => None,
    }
}

/// Map Agda messages about `module` (tangled as `ex`) to
/// `(piece, 0-based piece line, message)`.
pub fn map_messages<'a>(ex: &Expansion, module: &str, msgs: &'a [Message]) -> Vec<(usize, usize, &'a Message)> {
    let mut out = Vec::new();
    for m in msgs {
        if m.module != module {
            continue;
        }
        if let Some(Origin::Piece { piece, line, .. }) = m.line.checked_sub(1).and_then(|l| ex.lines.get(l)) {
            out.push((*piece, *line, m));
        }
    }
    out
}

/// hl- classes (helia-highlight's vocabulary) for Agda's classes.
pub fn hl_classes(agda_class: &str) -> String {
    let mut v: Vec<&str> = Vec::new();
    for c in agda_class.split_whitespace() {
        let m: &[&str] = match c {
            "Keyword" => &["hl-keyword"],
            "Symbol" => &["hl-punctuation"],
            "Comment" => &["hl-comment"],
            "Pragma" => &["hl-comment"],
            "String" => &["hl-string"],
            "Number" => &["hl-constant", "hl-numeric"],
            "Function" | "Macro" => &["hl-function"],
            "Datatype" | "Record" => &["hl-type"],
            "InductiveConstructor" | "CoinductiveConstructor" => &["hl-constructor"],
            "Postulate" => &["hl-postulate"],
            "Primitive" | "PrimitiveType" => &["hl-primitive"],
            "Module" => &["hl-module"],
            "Bound" | "Generalizable" => &["hl-variable", "hl-parameter"],
            "Field" => &["hl-variable"],
            "Operator" => &["hl-operator"],
            "Hole" => &["hl-hole"],
            "Error" | "UnsolvedMeta" | "UnsolvedConstraint" | "TerminationProblem" => &["hl-invalid"],
            _ => &[],
        };
        v.extend_from_slice(m);
    }
    v.sort_unstable();
    v.dedup();
    let mut s = v.join(" ");
    for c in agda_class.split_whitespace() {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str("agda-");
        s.push_str(c);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_and_imports() {
        let t = "{-# OPTIONS --safe #-}\nmodule Foo.Bar (A : Set) where\nopen import Agda.Builtin.Nat\nimport Foo.Baz as B\n";
        assert_eq!(module_name(t).as_deref(), Some("Foo.Bar"));
        assert_eq!(imports(t), vec!["Agda.Builtin.Nat", "Foo.Baz"]);
        assert_eq!(module_path("Foo.Bar"), "Foo/Bar.agda");
    }

    #[test]
    fn html_tokens() {
        let h = r#"<a id="1" class="Keyword">module</a> <a id="8" href="Hello.html" class="Module">Hello</a>
<a id="main"></a><a id="336" href="Hello.html#336" class="Function">main</a> <a id="364" class="String">&quot;hi&quot;</a>"#;
        let t = tokens(h);
        assert_eq!(t.len(), 4);
        assert_eq!(t[1].target, None);
        assert_eq!(t[2].target, Some(("Hello".into(), 336)));
        assert_eq!(t[3].text, "\"hi\"");
    }

    #[test]
    fn messages() {
        let out = "Checking Hello (Hello.agda).\nHello.agda:5.8-11: error: [UnboundVariable]\nNot in scope:\n  Natt\nFoo/Bar.agda:3.1-4.2: warning: -W[no]UnreachableClauses\nunreachable\n";
        let m = parse_messages(out);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].module.as_str(), m[0].line, m[0].col, m[0].end_col, m[0].error), ("Hello", 5, 8, 11, true));
        assert!(m[0].text.contains("Natt"));
        assert_eq!((m[1].module.as_str(), m[1].line, m[1].end_line, m[1].error), ("Foo.Bar", 3, 4, false));
    }

    #[test]
    fn messages_with_absolute_paths() {
        // Agda 2.9 prints absolute paths; the `Checking` line names the module.
        let out = "Checking Foo.Bar (/tmp/w/src/Foo/Bar.agda).
/tmp/w/src/Foo/Bar.agda:6.5-6: error: [UnequalTypes]
The type
";
        let m = parse_messages(out);
        assert_eq!((m[0].module.as_str(), m[0].line, m[0].col, m[0].error), ("Foo.Bar", 6, 5, true));
    }

    #[test]
    fn check_output() {
        let r = parse_check(
            "@@fx-status ok\n@@fx-html M\n<a id=\"1\" class=\"Keyword\">module</a>\n@@fx-output\nChecking M\n",
        );
        assert_eq!(r.status, "ok");
        assert!(r.html["M"].contains("Keyword"));
        assert_eq!(r.output, "Checking M\n");
    }

    #[test]
    fn classes() {
        assert_eq!(hl_classes("Primitive Operator"), "hl-operator hl-primitive agda-Primitive agda-Operator");
    }
}
