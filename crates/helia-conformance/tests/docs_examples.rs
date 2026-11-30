//! Documentation truthfulness: the code examples in every Markdown document
//! of [`doc_files`] (`docs/manual/*.md`, `crates/*/README.md`,
//! `base/README.md`, `clients/emacs/README.md`) are checked against the real
//! `helia`. Test IDs: `D-<page>-NN`.
//!
//! # Convention
//!
//! A fenced block is checked when it is a *complete* `.hel` snippet, a
//! `helia.toml` example, a CLI invocation or a Datalog program. A block that
//! is intentionally partial is marked `helia:skip`, either in the fence info
//! string (```` ```typst helia:skip ````) or as a first-line comment
//! (`// helia:skip`, `# helia:skip`, `% helia:skip`). Blocks are classified as:
//!
//! 1. **typst** (```` ```typst ````, ```` ```helia ````): complete unless
//!    marked, or heuristically partial: a `...` placeholder in code position
//!    (`[...]`, `(...)`, `{ ... }`, a line that is just `...`/`...,`), or a
//!    first line that is a bare code fragment (`helia.group(..)` or a
//!    `key: value` dictionary field, i.e. no leading `#`), or a capture of a
//!    path under `~/` (the author's machine); blocks computing with
//!    `python-json` data run only when `python3` and `dot` exist (the fake
//!    tools cannot produce the data the example uses). A complete block is written as
//!    an entry into a temp project with stub entries for the IDs the examples
//!    use (`ex-0042`, `me-0001`, `latex-preamble`, ...), a bibliography with
//!    `knuth84`, assets `tetris.tsx`/`diagram.svg`, `HELIA_FAKE_TOOLS=1`, and
//!    must pass `helia check` with no errors, except codes the block itself
//!    announces in a comment (`// E-STRATIFY`). A `// entry: NAME` first
//!    line names the entry (`@base/NAME` becomes a local copy); a
//!    `// elsewhere` line starts a second entry; entries named by other blocks
//!    of the same page are available to it.
//! 2. **toml** (```` ```toml ```` and `<<'TOML'` heredocs in shell blocks):
//!    `helia check` in a project with that `helia.toml` reports no `E-CONFIG`,
//!    and every section and key exists in `helia_core::Config` at HEAD (read
//!    from `crates/helia-core/src/config.rs`, since serde silently ignores
//!    unknown keys).
//! 3. **CLI** (```` ```sh ````, bare blocks): every `helia ...` invocation (a
//!    `$ helia` line, or a synopsis line starting with `helia `) uses
//!    a real subcommand and only flags its `--help` lists; a synopsis
//!    comment claiming "not yet implemented" must be true. Pages written as a
//!    walkthrough (a `$ mkdir X && cd X` start: the quickstart) are executed
//!    in order and every documented output line must appear in the real
//!    output.
//! 4. **Datalog** (bare blocks with `-:` or `<-` and no `$` prompt): parsed
//!    and run by `helia query` in a small project (a trivial query is appended to
//!    rule-only programs); no `E-DATALOG-*` unless the block announces it.
//!
//! Examples that are genuinely wrong are listed in [`KNOWN_DOC_BUGS`]: the
//! harness expects them to fail (and fails if they start passing, so the list
//! stays honest).

use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Stdio};
use std::time::Duration;

use helia_conformance::*;

/// `(file, snippet, reason)`: confirmed doc bugs, expected to fail. The
/// failing block is the first fenced block of `file` whose text contains
/// `snippet` (so the list survives edits that shift line numbers). The
/// reason starts with the check category (`typst:`, `toml:`, `cli:`,
/// `walkthrough:`, `datalog:`) whose failure it explains.
const KNOWN_DOC_BUGS: &[(&str, &str, &str)] = &[];

/// Documents of features other agents were building when this suite was
/// written. Their
/// examples are not checked yet; remove an entry once its feature lands
/// and its examples are expected to run.
const IN_PROGRESS_DOCS: &[&str] =
    &["docs/manual/slides-and-scenes.md", "crates/helia-wasm/README.md", "crates/helia-scene/README.md"];

// ------------------------------------------------------------ harness

