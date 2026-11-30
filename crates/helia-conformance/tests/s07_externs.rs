//! Externs: docs/manual/externs.md, crates/helia-extern/README.md.
//!
//! Test IDs: S7-NN, Mexterns-NN, Rextern-NN.

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

/// Write an executable script into the project.
fn script(f: &TempProject, rel: &str, body: &str) {
    f.write(rel, body);
    let p = f.path(rel);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A project-local `bin/count-extern` that logs each spawn to `<root>/spawns.log`
/// (outside the scratch dir: the environment of externs is cleared, so
/// `FAKE_EXTERN_LOG` does not reach them) and then runs `fake-extern`.
fn counting_bin(f: &TempProject) -> Utf8PathBuf {
    let log = f.path("spawns.log");
    script(f, "bin/count-extern", &format!("#!/bin/sh\necho \"$*\" >> '{log}'\nexec fake-extern \"$@\"\n"));
    log
}

fn spawns(log: &Utf8Path) -> Vec<String> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(str::to_string).collect()
}

fn clear(log: &Utf8Path) {
    let _ = std::fs::remove_file(log);
}

/// Recursive copy including dot-directories (`.store`).
fn copy_tree(src: &Utf8Path, dst: &Utf8Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        let p = Utf8PathBuf::from_path_buf(e.path()).unwrap();
        let to = dst.join(p.file_name().unwrap());
        let ft = e.file_type().unwrap();
        if ft.is_dir() {
            copy_tree(&p, &to);
        } else if ft.is_file() {
            std::fs::copy(&p, &to).unwrap();
        }
    }
}

const SVG_DECL: &str = r#"#let e = helia.extern(
  name: "e",
  args: (src: "string"),
  returns: "svg",
  run: (command: ("count-extern", "svg"), stdin: (src) => src, stdout: "svg", timeout: 10, network: false),
  version: "v1",
)
"#;

fn island_classes(html: &str) -> Vec<String> {
    html.match_indices("class=\"helia-island ")
        .map(|(i, _)| {
            let rest = &html[i + "class=\"".len()..];
            rest[..rest.find('"').unwrap()].to_string()
        })
        .collect()
}

// ------------------------------------------------------------------ declaring and calling

/// S7-01, Mexterns-01, Mexterns-02: an extern declared with every documented key is
/// called like a function; an `svg` result renders inline, and `uses-extern(entry, name)`
/// is recorded.
#[test]
fn s7_01_declare_all_keys_and_call() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Ext])
#let e = helia.extern(
  name: "diagram",
  args: (src: "string", n: "int", flag: "bool", data: "json", body: "content", x: "any"),
  returns: "svg",
  run: (
    command: ("count-extern", "svg"),
    stdin: (src, n, flag, data, body, x) => src + str(n) + repr(flag),
    stdout: "svg",
    timeout: 30,
    network: false,
    read-paths: (),
    files: (:),
  ),
  version: "diagram-1",
  trusted: false,
  concurrency: 2,
)
Here: #e(src: "a", n: 3, flag: true, data: (k: 1), body: [hi], x: none).
"#,
        )
        .build();
    let log = counting_bin(&f);
    let r = f.build(&[]);
    r.ok();
    let html = f.read("output/t-0001.html");
    assert_eq!(island_classes(&html), vec!["helia-island helia-svg"], "{html}");
    assert!(html.contains("<svg"), "{html}");
    assert!(html.contains("data-extern=\"diagram\""));
    assert_eq!(spawns(&log).len(), 1);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("uses-extern", &["t-0001", "diagram"]), "{:?}", facts.rel("uses-extern"));
}

/// Mexterns-03: an unknown `run` option is an error, not silently ignored.
#[test]
fn mexterns_03_unknown_run_option_is_an_error() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Ext])
#let e = helia.extern(name: "e", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern",), bogus: 1))
"#,
        )
        .build();
    f.check().expect("E-EXTERN", "error");
}

/// Mexterns-04: `run.command[0]` resolves under the project's `bin/` before `PATH`, and
/// base-library commands resolve under the base library's `bin/`.
#[test]
fn mexterns_04_command_resolution_order() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Ext])
#let t = helia.extern(name: "t", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text"))
#let s = helia.extern(name: "s", args: (src: "string"), returns: "text",
  run: (command: ("helia-shell",), stdin: (src) => src, stdout: "text"))
