//! Fact parity between a converted forest and Forester's own view of the
//! same trees (the acceptance test in `tests/real_forest.rs`).
//!
//! Three extractors produce the same [`Facts`] shape (`link`, `transclude`,
//! `tag`):
//!
//! - [`facts_from_helia`]: a lightweight scan of the typst syntax tree of a
//!   converted entry (`helia.link`, `helia.transclude`, `@ref`, and the
//!   `tags` of `helia.meta`). helia-elab computes the real facts; this scan is
//!   enough for the converter's own acceptance test.
//! - [`facts_from_forester_output`]: Forester's build output (`*/index.xml`
//!   plus `forest.json` for tags).
//! - [`facts_from_trees`]: Forester sources through the converter's
//!   evaluator, when no build output is available.
//!
//! Entries split from *anonymous* `\subtree`s are folded back into their
//! parent before comparing, because Forester has no identity for them.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use camino::Utf8Path;
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::emit::is_local_dest;
use crate::eval::Evaluator;
use crate::ir::{C, Doc};

/// Tags added by the converter itself, ignored when comparing.
pub const CONVERTER_TAGS: &[&str] = &["migrate-math", "migrate-error"];

/// Link, transclude and tag facts, as `(from, to)` / `(entry, tag)` pairs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub links: BTreeSet<(String, String)>,
    pub transcludes: BTreeSet<(String, String)>,
    pub tags: BTreeSet<(String, String)>,
}