fn blocks() -> Vec<CodeBlock> {
    let root = workspace_root();
    let mut out = vec![];
    for p in doc_files() {
        let rel = p.strip_prefix(&root).unwrap_or(&p).to_string();
        if IN_PROGRESS_DOCS.contains(&rel.as_str()) {
            eprintln!("skip {rel} (feature in progress)");
            continue;
        }
        let md = std::fs::read_to_string(&p).unwrap();
        out.extend(code_blocks(&rel, &md));
    }
    out
}

/// `file:line` of each known doc bug, resolved by snippet.
fn known_locations() -> Vec<(String, &'static str)> {
    let all = blocks();
    KNOWN_DOC_BUGS
        .iter()
        .map(|(file, snippet, reason)| {
            let b = all
                .iter()
                .find(|b| b.file == *file && b.text.contains(snippet))
                .unwrap_or_else(|| panic!("KNOWN_DOC_BUGS: no block in {file} contains {snippet:?}; update the list"));
            (b.loc(), *reason)
        })
        .collect()
}

/// Assert the failures of one category are exactly the known doc bugs among
/// the blocks it checked.
fn finish(category: &str, checked: &BTreeSet<String>, failures: Vec<(String, String)>) {
    let known: BTreeMap<String, &str> = known_locations()
        .into_iter()
        .filter(|(_, r)| r.starts_with(&format!("{category}: ")))
        .filter(|(k, _)| checked.contains(k))
        .collect();
    let failed: BTreeSet<&String> = failures.iter().map(|(l, _)| l).collect();
    let mut report = String::new();
    for (loc, msg) in &failures {
        if !known.contains_key(loc) {
            report.push_str(&format!("\n{loc}: {msg}"));
        } else {
            eprintln!("[{category}] known doc bug {loc}: {msg}");
        }
    }
    for (loc, reason) in &known {
        if !failed.contains(loc) {
            report.push_str(&format!("\n{loc}: listed in KNOWN_DOC_BUGS ({reason}) but passes now; remove it"));
        }
    }
    eprintln!("[{category}] checked {} blocks, {} failures ({} known)", checked.len(), failures.len(), known.len());
    assert!(report.is_empty(), "[{category}] doc example failures:{report}");
}

// ------------------------------------------------------------ 1. typst

/// Stub entries for IDs the examples import, link or transclude.
const STUBS: &[(&str, &str)] = &[
    (
        "ex-0042",
        "#helia.meta(title: [Macros])\n#let tikz(body) = body\n#let grammar-macros = none\n\n= Lemma <lemma>\n\nText.\n",
    ),
    ("ex-0043", "#helia.meta(title: [Child])\nChild.\n"),
    ("me-0001", "#helia.meta(title: [Monoid])\nA monoid.\n"),
    ("me-0002", "#helia.meta(title: [Uniqueness of units])\n= Proof <proof>\nText.\n"),
    ("me-0003", "#helia.meta(title: [Write up the proof])\nTodo.\n"),
    ("euclid-elements", "#helia.meta(title: [Elements])\nEuclid.\n"),
    ("grammar-macros", "#helia.meta(title: [Grammar macros])\n#let lto = $⊸$\n#let with = $\\&$\n"),
    ("latex-preamble", "#helia.meta(title: [Preamble])\n#let preamble = ```latex\n\\usepackage{tikz-cd}\n```\n"),
];

const DOC_CONFIG: &str =
    "[project]\nid-prefix = \"doc\"\ndefault-visibility = \"public\"\nbibliography = [\"refs.bib\"]\n";

const DOC_BIB: &str = "@book{knuth84,\n  title = {The TeXbook},\n  author = {Knuth, Donald},\n  year = {1984},\n  publisher = {Addison-Wesley}\n}\n";

fn is_typst(b: &CodeBlock) -> bool {
    matches!(b.lang(), "typst" | "helia" | "hel")
}

