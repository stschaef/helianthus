//! Parity of a *built* helia forest against Forester's build output.
//!
//! ```sh
//! cargo run --release --example output_parity -- FORESTER_OUT HELIA_ROOT HELIA_OUTPUT
//! # e.g. fixtures/forest-real/_forester fixtures/forest-real fixtures/forest-real/output/private
//! ```
//!
//! Compares, for the trees present in both builds:
//! - link / transclude / tag facts: `HELIA_OUTPUT/facts.json` (helia-elab's real
//!   facts) against `parity::facts_from_forester_output`;
//! - backlinks: the Backlinks section of each Forester page against the
//!   `helia-backlinks` group of each helia page;
//! - transclusion parents: Forester's Context section against the reverse
//!   of helia's `transclude` facts.
//!
//! Entries split from anonymous subtrees are folded into their parent, as
//! in the converter's own parity check. Prints every difference.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use camino::{Utf8Path, Utf8PathBuf};
use forester_convert::parity::{self, CONVERTER_TAGS, Facts};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [forester, root, output] = args.as_slice() else {
        eprintln!("usage: output_parity FORESTER_OUT HELIA_ROOT HELIA_OUTPUT");
        std::process::exit(2);
    };
    let (forester, root, output) = (Utf8PathBuf::from(forester), Utf8PathBuf::from(root), Utf8PathBuf::from(output));

    let (ff, fids) = parity::facts_from_forester_output(&forester).expect("forester output");
    let (xf, parents, written) = helia_facts(&root, &output);
    let ids: BTreeSet<String> = fids.intersection(&written).cloned().collect();
    println!(
        "trees: forester {}, helia written {}, compared {} (only forester: {}, only helia: {})",
        fids.len(),
        written.len(),
        ids.len(),
        fids.difference(&written).count(),
        written.difference(&fids).filter(|i| !parents.contains_key(*i)).count()
    );
    for i in fids.difference(&written) {
        println!("  not written by helia: {i}");
    }

    let diff = parity::compare(&xf.restrict(&ids), &ff.restrict(&ids));
    println!(
        "facts: helia {} forester {}; only helia: {} links {} transcludes {} tags; only forester: {} links {} transcludes {} tags",
        xf.restrict(&ids).len(),
        ff.restrict(&ids).len(),
        diff.only_converted.links.len(),
        diff.only_converted.transcludes.len(),
        diff.only_converted.tags.len(),
        diff.only_forester.links.len(),
        diff.only_forester.transcludes.len(),
        diff.only_forester.tags.len()
    );
    for (what, s) in [
        ("only helia link", &diff.only_converted.links),
        ("only helia transclude", &diff.only_converted.transcludes),
        ("only helia tag", &diff.only_converted.tags),
        ("only forester link", &diff.only_forester.links),
        ("only forester transclude", &diff.only_forester.transcludes),
        ("only forester tag", &diff.only_forester.tags),
    ] {
        for (a, b) in s {
            println!("  {what}: {a} -> {b}");
        }
    }

    // Backlinks and contexts, page by page.
    let resolve = |id: &str| -> String {
        let mut id = id.to_string();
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
    let mut bl_same = 0;
    let mut bl_diff = 0;
    let mut ctx_same = 0;
    let mut ctx_diff = 0;
    let mut helia_parents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (a, b) in &xf.transcludes {
        helia_parents.entry(b.clone()).or_default().insert(a.clone());
    }
    for id in &ids {
        let xml = std::fs::read_to_string(forester.join(id).join("index.xml")).unwrap_or_default();
        let fb = section_uris(&xml, "Backlinks");
        let html = std::fs::read_to_string(output.join(format!("{id}.html")))
            .or_else(|_| std::fs::read_to_string(output.join(id).join("index.html")))
            .unwrap_or_default();
        let xb: BTreeSet<String> = html_backlinks(&html).iter().map(|b| resolve(b)).filter(|b| b != id).collect();
        if fb == xb {
            bl_same += 1;
        } else {
            bl_diff += 1;
            println!(
                "  backlinks {id}: only helia {:?}; only forester {:?}",
                xb.difference(&fb).collect::<Vec<_>>(),
                fb.difference(&xb).collect::<Vec<_>>()
            );
        }
        let fc = section_uris(&xml, "Context");
        let xc = helia_parents.get(id).cloned().unwrap_or_default();
        if fc == xc {
            ctx_same += 1;
        } else {
            ctx_diff += 1;
            println!(
                "  context {id}: only helia {:?}; only forester {:?}",
                xc.difference(&fc).collect::<Vec<_>>(),
                fc.difference(&xc).collect::<Vec<_>>()
            );
        }
    }
    println!("backlinks: {bl_same} pages equal, {bl_diff} differ");
    println!("context (transcluded by): {ctx_same} pages equal, {ctx_diff} differ");
}

