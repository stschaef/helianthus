//! Markup-level differential testing against typst's HTML export (the
//! typst-compatibility constraint; extends T2 from pure values to content).
//!
//! Every case in `tests/markup_parity/corpus.txt` is compiled twice:
//!
//! - **ours**: `helia_elab::elaborate` (pass 2, HTML target, `StubHost`) and
//!   `helia_render::render_page` (no collapsible sections, footnotes collected);
//! - **typst**: `typst::compile::<HtmlDocument>` with the `html` feature and
//!   `typst_html::html`.
//!
//! Both HTML strings are parsed with html5ever and normalized into a small
//! structural form (see [`normalize`]): an element tree of
//! `p h2..h7 ul ol li dl dt dd em strong code pre a blockquote figure
//! figcaption table tr th td br hr sub sup smallcaps underline overline strike
//! highlight math math-block fnref footnotes fn` plus text. Everything else
//! (classes, ids, wrappers such as `section`/`details`/`div`/`span`, theme
//! furniture) is unwrapped. Attributes kept: `a[href]`, `ol[start]`,
//! `ol[reversed]`, `li[value]`, `code[lang]`, `td/th[colspan,rowspan]`.
//! Math is compared by placement and count only.
//!
//! Corpus format: `## group` starts a group; `>>> name` starts a case whose
//! source runs to the next `>>>`/`##` line. Case ids are `group/name`. A case
//! whose first source line is `%% unsupported` must give `E-UNSUPPORTED` on
//! our side (typst is not consulted). `%% ours-error` means both sides are
//! expected to produce an error. When both sides fail, the case agrees.
//!
//! Intentional differences live in `tests/markup_parity/allowed-diffs.toml`
//! as `[[diff]] case = "group/name", reason = "..."`. An allowed diff that
//! stops differing fails the test, as does an unknown case id.
//!
//! Debugging: `HELIA_PARITY_DUMP=1` prints every case with both normal forms
//! (`HELIA_PARITY_DUMP=raw` also prints both HTML strings);
//! `HELIA_PARITY_ONLY=substr` restricts the run to matching case ids.
//! `cargo test -p helia-elab --test markup_parity -- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use helia_core::{EntryId, Pass, Target, codes};
use helia_render::{RenderOpts, render_page};
use helia_testing::{StubHost, StubRenderCtx};
use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Feature, Library, LibraryExt, World};
use typst_html::HtmlDocument;

const CORPUS: &str = include_str!("markup_parity/corpus.txt");
const ALLOWED: &str = include_str!("markup_parity/allowed-diffs.toml");

// ------------------------------------------------------------------ typst side

struct HtmlWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: FileId,
    source: Source,
}

impl HtmlWorld {
    fn new(fonts: &[Font], book: &FontBook, src: &str) -> Self {
        let path = VirtualPath::new("main.typ").expect("valid virtual path");
        let main = RootedPath::new(VirtualRoot::Project, path).intern();
        let features = [Feature::Html].into_iter().collect();
        HtmlWorld {
            library: LazyHash::new(Library::builder().with_features(features).build()),
            book: LazyHash::new(book.clone()),
            fonts: fonts.to_vec(),
            main,
            source: Source::new(main, src.to_string()),
        }
    }
}

impl World for HtmlWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main { Ok(self.source.clone()) } else { Err(FileError::AccessDenied) }
    }
    fn file(&self, _id: FileId) -> FileResult<Bytes> {
        Err(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        Datetime::from_ymd(2026, 9, 24)
    }
}

fn typst_html(fonts: &[Font], book: &FontBook, src: &str) -> Result<String, String> {
    let world = HtmlWorld::new(fonts, book, src);
    let doc = typst::compile::<HtmlDocument>(&world)
        .output
        .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))?;
    typst_html::html(&doc, &typst_html::HtmlOptions::default())
        .map_err(|errs| errs.iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; "))
}

// ------------------------------------------------------------------- our side