T=#t("x"). S=#s("echo hi").
"#,
        )
        .build();
    // A project-local `fake-extern` shadows the one on PATH.
    script(&f, "bin/fake-extern", "#!/bin/sh\ncat >/dev/null\nprintf project-bin\n");
    f.helia_env(&["build"], &[("HELIA_FAKE_TOOLS", "1")]).ok();
    let text = html_text(&f.read("output/t-0001.html"));
    assert!(text.contains("T=project-bin."), "{text}");
    assert!(text.contains("S=fake-shell "), "base bin/helia-shell in fake mode: {text}");
}

// ------------------------------------------------------------------ caching

/// S7-02, Mexterns-05: a result is cached; a second build (a fresh `helia` process) with
/// equal arguments does not spawn the command; a changed argument reruns only that call.
#[test]
fn s7_02_second_build_does_not_spawn() {
    let f = TestProject::new()
        .entry("t-0001", &format!("#helia.meta(title: [A])\n{SVG_DECL}\n#e(\"one\") #e(\"two\")\n"))
        .build();
    let log = counting_bin(&f);
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 2);
    clear(&log);
    let (_, rep) = f.build_json(&[]);
    assert_eq!(spawns(&log).len(), 0, "second build must not spawn");
    assert_eq!(rep["externs_run"], 0);
    // Delete the output: still no spawn (the cache is the store, not the output).
    std::fs::remove_dir_all(f.path("output")).unwrap();
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 0);
    f.write("entries/t-0001.hel", format!("#helia.meta(title: [A])\n{SVG_DECL}\n#e(\"one\") #e(\"three\")\n"));
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 1, "only the changed call reruns");
}

/// S7-03, Mexterns-06: bumping `version` reruns every call.
#[test]
fn s7_03_version_bump_reruns() {
    let f = TestProject::new()
        .entry("t-0001", &format!("#helia.meta(title: [A])\n{SVG_DECL}\n#e(\"one\") #e(\"two\")\n"))
        .build();
    let log = counting_bin(&f);
    f.build(&[]).ok();
    clear(&log);
    f.write(
        "entries/t-0001.hel",
        format!("#helia.meta(title: [A])\n{}\n#e(\"one\") #e(\"two\")\n", SVG_DECL.replace("\"v1\"", "\"v2\"")),
    );
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 2);
}

/// S7-04: the cache key includes the extern's declaration (here: its timeout) ...
#[test]
fn s7_04_declaration_change_reruns() {
    let f = TestProject::new().entry("t-0001", &format!("#helia.meta(title: [A])\n{SVG_DECL}\n#e(\"one\")\n")).build();
    let log = counting_bin(&f);
    f.build(&[]).ok();
    clear(&log);
    f.write(
        "entries/t-0001.hel",
        format!("#helia.meta(title: [A])\n{}\n#e(\"one\")\n", SVG_DECL.replace("timeout: 10", "timeout: 11")),
    );
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 1);
}

/// S7-05: ... and the resolved command path: the same command name resolving to another
/// file (a project-local `bin/fake-extern` shadowing PATH) reruns the call.
#[test]
fn s7_05_resolved_command_path_is_in_the_key() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [A])
#let t = helia.extern(name: "t", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text"))
R=#t("x").
"#,
        )
        .build();
    f.build(&[]).ok();
    let before = html_text(&f.read("output/t-0001.html"));
    script(&f, "bin/fake-extern", "#!/bin/sh\ncat >/dev/null\nprintf shadowed\n");
    f.build(&[]).ok();
    let after = html_text(&f.read("output/t-0001.html"));
    assert!(!before.contains("R=shadowed"), "{before}");
    assert!(after.contains("R=shadowed."), "a different resolved command must rerun: {after}");
}

/// S7-06, Mexterns-07: the cache lives in the store and travels with the project: a copy
/// of the project including `.store` in another directory (a "second machine") builds
/// without spawning, for a command at the same absolute path on both.
#[test]
fn s7_06_cold_build_elsewhere_uses_the_store() {
    // The counting command lives outside both projects, at one absolute path.
    let tools = TestProject::new().no_config().build();
    let log = counting_bin(&tools);
    let cmd = tools.path("bin/count-extern");
    let src = format!(
        r#"#helia.meta(title: [A])
#let t = helia.extern(name: "t", args: (src: "string"), returns: "svg",
  run: (command: ("{cmd}", "svg"), stdin: (src) => src))
#let j = helia.extern(name: "j", args: (src: "string"), returns: "json",
  run: (command: ("{cmd}", "json"), stdin: (src) => src))