/// Why a typst block is not a complete example, if it is not.
fn typst_partial(b: &CodeBlock) -> Option<&'static str> {
    if b.skipped() {
        return Some("marked helia:skip");
    }
    for l in b.text.lines() {
        let t = l.trim();
        if t == "..." || t == "...," {
            return Some("`...` placeholder line");
        }
    }
    let squash: String = b.text.split_whitespace().collect::<Vec<_>>().join("");
    for pat in ["[...]", "(...)", "{...}", "[...", "(...", "{...", "...]", "...)", "...}"] {
        if squash.contains(pat) {
            return Some("`...` placeholder");
        }
    }
    let first = b.text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("//"));
    if let Some(first) = first {
        let ident_end = first.find(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-' || c == '_')).unwrap_or(0);
        if ident_end > 0 && first.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
            let rest = first[ident_end..].trim_start();
            if rest.starts_with('(') || rest.starts_with(": ") {
                return Some("bare code fragment (no leading `#`)");
            }
        }
    }
    // Typst packages come from `helia typst fetch` (network); the suite is
    // offline, and a missing package is a documented, immediate E-PACKAGE.
    if b.text.contains("\"@preview/") {
        return Some("uses a typst package (needs `helia typst fetch`)");
    }
    if b.text.contains("helia.capture(\"~/") {
        return Some("captures a repository on the author's machine");
    }
    // `python-json` results are data the example computes with; the fake
    // tool returns placeholder JSON, so these need the real tools.
    if b.text.contains("python-json(") && !(has_tool("python3") && has_tool("dot")) {
        return Some("needs python3 and dot (python-json data cannot be faked)");
    }
    None
}

fn has_tool(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether a (complete) typst block runs its externs for real.
fn real_tools(b: &CodeBlock) -> bool {
    b.text.contains("python-json(")
}

/// The entries a typst block defines: `(file path under entries/, id, src)`.
fn block_entries(b: &CodeBlock, n: usize) -> Vec<(String, String, String)> {
    let mut parts: Vec<String> = vec![String::new()];
    for l in b.text.lines() {
        if l.trim() == "// elsewhere" {
            parts.push(String::new());
        } else {
            let last = parts.last_mut().unwrap();
            last.push_str(l);
            last.push('\n');
        }
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(i, src)| {
            let name =
                src.lines().next().and_then(|l| l.trim().strip_prefix("// entry:")).map(|s| s.trim().to_string());
            match name {
                Some(n) if n.starts_with("@base/") => {
                    let id = format!("doc-base-{}", &n["@base/".len()..]);
                    (format!("{id}.hel"), id, src)
                }
                Some(n) => {
                    let id = n.rsplit('/').next().unwrap().to_string();
                    (format!("{n}.hel"), id, src)
                }
                None => {
                    let id = format!("doc-{n:02}{i}");
                    (format!("{id}.hel"), id, src)
                }
            }
        })
        .collect()
}

/// Diagnostic codes a block announces (`// E-STRATIFY`).
fn announced(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for l in text.lines() {
        if let Some(i) = l.find("// ") {
            for w in l[i + 3..].split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
                if (w.starts_with("E-") || w.starts_with("W-")) && w.len() > 3 {
                    out.insert(w.to_string());
                }
            }
        }
    }
    out
}

fn diag_line(d: &Diag) -> String {
    format!(
        "{}[{}] {}:{}:{}: {}",
        d.severity,
        d.code,
        d.entry.as_deref().unwrap_or("-"),
        d.line.unwrap_or(0),
        d.column.unwrap_or(0),
        d.message
    )
}

