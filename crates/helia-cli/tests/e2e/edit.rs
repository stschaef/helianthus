//! `helia new`, `helia set`, `helia get`, `helia query`.

use crate::*;

/// The integer after `servings:` in min-0002 (the recipe).
fn servings(root: &Utf8Path) -> i64 {
    let s = std::fs::read_to_string(root.join("entries/min-0002.hel")).unwrap();
    let rest = &s[s.find("servings:").expect("min-0002 has servings") + 9..];
    rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap()
}

#[test]
fn new_entry_from_skeleton() {
    let (_t, root) = minimal();
    let id = next_id(&root);
    let o = helia(&root, &["new", "--kind", "todo", "--title", "Buy *milk*", "--field", "due=2026-10-01"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), id);
    let src = std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap();
    assert!(src.contains("#show: todo"), "{src}");
    assert!(src.contains("title: [Buy \\*milk\\*]"), "{src}");
    assert!(src.contains("due: \"2026-10-01\""), "{src}");
    assert!(!src.contains("$CURSOR") && !src.contains("$TITLE"), "{src}");
    let o = helia(&root, &["get", &id, "status"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "pending");
    // --print-path and --json.
    let id2 = next_id(&root);
    let o = helia(&root, &["new", "--kind", "note", "--title", "Plain", "--print-path"]);
    code(&o, 0);
    let p = stdout(&o).trim().to_string();
    assert!(p.ends_with(&format!("entries/{id2}.hel")) && Utf8Path::new(&p).is_file(), "{p}");
    let id3 = next_id(&root);
    let o = helia(&root, &["new", "--kind", "recipe", "--json"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["id"], id3.as_str());
    assert!(v["path"].as_str().unwrap().ends_with(".hel"));
    let o = helia(&root, &["check"]);
    code(&o, 0);
}

#[test]
fn new_rejects_unknown_kind_and_skeleton() {
    let (_t, root) = minimal();
    let o = helia(&root, &["new", "--kind", "nonsense"]);
    code(&o, 1);
    assert!(stderr(&o).contains("E-UNKNOWN-KIND"), "{}", stderr(&o));
    let o = helia(&root, &["new", "--kind", "todo", "--skeleton", "nope"]);
    code(&o, 1);
    let id = next_id(&root);
    let o = helia(&root, &["new", "--kind", "todo", "--skeleton", "with-due", "--title", "T"]);
    code(&o, 0);
    let src = std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap();
    assert!(src.contains("due: \"2026-09-24\""), "$DATE filled: {src}");
}

#[test]
fn set_rewrites_one_field() {
    let (_t, root) = minimal();
    let p = root.join("entries/min-0002.hel");
    let before = std::fs::read_to_string(&p).unwrap();
    let n = servings(&root);
    let o = helia(&root, &["set", "min-0002", "servings", &(n + 2).to_string()]);
    code(&o, 0);
    assert!(stdout(&o).trim().ends_with("entries/min-0002.hel"));
    let after = std::fs::read_to_string(&p).unwrap();
    assert_eq!(after, before.replacen(&format!("servings: {n}"), &format!("servings: {}", n + 2), 1));
    let o = helia(&root, &["get", "min-0002", "servings"]);
    assert_eq!(stdout(&o).trim(), (n + 2).to_string());
    let o = helia(&root, &["set", "min-0002", "tags", "a, b"]);
    code(&o, 0);
    let after = std::fs::read_to_string(&p).unwrap();
    assert!(after.contains("tags: (\"a\", \"b\")"), "{after}");
    let o = helia(&root, &["set", "no-such", "x", "1"]);
    code(&o, 1);
}

#[test]
fn set_preserves_formatting() {
    let (_t, root) = helia_testing::temp_fixture("build/set");
    let expected = helia_testing::fixture_dir("build/set/expected");
    let e1 = root.join("entries/set-0001.hel");
    let original = std::fs::read_to_string(&e1).unwrap();
    code(&helia(&root, &["set", "set-0001", "status", "done"]), 0);
    assert_eq!(
        std::fs::read_to_string(&e1).unwrap(),
        std::fs::read_to_string(expected.join("set-0001.status.hel")).unwrap()
    );
    std::fs::write(&e1, &original).unwrap();
    // `--expr`: independent of how the base library types `author`.
    code(&helia(&root, &["set", "set-0001", "author", "--expr", "\"Someone\""]), 0);
    assert_eq!(
        std::fs::read_to_string(&e1).unwrap(),
        std::fs::read_to_string(expected.join("set-0001.author.hel")).unwrap()
    );
    let e2 = root.join("entries/set-0002.hel");
    code(&helia(&root, &["set", "set-0002", "status", "x"]), 0);
    assert_eq!(
        std::fs::read_to_string(&e2).unwrap(),
        std::fs::read_to_string(expected.join("set-0002.status.hel")).unwrap()
    );
    // `--expr` inserts verbatim.
    code(&helia(&root, &["set", "set-0002", "status", "--expr", "none"]), 0);
    assert!(std::fs::read_to_string(&e2).unwrap().contains("status: none"));
}

#[test]
fn get_prints_metadata() {
    let (_t, root) = minimal();
    let n = servings(&root);
    let o = helia(&root, &["get", "min-0002"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["id"], "min-0002");
    assert_eq!(v["kind"], "recipe");
    assert_eq!(v["meta"]["servings"], n);
    assert_eq!(v["path"], "entries/min-0002.hel");
    let o = helia(&root, &["get", "min-0002", "title"]);
    code(&o, 0);
    assert!(!stdout(&o).trim().is_empty());
    let o = helia(&root, &["get", "min-0002", "missing"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "null");
    code(&helia(&root, &["get", "nope"]), 1);
}

#[test]
fn query_table_and_json() {
    let (_t, root) = minimal();
    let tagged: Vec<String> =
        sources(&root).into_iter().filter(|(_, s)| s.contains("\"fixture\"")).map(|(id, _)| id).collect();
    let o = helia(&root, &["query", "?X -: tag ?X \"fixture\" order by ?X"]);
    code(&o, 0);
    let out = stdout(&o);
    for id in &tagged {
        assert!(out.contains(&format!("@{id}")), "{id} in {out}");
    }
    assert!(out.contains(&format!("({} rows)", tagged.len())), "{out}");
    let o = helia(&root, &["query", "--json", "?X, ?N -: meta ?X \"servings\" ?N, ?X = \"min-0002\""]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v[0]["X"]["id"], "min-0002");
    assert!(v[0]["X"]["title"].is_string(), "entry refs carry titles");
    assert_eq!(v[0]["N"], servings(&root));
    // Derived relations from base/rules.dl are available.
    let o = helia(&root, &["query", "--json", "?F -: backlink \"min-0001\" ?F"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    let from: Vec<&str> = v.as_array().unwrap().iter().filter_map(|r| r["F"]["id"].as_str()).collect();
    assert!(!from.is_empty());
    for f in from {
        let s = std::fs::read_to_string(root.join(format!("entries/{f}.hel"))).unwrap();
        assert!(s.contains("min-0001"), "{f} links to min-0001");
    }
    let o = helia(&root, &["query", "?X -: tag ?X \"unterminated"]);
    code(&o, 1);
    assert!(stderr(&o).contains("E-DATALOG"), "{}", stderr(&o));
}
