//! Captures: docs/manual/captures.md, crates/helia-capture/README.md.
//!
//! Test IDs: S8-NN, Mcaptures-NN, Rcapture-NN.

use std::process::Command;

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A git repository at `<root>/<rel>` with the known two-commit history of
/// `helia-testing/scripts/make-git-repo.sh` (src/Main.agda: "line 1".."line 5" at v1,
/// plus "line 6" at v2 = main). Returns (commit1, commit2).
fn git_repo(f: &TempProject, rel: &str) -> (String, String) {
    let out = helia_testing::run_script("make-git-repo.sh", &[f.path(rel).as_str()]);
    let mut it = out.split_whitespace();
    (it.next().unwrap().to_string(), it.next().unwrap().to_string())
}

fn git(dir: &Utf8Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "helia")
        .env("GIT_AUTHOR_EMAIL", "helia@example.net")
        .env("GIT_COMMITTER_NAME", "helia")
        .env("GIT_COMMITTER_EMAIL", "helia@example.net")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn jj(dir: &Utf8Path, args: &[&str]) -> String {
    let o = Command::new("jj")
        .args(args)
        .current_dir(dir)
        .env("JJ_USER", "helia")
        .env("JJ_EMAIL", "helia@example.net")
        .env("JJ_CONFIG", "/dev/null")
        .output()
        .unwrap();
    assert!(o.status.success(), "jj {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn text_of(f: &TempProject, id: &str) -> String {
    html_text(&f.read(&format!("output/{id}.html")))
}

/// Value printed as `KEY=<repr>|` in the entry's text.
fn field(text: &str, key: &str) -> String {
    let start = text.find(&format!("{key}=")).unwrap_or_else(|| panic!("{key} missing in {text}")) + key.len() + 1;
    let rest = &text[start..];
    rest[..rest.find('|').unwrap()].to_string()
}

const CODE: &str = "a\nb\nSTART\nc\nd\nEND\ne\n";

// ------------------------------------------------------------------ record fields

/// S8-01, Mcaptures-01: `helia.capture` returns a record with path, source, rev, commit,
/// hash, text, url, lang, stale and start-line; a relative source is relative to the
/// project root; an unpinned plain path has no rev/commit, `stale: false`, a `file://`
/// url and the language from the extension; `hash` is BLAKE3 of the full file.
#[test]
fn s8_01_record_fields_for_a_plain_path() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Cap])
#let p = helia.capture("code", "x.py")
PATH=#p.path| SRC=#p.source| REV=#repr(p.rev)| COMMIT=#repr(p.commit)| HASH=#p.hash| LANG=#p.lang| STALE=#repr(p.stale)| URL=#p.url| START=#p.at("start-line")| TEXT=#repr(p.text)|
"#,
        )
        .build();
    f.build(&[]).ok();
    let t = text_of(&f, "t-0001");
    assert_eq!(field(&t, "PATH"), "x.py");
    assert_eq!(field(&t, "SRC"), "code");
    assert_eq!(field(&t, "REV"), "none");
    assert_eq!(field(&t, "COMMIT"), "none");
    assert_eq!(field(&t, "HASH"), helia_core::Hash::of(CODE.as_bytes()).to_hex());
    assert_eq!(field(&t, "LANG"), "python");
    assert_eq!(field(&t, "STALE"), "false");
    assert_eq!(field(&t, "URL"), format!("file://{}", f.path("code/x.py")));
    assert_eq!(field(&t, "START"), "1");
    assert!(field(&t, "TEXT").contains("START\\nc\\nd"), "{t}");
}

/// Mcaptures-02: `~` in the source is expanded (to `$HOME`).
#[test]
fn mcaptures_02_tilde_is_expanded() {
    let f = TestProject::new()
        .file("home/proj/x.py", CODE)
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let p = helia.capture(\"~/proj\", \"x.py\")\nL=#p.text.len()|\n")
        .build();
    let home = f.path("home");
    let r = f.helia_env(&["build"], &[("HOME", home.as_str())]);
    r.ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "L"), CODE.len().to_string());
}

/// Mcaptures-03: `lang:` overrides the extension-derived language.
#[test]
fn mcaptures_03_lang_override() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\", lang: \"haskell\")\nL=#p.lang|\n",
        )
        .build();
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "L"), "haskell");
}