/// T-docs-1: every complete typst example elaborates without errors.
#[test]
fn docs_typst_examples_elaborate() {
    let all = blocks();
    let typst: Vec<&CodeBlock> = all.iter().filter(|b| is_typst(b)).collect();
    // Entries named by `// entry:` blocks, per page.
    let mut named: BTreeMap<&str, Vec<(String, String, String)>> = BTreeMap::new();
    for (n, b) in typst.iter().enumerate() {
        if typst_partial(b).is_none() && b.text.trim_start().starts_with("// entry:") {
            named.entry(b.file.as_str()).or_default().extend(block_entries(b, n));
        }
    }
    let mut checked = BTreeSet::new();
    let mut failures = vec![];
    for (n, b) in typst.iter().enumerate() {
        if let Some(why) = typst_partial(b) {
            eprintln!("skip {} ({why})", b.loc());
            continue;
        }
        checked.insert(b.loc());
        let mine = block_entries(b, n);
        let mut t = TestProject::new()
            .config(DOC_CONFIG)
            .file("refs.bib", DOC_BIB)
            .file("assets/tetris.tsx", "export default function mount(el) { el.textContent = 'tetris'; }\n")
            .file("assets/diagram.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n")
            .file("assets/notes/draft.pdf", "%PDF-1.4\n%%EOF\n");
        let my_ids: BTreeSet<&str> = mine.iter().map(|(_, id, _)| id.as_str()).collect();
        for (id, src) in STUBS {
            if !my_ids.contains(id) {
                t = t.entry(id, src);
            }
        }
        for (path, id, src) in named.get(b.file.as_str()).into_iter().flatten() {
            if !my_ids.contains(id.as_str()) {
                t = t.file(&format!("entries/{path}"), src);
            }
        }
        for (path, _, src) in &mine {
            t = t.file(&format!("entries/{path}"), src);
        }
        let f = t.build();
        let fake = if real_tools(b) { "0" } else { "1" };
        let r = f.helia_env(&["check", "--json"], &[("HELIA_FAKE_TOOLS", fake)]);
        let ds = Diags::from_json(&serde_json::from_str::<Value>(r.stdout.trim()).unwrap_or(Value::Null));
        if r.code == 2 || (r.code != 0 && ds.0.is_empty()) {
            failures.push((b.loc(), format!("helia check failed (exit {}): {}", r.code, r.stderr.trim())));
            continue;
        }
        let expect = announced(&b.text);
        let bad: Vec<String> =
            ds.0.iter()
                .filter(|d| d.severity == "error")
                .filter(|d| d.entry.as_deref().is_none_or(|e| my_ids.contains(e)))
                .filter(|d| !expect.contains(&d.code))
                // Offline suite: no external snapshots exist, so an external page
                // is always "not fetched" (documented; X-external-01).
                .filter(|d| d.code != "E-EXTERNAL-MISSING")
                .map(diag_line)
                .collect();
        let missing: Vec<&String> = expect.iter().filter(|c| !ds.has(c)).collect();
        if !bad.is_empty() || !missing.is_empty() {
            let mut msg = String::new();
            if !bad.is_empty() {
                msg.push_str(&format!("errors: {}", bad.join(" | ")));
            }
            if !missing.is_empty() {
                msg.push_str(&format!(" announced but not reported: {missing:?}"));
            }
            failures.push((b.loc(), msg));
        }
    }
    finish("typst", &checked, failures);
}

// ------------------------------------------------------------ 2. toml

/// Tables read by other crates from `helia.toml` directly, not by
/// `helia_core::Config`: `[literate]` (helia-literate),
/// `[export.*]` (helia-export), `[widgets]`/`[calendar]` (helia-build data),
/// `[time]` (helia-build clock), `[graph]` (helia-build graph), `[actions]`
/// (helia-build actions), `[encryption]` (helia-crypt).
/// Their keys are not checked against the Config schema; `E-CONFIG` still is.
const FOREIGN_SECTIONS: &[&str] =
    &["literate", "export", "widgets", "calendar", "time", "graph", "actions", "encryption"];

/// `section path -> allowed keys` from `crates/helia-core/src/config.rs`.
/// `profiles.*` stands for any profile name. Map-typed keys accept anything.
fn config_schema() -> BTreeMap<String, BTreeSet<String>> {
    let src = std::fs::read_to_string(workspace_root().join("crates/helia-core/src/config.rs")).unwrap();
    // struct name -> [(kebab field, type)]
    let mut structs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut cur: Option<String> = None;
    let mut skip_next = false;
    for l in src.lines() {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix("pub struct ") {
            if let Some(name) = rest.strip_suffix(" {") {
                cur = Some(name.trim().to_string());
                structs.entry(name.trim().to_string()).or_default();
            }
            continue;
        }
        if l.starts_with('}') {
            cur = None;
            continue;
        }
        let Some(s) = &cur else { continue };
        if t.starts_with("#[serde(skip") {
            skip_next = true;
            continue;
        }
        if let Some(rest) = t.strip_prefix("pub ")
            && let Some((name, ty)) = rest.split_once(':')
        {
            if !skip_next {
                let ty = ty.trim().trim_end_matches(',').to_string();
                structs.get_mut(s).unwrap().push((name.trim().replace('_', "-"), ty));
            }
            skip_next = false;
        }
    }
    let mut out = BTreeMap::new();
    for (section, ty) in structs.get("Config").cloned().unwrap_or_default() {
        let (path, inner) = match ty.strip_prefix("BTreeMap<String, ") {
            Some(i) => (format!("{section}.*"), i.trim_end_matches('>').to_string()),
            None => (section.clone(), ty.clone()),
        };
        let keys = structs.get(&inner).map(|v| v.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default();
        out.insert(path, keys);
    }
    out
}

/// `(section, key, line offset)` of a TOML document (simple subset: headers,
/// `key = value`, multi-line arrays; inline tables are values).
fn toml_keys(text: &str) -> Vec<(String, String, usize)> {
    let mut out = vec![];
    let mut section = String::new();
    let mut depth = 0i32;
    for (i, l) in text.lines().enumerate() {
        let t = strip_toml_comment(l).trim().to_string();
        if depth > 0 {
            depth += t.matches('[').count() as i32 - t.matches(']').count() as i32;
            continue;
        }
        if t.is_empty() {
            continue;
        }
        if t.starts_with('[') {
            section = t.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            out.push((section.clone(), k.trim().trim_matches('"').to_string(), i));
            let v = v.trim();
            if v.starts_with('[') {
                depth = v.matches('[').count() as i32 - v.matches(']').count() as i32;
            }
        }
    }
    out
}

fn strip_toml_comment(l: &str) -> &str {
    let mut in_str = false;
    for (i, c) in l.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &l[..i],
            _ => {}
        }
    }
    l
}