/// Link/transclude/tag facts of the helia build, folded like the converter's
/// parity check; the anonymous-split parent map; the written entry IDs.
fn helia_facts(root: &Utf8Path, output: &Utf8Path) -> (Facts, HashMap<String, String>, BTreeSet<String>) {
    let text = std::fs::read_to_string(output.join("facts.json")).expect("facts.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("facts.json is JSON");
    let mut raw = Facts::default();
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    let mut written = BTreeSet::new();
    let arg = |f: &serde_json::Value, i: usize| -> String {
        f["args"][i]["v"].as_str().map(str::to_string).unwrap_or_default()
    };
    for f in v["facts"].as_array().into_iter().flatten() {
        match f["relation"].as_str().unwrap_or("") {
            "entry" => {
                written.insert(arg(f, 0));
            }
            "link" => {
                raw.links.insert((arg(f, 0), arg(f, 1)));
            }
            "transclude" => {
                raw.transcludes.insert((arg(f, 0), arg(f, 1)));
            }
            "tag" if !CONVERTER_TAGS.contains(&arg(f, 1).as_str()) => {
                raw.tags.insert((arg(f, 0), arg(f, 1)));
            }
            "path" => {
                paths.insert(arg(f, 0), arg(f, 1));
            }
            _ => {}
        }
    }
    written.retain(|i| !i.starts_with('@'));
    let mut parents = HashMap::new();
    for (id, p) in &paths {
        let src = std::fs::read_to_string(root.join(p)).unwrap_or_default();
        if let Some(parent) = src
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("// Split from an anonymous \\subtree of "))
            .map(|s| s.trim_end_matches('.').trim().to_string())
        {
            parents.insert(id.clone(), parent);
        }
    }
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
    for (a, b) in raw.links {
        all.links.insert((resolve(a), b));
    }
    for (a, b) in raw.transcludes {
        if !parents.contains_key(&b) {
            all.transcludes.insert((resolve(a), b));
        }
    }
    for (a, b) in raw.tags {
        if !parents.contains_key(&a) {
            all.tags.insert((a, b));
        }
    }
    (all, parents, written)
}

/// IDs of the trees listed in a Forester backmatter section (`Backlinks`,
/// `Context`, ...): the `fr:uri`s of the section tree's direct children.
fn section_uris(xml: &str, title: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let marker = format!("<fr:title text=\"{title}\">");
    let Some(at) = xml.find(&marker) else { return out };
    let rest = &xml[at..];
    let Some(mm) = rest.find("<fr:mainmatter") else { return out };
    let rest = &rest[mm..];
    if rest.starts_with("<fr:mainmatter />") || rest.starts_with("<fr:mainmatter/>") {
        return out;
    }
    let mut depth = 0i32;
    let mut i = 0;
    let b = rest.as_bytes();
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let r = &rest[i..];
        if r.starts_with("<![CDATA[") {
            i += r.find("]]>").map(|j| j + 3).unwrap_or(r.len());
            continue;
        }
        let end = r.find('>').unwrap_or(r.len() - 1);
        let tag = &r[..=end];
        if tag.starts_with("</fr:mainmatter") && depth == 0 {
            break;
        }
        if tag.starts_with("<fr:tree") && !tag.ends_with("/>") {
            depth += 1;
        } else if tag.starts_with("</fr:tree") {
            depth -= 1;
        } else if tag == "<fr:uri>" && depth == 1 {
            let body = &r[end + 1..];
            if let Some(close) = body.find("</fr:uri>") {
                let uri = body[..close].trim().trim_end_matches('/');
                out.insert(uri.rsplit('/').next().unwrap_or(uri).to_string());
            }
        }
        i += end + 1;
    }
    out
}

/// Entry IDs linked from the `helia-backlinks` group of a helia page.
fn html_backlinks(html: &str) -> Vec<String> {
    let Some(at) = html.find("class=\"helia-backlinks") else { return vec![] };
    let rest = &html[at..];
    let end = rest.find("</details>").unwrap_or(rest.len());
    let sect = &rest[..end];
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(k) = sect[from..].find("data-entry=\"") {
        let s = from + k + "data-entry=\"".len();
        let e = sect[s..].find('"').map(|e| s + e).unwrap_or(sect.len());
        out.push(sect[s..e].to_string());
        from = e;
    }
    out
}