/// S8-02, Mcaptures-04: `.code()` returns a raw block of the selection with provenance
/// attributes (path, revision, commit, lines), highlighted in the capture's language.
#[test]
fn s8_02_code_is_a_raw_block_with_provenance() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\")\n#p.code(lines: (2, 3))\n",
        )
        .build();
    f.build(&[]).ok();
    let html = f.read("output/t-0001.html");
    assert!(
        html.contains(r#"class="helia-capture" data-path="x.py" data-rev="" data-commit="" data-lines="2-3""#),
        "{html}"
    );
    assert!(html.contains("language-python"));
    let code = &html[html.find("<pre").unwrap()..];
    let code = html_text(&code[..code.find("</pre>").unwrap()]);
    assert!(code.contains('b') && code.contains("START") && !code.contains('c'), "{code}");
}

// ------------------------------------------------------------------ selectors

/// S8-03, Mcaptures-05: `lines: (a, b)` is 1-based and inclusive; `start-line` reports
/// the first line.
#[test]
fn s8_03_lines_selector() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let l = helia.capture(\"code\", \"x.py\", lines: (3, 5))\nT=#repr(l.text)| S=#l.at(\"start-line\")|\n",
        )
        .build();
    f.build(&[]).ok();
    let t = text_of(&f, "t-0001");
    assert_eq!(field(&t, "T"), "\"START\\nc\\nd\"");
    assert_eq!(field(&t, "S"), "3");
}

/// S8-04, Mcaptures-06: `between: (re1, re2)` selects the lines strictly between the
/// first match of re1 and the next match of re2.
#[test]
fn s8_04_between_selector() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let b = helia.capture(\"code\", \"x.py\", between: (\"^START\", \"^END\"))\nT=#repr(b.text)| S=#b.at(\"start-line\")|\n",
        )
        .build();
    f.build(&[]).ok();
    let t = text_of(&f, "t-0001");
    assert_eq!(field(&t, "T"), "\"c\\nd\"");
    assert_eq!(field(&t, "S"), "4");
}

/// S8-05, Mcaptures-07: selectors given to `helia.capture` compose with `.code()`
/// (the second selector is relative to the first selection).
#[test]
fn s8_05_selectors_compose_with_code() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let l = helia.capture(\"code\", \"x.py\", lines: (3, 7))\n#l.code(lines: (2, 3))\n\n#l.code(between: (\"START\", \"END\"))\n",
        )
        .build();
    f.build(&[]).ok();
    let html = f.read("output/t-0001.html");
    assert_eq!(count(&html, "data-lines=\"4-5\""), 2, "{html}");
}

/// S8-06, Mcaptures-08, Rcapture-01: `symbol:` selectors are v2: E-CAPTURE (both on
/// `helia.capture` and on `.code()`).
#[test]
fn s8_06_symbol_selector_is_e_capture() {
    let src = "#helia.meta(title: [Cap])\n#let s = helia.capture(\"code\", \"x.py\", symbol: \"f\")\n";
    let f = TestProject::new().file("code/x.py", CODE).entry("t-0001", src).build();
    f.check().expect_at("E-CAPTURE", "error", "t-0001", src, "helia.capture");
    let src2 = "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\")\n#p.code(symbol: \"f\")\n";
    let g = TestProject::new().file("code/x.py", CODE).entry("t-0001", src2).build();
    g.check().expect("E-CAPTURE", "error");
}

/// Rcapture-02: `lines` and `between` together in one selector, an out-of-range line
/// selection and `rev:` on a plain path are E-CAPTURE.
#[test]
fn rcapture_02_invalid_selectors() {
    for (i, call) in [
        "helia.capture(\"code\", \"x.py\", lines: (1, 2), between: (\"a\", \"b\"))",
        "helia.capture(\"code\", \"x.py\", lines: (5, 99))",
        "helia.capture(\"code\", \"x.py\", rev: \"abc\")",
        "helia.capture(\"code\", \"nope.py\")",
    ]
    .iter()
    .enumerate()
    {
        let src = format!("#helia.meta(title: [Cap])\n#let s = {call}\n");
        let f = TestProject::new().file("code/x.py", CODE).entry("t-0001", &src).build();
        let d = f.check();
        assert!(d.has("E-CAPTURE"), "case {i} ({call}): {:?}", d.0);
    }
}

