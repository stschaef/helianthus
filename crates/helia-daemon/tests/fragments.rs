//! `render.fragments`, `render.math`, `render.close` and the
//! `render.fragments.progress` notification (editor previews), over the
//! socket on temp copies of `fixtures/minimal`: byte ranges line up with
//! the `$` delimiters (also after non-ASCII text), SVGs are well-formed with
//! the requested color substituted, islands are located at their calls,
//! incremental edits answer with splices, `have` suppresses SVGs, stream
//! mode delivers the rest as notifications, and every response validates
//! against its schema.

use crate::common;

use std::time::Duration;

use common::*;
use helia_daemon::{Client, DaemonOptions, schema};
use serde_json::{Value, json};

fn call(c: &mut Client, method: &str, params: Value) -> Value {
    if let Err(e) = schema::validate_params(method, &params) {
        panic!("{method} params {params} violate the schema: {e:#?}");
    }
    let v = c.call(method, params.clone()).unwrap_or_else(|e| panic!("{method} {params}: {e}"));
    if let Err(e) = schema::validate_result(method, &v) {
        panic!("{method} result violates the schema: {e:#?}\n{}", serde_json::to_string_pretty(&v).unwrap());
    }
    v
}

/// A minimal XML well-formedness check: tags balance, attributes are
/// quoted, one root element.
pub fn assert_well_formed(svg: &str) {
    let b = svg.as_bytes();
    let mut stack: Vec<String> = vec![];
    let mut roots = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        if svg[i..].starts_with("<!--") {
            i += svg[i..].find("-->").expect("unterminated comment") + 3;
            continue;
        }
        if svg[i..].starts_with("<?") || svg[i..].starts_with("<!") {
            i += svg[i..].find('>').expect("unterminated declaration") + 1;
            continue;
        }
        // Find the end of the tag outside quotes.
        let mut j = i + 1;
        let mut q: Option<u8> = None;
        while j < b.len() {
            match (q, b[j]) {
                (None, b'"' | b'\'') => q = Some(b[j]),
                (Some(c), x) if c == x => q = None,
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        assert!(j < b.len(), "unterminated tag at {i}");
        let tag = &svg[i + 1..j];
        if let Some(name) = tag.strip_prefix('/') {
            let open = stack.pop().unwrap_or_else(|| panic!("closing </{name}> without opening"));
            assert_eq!(open, name.trim(), "mismatched tags");
        } else {
            let name: String = tag.chars().take_while(|c| !c.is_whitespace() && *c != '/').collect();
            assert!(!name.is_empty(), "empty tag name at {i}");
            if stack.is_empty() {
                roots += 1;
            }
            // Attributes: name="value" pairs.
            let attrs = tag[name.len()..].trim().trim_end_matches('/');
            let quotes = attrs.matches('"').count() + attrs.matches('\'').count();
            assert!(quotes.is_multiple_of(2), "unbalanced quotes in <{name} {attrs}>");
            if !tag.ends_with('/') {
                stack.push(name);
            }
        }
        i = j + 1;
    }
    assert!(stack.is_empty(), "unclosed tags: {stack:?}");
    assert_eq!(roots, 1, "exactly one root element");
    assert!(svg.trim_start().starts_with("<svg") || svg.contains("<svg"), "not an svg");
}

fn frags(v: &Value) -> &Vec<Value> {
    v["fragments"].as_array().expect("fragments")
}

fn num(v: &Value, k: &str) -> usize {
    v[k].as_u64().unwrap_or_else(|| panic!("no {k} in {v}")) as usize
}

#[test]
fn math_ranges_line_up_with_dollars_and_svgs_are_themed() {
    let t = start("minimal", DaemonOptions::default());
    let mut c = t.client();
    for id in ["min-0001", "min-0007", "min-0009"] {
        let src = std::fs::read_to_string(t.file(&format!("entries/{id}.hel"))).unwrap();
        let v = call(&mut c, "render.fragments", json!({ "id": id, "color": "#1a2b3c", "scale": 1.5, "size": 20 }));
        let fs = frags(&v);
        let math: Vec<&Value> = fs.iter().filter(|f| f["kind"] == "math" || f["kind"] == "display").collect();
        // Every `$..$` of the source (outside comments/raw) is a fragment.
        let dollars = src.matches('$').count() - src.matches("\\$").count();
        assert_eq!(math.len() * 2, dollars, "{id}: {} fragments for {dollars} dollars", math.len());
        for f in &math {
            let (s, e) = (num(f, "start"), num(f, "end"));
            assert_eq!(&src[s..s + 1], "$", "{id}: fragment starts at `$`: {f}");
            assert_eq!(&src[e - 1..e], "$", "{id}: fragment ends at `$`");
            let inner = &src[s + 1..e - 1];
            let display = f["kind"] == "display";
            assert_eq!(display, inner.starts_with(char::is_whitespace) && inner.ends_with(char::is_whitespace));
            let svg = f["svg"].as_str().unwrap_or_else(|| panic!("{id}: no svg for {}", &src[s..e]));
            assert_well_formed(svg);
            assert!(svg.contains("#1a2b3c"), "color substituted");
            assert!(!svg.contains("currentColor"), "no currentColor left");
            assert!(!svg.contains("em\""), "no em units left: {}", &svg[..200.min(svg.len())]);
            let (w, h) = (f["width"].as_f64().unwrap(), f["height"].as_f64().unwrap());
            assert!(w > 0.0 && h > 0.0);
            assert!(svg.contains(&format!("height=\"{}\"", h)), "px height in the root");
            if !display {
                let b = f["baseline"].as_f64().expect("inline math has a baseline");
                assert!(b >= 0.0 && b < h, "baseline {b} within height {h}");
            }
        }
        // Positions are sorted and disjoint.
        assert!(fs.windows(2).all(|w| num(&w[0], "end") <= num(&w[1], "start")));
    }
    // Scale doubles the pixel size of the same formula.
    let a = call(&mut c, "render.math", json!({ "src": "x^2", "size": 16, "scale": 1 }));
    let b = call(&mut c, "render.math", json!({ "src": "x^2", "size": 16, "scale": 2 }));
    let (ha, hb) = (a["height"].as_f64().unwrap(), b["height"].as_f64().unwrap());
    assert!((hb / ha - 2.0).abs() < 0.05, "{ha} vs {hb}");
    assert_ne!(a["hash"], b["hash"]);
    let m = call(&mut c, "render.math", json!(["sum_(i=0)^n i", true, "red"]));
    assert_eq!(m["kind"], "display");
    assert!(m["baseline"].is_null());
    assert!(m["svg"].as_str().unwrap().contains("fill=\"red\""));
    // A typst error is an error item, not an RPC error.
    let bad = call(&mut c, "render.math", json!({ "src": "frac(" }));
    assert!(bad["error"].is_string() && bad["svg"].is_null(), "{bad}");
    // Bad colors are refused (they would be injected into the SVG).
    let e = c.call("render.math", json!({ "src": "x", "color": "\"><script>" })).unwrap_err();
    assert!(e.to_string().contains("color"), "{e}");
}

#[test]
fn unsaved_text_with_non_ascii_offsets() {
    let t = start("minimal", DaemonOptions::default());
    let mut c = t.client();
    let text = "Ünïcødé — ∑ café $α + β$ and 日本語 $ x^2 $ then $\"é\"$.\n";
    let v = call(&mut c, "render.fragments", json!({ "id": { "text": text } }));
    let fs = frags(&v);
    assert_eq!(fs.len(), 3, "{v}");
    let expect = ["$α + β$", "$ x^2 $", "$\"é\"$"];
    for (f, e) in fs.iter().zip(expect) {
        let (s, en) = (num(f, "start"), num(f, "end"));
        assert_eq!(&text[s..en], e, "byte offsets");
    }
    assert_eq!(fs[1]["kind"], "display");
    // With an entry: the text overrides the file for equations.
    let v = call(&mut c, "render.fragments", json!({ "id": "min-0009", "text": text, "buffer": "b1" }));
    assert_eq!(frags(&v).len(), 3);
    // An unclosed `$` (being typed) is not a fragment.
    let v = call(&mut c, "render.fragments", json!({ "id": { "text": "a $x$ and $y" } }));
    assert_eq!(frags(&v).len(), 1);
}

#[test]
fn islands_are_located_at_their_calls() {
    let t = start("minimal", DaemonOptions::default());
    // A typst island (in-process) next to the cached fakesvg command island.
    let path = t.file("entries/min-0004.hel");
    let mut src = std::fs::read_to_string(&path).unwrap();
    src.push_str(
        "\n#let typ = helia.extern(name: \"typst\", args: (src: \"string\"), returns: \"svg\", run: \"typst\", version: \"t1\")\n\
         A typst island: #typ(\"*bold* island\") and $y$.\n\
         An uncached one: #fakesvg(\"never built before\")\n",
    );
    let mut c = t.client();
    let v =
        call(&mut c, "render.fragments", json!({ "id": "min-0004", "text": src, "sync": true, "color": "#00ff00" }));
    let fs = frags(&v);
    let find = |k: &str| fs.iter().filter(|f| f["kind"] == k).cloned().collect::<Vec<_>>();
    let ext = find("extern");
    assert_eq!(ext.len(), 2, "{v}");
    let hello = ext.iter().find(|f| src[num(f, "start")..num(f, "end")].contains("hello")).expect("fakesvg(hello)");
    assert_eq!(&src[num(hello, "start")..num(hello, "end")], "#fakesvg(\"hello\")");
    assert_eq!(hello["name"], "fakesvg");
    assert_well_formed(hello["svg"].as_str().expect("cached by the initial build"));
    let never = ext.iter().find(|f| src[num(f, "start")..num(f, "end")].contains("never")).unwrap();
    assert_eq!(never["pending"], true, "command externs are not run without `run`: {never}");
    assert!(never["svg"].is_null());
    let typ = find("typst");
    assert_eq!(typ.len(), 1, "{v}");
    assert_eq!(&src[num(&typ[0], "start")..num(&typ[0], "end")], "#typ(\"*bold* island\")");
    let svg = typ[0]["svg"].as_str().expect("typst islands render in-process");
    assert_well_formed(svg);
    assert_eq!(find("math").len(), 1);
    // `run: true` runs the command extern (fake-extern is fast).
    let v =
        call(&mut c, "render.fragments", json!({ "id": "min-0004", "text": src, "run": true, "kinds": ["extern"] }));
    assert!(frags(&v).iter().all(|f| f["svg"].is_string() && f["kind"] == "extern"), "{v}");
    // Only the requested kinds.
    let v = call(&mut c, "render.fragments", json!({ "id": "min-0004", "text": src, "kinds": "equations" }));
    assert!(frags(&v).iter().all(|f| f["kind"] == "math"));
}

#[test]
fn incremental_edits_answer_with_splices() {
    let t = start("minimal", DaemonOptions { watch: false, ..Default::default() });
    let mut c = t.client();
    let text = "a $x$ b $y^2$ c $ z $ d $w$\n";
    let base = json!({ "buffer": "inc", "color": "#000000" });
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let v = call(&mut c, "render.fragments", with(json!({ "text": text, "version": 1 })));
    assert_eq!(frags(&v).len(), 4);
    assert!(v["splice"].is_null());
    let hashes: Vec<String> = frags(&v).iter().map(|f| f["hash"].as_str().unwrap().to_string()).collect();

    // Edit inside the second formula: `y^2` -> `y^3`.
    let at = text.find("y^2").unwrap() + 2;
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": at, "end": at + 1, "text": "3" }], "base": 1, "version": 2, "list": 1 })),
    );
    assert_eq!(v["splice"], json!([1, 1]), "{v}");
    assert_eq!(frags(&v).len(), 1);
    assert_eq!(v["total"], 4);
    assert_eq!(v["stats"]["rendered"], 1, "only the edited formula is typeset: {v}");
    let text2 = text.replace("y^2", "y^3");
    assert_eq!(&text2[num(&frags(&v)[0], "start")..num(&frags(&v)[0], "end")], "$y^3$");

    // Typing plain text in front moves everything: nothing to send.
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": 0, "end": 0, "text": "héllo " }], "base": 2, "version": 3, "list": 2 })),
    );
    assert_eq!(v["splice"], json!([4, 0]), "{v}");
    assert!(frags(&v).is_empty());

    // Undo the formula edit: the old hash comes back from the cache.
    let text3 = format!("héllo {text2}");
    let at = text3.find("y^3").unwrap() + 2;
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": at, "end": at + 1, "text": "2" }], "base": 3, "version": 4, "list": 3 })),
    );
    assert_eq!(frags(&v)[0]["hash"], json!(hashes[1]));
    assert_eq!(v["stats"]["hits"], 1);
    assert_eq!(v["stats"]["rendered"], 0);

    // Deleting a whole formula and adding one; two edits in one request.
    let text4 = format!("héllo {text}");
    let s = text4.find("$ z $").unwrap();
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({
            "edits": [{ "start": s, "end": s + 5, "text": "" }, { "start": 0, "end": 0, "text": "$q$" }],
            "base": 4, "version": 5, "list": 4,
        })),
    );
    assert_eq!(v["total"], 4);
    assert_eq!(v["splice"], json!([0, 3]), "{v}");

    // A stale list version gets the full list; a wrong base asks to resync.
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": 0, "end": 0, "text": " " }], "base": 5, "version": 6, "list": 2 })),
    );
    assert!(v["splice"].is_null());
    assert_eq!(frags(&v).len(), 4);
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": 0, "end": 0, "text": " " }], "base": 99, "version": 100 })),
    );
    assert_eq!(v["resync"], true);
    // An edit that splits a UTF-8 character asks to resync as well.
    let v = call(&mut c, "render.fragments", with(json!({ "text": "é $x$", "version": 1 })));
    assert_eq!(frags(&v).len(), 1);
    let v = call(
        &mut c,
        "render.fragments",
        with(json!({ "edits": [{ "start": 1, "end": 1, "text": "x" }], "base": 1, "version": 2 })),
    );
    assert_eq!(v["resync"], true);

    // `have`: no SVG for hashes the client holds.
    let v = call(&mut c, "render.fragments", with(json!({ "text": text, "have": [hashes[0]] })));
    let f0 = &frags(&v)[0];
    assert_eq!(f0["cached"], true);
    assert!(f0["svg"].is_null());
    assert!(frags(&v)[1]["svg"].is_string());
    // Ranges: only fragments intersecting it; the session list is unchanged.
    let at = text.find("$ z $").unwrap() + 2;
    let v = call(&mut c, "render.fragments", with(json!({ "text": text, "range": [at, at] })));
    assert_eq!(frags(&v).len(), 1);
    assert_eq!(frags(&v)[0]["kind"], "display");

    let closed = call(&mut c, "render.close", json!({ "buffer": "inc" }));
    assert_eq!(closed["closed"], true);
    let v =
        call(&mut c, "render.fragments", with(json!({ "edits": [{ "start": 0, "end": 0, "text": " " }], "base": 7 })));
    assert_eq!(v["resync"], true, "closed sessions need a full text");
}