struct Ours {
    html: String,
    errors: Vec<String>,
}

fn our_html(src: &str) -> Ours {
    let host = StubHost::new();
    let id = EntryId::new("parity");
    let m = helia_elab::elaborate(&host, &id, src, Pass::Render { target: Target::Html });
    let errors: Vec<String> = m
        .diagnostics
        .iter()
        .filter(|d| d.severity == helia_core::Severity::Error)
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    let page = m.page.clone().unwrap_or_else(|| m.body.clone());
    let ctx = StubRenderCtx::default();
    let opts = RenderOpts { collapsible: false, ..RenderOpts::default() };
    let r = render_page(&page, &id, &ctx, &opts);
    Ours { html: r.body_html, errors }
}

// --------------------------------------------------------------- normalization

#[derive(Clone, Debug, PartialEq)]
enum N {
    El(String, Vec<(String, String)>, Vec<N>),
    Text(String),
}

fn attr(attrs: &[(String, String)], k: &str) -> Option<String> {
    attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

fn has_class(attrs: &[(String, String)], c: &str) -> bool {
    attr(attrs, "class").is_some_and(|v| v.split_whitespace().any(|x| x == c))
}

fn style_has(attrs: &[(String, String)], needle: &str) -> bool {
    attr(attrs, "style").is_some_and(|v| v.replace(' ', "").contains(needle))
}

const KEEP: &[&str] = &[
    "p",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "em",
    "strong",
    "code",
    "pre",
    "a",
    "blockquote",
    "figure",
    "figcaption",
    "table",
    "tr",
    "th",
    "td",
    "br",
    "hr",
    "sub",
    "sup",
];

const BLOCK: &[&str] = &[
    "root",
    "p",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "h7",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "pre",
    "blockquote",
    "figure",
    "figcaption",
    "table",
    "tr",
    "th",
    "td",
    "hr",
    "math-block",
    "footnotes",
    "fn",
];

fn is_block(n: &N) -> bool {
    matches!(n, N::El(t, _, _) if BLOCK.contains(&t.as_str()))
}

enum Act {
    Keep(String),
    Unwrap,
    Drop,
    /// A leaf placeholder whose children are not compared.
    Leaf(String),
}

fn classify(tag: &str, attrs: &[(String, String)]) -> Act {
    let role = attr(attrs, "role").unwrap_or_default();
    match tag {
        "head" | "script" | "style" | "template" => return Act::Drop,
        _ => {}
    }
    if role == "doc-backlink" || has_class(attrs, "helia-footnote-back") {
        return Act::Drop;
    }
    if tag == "math" {
        return Act::Leaf(
            if attr(attrs, "display").as_deref() == Some("block") { "math-block" } else { "math" }.into(),
        );
    }
    if has_class(attrs, "helia-math") {
        return Act::Leaf(if has_class(attrs, "helia-math-display") { "math-block" } else { "math" }.into());
    }
    if has_class(attrs, "helia-footnote-ref") || role == "doc-noteref" {
        return Act::Leaf("fnref".into());
    }
    if has_class(attrs, "helia-footnotes") || role == "doc-endnotes" {
        return Act::Keep("footnotes".into());
    }
    if has_class(attrs, "helia-footnote") {
        return Act::Keep("fn".into());
    }
    // typst: section[role=doc-endnotes] > ol > li
    if tag == "summary" && has_class(attrs, "helia-code-summary") {
        return Act::Drop;
    }
    if tag == "span" || tag == "s" || tag == "del" || tag == "mark" || tag == "u" {
        let styled = [
            ("helia-smallcaps", "font-variant-caps:small-caps", "smallcaps"),
            ("helia-smallcaps", "font-variant-caps:all-small-caps", "smallcaps"),
            ("helia-underline", "text-decoration:underline", "underline"),
            ("helia-overline", "text-decoration:overline", "overline"),
            ("helia-strike", "text-decoration:line-through", "strike"),
            ("helia-highlight", "background", "highlight"),
            ("helia-sub", "\u{0}", "sub"),
            ("helia-super", "\u{0}", "sup"),
        ];
        for (class, style, canon) in styled {
            if has_class(attrs, class) || style_has(attrs, style) {
                return Act::Keep(canon.into());
            }
        }
        return match tag {
            "s" | "del" => Act::Keep("strike".into()),
            "mark" => Act::Keep("highlight".into()),
            "u" => Act::Keep("underline".into()),
            _ => Act::Unwrap,
        };
    }
    if role == "heading" {
        let lvl = attr(attrs, "aria-level").unwrap_or_else(|| "7".into());
        return Act::Keep(format!("h{lvl}"));
    }
    if tag == "h6"
        && let Some(l) = attr(attrs, "aria-level")
    {
        return Act::Keep(format!("h{l}"));
    }
    if KEEP.contains(&tag) {
        return Act::Keep(tag.into());
    }
    Act::Unwrap
}

fn kept_attrs(canon: &str, attrs: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut push = |k: &str| {
        if let Some(v) = attr(attrs, k) {
            out.push((k.to_string(), v));
        }
    };
    if !matches!(canon, "fn" | "footnotes" | "fnref") {
        push("id");
    }
    match canon {
        "a" => push("href"),
        "ol" => {
            push("start");
            push("reversed");
        }
        "li" => push("value"),
        "td" | "th" => {
            push("colspan");
            push("rowspan");
        }
        _ => {}
    }
    if canon == "code" {
        let lang = attr(attrs, "data-lang").or_else(|| {
            attr(attrs, "class")
                .and_then(|c| c.split_whitespace().find_map(|x| x.strip_prefix("language-").map(str::to_string)))
        });
        if let Some(l) = lang.filter(|l| !l.is_empty()) {
            out.push(("lang".into(), l));
        }
    }
    if canon == "ol" && attr(attrs, "reversed").is_some() {
        out.retain(|(k, _)| k != "reversed");
        out.push(("reversed".into(), String::new()));
    }
    out
}

fn conv(h: &Handle, in_pre: bool, out: &mut Vec<N>) {
    match &h.data {
        NodeData::Document => {
            for c in h.children.borrow().iter() {
                conv(c, in_pre, out);
            }
        }
        NodeData::Text { contents } => out.push(N::Text(contents.borrow().to_string())),
        NodeData::Element { name, attrs, .. } => {
            let tag = name.local.to_string();
            let attrs: Vec<(String, String)> =
                attrs.borrow().iter().map(|a| (a.name.local.to_string(), a.value.to_string())).collect();
            match classify(&tag, &attrs) {
                Act::Drop => {}
                Act::Leaf(t) => out.push(N::El(t, vec![], vec![])),
                Act::Unwrap => {
                    for c in h.children.borrow().iter() {
                        conv(c, in_pre, out);
                    }
                }
                Act::Keep(t) => {
                    if in_pre && t == "br" {
                        out.push(N::Text("\n".into()));
                        return;
                    }
                    let pre = in_pre || t == "pre";
                    let mut kids = Vec::new();
                    for c in h.children.borrow().iter() {
                        if t == "code" {
                            // Highlighting markup differs by design: compare
                            // the code's text and line breaks only.
                            code_text(c, pre, &mut kids);
                        } else {
                            conv(c, pre, &mut kids);
                        }
                    }
                    let a = kept_attrs(&t, &attrs);
                    out.push(N::El(t, a, kids));
                }
            }
        }
        _ => {}
    }
}

fn code_text(h: &Handle, in_pre: bool, out: &mut Vec<N>) {
    match &h.data {
        NodeData::Text { contents } => out.push(N::Text(contents.borrow().to_string())),
        NodeData::Element { name, .. } if &*name.local == "br" => {
            out.push(if in_pre { N::Text("\n".into()) } else { N::El("br".into(), vec![], vec![]) })
        }
        NodeData::Element { .. } => {
            for c in h.children.borrow().iter() {
                code_text(c, in_pre, out);
            }
        }
        _ => {}
    }
}

/// Merge adjacent text, collapse ASCII whitespace outside `pre`, and trim
/// whitespace at block boundaries.
fn tidy(tag: &str, kids: Vec<N>, in_pre: bool) -> Vec<N> {
    let mut merged: Vec<N> = Vec::new();
    for k in kids {
        let k = match k {
            N::El(t, a, c) => {
                let pre = in_pre || t == "pre";
                let c = tidy(&t, c, pre);
                N::El(t, a, c)
            }
            N::Text(s) => {
                if in_pre {
                    N::Text(s)
                } else {
                    let mut o = String::new();
                    let mut ws = false;
                    for ch in s.chars() {
                        if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                            ws = true;
                        } else {
                            if ws {
                                o.push(' ');
                            }
                            ws = false;
                            o.push(ch);
                        }
                    }
                    if ws {
                        o.push(' ');
                    }
                    N::Text(o)
                }
            }
        };
        match (merged.last_mut(), k) {
            (Some(N::Text(a)), N::Text(b)) => {
                if !in_pre && a.ends_with(' ') && b.starts_with(' ') {
                    a.push_str(&b[1..]);
                } else {
                    a.push_str(&b);
                }
            }
            (_, k) => merged.push(k),
        }
    }
    if in_pre {
        // Raw blocks: drop the trailing newline(s) of the last line.
        if let Some(N::Text(s)) = merged.last_mut() {
            while s.ends_with('\n') {
                s.pop();
            }
        }
        return merged.into_iter().filter(|n| !matches!(n, N::Text(s) if s.is_empty())).collect();
    }
    let parent_block = BLOCK.contains(&tag) || tag == "fnwrap";
    let n = merged.len();
    let blockish = |n: Option<&N>| n.is_some_and(|n| is_block(n) || matches!(n, N::El(t, _, _) if t == "br"));
    let mut out = Vec::new();
    for i in 0..n {
        let prev_block = if i == 0 { parent_block } else { blockish(merged.get(i - 1)) };
        let next_block = if i + 1 == n { parent_block } else { blockish(merged.get(i + 1)) };
        match &merged[i] {
            N::Text(s) => {
                let mut s = s.as_str();
                if prev_block {
                    s = s.trim_start_matches(' ');
                }
                if next_block {
                    s = s.trim_end_matches(' ');
                }
                if !s.is_empty() {
                    out.push(N::Text(s.to_string()));
                }
            }
            other => out.push(other.clone()),
        }
    }
    out
}

