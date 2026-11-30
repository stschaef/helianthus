//! The helia-runner widget's worker under node: the JS engine, the WASI shim on
//! real zig-compiled modules (committed under fixtures/literate/wasm), a
//! freshly compiled C program (needs zig), and Agda compiled to JavaScript
//! (needs agda). Tests needing a missing tool print a note and pass.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn have(cmd: &str, arg: &str) -> bool {
    Command::new(cmd).arg(arg).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// The worker as helia ships it inside the widget bundle, extracted again, so
/// the test covers what browsers get.
fn worker_file(dir: &Path) -> PathBuf {
    let src = helia_widgets::builtin_source("helia-runner").unwrap();
    let start = src.find("const WORKER_SRC = ").unwrap() + "const WORKER_SRC = ".len();
    let end = src[start..].find(";\n").unwrap() + start;
    let worker: String = serde_json::from_str(&src[start..end]).unwrap();
    assert_eq!(worker, helia_widgets::HELIA_RUNNER_WORKER_JS);
    let p = dir.join("worker.js");
    std::fs::write(&p, worker).unwrap();
    p
}

fn node(args: &[&str]) -> (bool, String, String) {
    let t = root().join("crates/helia-widgets/tests/runner_worker.mjs");
    let o = Command::new("node").arg(t).args(args).output().expect("node");
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

fn run_case(args: &[&str]) -> serde_json::Value {
    let (ok, out, err) = node(args);
    assert!(ok, "node {args:?} failed:\n{out}\n{err}");
    serde_json::from_str(out.trim().lines().last().unwrap()).unwrap()
}

fn helper(name: &str, input: &str) -> std::process::Output {
    let mut c = Command::new(root().join("base/bin").join(name))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

#[test]
fn js_engine() {
    if !have("node", "--version") {
        eprintln!("node not found; skipping");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let w = worker_file(d.path());
    run_case(&[w.to_str().unwrap(), "js"]);
}

#[test]
fn wasi_shim_runs_compiled_hello_and_stdin_echo() {
    if !have("node", "--version") {
        eprintln!("node not found; skipping");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let w = worker_file(d.path());
    let wasm = root().join("fixtures/literate/wasm");
    run_case(&[w.to_str().unwrap(), "wasi-hello", wasm.join("hello.wasm").to_str().unwrap()]);
    run_case(&[w.to_str().unwrap(), "wasi-echo", wasm.join("echo.wasm").to_str().unwrap()]);
}

#[test]
fn c_to_wasm_then_wasi_shim() {
    let zig = std::env::var("HELIA_ZIG").unwrap_or_else(|_| "zig".into());
    if !have("node", "--version") || !have(&zig, "version") {
        eprintln!("node or zig not found; skipping");
        return;
    }
    let src = std::fs::read_to_string(root().join("fixtures/literate/wasm/echo.c")).unwrap();
    let o = helper("c-to-wasm", &format!("-Os\n{src}"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(o.stdout.starts_with(b"\0asm"));
    let d = tempfile::tempdir().unwrap();
    let wasm = d.path().join("echo.wasm");
    std::fs::write(&wasm, &o.stdout).unwrap();
    let w = worker_file(d.path());
    let r = run_case(&[w.to_str().unwrap(), "wasi-file", wasm.to_str().unwrap(), "one\ntwo\n"]);
    assert_eq!(r["stdout"], "ONE\nTWO\n2 lines\n");
}

#[test]
fn c_to_wasm_missing_zig_is_exit_127() {
    let o = Command::new(root().join("base/bin/c-to-wasm"))
        .env("HELIA_ZIG", "/nonexistent/zig")
        // The runner passes `HELIA_X` also as `FX_X`, the name this script reads.
        .env("FX_ZIG", "/nonexistent/zig")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&o.stderr).contains("not found"));
}

pub const AGDA_HELLO: &str = r#"module Hello where

open import Agda.Builtin.String
open import Agda.Builtin.Unit
open import Agda.Builtin.IO
open import Agda.Builtin.Nat

postulate putStrLn : String → IO ⊤
{-# COMPILE JS putStrLn = s => cb => { process.stdout.write(s + "\n"); cb(0); } #-}

postulate showNat : Nat → String
{-# COMPILE JS showNat = n => n.toString() #-}

main : IO ⊤
main = putStrLn (primStringAppend "hello from agda, 6 * 7 = " (showNat (6 * 7)))
"#;

#[test]
fn agda_to_js_runs_in_the_worker() {
    let agda = std::env::var("HELIA_AGDA").unwrap_or_else(|_| "agda".into());
    if !have("node", "--version") || !have(&agda, "--version") {
        eprintln!("node or agda not found; skipping");
        return;
    }
    let o = helper("agda-to-js", &format!("\n{AGDA_HELLO}"));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let d = tempfile::tempdir().unwrap();
    let js = d.path().join("hello.js");
    std::fs::write(&js, &o.stdout).unwrap();
    let w = worker_file(d.path());
    let r = run_case(&[w.to_str().unwrap(), "script", js.to_str().unwrap()]);
    assert_eq!(r["stdout"], "hello from agda, 6 * 7 = 42\n", "{r}");
    assert_eq!(r["code"], 0);
}