#[test]
fn stream_mode_delivers_deferred_svgs_as_notifications() {
    let t = start("minimal", DaemonOptions { watch: false, ..Default::default() });
    let mut c = t.client();
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(&format!("line {i}: $x_{i} + y^{i}$\n"));
    }
    let first_line = text.find('\n').unwrap();
    let v = call(
        &mut c,
        "render.fragments",
        json!({ "id": { "text": text }, "buffer": "s", "stream": true, "priority": [0, first_line] }),
    );
    let fs = frags(&v);
    assert_eq!(fs.len(), 60);
    assert!(fs[0]["svg"].is_string(), "the priority range is rendered before answering");
    let deferred: Vec<&str> =
        fs.iter().filter(|f| f["deferred"] == true).map(|f| f["hash"].as_str().unwrap()).collect();
    assert_eq!(deferred.len(), 59);
    let mut got = std::collections::HashSet::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let n = c
            .next_notification(Some(deadline.saturating_duration_since(std::time::Instant::now())))
            .expect("notification")
            .expect("before the deadline");
        if n.method != "render.fragments.progress" {
            continue;
        }
        let s = schema::notification_schema(&n.method).expect("schema");
        schema::validate(&s, &n.params, "notifications.json").unwrap_or_else(|e| panic!("{e:#?}"));
        assert_eq!(n.params["buffer"], "s");
        for it in n.params["items"].as_array().unwrap() {
            assert_well_formed(it["svg"].as_str().unwrap());
            got.insert(it["hash"].as_str().unwrap().to_string());
        }
        if n.params["done"] == true {
            break;
        }
    }
    for h in deferred {
        assert!(got.contains(h), "hash {h} streamed");
    }
}