fn parse(html: &str) -> RcDom {
    parse_document(RcDom::default(), ParseOpts::default()).from_utf8().read_from(&mut html.as_bytes()).unwrap()
}

fn normalize(html: &str, fragment: bool) -> String {
    let doc = if fragment { format!("<!DOCTYPE html><html><body>{html}</body></html>") } else { html.to_string() };
    let dom = parse(&doc);
    let mut out = Vec::new();
    conv(&dom.document, false, &mut out);
    // Typst footnote entries: `fn` holds `li` holding the entry.
    let out = tidy("root", out, false);
    let out = canon_lists(fix_footnotes(out));
    // Ids matter only as link targets: typst emits an id only for a label
    // that something links to, we emit every label. Keep referenced ids.
    let mut hrefs = BTreeSet::new();
    collect_hrefs(&out, &mut hrefs);
    let out = keep_ids(out, &hrefs);
    let mut s = String::new();
    for n in &out {
        print(n, &mut s);
        s.push('\n');
    }
    s.trim_end().to_string()
}

/// Typst's endnotes are `footnotes > ol > li`; ours `footnotes > fn`. Map
/// typst's `ol > li` inside `footnotes` to `fn`.
fn fix_footnotes(v: Vec<N>) -> Vec<N> {
    v.into_iter()
        .flat_map(|n| match n {
            N::El(t, a, c) if t == "footnotes" => {
                let mut kids = Vec::new();
                for k in c {
                    match k {
                        N::El(ol, _, items) if ol == "ol" => {
                            for it in items {
                                match it {
                                    N::El(li, _, c) if li == "li" => kids.push(N::El("fn".into(), vec![], c)),
                                    other => kids.push(other),
                                }
                            }
                        }
                        other => kids.push(other),
                    }
                }
                vec![N::El(t, a, kids)]
            }
            N::El(t, a, c) => vec![N::El(t, a, fix_footnotes(c))],
            other => vec![other],
        })
        .collect()
}