/// The `helia.toml` examples: toml blocks, and heredoc bodies written to
/// `helia.toml` in shell blocks.
fn toml_examples(all: &[CodeBlock]) -> Vec<(String, String)> {
    let mut out = vec![];
    for b in all {
        if b.skipped() {
            continue;
        }
        if b.lang() == "toml" {
            out.push((b.loc(), b.text.clone()));
        } else if matches!(b.lang(), "" | "sh" | "shell" | "console") {
            let mut lines = b.text.lines();
            while let Some(l) = lines.next() {
                if l.contains("helia.toml")
                    && let Some(i) = l.find("<<")
                {
                    let delim = l[i + 2..].trim().trim_matches(|c| c == '\'' || c == '"').to_string();
                    let body: Vec<&str> = lines.by_ref().take_while(|x| x.trim() != delim).collect();
                    out.push((b.loc(), body.join("\n") + "\n"));
                }
            }
        }
    }
    out
}

/// T-docs-2: helia.toml examples parse and use only existing keys.
#[test]
fn docs_toml_examples_are_valid_config() {
    let all = blocks();
    let schema = config_schema();
    assert!(schema.contains_key("project") && schema.contains_key("profiles.*"), "{schema:?}");
    let mut checked = BTreeSet::new();
    let mut failures = vec![];
    for (loc, text) in toml_examples(&all) {
        checked.insert(loc.clone());
        for (section, key, _) in toml_keys(&text) {
            let path = match section.split_once('.') {
                Some((head, _)) if schema.contains_key(&format!("{head}.*")) => format!("{head}.*"),
                _ => section.clone(),
            };
            let head = section.split('.').next().unwrap_or("");
            if FOREIGN_SECTIONS.contains(&head) {
                continue;
            }
            match schema.get(&path) {
                None => failures.push((loc.clone(), format!("unknown section [{section}]"))),
                Some(keys) if !keys.contains(&key) => {
                    failures.push((loc.clone(), format!("unknown key `{key}` in [{section}] (Config at HEAD)")))
                }
                _ => {}
            }
        }
        let f = TestProject::new().config(&text).entry("doc-0001", "#helia.meta(title: [A])\n").build();
        let r = f.helia(&["check", "--json"]);
        if r.stderr.contains("E-CONFIG") || r.stdout.contains("E-CONFIG") {
            failures.push((loc.clone(), format!("E-CONFIG: {}", r.stderr.trim())));
        }
    }
    finish("toml", &checked, failures);
}

// ------------------------------------------------------------ 3. CLI