#t("x") L=#j("y").len.
"#
    );
    let f = TestProject::new().entry("t-0001", &src).build();
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 2);
    clear(&log);
    let g = TestProject::new().no_config().build();
    for part in ["helia.toml", "entries", ".store"] {
        let src = f.path(part);
        if src.is_dir() {
            copy_tree(&src, &g.path(part));
        } else {
            std::fs::copy(&src, g.path(part)).unwrap();
        }
    }
    g.build(&[]).ok();
    assert_eq!(spawns(&log), Vec::<String>::new(), "cold build must not rerun");
    let html = g.read("output/t-0001.html");
    assert!(html.contains("helia-island helia-svg") && html_text(&html).contains("L=1."), "{html}");
}

/// S7-07, Mexterns-07: the same, for a command under the project's own `bin/`: the
/// resolved path differs between the two directories, but the manual promises that a
/// second machine does not rerun externs already rendered.
#[test]
fn s7_07_cold_build_elsewhere_project_bin_command() {
    let f = TestProject::new().entry("t-0001", &format!("#helia.meta(title: [A])\n{SVG_DECL}\n#e(\"one\")\n")).build();
    let log = counting_bin(&f);
    f.build(&[]).ok();
    assert_eq!(spawns(&log).len(), 1);
    clear(&log);
    let g = TestProject::new().no_config().build();
    for part in ["helia.toml", "entries", ".store", "bin"] {
        let src = f.path(part);
        if src.is_dir() {
            copy_tree(&src, &g.path(part));
        } else {
            std::fs::copy(&src, g.path(part)).unwrap();
        }
    }
    g.build(&[]).ok();
    assert_eq!(spawns(&log), Vec::<String>::new(), "second machine reran the extern");
}

/// S7-08, Rextern-01: failures are not cached: a failing extern reruns next build.
#[test]
fn s7_08_failures_are_not_cached() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [A])
#let bad = helia.extern(name: "bad", args: (src: "string"), returns: "svg",
  run: (command: ("count-extern", "fail"), stdin: (src) => src))
#bad("x")
"#,
        )
        .build();
    let log = counting_bin(&f);
    f.build(&[]);
    f.build(&[]);
    assert_eq!(spawns(&log).len(), 2);
}

// ------------------------------------------------------------------ scheduling

fn timing_bin(f: &TempProject) -> Utf8PathBuf {
    let log = f.path("timing.log");
    script(
        f,
        "bin/timed",
        &format!(
            "#!/bin/sh\necho \"s $(date +%s%N)\" >> '{log}'\nfake-extern \"$@\"\necho \"e $(date +%s%N)\" >> '{log}'\n"
        ),
    );
    log
}

fn max_overlap(log: &Utf8Path) -> usize {
    let mut ev: Vec<(u128, i32)> = std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|l| {
            let (k, t) = l.split_once(' ').unwrap();
            (t.parse().unwrap(), if k == "s" { 1 } else { -1 })
        })
        .collect();
    ev.sort();
    let (mut cur, mut max) = (0i32, 0i32);
    for (_, d) in ev {
        cur += d;
        max = max.max(cur);
    }
    max as usize
}

fn slow_calls(concurrency: &str) -> String {
    format!(
        r#"#helia.meta(title: [A])
#let s = helia.extern(name: "s", args: (src: "string"), returns: "svg",
  run: (command: ("timed", "sleep:400"), stdin: (src) => src){concurrency})
#s("1") #s("2") #s("3")
"#
    )
}

/// S7-09, Mexterns-08: externs run in parallel ...
#[test]
fn s7_09_externs_run_in_parallel() {
    let f = TestProject::new().entry("t-0001", &slow_calls("")).build();
    let log = timing_bin(&f);
    f.build(&[]).ok();
    assert!(max_overlap(&log) >= 2, "{}", std::fs::read_to_string(&log).unwrap());
}

/// S7-10, Mexterns-08: ... with a per-extern concurrency limit (`concurrency: 1`
/// serializes the runs of that extern).
#[test]
fn s7_10_per_extern_concurrency_limit() {
    let f = TestProject::new().entry("t-0001", &slow_calls(", concurrency: 1")).build();
    let log = timing_bin(&f);
    f.build(&[]).ok();
    assert_eq!(max_overlap(&log), 1, "{}", std::fs::read_to_string(&log).unwrap());
}

