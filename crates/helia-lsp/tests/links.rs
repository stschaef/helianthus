//! Typed links in the editor on a temp copy of `fixtures/links`:
//! completion of registered schemes in `link("` and `helia.link("`, hover
//! (link type, resolved URL), definition (the link type's declaration), no
//! dangling-link diagnostic for `helia.link("nlab:..")`, and the compiler's
//! unknown-scheme warning with its span.

use crate::common;

use common::*;
use serde_json::{Value, json};

fn tdp(u: &lsp_types::Url, pos: Value) -> Value {
    json!({ "textDocument": { "uri": u }, "position": pos })
}

fn labels(items: &Value) -> Vec<String> {
    let arr = items.get("items").unwrap_or(items);
    arr.as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap().to_string()).collect()
}

#[test]
fn completion_hover_definition_and_diagnostics() {
    helia_testing::pin_time();
    let (_tmp, root) = helia_testing::temp_fixture("links");
    let mut c = Client::start(&root);
    let p1 = root.join("entries/lk-0001.hel");
    let text = std::fs::read_to_string(&p1).unwrap();
    let u = c.open(&p1, &text);
    let d = c.diagnostics(&u, Some(1));
    let codes: Vec<&str> = d.iter().filter_map(|d| d["code"].as_str()).collect();
    assert!(!codes.contains(&"E-DANGLING-LINK") && !codes.contains(&"E-UNRESOLVED-LABEL"), "{d:#?}");

    // Completion inside `link("`: the registered schemes only.
    let edit = format!("{text}\n#link(\"");
    c.change_full(&u, 2, &edit);
    let r = c.request("textDocument/completion", tdp(&u, pos_at(&edit, edit.len()))).unwrap();
    let got = labels(&r);
    for s in ["doi:", "arxiv:", "isbn:", "file:", "agda:", "github:", "nlab:", "wiki:", "mailto:", "lean:", "ticket:"] {
        assert!(got.contains(&s.to_string()), "missing {s} in {got:?}");
    }
    assert!(!got.iter().any(|l| l == "lk-0002"), "no entry IDs in a URL: {got:?}");
    let doi = r["items"].as_array().unwrap().iter().find(|i| i["label"] == "doi:").unwrap();
    assert!(doi["detail"].as_str().unwrap().contains("DOI"), "{doi}");
    assert!(doi["documentation"]["value"].as_str().unwrap().contains("https://doi.org/{}"), "{doi}");
    let lean = r["items"].as_array().unwrap().iter().find(|i| i["label"] == "lean:").unwrap();
    assert!(lean["detail"].as_str().unwrap().contains("my-links"));
    assert!(lean["documentation"]["value"].as_str().unwrap().contains("Mathlib"));

    // In `helia.link("`: schemes and entry IDs.
    let edit2 = format!("{text}\n#helia.link(\"");
    c.change_full(&u, 3, &edit2);
    let r = c.request("textDocument/completion", tdp(&u, pos_at(&edit2, edit2.len()))).unwrap();
    let got = labels(&r);
    assert!(got.contains(&"doi:".to_string()) && got.contains(&"lk-0002".to_string()), "{got:?}");
    c.change_full(&u, 4, &text);

    // Hover: the link type and the URL the compiler resolved.
    let r = c.request("textDocument/hover", tdp(&u, pos_of(&text, "doi:10.9999", 2))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("`doi:`") && md.contains("(DOI)") && md.contains("@base/links"), "{md}");
    assert!(md.contains("<https://doi.org/10.9999/NOPE>"), "{md}");
    let r = c.request("textDocument/hover", tdp(&u, pos_of(&text, "github:typst/typst#1", 3))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("<https://github.com/typst/typst/issues/1>"), "function URL from the link-ext fact: {md}");
    let r = c.request("textDocument/hover", tdp(&u, pos_of(&text, "nlab:adjoint", 2))).unwrap();
    let md = r["contents"]["value"].as_str().unwrap();
    assert!(md.contains("ncatlab.org/nlab/show/adjoint+functor"), "{md}");
    // A plain URL has no hover.
    let r = c.request("textDocument/hover", tdp(&u, pos_of(&text, "https://example.org", 3))).unwrap();
    assert!(r.is_null(), "{r}");

    // Definition: the declaration of the link type.
    let r = c.request("textDocument/definition", tdp(&u, pos_of(&text, "lean:Nat", 2))).unwrap();
    assert!(r["uri"].as_str().unwrap().ends_with("entries/my-links.hel"), "{r}");
    let ml = std::fs::read_to_string(root.join("entries/my-links.hel")).unwrap();
    let line = ml[..ml.find("name: \"lean\"").unwrap()].matches('\n').count();
    assert_eq!(r["range"]["start"]["line"], line as u64);

    // The compiler's warning for an unknown scheme, at the link.
    let p2 = root.join("entries/lk-0002.hel");
    let t2 = std::fs::read_to_string(&p2).unwrap();
    let u2 = c.open(&p2, &t2);
    let d = c.diagnostics(&u2, Some(1));
    let w = d.iter().find(|d| d["code"] == "W-LINK-SCHEME").unwrap_or_else(|| panic!("{d:#?}"));
    assert_eq!(w["severity"], 2, "warning");
    assert_eq!(w["range"]["start"]["line"], 1);
    assert!(w["message"].as_str().unwrap().contains("bogus"));
    c.shutdown();
}