/// Split a shell line into words (quotes respected, no expansion).
fn words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut q: Option<char> = None;
    let mut any = false;
    for c in s.chars() {
        match (q, c) {
            (Some(qc), c) if c == qc => q = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                q = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() || any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

/// Strip a trailing `# comment` (outside quotes); returns (code, comment).
fn split_comment(l: &str) -> (&str, &str) {
    let mut q: Option<char> = None;
    for (i, c) in l.char_indices() {
        match (q, c) {
            (Some(qc), c) if c == qc => q = None,
            (None, '\'' | '"') => q = Some(c),
            (None, '#') if i == 0 || l[..i].ends_with(' ') => return (&l[..i], &l[i + 1..]),
            _ => {}
        }
    }
    (l, "")
}

/// Every `helia` invocation of a block: `(words, comment)`.
fn helia_invocations(b: &CodeBlock) -> Vec<(Vec<String>, String)> {
    let mut out = vec![];
    let sh = matches!(b.lang(), "sh" | "shell" | "console" | "bash");
    if !(sh || b.lang().is_empty()) || b.skipped() {
        return out;
    }
    for l in b.text.lines() {
        let t = l.trim_start();
        let (cmd, synopsis) = match t.strip_prefix("$ ") {
            Some(c) => (c, false),
            None if t.starts_with("helia ") || t == "helia" => (t, true),
            None => continue,
        };
        let _ = synopsis;
        let (code, comment) = split_comment(cmd);
        for piece in code.split("&&").flat_map(|p| p.split(';')).flat_map(|p| p.split('|')) {
            let w = words(piece.trim());
            if w.first().is_some_and(|x| x == "helia") {
                out.push((w, comment.trim().to_string()));
            }
        }
    }
    out
}

/// Options a subcommand's `--help` lists (and whether the subcommand exists).
fn help_flags(
    f: &TempProject,
    sub: &[String],
    cache: &mut BTreeMap<Vec<String>, Option<(String, BTreeSet<String>)>>,
) -> Option<(String, BTreeSet<String>)> {
    cache
        .entry(sub.to_vec())
        .or_insert_with(|| {
            let mut args: Vec<&str> = sub.iter().map(String::as_str).collect();
            args.push("--help");
            let r = f.helia(&args);
            if r.code != 0 {
                return None;
            }
            let mut flags = BTreeSet::new();
            for w in r.stdout.split(|c: char| c.is_whitespace() || c == ',' || c == '[' || c == ']') {
                if w.starts_with('-') && w.len() > 1 {
                    flags.insert(w.split('=').next().unwrap().split('<').next().unwrap().to_string());
                }
            }
            Some((r.stdout, flags))
        })
        .clone()
}

/// T-docs-3a: every documented `helia` invocation uses a real subcommand and
/// real flags.
#[test]
fn docs_cli_invocations_parse() {
    let all = blocks();
    let f = TestProject::new().build();
    let mut cache = BTreeMap::new();
    let mut checked = BTreeSet::new();
    let mut failures = vec![];
    for b in &all {
        for (w, comment) in helia_invocations(b) {
            checked.insert(b.loc());
            let shown = w.join(" ");
            let flags = |from: usize| -> Vec<String> {
                w[from..]
                    .iter()
                    .map(|x| x.trim_start_matches('[').trim_end_matches("...").trim_end_matches(']').to_string())
                    .filter(|x| x.starts_with('-') && x.len() > 1)
                    .map(|x| x.split('=').next().unwrap().to_string())
                    .collect()
            };
            let Some(sub) = w.get(1).filter(|s| !s.starts_with('-')) else { continue };
            let mut path = vec![sub.clone()];
            let Some((mut help, mut known)) = help_flags(&f, &path, &mut cache) else {
                failures.push((b.loc(), format!("`{shown}`: no subcommand `helia {sub}`")));
                continue;
            };
            let mut from = 2;
            if help.contains("\nCommands:")
                && let Some(s2) = w.get(2).filter(|s| !s.starts_with('-'))
            {
                path.push(s2.clone());
                match help_flags(&f, &path, &mut cache) {
                    Some((h, k)) => {
                        help = h;
                        known = k;
                    }
                    None => {
                        failures.push((b.loc(), format!("`{shown}`: no subcommand `helia {sub} {s2}`")));
                        continue;
                    }
                }
                from = 3;
            }
            let _ = help;
            for fl in flags(from) {
                if !known.contains(&fl) {
                    failures.push((b.loc(), format!("`{shown}`: `helia {}` has no flag {fl}", path.join(" "))));
                }
            }
            if comment.contains("not yet implemented") {
                failures.push((
                    b.loc(),
                    format!("`{shown}`: documented as \"{comment}\" but `helia {}` exists", path.join(" ")),
                ));
            }
        }
    }
    finish("cli", &checked, failures);
}

/// Scenario edits applied around a documented command so that its
/// hypothetical example output can occur: `(file, command, path, from, to)`.
/// The quickstart's `helia check` example reports `me-0009` at
/// `entries/me-0003.hel:5:7`, i.e. the todo's `About @me-0002.` line
/// linking to `me-0009` instead.
const SCENARIO_EDITS: &[(&str, &str, &str, &str, &str)] =
    &[("docs/manual/quickstart.md", "helia check", "entries/me-0003.hel", "@me-0002", "@me-0009")];

/// Run a walkthrough command; returns (exit code, combined output).
fn run_shell(cwd: &Utf8Path, cmd: &str) -> (i32, String) {
    let w = words(cmd);
    let serve = w.first().is_some_and(|x| x == "helia") && w.get(1).is_some_and(|x| x == "serve");
    let mut c = Command::new("sh");
    c.current_dir(cwd)
        .env("PATH", format!("{}:{}", helia_bin().parent().unwrap(), path_env()))
        .env("HELIA_TODAY", TODAY)
        .env("HELIA_NOW", NOW)
        .env("HELIA_NO_DAEMON", "1")
        .env("HELIA_BASE_DIR", base_dir())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("HELIA_DAEMON_SOCKET")
        .stdin(Stdio::null());
    if serve {
        // `helia serve` runs forever: take its first line, on a free port.
        c.arg("-c").arg(format!("exec {cmd} --port 0")).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().expect("spawn sh");
        let mut out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let mut line = String::new();
            let _ = std::io::BufReader::new(&mut out).read_line(&mut line);
            let _ = tx.send(line);
        });
        let line = rx.recv_timeout(Duration::from_secs(60)).unwrap_or_default();
        let _ = child.kill();
        let _ = child.wait();
        // Normalize the free port to the default the docs show.
        let line = match line.find("127.0.0.1:") {
            Some(i) => {
                let rest = &line[i + 10..];
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                format!("{}127.0.0.1:1313{}", &line[..i], &rest[digits..])
            }
            None => line,
        };
        return (0, line);
    }
    let o = c.arg("-c").arg(cmd).output().expect("run sh");
    (
        o.status.code().unwrap_or(-1),
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
    )
}