impl Facts {
    pub fn extend(&mut self, o: Facts) {
        self.links.extend(o.links);
        self.transcludes.extend(o.transcludes);
        self.tags.extend(o.tags);
    }
    /// Restrict to facts whose subject is in `ids`.
    pub fn restrict(&self, ids: &BTreeSet<String>) -> Facts {
        Facts {
            links: self.links.iter().filter(|(a, _)| ids.contains(a)).cloned().collect(),
            transcludes: self.transcludes.iter().filter(|(a, _)| ids.contains(a)).cloned().collect(),
            tags: self.tags.iter().filter(|(a, _)| ids.contains(a)).cloned().collect(),
        }
    }
    pub fn len(&self) -> usize {
        self.links.len() + self.transcludes.len() + self.tags.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Facts of one converted entry, plus the parent named by an "anonymous
/// subtree" header comment if the entry was split from one.
pub fn facts_from_helia(id: &str, src: &str) -> (Facts, Option<String>) {
    let mut f = Facts::default();
    let root = typst_syntax::parse(src);
    walk(&root, id, &mut f);
    let parent = src
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("// Split from an anonymous \\subtree of "))
        .map(|s| s.trim_end_matches('.').trim().to_string());
    (f, parent)
}

fn str_value(n: &SyntaxNode) -> Option<String> {
    if n.kind() == SyntaxKind::Str {
        let t = n.leaf_text();
        let inner = &t[1..t.len().saturating_sub(1)];
        Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
    } else {
        None
    }
}

fn callee_name(n: &SyntaxNode) -> Option<String> {
    match n.kind() {
        SyntaxKind::Ident | SyntaxKind::MathIdent => Some(n.leaf_text().to_string()),
        SyntaxKind::FieldAccess => {
            let parts: Vec<String> = n.children().filter_map(callee_name).collect();
            if parts.len() == 2 { Some(parts.join(".")) } else { None }
        }
        _ => None,
    }
}

fn walk(n: &SyntaxNode, id: &str, f: &mut Facts) {
    match n.kind() {
        SyntaxKind::Ref => {
            if let Some(m) = n.children().find(|c| c.kind() == SyntaxKind::RefMarker) {
                f.links.insert((id.to_string(), m.leaf_text().trim_start_matches('@').to_string()));
            }
        }
        SyntaxKind::FuncCall => {
            let mut ch = n.children();
            let callee = ch.next().and_then(callee_name);
            let args = n.children().find(|c| c.kind() == SyntaxKind::Args);
            if let (Some(callee), Some(args)) = (callee, args) {
                let first_str = args.children().find_map(str_value);
                // Old conversions wrote the deprecated `forest.*`.
                match helia_core::naming::namespace_member(&callee).unwrap_or("") {
                    "link" => {
                        if let Some(to) = first_str {
                            f.links.insert((id.to_string(), to.split(':').next().unwrap_or(&to).to_string()));
                        }
                    }
                    "transclude" => {
                        if let Some(to) = first_str {
                            f.transcludes.insert((id.to_string(), to));
                        }
                    }
                    "meta" => {
                        for named in args.children().filter(|c| c.kind() == SyntaxKind::Named) {
                            let key = named
                                .children()
                                .find(|c| c.kind() == SyntaxKind::Ident)
                                .map(|k| k.leaf_text().to_string());
                            if key.as_deref() == Some("tags")
                                && let Some(arr) = named.children().find(|c| c.kind() == SyntaxKind::Array)
                            {
                                for s in arr.children().filter_map(str_value) {
                                    if !CONVERTER_TAGS.contains(&s.as_str()) {
                                        f.tags.insert((id.to_string(), s));
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    for c in n.children() {
        walk(c, id, f);
    }
}

/// Facts of a converted project directory (`entries/**.hel`), with entries
/// split from anonymous subtrees folded into their parents.
pub fn facts_from_helia_project(entries: &Utf8Path) -> std::io::Result<(Facts, BTreeSet<String>)> {
    let mut per: Vec<(String, Facts, Option<String>)> = Vec::new();
    let mut stack = vec![entries.to_path_buf()];
    while let Some(d) = stack.pop() {
        for ent in std::fs::read_dir(&d)? {
            let p = ent?.path();
            if p.is_dir() {
                if let Ok(u) = camino::Utf8PathBuf::from_path_buf(p) {
                    stack.push(u);
                }
            } else if p.extension().is_some_and(|e| e.to_str().is_some_and(helia_core::naming::is_entry_ext)) {
                let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
                let src = std::fs::read_to_string(&p)?;
                let (f, parent) = facts_from_helia(&id, &src);
                per.push((id, f, parent));
            }
        }
    }
    let parents: HashMap<String, String> =
        per.iter().filter_map(|(id, _, p)| p.clone().map(|p| (id.clone(), p))).collect();
    let resolve = |mut id: String| -> String {
        let mut guard = 0;
        while let Some(p) = parents.get(&id) {
            id = p.clone();
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        id
    };
    let mut all = Facts::default();
    let mut roots = BTreeSet::new();
    for (id, f, parent) in per {
        if parent.is_none() {
            roots.insert(id.clone());
        }
        for (a, b) in f.links {
            all.links.insert((resolve(a), b));
        }
        for (a, b) in f.transcludes {
            if parents.contains_key(&b) {
                continue; // transclusion of an anonymous split: not a Forester fact
            }
            all.transcludes.insert((resolve(a), b));
        }
        for (a, b) in f.tags {
            if parents.contains_key(&a) {
                continue; // tags of anonymous subtrees are not tree tags in Forester
            }
            all.tags.insert((a, b));
        }
    }
    Ok((all, roots))
}

// ------------------------------------------------------------------ XML

struct TreeCtx {
    uri: Option<String>,
    query_result: bool,
    section: u8, // 0 none, 1 front, 2 main, 3 back
    depth: usize,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pat = format!(" {name}=\"");
    let i = tag.find(&pat)? + pat.len();
    let j = tag[i..].find('"')?;
    Some(&tag[i..i + j])
}

fn uri_to_id(uri: &str) -> String {
    uri.trim_end_matches('/').rsplit('/').next().unwrap_or(uri).to_string()
}

/// Facts of one Forester `index.xml` for the tree `root`.
pub fn facts_from_forester_xml(root: &str, xml: &str) -> Facts {
    let mut f = Facts::default();
    let mut trees: Vec<TreeCtx> = Vec::new();
    let mut elems: Vec<String> = Vec::new();
    let mut i = 0;
    let b = xml.as_bytes();
    let mut text_start: Option<usize> = None;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &xml[i..];
        if rest.starts_with("<![CDATA[") {
            i += rest.find("]]>").map(|j| j + 3).unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("<!--") {
            i += rest.find("-->").map(|j| j + 3).unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            i += rest.find('>').map(|j| j + 1).unwrap_or(rest.len());
            continue;
        }
        let end = rest.find('>').unwrap_or(rest.len() - 1);
        let tag = &rest[..=end];
        let text_before = text_start.map(|s| &xml[s..i]);
        i += end + 1;
        text_start = Some(i);
        if let Some(name) = tag.strip_prefix("</") {
            let name = name.trim_end_matches('>').trim().to_string();
            if name == "fr:uri"
                && let Some(t) = text_before
            {
                // The URI of the innermost tree, if we are in its frontmatter.
                let n = trees.len();
                if n > 0 && trees[n - 1].section == 1 && trees[n - 1].uri.is_none() {
                    let id = uri_to_id(t.trim());
                    trees[n - 1].uri = Some(id.clone());
                    if n > 1 && !trees[n - 1].query_result && owner_is_root(&trees[..n - 1]) {
                        f.transcludes.insert((root.to_string(), id));
                    }
                }
            }
            elems.pop();
            if let Some(t) = trees.last()
                && t.depth == elems.len()
                && name == "fr:tree"
            {
                trees.pop();
            }
            continue;
        }
        let self_closing = tag.ends_with("/>");
        let name: String = tag[1..].chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
        match name.as_str() {
            "fr:tree" => {
                let q = attr(tag, "show-metadata") == Some("true")
                    && attr(tag, "expanded") == Some("false")
                    && attr(tag, "toc") == Some("false")
                    && attr(tag, "numbered") == Some("false");
                trees.push(TreeCtx { uri: None, query_result: q, section: 0, depth: elems.len() });
            }
            "fr:frontmatter" | "fr:mainmatter" | "fr:backmatter" => {
                if let Some(t) = trees.last_mut()
                    && elems.len() == t.depth + 1
                {
                    t.section = match name.as_str() {
                        "fr:frontmatter" => 1,
                        "fr:mainmatter" => 2,
                        _ => 3,
                    };
                }
            }
            "fr:link" => {
                // Links in the root's mainmatter, or in a `\meta` value of
                // the root's frontmatter (author links are not facts).
                let in_main = trees.last().is_some_and(|t| t.section == 2)
                    && trees.iter().all(|t| t.section == 2)
                    && owner_is_root(&trees);
                let in_meta = trees.len() == 1 && trees[0].section == 1 && elems.iter().any(|e| e == "fr:meta");
                if attr(tag, "type") == Some("local")
                    && let Some(uri) = attr(tag, "uri")
                    && (in_main || in_meta)
                {
                    f.links.insert((root.to_string(), uri_to_id(uri)));
                }
            }
            _ => {}
        }
        if !self_closing {
            elems.push(name);
        }
    }
    f
}

/// Is the nearest addressed tree on the stack the file's root tree?
fn owner_is_root(trees: &[TreeCtx]) -> bool {
    for (k, t) in trees.iter().enumerate().rev() {
        if k == 0 {
            return true;
        }
        if t.uri.is_some() {
            return false;
        }
    }
    true
}

/// Facts from a Forester output directory: `<id>/index.xml` for links and
/// transclusions, `forest.json` for tags. Returns the facts and the set of
/// tree IDs that have an `index.xml`.
pub fn facts_from_forester_output(dir: &Utf8Path) -> std::io::Result<(Facts, BTreeSet<String>)> {
    let mut f = Facts::default();
    let mut ids = BTreeSet::new();
    for ent in std::fs::read_dir(dir)? {
        let p = ent?.path();
        let xml = p.join("index.xml");
        if p.is_dir() && xml.exists() {
            let id = p.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            let text = std::fs::read_to_string(&xml)?;
            f.extend(facts_from_forester_xml(&id, &text));
            ids.insert(id);
        } else if p.extension().is_some_and(|e| e == "xml") {
            // Flattened layout: <id>.xml
            let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            let text = std::fs::read_to_string(&p)?;
            f.extend(facts_from_forester_xml(&id, &text));
            ids.insert(id);
        }
    }
    let json = dir.join("forest.json");
    if json.exists() {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(json)?)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        for t in v.as_array().into_iter().flatten() {
            let Some(uri) = t.get("uri").and_then(|u| u.as_str()) else { continue };
            let id = uri_to_id(uri);
            for tag in t.get("tags").and_then(|x| x.as_array()).into_iter().flatten() {
                if let Some(s) = tag.as_str() {
                    f.tags.insert((id.clone(), s.to_string()));
                }
            }
        }
    }
    Ok((f, ids))
}

/// Facts from Forester sources through the converter's evaluator (used when
/// Forester's build output is not available).
pub fn facts_from_trees(sources: &HashMap<String, String>) -> Facts {
    let mut ev = Evaluator::new(Rc::new(sources.clone()));
    let mut f = Facts::default();
    let mut ids: Vec<&String> = sources.keys().collect();
    ids.sort();
    for id in ids {
        let Ok(nodes) = crate::syntax::parse(&sources[id]) else { continue };
        let e = ev.eval_tree(id, &nodes);
        doc_facts(id, &e.doc, &mut f, true);
    }
    f
}

fn doc_facts(owner: &str, doc: &Doc, f: &mut Facts, root: bool) {
    if root || doc.id.is_some() {
        for t in &doc.tags {
            f.tags.insert((owner.to_string(), t.clone()));
        }
    }
    for (_, v) in &doc.metas {
        content_facts(owner, v, f);
    }
    content_facts(owner, &doc.body, f);
}

fn content_facts(owner: &str, cs: &[C], f: &mut Facts) {
    for c in cs {
        match c {
            C::Link { dest, title } => {
                if is_local_dest(dest) {
                    f.links.insert((owner.to_string(), dest.clone()));
                }
                if let Some(t) = title {
                    content_facts(owner, t, f);
                }
            }
            C::Ref(id) => {
                f.links.insert((owner.to_string(), id.clone()));
            }
            C::Transclude { id, .. } => {
                f.transcludes.insert((owner.to_string(), id.clone()));
            }
            C::Subtree { doc, .. } => match &doc.id {
                Some(id) => {
                    f.transcludes.insert((owner.to_string(), id.clone()));
                    doc_facts(id, doc, f, false);
                }
                None => doc_facts(owner, doc, f, false),
            },
            C::Prim(_, b) | C::Xml { body: b, .. } => content_facts(owner, b, f),
            _ => {}
        }
    }
}

/// Differences between two fact sets.
#[derive(Clone, Debug, Default)]
pub struct FactDiff {
    pub only_converted: Facts,
    pub only_forester: Facts,
}

impl FactDiff {
    pub fn is_empty(&self) -> bool {
        self.only_converted.is_empty() && self.only_forester.is_empty()
    }
}

/// Compare converted facts against Forester's.
pub fn compare(converted: &Facts, forester: &Facts) -> FactDiff {
    FactDiff {
        only_converted: Facts {
            links: converted.links.difference(&forester.links).cloned().collect(),
            transcludes: converted.transcludes.difference(&forester.transcludes).cloned().collect(),
            tags: converted.tags.difference(&forester.tags).cloned().collect(),
        },
        only_forester: Facts {
            links: forester.links.difference(&converted.links).cloned().collect(),
            transcludes: forester.transcludes.difference(&converted.transcludes).cloned().collect(),
            tags: forester.tags.difference(&converted.tags).cloned().collect(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helia_scan() {
        let src = "#helia.meta(title: [T], tags: (\"a\", \"migrate-math\"))\n\nSee #helia.link(\"x\")[y] and @z.\n\n#helia.transclude(\"w\", expanded: false)\n";
        let (f, parent) = facts_from_helia("e", src);
        assert!(parent.is_none());
        assert!(f.links.contains(&("e".into(), "x".into())));
        assert!(f.links.contains(&("e".into(), "z".into())));
        assert!(f.transcludes.contains(&("e".into(), "w".into())));
        assert_eq!(f.tags.len(), 1);
    }

    #[test]
    fn xml_scan() {
        let xml = r#"<fr:tree root="false"><fr:frontmatter><fr:authors><fr:author><fr:link type="local" uri="https://x.net/me/">me</fr:link></fr:author></fr:authors><fr:uri>https://x.net/r/</fr:uri></fr:frontmatter><fr:mainmatter><html:p><fr:link type="local" uri="https://x.net/a/">a</fr:link></html:p><fr:tree expanded="true"><fr:frontmatter><fr:uri>https://x.net/c/</fr:uri></fr:frontmatter><fr:mainmatter><fr:link type="local" uri="https://x.net/inner/">i</fr:link></fr:mainmatter></fr:tree><fr:tree show-metadata="true" expanded="false" toc="false" numbered="false"><fr:frontmatter><fr:uri>https://x.net/q/</fr:uri></fr:frontmatter><fr:mainmatter></fr:mainmatter></fr:tree><fr:tree><fr:frontmatter></fr:frontmatter><fr:mainmatter><fr:link type="local" uri="https://x.net/anon/">z</fr:link></fr:mainmatter></fr:tree></fr:mainmatter><fr:backmatter><fr:link type="local" uri="https://x.net/back/">b</fr:link></fr:backmatter></fr:tree>"#;
        let f = facts_from_forester_xml("r", xml);
        let links: Vec<_> = f.links.iter().map(|(_, b)| b.as_str()).collect();
        assert_eq!(links, vec!["a", "anon"]);
        let tr: Vec<_> = f.transcludes.iter().map(|(_, b)| b.as_str()).collect();
        assert_eq!(tr, vec!["c"]);
    }
}