/// S7-11: externs run in the effects stage after elaboration; a missing result blocks
/// only the pages that need it: other pages are written before the slow extern even
/// starts, and the slow page is written after it finishes (no pending placeholder).
#[test]
fn s7_11_missing_result_blocks_only_its_pages() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Slow])
#let slow = helia.extern(name: "slow", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "sleep:1000"), stdin: (src) => src, timeout: 30))
A slow island: #slow("x")
"#,
        )
        .entry("t-0002", "#helia.meta(title: [Fast])\nFast page.\n")
        .build();
    let mut project = f.open();
    let rep = project.build(None);
    assert_eq!(rep.errors, 0, "{:#?}", rep.diagnostics);
    let ev = project.take_events();
    let pos =
        |pred: &dyn Fn(&helia_build::Event) -> bool| ev.iter().position(pred).unwrap_or_else(|| panic!("{ev:#?}"));
    let start = pos(&|e| matches!(e, helia_build::Event::ExternStart(_)));
    let done = pos(&|e| matches!(e, helia_build::Event::ExternDone(_)));
    let fast = pos(&|e| matches!(e, helia_build::Event::Write(p) if p == "t-0002.html"));
    let slow = pos(&|e| matches!(e, helia_build::Event::Write(p) if p == "t-0001.html"));
    assert!(fast < start && start < done && done < slow, "{ev:#?}");
    let html = f.read("output/t-0001.html");
    assert!(html.contains("helia-island helia-svg") && !html.contains("helia-pending"), "{html}");
}

// ------------------------------------------------------------------ result types

/// S7-12, Mexterns-09: every `returns` type renders: svg, html, text, json, png, asset.
#[test]
fn s7_12_every_return_type() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [Types])
#let mk(name, mode, returns, stdout) = helia.extern(name: name, args: (src: "string"), returns: returns,
  run: (command: ("fake-extern", mode), stdin: (src) => src, stdout: stdout))
#let s = mk("s", "svg", "svg", "svg")
#let h = mk("h", "html", "html", "html")
#let png = mk("p", "png", "png", "png")
#let a = mk("a", "svg", "asset", "asset:svg")
#let t = mk("t", "text", "text", "text")
#let j = mk("j", "json", "json", "json")
#s("1") #h("2") #png("3") #a("4")

T=#t("5"). J=#j("abcd").len.
"#,
        )
        .build();
    let r = f.build(&[]);
    r.ok();
    let html = f.read("output/t-0001.html");
    let cls = island_classes(&html);
    for k in ["helia-svg", "helia-html", "helia-png", "helia-asset"] {
        assert!(cls.iter().any(|c| c.ends_with(k)), "{k} missing in {cls:?}\n{html}");
    }
    assert!(html.contains("data:image/png;base64,"), "png inlined");
    let text = html_text(&html);
    assert!(text.contains("J=4."), "json is data: {text}");
    let t = text.split("T=").nth(1).unwrap();
    assert_eq!(t.find('.'), Some(64), "text is the hash string: {t}");
}

/// S7-13, Mexterns-10: the checker types call sites: argument types are checked
/// statically (E-TYPE) and dynamically (E-EXTERN-ARGS), and a `text` result is a
/// string (adding an int to it is a type error).
#[test]
fn s7_13_checker_types_call_sites() {
    let src = r#"#helia.meta(title: [A])
#let t = helia.extern(name: "t", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text"))
#t(3)
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    d.expect_at("E-EXTERN-ARGS", "error", "t-0001", src, "t(3)");
    let src2 = r#"#helia.meta(title: [A])
#let t = helia.extern(name: "t", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text"))
#(t("x") + 1)
"#;
    let g = TestProject::new().entry("t-0001", src2).build();
    let d = g.check();
    assert!(d.has("E-TYPE"), "{:?}", d.codes());
}

/// S7-14, Mexterns-11: unknown argument names and missing arguments are E-EXTERN-ARGS.
#[test]
fn s7_14_extern_args_errors() {
    let src = r#"#helia.meta(title: [A])
#let t = helia.extern(name: "t", args: (src: "string", n: "int"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src, n) => src, stdout: "text"))
#t(src: "x", n: 1, extra: 2)

#t(src: "y")
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    d.expect_at("E-EXTERN-ARGS", "error", "t-0001", src, "extra: 2");
    assert!(d.with_code("E-EXTERN-ARGS").len() >= 2 || d.has("E-ARITY") || d.has("E-TYPE"), "{:?}", d.codes());
}

/// S7-15, Mexterns-12: `svg` and `html` results are sanitized unless the extern is
/// `trusted`.
#[test]
fn s7_15_sanitization_unless_trusted() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [A])
#let h = helia.extern(name: "h", args: (src: "string"), returns: "html",
  run: (command: ("fake-extern", "html"), stdin: (src) => src))
#let s = helia.extern(name: "s", args: (src: "string"), returns: "svg",
  run: (command: ("evil-svg",), stdin: (src) => src))