/// Whether `want` lines occur in `got` in order (trailing spaces ignored).
fn subsequence(want: &[String], got: &str) -> bool {
    let mut it = got.lines().map(str::trim_end);
    want.iter().all(|w| it.any(|g| g == w.trim_end()))
}

/// T-docs-3b: walkthrough pages run as documented, and the output they show
/// is the output `helia` prints.
#[test]
fn docs_cli_walkthrough_outputs() {
    let all = blocks();
    let mut checked = BTreeSet::new();
    let mut failures = vec![];
    let files: BTreeSet<&str> = all
        .iter()
        .filter(|b| b.text.lines().next().is_some_and(|l| l.starts_with("$ mkdir ") && l.contains("&& cd ")))
        .map(|b| b.file.as_str())
        .collect();
    for file in files {
        let dir = tempfile::Builder::new().prefix("fxc-walk-").tempdir().unwrap();
        let mut cwd = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        // The file the last `helia new` created, which the next typst block fills.
        let mut pending_file: Option<Utf8PathBuf> = None;
        for b in all.iter().filter(|b| b.file == file) {
            if is_typst(b) {
                if let Some(p) = pending_file.take() {
                    std::fs::write(&p, &b.text).unwrap();
                }
                continue;
            }
            if !b.lang().is_empty() || !b.text.trim_start().starts_with("$ ") || b.skipped() {
                continue;
            }
            // Group lines into (command, heredoc body, documented output).
            let lines: Vec<&str> = b.text.lines().collect();
            let mut i = 0;
            while i < lines.len() {
                let Some(cmd) = lines[i].strip_prefix("$ ") else {
                    i += 1;
                    continue;
                };
                let mut cmd = cmd.to_string();
                i += 1;
                if let Some(h) = cmd.find("<<") {
                    let delim = cmd[h + 2..].trim().trim_matches(|c| c == '\'' || c == '"').to_string();
                    while i < lines.len() {
                        cmd.push('\n');
                        cmd.push_str(lines[i]);
                        i += 1;
                        if lines[i - 1].trim() == delim {
                            break;
                        }
                    }
                }
                let mut want = vec![];
                while i < lines.len() && !lines[i].starts_with("$ ") {
                    want.push(lines[i].to_string());
                    i += 1;
                }
                let want: Vec<String> = want.into_iter().filter(|l| !l.trim().is_empty()).collect();
                checked.insert(b.loc());
                let edits: Vec<_> = SCENARIO_EDITS.iter().filter(|e| e.0 == file && cmd.starts_with(e.1)).collect();
                for e in &edits {
                    let p = cwd.join(e.2);
                    let s = std::fs::read_to_string(&p).unwrap_or_default();
                    std::fs::write(&p, s.replacen(e.3, e.4, 1)).unwrap();
                }
                let entries = cwd.join("entries");
                let before: BTreeSet<String> = std::fs::read_dir(&entries)
                    .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                    .unwrap_or_default();
                let (code, out) = run_shell(&cwd, &cmd);
                for e in &edits {
                    let p = cwd.join(e.2);
                    let s = std::fs::read_to_string(&p).unwrap_or_default();
                    std::fs::write(&p, s.replacen(e.4, e.3, 1)).unwrap();
                }
                let first = cmd.lines().next().unwrap_or("").to_string();
                if want.is_empty() && code != 0 {
                    failures.push((b.loc(), format!("`{first}` exited {code}: {}", out.trim())));
                }
                if !want.is_empty() && !subsequence(&want, &out) {
                    failures.push((
                        b.loc(),
                        format!("`{first}`: documented output {want:?} but helia printed {:?}", out.trim_end()),
                    ));
                }
                if first.starts_with("helia new") {
                    let after: BTreeSet<String> = std::fs::read_dir(&entries)
                        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                        .unwrap_or_default();
                    pending_file = after.difference(&before).next().map(|n| entries.join(n));
                }
                for piece in first.split("&&") {
                    if let Some(d) = piece.trim().strip_prefix("cd ") {
                        cwd = cwd.join(d.trim());
                    }
                }
            }
        }
    }
    finish("walkthrough", &checked, failures);
}

