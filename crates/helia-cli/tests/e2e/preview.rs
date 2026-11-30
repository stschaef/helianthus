//! `helia render-fragments FILE`: fragments with byte ranges and editor SVGs,
//! in-process (what the Emacs client runs without a daemon).

use std::io::Write;
use std::process::Stdio;

use serde_json::Value;

use crate::*;

fn parse(o: &std::process::Output) -> Value {
    serde_json::from_str(&stdout(o)).unwrap_or_else(|e| panic!("bad JSON ({e}): {}", stdout(o)))
}

#[test]
fn render_fragments_json() {
    let (_t, root) = minimal();
    let src = std::fs::read_to_string(root.join("entries/min-0007.hel")).unwrap();
    let o = helia(&root, &["render-fragments", "entries/min-0007.hel", "--json", "--color", "#ff0000", "--scale", "2"]);
    code(&o, 0);
    let v = parse(&o);
    let fs = v["fragments"].as_array().unwrap();
    assert_eq!(fs.len(), 12, "{v}");
    for f in fs {
        let (s, e) = (f["start"].as_u64().unwrap() as usize, f["end"].as_u64().unwrap() as usize);
        assert!(src[s..e].starts_with('$') && src[s..e].ends_with('$'), "{}", &src[s..e]);
        let svg = f["svg"].as_str().unwrap();
        assert!(svg.starts_with("<svg") || svg.contains("<svg"));
        assert!(svg.contains("#ff0000") && !svg.contains("currentColor"));
        assert!(svg.trim_end().ends_with("</svg>"));
    }
    // Human output.
    let o = helia(&root, &["render-fragments", "entries/min-0009.hel", "--kinds", "display"]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.contains("display") && out.contains("1 fragments"), "{out}");
}

#[test]
fn render_fragments_stdin_non_ascii_and_islands() {
    let (_t, root) = minimal();
    let text = "Ünïcødé ∑ $α$ then #fakesvg(\"hello\") and $ β $\n";
    let mut child = cmd(&root, &["render-fragments", "entries/min-0004.hel", "--json", "--stdin", "--run"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(format!("#import \"min-0003\": fakesvg\n{text}").as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    code(&o, 0);
    let v = parse(&o);
    let full = format!("#import \"min-0003\": fakesvg\n{text}");
    let got: Vec<(String, String)> = v["fragments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let (s, e) = (f["start"].as_u64().unwrap() as usize, f["end"].as_u64().unwrap() as usize);
            (f["kind"].as_str().unwrap().to_string(), full[s..e].to_string())
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("math".into(), "$α$".into()),
            ("extern".into(), "#fakesvg(\"hello\")".into()),
            ("display".into(), "$ β $".into())
        ],
        "{v}"
    );
    // Not in a project: an error.
    let o = helia(&root, &["render-fragments", "/nonexistent/x.hel"]);
    code(&o, 2);
}