#h("<b onclick=\"steal()\">bold</b><script>alert(1)</script>") #s("x")
"#,
        )
        .entry(
            "t-0002",
            r#"#helia.meta(title: [B])
#let h = helia.extern(name: "h", args: (src: "string"), returns: "html", trusted: true,
  run: (command: ("fake-extern", "html"), stdin: (src) => src))
#let s = helia.extern(name: "s", args: (src: "string"), returns: "svg", trusted: true,
  run: (command: ("evil-svg",), stdin: (src) => src))
#h("<b onclick=\"steal()\">bold</b><script>alert(1)</script>") #s("x")
"#,
        )
        .build();
    script(
        &f,
        "bin/evil-svg",
        "#!/bin/sh\ncat >/dev/null\nprintf '<svg xmlns=\"http://www.w3.org/2000/svg\"><script>evil()</script><rect onload=\"evil()\" width=\"1\" height=\"1\"/></svg>'\n",
    );
    f.build(&[]).ok();
    let a = f.read("output/t-0001.html");
    let body = &a[a.find("helia-body").unwrap()..];
    assert!(!body.contains("alert(1)") && !body.contains("steal()") && !body.contains("evil()"), "{body}");
    assert!(body.contains("<b>bold</b>") || body.contains(">bold<"), "{body}");
    assert!(body.contains("<rect"), "{body}");
    let b = f.read("output/t-0002.html");
    assert!(b.contains("<script>alert(1)</script>"), "trusted html verbatim: {b}");
    assert!(b.contains("<script>evil()</script>"), "trusted svg verbatim");
}

/// S7-16, Mexterns-13: `json` and `text` results are language data awaited in the first
/// pass: they can feed metadata and therefore facts.
#[test]
fn s7_16_data_results_feed_facts() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#let j = helia.extern(name: "j", args: (src: "string"), returns: "json",
  run: (command: ("fake-extern", "json"), stdin: (src) => src))
#let t = helia.extern(name: "t", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text"))
#helia.meta(title: [A], tags: (j("computed-tag").stdin, t("x").slice(0, 8)))
"#,
        )
        .entry(
            "t-0002",
            "#helia.meta(title: [B])\n#let r = helia.query(\"?X -: tag ?X \\\"computed-tag\\\"\")\nN=#r.len().\n",
        )
        .build();
    f.build(&[]).ok();
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("tag", &["t-0001", "computed-tag"]), "{:?}", facts.rel("tag"));
    assert_eq!(facts.rel("tag").len(), 2);
    assert!(html_text(&f.read("output/t-0002.html")).contains("N=1."));
}

// ------------------------------------------------------------------ sandbox

/// S7-17, Mexterns-14, Rextern-02: path discipline: an argv mentioning an absolute path
/// outside the scratch dir is E-SANDBOX (before spawning); declaring it in `read-paths`
/// allows it; declared `files` are materialized in the scratch dir (the cwd).
#[test]
fn s7_17_sandbox_path_discipline() {
    let f = TestProject::new().build();
    f.write("secret/s.txt", "top secret");
    let dir = f.path("secret");
    let file = f.path("secret/s.txt");
    let src = format!(
        r#"#helia.meta(title: [A])
#let bad = helia.extern(name: "bad", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "read:{file}"), stdin: (src) => src, stdout: "text"))
#let ok = helia.extern(name: "ok", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "read:{file}"), stdin: (src) => src, stdout: "text", read-paths: ("{dir}",)))
#let inp = helia.extern(name: "inp", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "read:in.txt"), stdout: "text", files: ("in.txt": "src")))
#let dots = helia.extern(name: "dots", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "read:../x"), stdin: (src) => src, stdout: "text"))
B=#bad("x"). OK=#ok("y"). IN=#inp("materialized input"). D=#dots("z").
"#
    );
    f.write("entries/t-0001.hel", &src);
    let d = f.check();
    d.expect_at("E-SANDBOX", "error", "t-0001", &src, "bad(\"x\")");
    d.expect_at("E-SANDBOX", "error", "t-0001", &src, "dots(\"z\")");
    assert_eq!(d.with_code("E-SANDBOX").len(), 2, "{:?}", d.0);
    f.build(&[]);
    let text = html_text(&f.read("output/t-0001.html"));
    assert!(text.contains("OK=top secret."), "{text}");
    assert!(text.contains("IN=materialized input."), "{text}");
}

// ------------------------------------------------------------------ failures

