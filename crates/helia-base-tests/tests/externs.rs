//! Smoke tests for the extern helper scripts in `base/bin`.
//!
//! By default every script runs in fake mode (`HELIA_FAKE_TOOLS=1`): no LaTeX,
//! KaTeX, Graphviz, Python or Agda is needed, output is a deterministic
//! function of stdin, and the scripts' failure paths are exercised. With
//! `--features real-tools` the same inputs go through the real toolchain.
//! The stdin strings below are what the `stdin` closures of the extern
//! declarations in `base/entries` produce.

use std::io::Write;
use std::process::{Command, Output, Stdio};

use helia_base_tests::base_bin;

fn run(script: &str, stdin: &str, fake: bool) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(base_bin().join(script));
    cmd.current_dir(dir.path())
        .env("TMPDIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The extern runner exports every `HELIA_X` also as `FX_X` (the scripts
    // whose bytes predate the rename read `FX_X`; see helia-extern). Mimic it.
    if fake {
        cmd.env("HELIA_FAKE_TOOLS", "1").env("FX_FAKE_TOOLS", "1");
    } else {
        cmd.env_remove("HELIA_FAKE_TOOLS").env_remove("FX_FAKE_TOOLS");
    }
    let mut child = cmd.spawn().unwrap_or_else(|e| panic!("{script}: {e}"));
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn ok(script: &str, stdin: &str, fake: bool) -> String {
    let out = run(script, stdin, fake);
    assert!(out.status.success(), "{script} failed ({}):\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("utf-8 output")
}

fn fails(script: &str, stdin: &str) -> String {
    let out = run(script, stdin, true);
    assert!(!out.status.success(), "{script} should fail on {stdin:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Same input, same output; different input, different output.
fn deterministic(script: &str, a: &str, b: &str) {
    assert_eq!(ok(script, a, true), ok(script, a, true), "{script} is not deterministic");
    assert_ne!(ok(script, a, true), ok(script, b, true), "{script} ignores its input");
}

// The `stdin` closures of the declarations, restated.
fn latex_stdin(src: &str, preamble: &str) -> String {
    format!("{preamble}\n\\begin{{document}}\n{src}\n\\end{{document}}")
}
fn katex_stdin(src: &str, display: bool, macros: &str) -> String {
    format!("{}{macros}\n{src}", if display { "%display\n" } else { "%inline\n" })
}
fn graphviz_stdin(src: &str, engine: &str) -> String {
    format!("{engine}\n{src}")
}
fn agda_stdin(code: &str, include_path: &str) -> String {
    format!("{include_path}\n{code}")
}

const PREAMBLE: &str = "\\documentclass[preview,border=2pt]{standalone}\n\\usepackage{tikz}";

#[test]
fn every_script_is_executable_and_honours_fake_mode() {
    for s in ["latex-to-svg", "katex-to-html", "graphviz-to-svg", "helia-shell", "helia-python", "agda-check"] {
        let p = base_bin().join(s);
        let text = std::fs::read_to_string(&p).unwrap();
        let shebang = text.lines().next().unwrap_or("");
        assert!(shebang.starts_with("#!") && shebang.ends_with("bash"), "{s}: not a bash script");
        assert!(text.contains("HELIA_FAKE_TOOLS") || text.contains("FX_FAKE_TOOLS"), "{s}: no fake mode");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert!(mode & 0o111 != 0, "{s}: not executable");
        }
    }
}

#[test]
fn latex_fake() {
    let out = ok("latex-to-svg", &latex_stdin("$x$", PREAMBLE), true);
    assert!(out.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{out}");
    assert!(out.contains("data-fake=\"latex\""));
    deterministic("latex-to-svg", &latex_stdin("a", PREAMBLE), &latex_stdin("b", PREAMBLE));
    assert!(fails("latex-to-svg", "no document here").contains("Missing \\begin{document}"));
}

#[test]
fn katex_fake() {
    let out = ok("katex-to-html", &katex_stdin("a<b", false, ""), true);
    assert!(out.contains("class=\"katex\""), "{out}");
    assert!(out.contains("a&lt;b"), "source is escaped: {out}");
    let display = ok("katex-to-html", &katex_stdin("a<b", true, ""), true);
    assert!(display.contains("katex-display"), "{display}");
    deterministic("katex-to-html", &katex_stdin("x", false, ""), &katex_stdin("y", false, ""));
    assert!(fails("katex-to-html", "%bogus\nx").contains("first line"));
}

#[test]
fn graphviz_fake() {
    let out = ok("graphviz-to-svg", &graphviz_stdin("digraph { a -> b }", "dot"), true);
    assert!(out.starts_with("<svg"), "{out}");
    assert!(out.contains("data-engine=\"dot\""));
    let neato = ok("graphviz-to-svg", &graphviz_stdin("graph { a -- b }", "neato"), true);
    assert!(neato.contains("data-engine=\"neato\""));
    deterministic("graphviz-to-svg", &graphviz_stdin("digraph { a }", "dot"), &graphviz_stdin("digraph { b }", "dot"));
    assert!(fails("graphviz-to-svg", &graphviz_stdin("nodes and edges", "dot")).contains("syntax error"));
    assert!(fails("graphviz-to-svg", &graphviz_stdin("digraph {}", "rm -rf")).contains("unknown layout engine"));
}

#[test]
fn shell_fake() {
    let out = ok("helia-shell", "echo hello", true);
    assert!(out.starts_with("fake-shell "), "{out}");
    deterministic("helia-shell", "echo a", "echo b");
}

#[test]
fn shell_real_bash() {
    // bash is always available: run the real path too.
    assert_eq!(ok("helia-shell", "echo $((6 * 7))", false), "42\n");
    let out = run("helia-shell", "false\necho unreachable", false);
    assert!(!out.status.success(), "scripts run under -e");
}

#[test]
fn python_fake() {
    let out = ok("helia-python", "print(1)", true);
    assert!(out.starts_with("{\"fake\":\"python\",\"hash\":\""), "{out}");
    assert!(out.trim_end().ends_with("\"}"), "fake output is JSON: {out}");
    deterministic("helia-python", "print(1)", "print(2)");
}

#[test]
fn agda_fake() {
    let out = ok("agda-check", &agda_stdin("module Foo.Bar where\n", ""), true);
    assert!(out.starts_with("fake-agda: Foo.Bar OK "), "{out}");
    let scratch = ok("agda-check", &agda_stdin("data T : Set where", ""), true);
    assert!(scratch.starts_with("fake-agda: Scratch OK "), "default module name: {scratch}");
    deterministic("agda-check", &agda_stdin("module A where\n", ""), &agda_stdin("module B where\n", ""));
    assert!(fails("agda-check", &agda_stdin("module C where\n-- FAKE-TYPE-ERROR", "")).contains("type error"));
}

#[test]
fn missing_tool_is_a_clear_error() {
    let out = {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(base_bin().join("graphviz-to-svg"))
            .current_dir(dir.path())
            .env_remove("HELIA_FAKE_TOOLS")
            .env_remove("FX_FAKE_TOOLS")
            .env("HELIA_DOT", "helia-no-such-dot")
            .env("FX_DOT", "helia-no-such-dot")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"dot\ndigraph {}").unwrap();
        child.wait_with_output().unwrap()
    };
    assert_eq!(out.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));
}

/// The real toolchain: `cargo test -p helia-base-tests --features real-tools`.
#[cfg(feature = "real-tools")]
mod real {
    use super::*;

    #[test]
    fn latex_real() {
        let out = ok(
            "latex-to-svg",
            &latex_stdin("\\begin{tikzpicture}\\draw (0,0) -- (1,1);\\end{tikzpicture}", PREAMBLE),
            false,
        );
        assert!(out.contains("<svg"), "{out}");
    }

    #[test]
    fn katex_real() {
        let out = ok("katex-to-html", &katex_stdin("\\frac{a}{b}", true, "\\newcommand{\\RR}{\\mathbb{R}}"), false);
        assert!(out.contains("katex"), "{out}");
    }

    #[test]
    fn graphviz_real() {
        let out = ok("graphviz-to-svg", &graphviz_stdin("digraph { a -> b }", "dot"), false);
        assert!(out.contains("<svg"), "{out}");
    }

    #[test]
    fn python_real() {
        assert_eq!(ok("helia-python", "print(6 * 7)", false), "42\n");
        let json = ok("helia-python", "import json; print(json.dumps({'n': 3}))", false);
        assert_eq!(json.trim(), "{\"n\": 3}");
    }

    #[test]
    fn agda_real() {
        let out = ok("agda-check", &agda_stdin("module Unit where\ndata T : Set where\n  tt : T\n", ""), false);
        assert!(out.contains("Checking Unit (Unit.agda)"), "{out}");
        let bad = run("agda-check", &agda_stdin("module Bad where\nx : Set\nx = Set\n", ""), false);
        assert!(!bad.status.success());
    }
}