/// `<ol start=3><li value=3>` and `<ol><li value=3>` number the same way:
/// drop a `start` that the first item's explicit `value` makes redundant.
fn canon_lists(v: Vec<N>) -> Vec<N> {
    v.into_iter()
        .map(|n| match n {
            N::El(t, mut a, c) => {
                let c = canon_lists(c);
                if t == "ol"
                    && let Some(start) = attr(&a, "start")
                    && matches!(c.first(), Some(N::El(li, la, _)) if li == "li" && attr(la, "value").as_ref() == Some(&start))
                {
                    a.retain(|(k, _)| k != "start");
                }
                N::El(t, a, c)
            }
            other => other,
        })
        .collect()
}

fn print(n: &N, s: &mut String) {
    match n {
        N::Text(t) => {
            s.push_str(&format!("{t:?}"));
        }
        N::El(t, a, c) => {
            s.push('(');
            s.push_str(t);
            for (k, v) in a {
                if v.is_empty() {
                    s.push_str(&format!(" @{k}"));
                } else {
                    s.push_str(&format!(" @{k}={v:?}"));
                }
            }
            for k in c {
                s.push(' ');
                print(k, s);
            }
            s.push(')');
        }
    }
}

// ----------------------------------------------------------------------- corpus

struct Case {
    id: String,
    group: String,
    src: String,
    unsupported: bool,
}