/// S7-18, Mexterns-15: a failing extern (nonzero exit) is E-EXTERN on the calling entry at
/// the call site; the page renders with an error placeholder (`helia-error`), other pages
/// are written, and the build is not aborted (exit 1 = errors reported, not 2).
#[test]
fn s7_18_failure_is_a_diagnostic_and_placeholder() {
    let src = r#"#helia.meta(title: [A])
#let bad = helia.extern(name: "bad", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "fail"), stdin: (src) => src))
Before #bad("q") after.
"#;
    let f = TestProject::new().entry("t-0001", src).entry("t-0002", "#helia.meta(title: [B])\nFine.\n").build();
    let (r, rep) = f.build_json(&[]);
    r.code(1);
    let d = Diags::from_json(&rep["diagnostics"]);
    d.expect_at("E-EXTERN", "error", "t-0001", src, "bad(\"q\")");
    let html = f.read("output/t-0001.html");
    assert!(html.contains("helia-island helia-error"), "{html}");
    assert!(html_text(&html).contains("after."));
    assert!(f.exists("output/t-0002.html"));
}

/// S7-19, Mexterns-15: a data (`json`/`text`) extern's timeout and malformed output are
/// E-EXTERN-TIMEOUT and E-EXTERN-OUTPUT at the call site.
#[test]
fn s7_19_data_extern_timeout_and_output_codes() {
    let src = r#"#helia.meta(title: [A])
#let tj = helia.extern(name: "tj", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "sleep:3000"), stdin: (src) => src, stdout: "text", timeout: 1))
#let gj = helia.extern(name: "gj", args: (src: "string"), returns: "json",
  run: (command: ("fake-extern", "garbage"), stdin: (src) => src))
#let fj = helia.extern(name: "fj", args: (src: "string"), returns: "json",
  run: (command: ("fake-extern", "fail"), stdin: (src) => src))
A #tj("d") B #gj("c") C #fj("e")
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    let t0 = Instant::now();
    let (r, rep) = f.build_json(&[]);
    assert!(t0.elapsed() < Duration::from_secs(20));
    r.code(1);
    let d = Diags::from_json(&rep["diagnostics"]);
    d.expect_at("E-EXTERN-TIMEOUT", "error", "t-0001", src, "tj(\"d\")");
    d.expect_at("E-EXTERN-OUTPUT", "error", "t-0001", src, "gj(\"c\")");
    d.expect_at("E-EXTERN", "error", "t-0001", src, "fj(\"e\")");
    assert!(f.exists("output/t-0001.html"));
}

/// S7-20, Mexterns-15, Rextern-03: a rendering (`svg`) extern's timeout and malformed
/// output are E-EXTERN-TIMEOUT and E-EXTERN-OUTPUT, with an error placeholder.
#[test]
fn s7_20_render_extern_timeout_and_output_codes() {
    let src = r#"#helia.meta(title: [A])
#let slow = helia.extern(name: "slow", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "sleep:3000"), stdin: (src) => src, timeout: 1))
#let gar = helia.extern(name: "gar", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "garbage"), stdin: (src) => src))
A #slow("a") B #gar("b")
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    let (r, rep) = f.build_json(&[]);
    r.code(1);
    let html = f.read("output/t-0001.html");
    assert_eq!(count(&html, "helia-island helia-error"), 2, "{html}");
    let d = Diags::from_json(&rep["diagnostics"]);
    d.expect_at("E-EXTERN-TIMEOUT", "error", "t-0001", src, "slow(\"a\")");
    d.expect_at("E-EXTERN-OUTPUT", "error", "t-0001", src, "gar(\"b\")");
}

/// S7-21: under `helia check`, an extern failure fails (exit nonzero): data externs.
#[test]
fn s7_21_helia_check_fails_on_data_extern_failure() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [A])
#let fj = helia.extern(name: "fj", args: (src: "string"), returns: "json",
  run: (command: ("fake-extern", "fail"), stdin: (src) => src))
#fj("e")
"#,
        )
        .build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect("E-EXTERN", "error");
}

/// S7-22: under `helia check`, a failing rendering extern is reported too.
#[test]
fn s7_22_helia_check_fails_on_render_extern_failure() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [A])
#let bad = helia.extern(name: "bad", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "fail"), stdin: (src) => src))
#bad("e")
"#,
        )
        .build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect("E-EXTERN", "error");
}

// ------------------------------------------------------------------ in-process typst