// ------------------------------------------------------------------ sources

/// S8-07, Mcaptures-09: unpinned local sources track the file's content: editing the
/// file changes the next build's text and hash.
#[test]
fn s8_07_unpinned_tracks_content() {
    let f = TestProject::new()
        .file("code/x.py", "one\n")
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\")\nT=#p.text.trim()|\n")
        .build();
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "T"), "one");
    f.write("code/x.py", "two\n");
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "T"), "two");
}

/// S8-08, Mcaptures-10: a `.git` directory means git: unpinned reads the working tree
/// (commit none), `rev:` resolves to a commit and reads the file at that commit.
#[test]
fn s8_08_git_working_tree_and_pinned() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Cap])
#let w = helia.capture("repo", "src/Main.agda")
#let p = helia.capture("repo", "src/Main.agda", rev: "v1")
#let q = helia.capture("repo", "src/Main.agda", rev: "main")
WC=#repr(w.commit)| WN=#w.text.split("\n").filter(l => l != "").len()| COMMIT=#p.commit| PR=#p.rev| PN=#p.text.split("\n").filter(l => l != "").len()| QC=#q.commit|
"#,
        )
        .build();
    let (c1, c2) = git_repo(&f, "repo");
    // Uncommitted working-copy change: unpinned sees it.
    std::fs::write(f.path("repo/src/Main.agda"), "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\n").unwrap();
    f.build(&[]);
    let t = text_of(&f, "t-0001");
    assert_eq!(field(&t, "WC"), "none");
    assert_eq!(field(&t, "WN"), "7");
    assert_eq!(field(&t, "COMMIT"), c1);
    assert_eq!(field(&t, "PR"), "v1");
    assert_eq!(field(&t, "PN"), "5");
    assert_eq!(field(&t, "QC"), c2);
}

/// S8-09, Mcaptures-11: a pinned git capture is immutable and cached forever: moving the
/// ref it names does not change it; deleting the repository does not break the build.
#[test]
fn s8_09_git_pinned_is_immutable() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"repo\", \"src/Main.agda\", rev: \"v1\")\nCOMMIT=#p.commit|\n",
        )
        .build();
    let (c1, _) = git_repo(&f, "repo");
    f.build(&[]);
    assert_eq!(field(&text_of(&f, "t-0001"), "COMMIT"), c1);
    git(&f.path("repo"), &["tag", "-f", "v1", "main"]);
    f.build(&[]);
    assert_eq!(field(&text_of(&f, "t-0001"), "COMMIT"), c1, "pinned resolution is cached forever");
}

/// S8-10, Mcaptures-12: a `.jj` directory means jujutsu; a pinned change ID resolves to a
/// commit at build: after rewriting the change, `commit` changes while `rev` does not.
#[test]
fn s8_10_jj_change_id_follows_rewrites() {
    if !have("jj") {
        eprintln!("jj not installed: skipping");
        return;
    }
    let f = TestProject::new().build();
    let out = helia_testing::run_script("make-jj-repo.sh", &[f.path("repo").as_str()]);
    let mut it = out.split_whitespace();
    let (change, commit) = (it.next().unwrap().to_string(), it.next().unwrap().to_string());
    f.write(
        "entries/t-0001.hel",
        format!(
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"repo\", \"src/Main.agda\", rev: \"{change}\")\nCOMMIT=#p.commit| PR=#p.rev|\n"
        ),
    );
    f.build(&[]);
    let t = text_of(&f, "t-0001");
    assert_eq!(field(&t, "COMMIT"), commit);
    assert_eq!(field(&t, "PR"), change);
    jj(&f.path("repo"), &["describe", "-r", &change, "-m", "reworded"]);
    f.build(&[]);
    let t = text_of(&f, "t-0001");
    assert_ne!(field(&t, "COMMIT"), commit, "the rewritten change has a new commit");
    assert_eq!(field(&t, "PR"), change);
}