fn corpus() -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    let mut group = String::from("misc");
    let mut cur: Option<(String, Vec<&str>)> = None;
    let flush = |cur: &mut Option<(String, Vec<&str>)>, cases: &mut Vec<Case>, group: &str| {
        if let Some((name, lines)) = cur.take() {
            let mut lines = lines;
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            let unsupported = lines.first().is_some_and(|l| l.trim() == "%% unsupported");
            if unsupported {
                lines.remove(0);
            }
            cases.push(Case {
                id: format!("{group}/{name}"),
                group: group.to_string(),
                src: lines.join("\n") + "\n",
                unsupported,
            });
        }
    };
    for line in CORPUS.lines() {
        if let Some(g) = line.strip_prefix("## ") {
            flush(&mut cur, &mut cases, &group);
            group = g.trim().to_string();
        } else if let Some(n) = line.strip_prefix(">>> ") {
            flush(&mut cur, &mut cases, &group);
            cur = Some((n.trim().to_string(), Vec::new()));
        } else if let Some((_, lines)) = cur.as_mut() {
            lines.push(line);
        }
    }
    flush(&mut cur, &mut cases, &group);
    cases
}

#[derive(serde::Deserialize)]
struct AllowedFile {
    #[serde(default)]
    diff: Vec<AllowedDiff>,
}

#[derive(serde::Deserialize)]
struct AllowedDiff {
    case: String,
    reason: String,
}

fn allowed() -> BTreeMap<String, String> {
    let f: AllowedFile = toml::from_str(ALLOWED).expect("allowed-diffs.toml parses");
    let mut m = BTreeMap::new();
    for d in f.diff {
        assert!(!d.reason.trim().is_empty(), "allowed diff without a reason: {}", d.case);
        assert!(m.insert(d.case.clone(), d.reason).is_none(), "duplicate allowed diff: {}", d.case);
    }
    m
}