/// S7-23, Mexterns-16, Rextern-04: `$...$` renders through the in-process typst-math
/// extern to SVG with class-based coloring (currentColor, not black), glyph outlines and
/// no embedded fonts; inline vs block classes.
#[test]
fn s7_23_typst_math_svg() {
    let f = TestProject::new()
        .config(&format!("{}\n[math]\nhtml = \"svg\"\n", helia_conformance::DEFAULT_CONFIG))
        .entry("t-0001", "#helia.meta(title: [M])\nInline $x^2$ here.\n\n$ sum_i i $\n")
        .build();
    f.build(&[]).ok();
    let html = f.read("output/t-0001.html");
    assert!(html.contains("helia-math-svg helia-math-inline"), "{html}");
    assert!(html.contains("helia-math-svg helia-math-block"), "{html}");
    let body = &html[html.find("helia-math-svg").unwrap()..];
    assert!(body.contains("currentColor"));
    assert!(!body.contains("fill=\"#000000\"") && !body.contains("fill=\"#000\""), "no hardcoded black");
    assert!(!body.contains("@font-face") && !body.contains("<font") && !body.contains("font-family"));
    assert!(body.contains("em\""), "size in em");
}

/// S7-24, Mexterns-17: the in-process `typst` extern renders a full typst fragment to SVG.
#[test]
fn s7_24_typst_fragment_extern() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r##"#helia.meta(title: [T])
#let ty = helia.extern(name: "typst", args: (src: "string"), returns: "svg", run: "typst")
#ty("#rect(width: 1cm, height: 1cm)")
"##,
        )
        .build();
    f.build(&[]).ok();
    let html = f.read("output/t-0001.html");
    assert!(html.contains("helia-typst-svg"), "{html}");
}

/// S7-25, Mexterns-18: a missing typst package with network off is a diagnostic
/// (E-PACKAGE), promptly, not a hang.
#[test]
fn s7_25_missing_package_is_e_package() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r##"#helia.meta(title: [T])
#let ty = helia.extern(name: "typst", args: (src: "string"), returns: "svg", run: "typst")
#ty("#import \"@preview/helia-definitely-missing:0.1.0\": *\nhi")
"##,
        )
        .build();
    let t0 = Instant::now();
    let (r, rep) = f.build_json(&[]);
    assert!(t0.elapsed() < Duration::from_secs(30));
    r.code(1);
    let d = Diags::from_json(&rep["diagnostics"]);
    d.expect("E-PACKAGE", "error");
}

/// S7-26: the not-a-hang half of S7-25 (holds today): the build finishes promptly with an
/// error diagnostic mentioning the package and an error placeholder.
#[test]
fn s7_26_missing_package_does_not_hang() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r##"#helia.meta(title: [T])
#let ty = helia.extern(name: "typst", args: (src: "string"), returns: "svg", run: "typst")
#ty("#import \"@preview/helia-definitely-missing:0.1.0\": *\nhi")
"##,
        )
        .build();
    let t0 = Instant::now();
    let (r, rep) = f.build_json(&[]);
    assert!(t0.elapsed() < Duration::from_secs(30));
    r.code(1);
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(d.errors().iter().any(|e| e.message.contains("helia-definitely-missing")), "{:?}", d.0);
    assert!(f.read("output/t-0001.html").contains("helia-error"));
}

// ------------------------------------------------------------------ base externs

