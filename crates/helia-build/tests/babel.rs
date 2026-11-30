//! Build-time chunk evaluation (org-babel style) end to end on
//! `fixtures/babel`: results kinds (output, table, value, none, image),
//! `exports`, variables (literals, `<chunk>` results with `chunk-var` edges,
//! query rows in the second pass), `chunk-result` in prose and across
//! entries, cycles, caching by program, `W-CHUNK-PASS2`. Shell chunks need
//! only bash; Python and JavaScript parts run when `python3` / `node` are
//! found (`HELIA_TEST_PYTHON` names a python3 binary), else pass with a note.

use std::process::Command;

use helia_build::Project;
use helia_core::EntryId;

fn read(p: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

fn errors(f: &Project, r: &helia_build::BuildReport) -> Vec<String> {
    r.diagnostics.iter().filter(|d| d.is_error()).map(|d| f.render_diagnostic(d)).collect()
}

fn codes_of(r: &helia_build::BuildReport, entry: &str) -> Vec<String> {
    r.diagnostics
        .iter()
        .filter(|d| d.entry.as_ref().map(|e| e.as_str()) == Some(entry))
        .map(|d| d.diagnostic.code.to_string())
        .collect()
}

fn rows(f: &mut Project, prog: &str) -> Vec<Vec<String>> {
    let r = f.query(prog).unwrap_or_else(|d| panic!("{prog}: {}", d.message));
    r.rows
        .iter()
        .map(|row| row.iter().map(|t| t.as_text().map(str::to_string).unwrap_or_else(|| t.to_string())).collect())
        .collect()
}

/// Directory of a python3 to put on PATH, if any.
fn python_dir() -> Option<String> {
    let cand = std::env::var("HELIA_TEST_PYTHON").unwrap_or_else(|_| "python3".into());
    let out = Command::new(&cand).args(["-c", "import sys; print(sys.executable)"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let exe = String::from_utf8(out.stdout).ok()?;
    std::path::Path::new(exe.trim()).parent().map(|p| p.display().to_string())
}

fn have_node() -> bool {
    Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success())
}

#[test]
fn shell_results_vars_exports_and_cross_entry() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("babel");
    let e1 = root.join("entries/bb-0001.hel");
    std::fs::write(
        &e1,
        format!("{}\n#chunk(name: \"stamp\", eval: true)[```sh\nod -An -N8 -tx8 /dev/urandom\n```]\n", read(&e1)),
    )
    .unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty(), "{:#?}", errors(&f, &r));
    let out = root.join("output/public");
    let p = read(out.join("bb-0001.html"));

    // output: verbatim stdout under the code.
    assert!(p.contains(r#"class="helia-chunk-results" data-results="output" data-status="ok""#), "{p}");
    assert!(p.contains("hello from sh"));
    // table from TSV output, literal vars (quoted safely).
    let t = &p[p.find(r#"data-results="table""#).unwrap()..];
    assert!(
        t.contains("<table") && t.contains("<td>3</td>") && t.contains("<td>9</td>") && t.contains("it&#x27;s me")
            || t.contains("it's me"),
        "{t}"
    );
    // <greeting> result piped into another chunk.
    assert!(p.contains("HELLO FROM SH"));
    // exports.
    assert_eq!(p.matches("results only").count(), 1, "code hidden with exports: results");
    assert!(p.contains(r#"data-results="output" data-status="ok""#));
    assert_eq!(p.matches("code only").count(), 1, "results hidden with exports: code");
    assert_eq!(p.matches("not shown").count(), 1, "results: none shows nothing");
    // query rows: a second-pass chunk.
    let q = &p[p.find(r#"data-chunk="chunk-bb-0001-tags"#).map(|i| i.saturating_sub(200)).unwrap_or(0)..];
    assert!(q.contains("babel"), "query rows reached the program: {q}");
    // chunk-result in prose.
    assert!(p.contains("The greeting was hello from sh"), "{p}");

    // Facts: first-pass results and variable edges.
    let res = rows(&mut f, "?N, ?K, ?V -: chunk-result \"bb-0001\" ?N ?A ?K ?V\norder by ?N");
    let get = |n: &str| res.iter().find(|r| r[0] == n).map(|r| (r[1].clone(), r[2].clone()));
    assert_eq!(get("greeting").unwrap(), ("output".into(), "\"hello from sh\"".into()));
    assert_eq!(get("upper").unwrap().1, "\"HELLO FROM SH\"");
    assert_eq!(get("silent").unwrap().0, "none");
    assert!(get("tags").is_none(), "second-pass results are not facts: {res:#?}");
    let edges = rows(&mut f, "?C, ?V, ?R -: chunk-var ?E ?C ?V ?R\norder by ?C");
    assert!(edges.contains(&vec!["upper".into(), "g".into(), "greeting".into()]), "{edges:#?}");
    assert!(edges.contains(&vec!["reuse".into(), "u".into(), "upper".into()]), "{edges:#?}");

    // Another entry reads bb-0001's results in its second pass.
    let p2 = read(out.join("bb-0002.html"));
    assert!(p2.contains("Upper from bb-0001: HELLO FROM SH"), "{p2}");
    assert!(p2.contains("got: HELLO FROM SH"), "{p2}");

    // Cached by program: an unrelated edit re-runs nothing (a random stamp
    // stays), a changed variable re-runs exactly its chunk, and a fresh
    // process reads the store.
    let stamp = |f: &mut Project| rows(f, "?V -: chunk-result \"bb-0001\" \"stamp\" ?A ?K ?V")[0][0].clone();
    let count = |f: &mut Project| rows(f, "?V -: chunk-result \"bb-0001\" \"count\" ?A ?K ?V")[0][0].clone();
    let (s0, c0) = (stamp(&mut f), count(&mut f));
    assert!(s0.len() > 10, "{s0}");
    let e = root.join("entries/bb-0001.hel");
    std::fs::write(&e, read(&e).replace("The greeting was", "The greeting is")).unwrap();
    f.apply_changes(std::slice::from_ref(&e));
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty());
    assert_eq!((stamp(&mut f), count(&mut f)), (s0.clone(), c0.clone()), "nothing re-ran");
    std::fs::write(&e, read(&e).replace("(n: 3,", "(n: 4,")).unwrap();
    f.apply_changes(std::slice::from_ref(&e));
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty());
    assert_eq!(stamp(&mut f), s0, "the stamp chunk did not re-run");
    assert_ne!(count(&mut f), c0, "the chunk whose variable changed re-ran");
    assert!(read(out.join("bb-0001.html")).contains("<td>16</td>"));
    let mut g = Project::open(&root).unwrap();
    let _ = g.build(Some("public"));
    assert_eq!(stamp(&mut g), s0, "results come from the store in a fresh process");
}

#[test]
fn cycles_errors_and_pass2_diagnostic() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("babel");
    std::fs::write(
        root.join("entries/bb-0003.hel"),
        r#"#import "@base/literate": chunk, chunk-result, query-var
#helia.meta(title: [Problems], count: chunk-result("q"))

#chunk(name: "a", eval: true, vars: (x: <b>))[```sh
echo a
```]
#chunk(name: "b", eval: true, vars: (y: <a>))[```sh
echo b
```]
#chunk(name: "self", eval: true, vars: (z: <self>))[```sh
echo s
```]
#chunk(name: "q", eval: true, vars: (r: query-var("?E -: entry ?E")))[```sh
echo "$r" | head -c 1
```]
#chunk(name: "boom", eval: true)[```sh
echo oops >&2; exit 3
```]
#chunk(name: "rs", eval: true)[```rust
fn main() {}
```]
#chunk(name: "missing", eval: true, vars: (m: <nowhere>))[```sh
echo "$m"
```]
#chunk(eval: true, results: "sideways")[```sh
echo x
```]
#helia.meta(later: chunk-result("q"))
"#,
    )
    .unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let codes = codes_of(&r, "bb-0003");
    let msgs: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.entry.as_ref().map(|e| e.as_str()) == Some("bb-0003"))
        .map(|d| d.diagnostic.message.clone())
        .collect();
    assert!(msgs.iter().any(|m| m.contains("cycle: b → a → b") || m.contains("cycle: a → b → a")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("cycle: self → self")), "{msgs:#?}");
    assert!(codes.contains(&"W-CHUNK-PASS2".to_string()), "{codes:#?}");
    assert!(msgs.iter().any(|m| m.contains("chunk `q` reads query rows")), "{msgs:#?}");
    assert!(codes.iter().any(|c| c == "E-EXTERN" || c.starts_with("E-EXTERN")), "failing program: {codes:#?}");
    assert!(msgs.iter().any(|m| m.contains("no evaluator for language `rust`")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("no result for chunk `nowhere`")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("`results: \"sideways\"`")), "{msgs:#?}");
    // Every diagnostic points into the entry.
    for d in r.diagnostics.iter().filter(|d| d.entry.as_ref().map(|e| e.as_str()) == Some("bb-0003")) {
        let s = d.diagnostic.span.as_ref().unwrap_or_else(|| panic!("no span: {d:?}"));
        assert_eq!(s.entry.as_str(), "bb-0003", "{d:?}");
    }
    // The failing chunk shows its error; the page still renders.
    let p = read(root.join("output/public/bb-0003.html"));
    assert!(p.contains(r#"data-status="error""#) && p.contains("oops"), "{p}");
    // The query chunk ran in the second pass; its meta field is none.
    assert!(rows(&mut f, "?V -: meta \"bb-0003\" \"count\" ?V").is_empty());
}

#[test]
fn python_and_js_values_tables_images() {
    let _tools = crate::tools::real();
    let py = python_dir();
    let node = have_node();
    if py.is_none() && !node {
        eprintln!("skipped: neither python3 nor node found");
        return;
    }
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("babel");
    let mut src = String::from("#import \"@base/literate\": chunk, chunk-result\n#helia.meta(title: [Values])\n");
    if py.is_some() {
        src.push_str(
            r#"
#chunk(name: "sq", eval: true, results: "value", vars: (n: 4))[```python
print("ignored in value mode")
[[i, i * i] for i in range(1, n + 1)]
```]
#chunk(name: "people", eval: true, results: "table")[```python
[{"name": "Ada", "born": 1815}, {"name": "Alan", "born": 1912}]
```]
#chunk(name: "total", eval: true, results: "value", vars: (rows: <sq>))[```python
sum(r[1] for r in rows)
```]
#chunk(name: "pyout", eval: true)[```python
print("py says", 6 * 7)
```]
#chunk(name: "pic", eval: true, results: "image")[```python
import sys
sys.stdout.write('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>')
```]
Total: #chunk-result("total").
"#,
        );
    }
    if node {
        src.push_str(
            r#"
#chunk(name: "jsv", eval: true, results: "value", vars: (k: 3))[```js
console.log("hidden");
Array.from({length: k}, (_, i) => [i, 2 ** i])
```]
#chunk(name: "jso", eval: true)[```js
console.log("js says", 40 + 2)
```]
"#,
        );
    }
    std::fs::write(root.join("entries/bb-0004.hel"), &src).unwrap();
    if let Some(dir) = &py {
        // SAFETY: prepends a python3 directory only; other tests reading PATH
        // concurrently (externs inherit it when spawned) are unaffected.
        unsafe { std::env::set_var("PATH", format!("{dir}:{}", std::env::var("PATH").unwrap_or_default())) };
    }
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let errs: Vec<String> = errors(&f, &r).into_iter().filter(|e| e.contains("bb-0004")).collect();
    assert!(errs.is_empty(), "{errs:#?}");
    let p = read(root.join("output/public/bb-0004.html"));
    if py.is_some() {
        let v = rows(&mut f, "?V -: chunk-result \"bb-0004\" \"sq\" ?A ?K ?V");
        assert_eq!(v, vec![vec!["[[1,1],[2,4],[3,9],[4,16]]".to_string()]]);
        assert_eq!(p.matches("ignored in value mode").count(), 1, "stdout dropped in value mode");
        assert!(p.contains("<td>16</td>"), "{p}");
        assert!(
            p.contains(r#"<th scope="col">name</th>"#) && p.contains("<td>Ada</td>") && p.contains("<td>1912</td>"),
            "{p}"
        );
        assert!(p.contains("Total: 30"), "{p}");
        assert!(p.contains("py says 42"));
        let pic = &p[p.find(r#"data-results="image""#).expect("image result")..];
        assert!(pic[..pic.len().min(2000)].contains("<svg") || pic[..pic.len().min(2000)].contains("<img"), "{pic}");
    }
    if node {
        let v = rows(&mut f, "?V -: chunk-result \"bb-0004\" \"jsv\" ?A ?K ?V");
        assert_eq!(v, vec![vec!["[[0,1],[1,2],[2,4]]".to_string()]]);
        assert!(p.contains("js says 42") && p.matches("hidden").count() == 1, "{p}");
    }
    let _ = EntryId::new("bb-0004");
}

#[test]
fn chunk_eval_for_editors() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("babel");
    let mut f = Project::open(&root).unwrap();
    let id = EntryId::new("bb-0001");
    let src = read(root.join("entries/bb-0001.hel"));
    let line_of = |needle: &str| src[..src.find(needle).unwrap()].matches('\n').count() as u32 + 1;
    // On the header line, on a code line, by anchor.
    let r = f.chunk_eval(&id, None, Some(line_of("#chunk(name: \"greeting\"")), None);
    assert!(r.found && r.evaluated, "{r:?}");
    assert_eq!(
        (r.name.as_str(), r.status.as_str(), r.results.as_str(), r.text.as_str()),
        ("greeting", "ok", "output", "hello from sh")
    );
    assert_eq!(r.end_line, line_of("echo \"hello from sh\"") + 1, "the closing fence line");
    let r = f.chunk_eval(&id, None, Some(line_of("for i in")), None);
    assert_eq!(r.name, "count");
    assert!(r.text.starts_with("1\t1\n2\t4\n3\t9"), "tables as TSV: {:?}", r.text);
    let r2 = f.chunk_eval(&id, Some(&r.anchor), None, None);
    assert_eq!(r2.text, r.text);
    // A second-pass chunk still has its result (the daemon renders pass 2).
    let r = f.chunk_eval(&id, None, Some(line_of("printf '%s\\n' \"$rows\"")), None);
    assert_eq!((r.name.as_str(), r.status.as_str()), ("tags", "ok"));
    assert!(r.text.contains("babel"), "{r:?}");
    // An unsaved buffer: the edited chunk's new result.
    let edited = src.replace("hello from sh", "edited in the buffer");
    assert!(f.set_source(&id, &edited));
    let r = f.chunk_eval(&id, None, Some(line_of("#chunk(name: \"greeting\"")), None);
    assert_eq!(r.text, "edited in the buffer");
    // Outside any chunk.
    let r = f.chunk_eval(&id, None, Some(2), None);
    assert!(!r.found && r.anchor.is_empty());
}