fn fonts() -> (Vec<Font>, FontBook) {
    let fonts: Vec<Font> = typst_assets::fonts().flat_map(|b| Font::iter(Bytes::new(b))).collect();
    let book = FontBook::from_fonts(&fonts);
    (fonts, book)
}

#[derive(Default)]
struct Tally {
    cases: usize,
    matching: usize,
    allowed: usize,
    failing: usize,
}

fn big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn markup_matches_typst_html() {
    big_stack(run_corpus);
}

fn run_corpus() {
    let (fonts, book) = fonts();
    let allowed = allowed();
    let cases = corpus();
    let dump = std::env::var("HELIA_PARITY_DUMP").ok();
    let only = std::env::var("HELIA_PARITY_ONLY").ok();
    let ids: BTreeSet<String> = cases.iter().map(|c| c.id.clone()).collect();
    assert_eq!(ids.len(), cases.len(), "duplicate case ids in corpus.txt");
    let unknown: Vec<_> = allowed.keys().filter(|k| !ids.contains(*k)).collect();
    assert!(unknown.is_empty(), "allowed-diffs.toml names unknown cases: {unknown:?}");

    let mut tally: BTreeMap<String, Tally> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut stale = Vec::new();
    for c in &cases {
        if only.as_deref().is_some_and(|o| !c.id.contains(o)) {
            continue;
        }
        let t = tally.entry(c.group.clone()).or_default();
        t.cases += 1;
        let ours = catch_unwind(AssertUnwindSafe(|| our_html(&c.src)));
        let Ok(ours) = ours else {
            failures.push(format!("{}: PANIC in our pipeline", c.id));
            t.failing += 1;
            continue;
        };
        if c.unsupported {
            let ok = ours.errors.iter().any(|e| e.starts_with(codes::E_UNSUPPORTED));
            if dump.is_some() {
                eprintln!("{} {} (expect E-UNSUPPORTED): {:?}", if ok { "  " } else { "!!" }, c.id, ours.errors);
            }
            if ok {
                t.matching += 1;
            } else {
                t.failing += 1;
                failures.push(format!("{}: expected E-UNSUPPORTED, got {:?}", c.id, ours.errors));
            }
            continue;
        }
        let theirs = catch_unwind(AssertUnwindSafe(|| typst_html(&fonts, &book, &c.src)))
            .unwrap_or_else(|_| Err("PANIC in typst".into()));
        let (a, b, ok) = match (&theirs, ours.errors.is_empty()) {
            (Err(e), false) => (format!("ERROR({e})"), format!("ERROR({})", ours.errors.join("; ")), true),
            (Err(e), true) => (format!("ERROR({e})"), normalize(&ours.html, true), false),
            (Ok(h), false) => (normalize(h, false), format!("ERROR({})", ours.errors.join("; ")), false),
            (Ok(h), true) => {
                let a = normalize(h, false);
                let b = normalize(&ours.html, true);
                let ok = a == b;
                (a, b, ok)
            }
        };
        if let Some(d) = &dump {
            eprintln!(
                "{} {}\n  typst: {}\n  ours:  {}",
                if ok { "  " } else { "!!" },
                c.id,
                a.replace('\n', "\n         "),
                b.replace('\n', "\n         ")
            );
            if d == "raw" {
                eprintln!("  typst html: {:?}\n  ours html:  {:?}", theirs, ours.html);
            }
        }
        match (ok, allowed.contains_key(&c.id)) {
            (true, false) => t.matching += 1,
            (false, true) => t.allowed += 1,
            (false, false) => {
                t.failing += 1;
                failures.push(format!("{}\n  src:   {:?}\n  typst: {}\n  ours:  {}", c.id, c.src, a, b));
            }
            (true, true) => {
                t.failing += 1;
                stale.push(c.id.clone());
            }
        }
    }

    eprintln!("\nmarkup parity against typst HTML export:");
    eprintln!("{:<14} {:>5} {:>8} {:>8} {:>8}", "group", "cases", "match", "allowed", "failing");
    let mut tot = Tally::default();
    for (g, t) in &tally {
        eprintln!("{g:<14} {:>5} {:>8} {:>8} {:>8}", t.cases, t.matching, t.allowed, t.failing);
        tot.cases += t.cases;
        tot.matching += t.matching;
        tot.allowed += t.allowed;
        tot.failing += t.failing;
    }
    eprintln!("{:<14} {:>5} {:>8} {:>8} {:>8}", "total", tot.cases, tot.matching, tot.allowed, tot.failing);

    let mut msg = String::new();
    if !failures.is_empty() {
        msg.push_str(&format!("{} case(s) differ from typst:\n\n{}\n\n", failures.len(), failures.join("\n\n")));
    }
    if !stale.is_empty() {
        msg.push_str(&format!("allowed diffs that no longer differ (remove them): {stale:?}\n"));
    }
    assert!(msg.is_empty(), "{msg}");
}