/// Mexterns-19, Mexterns-21: the base externs run through `helia build` under
/// `HELIA_FAKE_TOOLS=1` (deterministic stand-ins), with the documented result types; a
/// `json` result (python-json) feeds a fact.
#[test]
fn mexterns_19_base_externs_fake_tools() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#import "@base/shell": shell
#import "@base/python": python, python-json
#import "@base/graphviz": dot, graphviz
#import "@base/latex": latex
#import "@base/katex": katex
#import "@base/agda-check": agda-check
#let stats = python-json(```py
print(1)
```)
#helia.meta(title: [Base], tags: (stats.fake,))
SH=#shell(```sh
echo hi
```). PY=#python(```py
print(2)
```). AG=#agda-check(```agda
module M where
```).

#dot(```dot
digraph { a -> b }
```)

#graphviz(src: "graph { a -- b }", engine: "neato")

#latex(src: "x", preamble: "\\documentclass{standalone}")

#katex("x^2")
"#,
        )
        .build();
    let rep = f.helia_env(&["build", "--json"], &[("HELIA_FAKE_TOOLS", "1")]).json();
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(d.errors().is_empty(), "{:#?}", d.0);
    let html = f.read("output/t-0001.html");
    let text = html_text(&html);
    assert!(text.contains("SH=fake-shell "), "{text}");
    assert!(text.contains("PY={\"fake\":\"python\""), "{text}");
    assert!(text.contains("AG=fake-agda: M OK"), "{text}");
    let cls = island_classes(&html);
    assert_eq!(cls.iter().filter(|c| c.ends_with("helia-svg")).count(), 3, "{cls:?}");
    assert!(cls.iter().any(|c| c.ends_with("helia-html")), "{cls:?}");
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("tag", &["t-0001", "python"]), "python-json result fed a fact");
    for n in ["shell", "python", "python-json", "graphviz", "latex", "katex", "agda-check"] {
        assert!(facts.has("uses-extern", &["t-0001", n]), "{n}: {:?}", facts.rel("uses-extern"));
    }
}

/// Mexterns-22: "Functions that take code accept a string, a raw block or a capture
/// record": plain strings.
#[test]
fn mexterns_22_base_functions_accept_strings() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#import "@base/shell": shell
#import "@base/python": python
#import "@base/agda-check": agda-check
#helia.meta(title: [Base])
SH=#shell("echo hi"). PY=#python("print(2)"). AG=#agda-check("module M where").
"#,
        )
        .build();
    let rep = f.helia_env(&["build", "--json"], &[("HELIA_FAKE_TOOLS", "1")]).json();
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(d.errors().is_empty(), "{:#?}", d.0);
}

/// Mexterns-23: ... and a raw block for `tex(src)`.
#[test]
fn mexterns_23_tex_accepts_raw_block() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#import \"@base/latex\": tex\n#helia.meta(title: [T])\n#tex(```latex\n\\begin{tikzcd} A \\end{tikzcd}\n```)\n",
        )
        .build();
    let rep = f.helia_env(&["build", "--json"], &[("HELIA_FAKE_TOOLS", "1")]).json();
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(d.errors().is_empty(), "{:#?}", d.0);
    assert!(f.read("output/t-0001.html").contains("helia-island helia-svg"));
}

/// Mexterns-24: the manual's base-extern example (`#dot(```dot` + newline + `digraph { .. }```)`, and
/// `python-json(```\nimport json; ..```)`) builds without errors under fake tools.
#[test]
fn mexterns_24_manual_base_extern_example() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#import \"@base/graphviz\": dot\n#helia.meta(title: [T])\n#dot(```dot\ndigraph { q0 -> q1 [label=\"a\"] }\n```)\n",
        )
        .build();
    let rep = f.helia_env(&["build", "--json"], &[("HELIA_FAKE_TOOLS", "1")]).json();
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(d.errors().is_empty(), "{:#?}", d.0);
}

/// Mexterns-20: a base extern whose tool is missing exits 127 with a message naming it,
/// which surfaces as an E-EXTERN diagnostic.
#[test]
fn mexterns_20_missing_tool_exits_127() {
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/python\": python\n#helia.meta(title: [P])\n#python(```py\nprint(1)\n```)\n")
        .build();
    let r = f.helia_env(&["build", "--json"], &[("HELIA_PYTHON", "helia-no-such-python")]);
    let d = Diags::from_json(&r.json()["diagnostics"]);
    let e = d.expect("E-EXTERN", "error");
    let all = e.raw.to_string();
    assert!(all.contains("127") && all.contains("helia-no-such-python"), "{all}");
}

/// S7-27 (T0: diagnostics carry code, severity and span): a failing command extern called
/// as a block (its own paragraph) is reported at its call site.
#[test]
fn s7_27_block_island_failure_has_a_span() {
    let src = r#"#helia.meta(title: [A])
#let bad = helia.extern(name: "bad", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "fail"), stdin: (src) => src))

#bad("block")
"#;
    let f = TestProject::new().entry("t-0001", src).build();
    let (_, rep) = f.build_json(&[]);
    let d = Diags::from_json(&rep["diagnostics"]);
    d.expect_at("E-EXTERN", "error", "t-0001", src, "bad(\"block\")");
}

/// S7-28 (T0): a failing in-process `typst` island is reported at its call site too.
#[test]
fn s7_28_typst_island_failure_has_a_span() {
    let src = r##"#helia.meta(title: [T])
#let ty = helia.extern(name: "typst", args: (src: "string"), returns: "svg", run: "typst")
Inline #ty("#undefined-fn()") here.
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    let (_, rep) = f.build_json(&[]);
    let d = Diags::from_json(&rep["diagnostics"]);
    assert!(!d.errors().is_empty(), "{rep}");
    let e = d.errors()[0];
    assert!(e.range.is_some() && e.line.is_some(), "{:?}", e.raw);
    d.expect_at(&e.code.clone(), "error", "t-0001", src, "ty(\"#undefined-fn()\")");
}