/// S8-11, Mcaptures-13, Rcapture-03: a remote source must name a branch or commit
/// (E-CAPTURE otherwise); `helia build` never fetches: a branch resolves only after
/// `helia capture refresh`, and moves only on the next refresh; remotes are mirrored under
/// the store's `mirrors/` directory.
#[test]
fn s8_11_remote_sources_and_refresh() {
    let f = TestProject::new().build();
    let (_c1, c2) = git_repo(&f, "work");
    let url = helia_testing::run_script("make-bare-remote.sh", &[f.path("work").as_str(), f.path("bare.git").as_str()]);
    let url = url.trim().to_string();
    // No rev: E-CAPTURE.
    f.write(
        "entries/t-0001.hel",
        format!("#helia.meta(title: [Cap])\n#let r = helia.capture(\"{url}\", \"src/Main.agda\")\n"),
    );
    f.check().expect("E-CAPTURE", "error");
    // A branch before any refresh: not resolvable offline.
    f.write(
        "entries/t-0001.hel",
        format!("#helia.meta(title: [Cap])\n#let r = helia.capture(\"{url}\", \"src/Main.agda\", rev: \"main\")\nRC=#r.commit|\n"),
    );
    let d = f.check();
    assert!(d.has("E-CAPTURE"), "helia build/check must not fetch: {:?}", d.0);
    f.helia(&["capture", "refresh"]).ok();
    assert!(f.list(".store").iter().any(|p| p.starts_with("mirrors/")), "{:?}", f.list(".store"));
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "RC"), c2);
    // Advance the remote: the branch does not move until the next refresh.
    std::fs::write(f.path("work/src/Main.agda"), "new\n").unwrap();
    git(&f.path("work"), &["commit", "-qam", "three"]);
    git(&f.path("work"), &["push", "-q", f.path("bare.git").as_str(), "main"]);
    let c3 = git(&f.path("work"), &["rev-parse", "HEAD"]);
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "RC"), c2, "helia build never fetches");
    f.helia(&["capture", "refresh"]).ok();
    f.build(&[]).ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "RC"), c3);
}

// ------------------------------------------------------------------ url

/// S8-12, Mcaptures-14: `url` uses the `[captures] forge-url` template for the source
/// (keyed by the source string as written), with {commit}, {path}, {start}, {end}.
#[test]
fn s8_12_forge_url_template() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n[captures]\nforge-url = { \"repo\" = \"https://forge.example/r/blob/{commit}/{path}#L{start}-L{end}\" }\n",
        )
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"repo\", \"src/Main.agda\", rev: \"v1\", lines: (2, 3))\nU=#p.url|\n",
        )
        .build();
    let (c1, _) = git_repo(&f, "repo");
    f.build(&[]);
    assert_eq!(field(&text_of(&f, "t-0001"), "U"), format!("https://forge.example/r/blob/{c1}/src/Main.agda#L2-L3"));
}

// ------------------------------------------------------------------ staleness, hermeticity, facts

/// S8-13, Mcaptures-15: `stale` reports whether the working copy differs from the
/// stored snapshot; a stale capture is a warning W-STALE-CAPTURE and a
/// `capture-stale(id, path)` fact.
#[test]
fn s8_13_stale_capture_warning_and_fact() {
    let src = "#helia.meta(title: [Cap])\n#let p = helia.capture(\"repo\", \"src/Main.agda\", rev: \"v2\")\nS=#repr(p.stale)|\n";
    let f = TestProject::new().entry("t-0001", src).build();
    git_repo(&f, "repo");
    let (r, rep) = f.build_json(&[]);
    r.ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "S"), "false");
    assert!(!Diags::from_json(&rep["diagnostics"]).has("W-STALE-CAPTURE"));
    assert!(f.sidecar_facts("output", "t-0001").rel("capture-stale").is_empty());
    std::fs::write(f.path("repo/src/Main.agda"), "edited\n").unwrap();
    let (r, rep) = f.build_json(&[]);
    r.ok();
    assert_eq!(field(&text_of(&f, "t-0001"), "S"), "true");
    Diags::from_json(&rep["diagnostics"]).expect_at("W-STALE-CAPTURE", "warning", "t-0001", src, "helia.capture");
    assert!(f.sidecar_facts("output", "t-0001").has("capture-stale", &["t-0001", "src/Main.agda"]));
    // helia check --strict fails on the warning.
    let (r, _) = f.check_with(&["--strict"]);
    r.code(1);
}