/// The normalizer itself: furniture is ignored, structure is not.
#[test]
fn normalizer_ignores_furniture() {
    let ours = r#"<section class="helia-heading-section"><details open><summary class="helia-heading-summary"><h2 class="helia-heading" id="x">A</h2></summary><div class="helia-heading-body"><p>Hi <em>there</em></p></div></details></section>"#;
    let theirs = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body><h2 id=\"x\">A</h2>\n<p>Hi <em>there</em></p></body></html>";
    assert_eq!(normalize(ours, true), normalize(theirs, false));
    assert_ne!(normalize("<p>a</p><p>b</p>", true), normalize("<p>a b</p>", true));
    assert_eq!(
        normalize("<pre><code class=\"language-rs\">a\nb\n</code></pre>", true),
        "(pre (code @lang=\"rs\" \"a\\nb\"))"
    );
}

fn collect_hrefs(v: &[N], out: &mut BTreeSet<String>) {
    for n in v {
        if let N::El(_, a, c) = n {
            if let Some(h) = attr(a, "href").and_then(|h| h.strip_prefix('#').map(str::to_string)) {
                out.insert(h);
            }
            collect_hrefs(c, out);
        }
    }
}

fn keep_ids(v: Vec<N>, hrefs: &BTreeSet<String>) -> Vec<N> {
    v.into_iter()
        .map(|n| match n {
            N::El(t, mut a, c) => {
                a.retain(|(k, v)| k != "id" || hrefs.contains(v));
                N::El(t, a, keep_ids(c, hrefs))
            }
            other => other,
        })
        .collect()
}

/// A typst package import in an entry is an explicit
/// elaboration-time error whose notes explain the typst-island route.
#[test]
fn package_import_rejection_explains_typst_islands() {
    let src = "#import \"@preview/cetz:0.4.2\": canvas, draw\nText.\n";
    let host = StubHost::new();
    let m = helia_elab::elaborate(&host, &EntryId::new("pkg"), src, Pass::Facts);
    let d = m.diagnostics.iter().find(|d| d.code == codes::E_UNSUPPORTED).expect("E-UNSUPPORTED");
    assert!(d.message.contains("@preview/cetz:0.4.2"), "{d:?}");
    let span = d.span.as_ref().expect("span");
    assert_eq!(&src[span.range.clone()], "\"@preview/cetz:0.4.2\"");
    let notes = d.notes.join("\n");
    assert!(notes.contains("#import \"@base/typst\": typst"), "{notes}");
    assert!(notes.contains("#import \"@preview/cetz:0.4.2\": canvas, draw"), "{notes}");
    assert!(notes.contains("helia typst fetch"), "{notes}");
    // The rest of the entry still elaborates.
    assert!(m.body.plain_text().contains("Text."));
}