// ------------------------------------------------------------ 4. Datalog

fn is_datalog(b: &CodeBlock) -> bool {
    b.lang().is_empty()
        && !b.skipped()
        && (b.text.contains("-:") || b.text.contains("<-"))
        && !b.text.lines().any(|l| l.trim_start().starts_with("$ "))
}

/// T-docs-4: Datalog examples parse and run.
#[test]
fn docs_datalog_examples_parse() {
    let all = blocks();
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], tags: (\"project-a\",))\n")
        .build();
    let mut checked = BTreeSet::new();
    let mut failures = vec![];
    for b in all.iter().filter(|b| is_datalog(b)) {
        checked.insert(b.loc());
        // A block with several queries is a list of independent one-line
        // examples: check each line on its own.
        let programs: Vec<String> = if b.text.matches("-:").count() > 1 {
            b.text
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('%'))
                .map(str::to_string)
                .collect()
        } else {
            vec![b.text.clone()]
        };
        for mut program in programs {
            if !program.contains("-:") {
                program.push_str("\n?X -: entry ?X\n");
            }
            let expect = announced(&program.replace('%', "//"));
            let r = f.helia(&["query", &program]);
            let codes: BTreeSet<String> =
                r.stderr.split(['[', ']']).filter(|w| w.starts_with("E-")).map(str::to_string).collect();
            let bad: Vec<&String> = codes.iter().filter(|c| !expect.contains(*c)).collect();
            if r.code != 0 && (!bad.is_empty() || codes.is_empty()) {
                failures.push((b.loc(), format!("helia query exited {}: {}", r.code, r.stderr.trim())));
            }
        }
    }
    finish("datalog", &checked, failures);
}

/// D-language-01: language.md documents `helia.link(<id:label>)` (a label
/// value as target); the evaluator accepts it but the static checker's
/// signature for `helia.link` requires a string.
#[test]
fn doc_helia_link_accepts_label() {
    let ds = TestProject::new()
        .entry("ex-0042", "#helia.meta(title: [M])\n= Lemma <lemma>\nText.\n")
        .entry("t-0001", "#helia.meta(title: [A])\n#helia.link(<ex-0042:lemma>)\n")
        .build()
        .check();
    ds.assert_no_errors();
}