/// S8-14, Mcaptures-16, Rcapture-04: the snapshot is stored at first resolution, so the
/// project builds after the repository is deleted (a fresh `helia` process, from the store),
/// with the same text; `stale` is then unknown (none).
#[test]
fn s8_14_snapshot_hermeticity() {
    let src = r#"#helia.meta(title: [Cap])
#let p = helia.capture("repo", "src/Main.agda", rev: "v1")
#let w = helia.capture("repo", "src/Main.agda")
PT=#repr(p.text)| WT=#repr(w.text)| PS=#repr(p.stale)|
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    git_repo(&f, "repo");
    f.build(&[]).ok();
    let before = text_of(&f, "t-0001");
    std::fs::remove_dir_all(f.path("repo")).unwrap();
    std::fs::remove_dir_all(f.path("output")).unwrap();
    let (r, rep) = f.build_json(&[]);
    r.ok();
    assert!(Diags::from_json(&rep["diagnostics"]).errors().is_empty());
    let after = text_of(&f, "t-0001");
    assert_eq!(field(&before, "PT"), field(&after, "PT"));
    assert_eq!(field(&before, "WT"), field(&after, "WT"));
    assert_eq!(field(&after, "PS"), "none");
}

/// S8-15, Mcaptures-17: each capture records `capture(id, source, path, rev, hash)`.
#[test]
fn s8_15_capture_fact() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry(
            "t-0001",
            "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\")\n#let g = helia.capture(\"repo\", \"src/Main.agda\", rev: \"v1\")\n",
        )
        .build();
    git_repo(&f, "repo");
    f.build(&[]).ok();
    let facts = f.sidecar_facts("output", "t-0001");
    let h = helia_core::Hash::of(CODE.as_bytes()).to_hex();
    assert!(facts.has("capture", &["t-0001", "code", "x.py", "", &h]), "{:?}", facts.rel("capture"));
    let v1 = "line 1\nline 2\nline 3\nline 4\nline 5\n";
    let hv1 = helia_core::Hash::of(v1.as_bytes()).to_hex();
    assert!(facts.has("capture", &["t-0001", "repo", "src/Main.agda", "v1", &hv1]), "{:?}", facts.rel("capture"));
}

/// S8-16: captures are build inputs with fingerprints: touching a captured file
/// re-elaborates only the capturing entry; a pinned capture is unaffected by
/// working-copy edits (beyond staleness).
#[test]
fn s8_16_captures_are_inputs() {
    let f = TestProject::new()
        .file("code/x.py", CODE)
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let p = helia.capture(\"code\", \"x.py\")\n#p.code()\n")
        .entry("t-0002", "#helia.meta(title: [Other])\nNo capture.\n")
        .build();
    let mut project = f.open();
    project.build(None);
    let _ = events(&project);
    f.write("code/x.py", "changed\n");
    project.apply_changes(&[f.path("code/x.py")]);
    project.build(None);
    let ev = events(&project);
    assert!(ev.contains(&"elab1:t-0001".to_string()), "{ev:?}");
    assert!(!ev.iter().any(|e| e.ends_with(":t-0002") && e.starts_with("elab")), "{ev:?}");
    assert!(f.read("output/t-0001.html").contains("changed"));
}

/// Mcaptures-18: the code-execution externs accept a capture record.
#[test]
fn mcaptures_18_code_externs_accept_captures() {
    let f = TestProject::new()
        .file("code/run.sh", "echo hi\n")
        .entry(
            "t-0001",
            "#import \"@base/shell\": shell\n#helia.meta(title: [Cap])\n#let c = helia.capture(\"code\", \"run.sh\")\nR=#shell(c)|\n",
        )
        .build();
    let rep = f.helia_env(&["build", "--json"], &[("HELIA_FAKE_TOOLS", "1")]).json();
    assert!(Diags::from_json(&rep["diagnostics"]).errors().is_empty(), "{rep}");
    assert!(field(&text_of(&f, "t-0001"), "R").starts_with("fake-shell "));
}
