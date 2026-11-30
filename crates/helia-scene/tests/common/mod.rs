//! Shared helpers for helia-scene tests: a persistent typst world as the
//! scene host, and scene values written as helia code.
#![allow(dead_code)]

use std::sync::OnceLock;

use helia_core::Value;
use helia_extern::{TypstOpts, TypstWorld};
use helia_scene::{Host, Scene};

pub fn world() -> &'static TypstWorld {
    static W: OnceLock<TypstWorld> = OnceLock::new();
    W.get_or_init(|| TypstWorld::new(TypstOpts::default()))
}

/// The build's host: typst rendering in-process.
pub struct TypstHost;

impl Host for TypstHost {
    fn math(&self, src: &str, block: bool) -> Result<String, String> {
        world().render_math(src, block).map_err(|d| d.message)
    }
    fn fragment(&self, src: &str) -> Result<String, String> {
        world().render_fragment(src).map_err(|d| d.message)
    }
}

/// A host without typst (math fails; objects fall back to text).
pub struct NoTypst;

impl Host for NoTypst {
    fn math(&self, _: &str, _: bool) -> Result<String, String> {
        Err("no typst".into())
    }
    fn fragment(&self, _: &str) -> Result<String, String> {
        Err("no typst".into())
    }
}

/// Evaluate helia code to a value (closures included).
pub fn value(src: &str) -> Value {
    match helia_elab::eval_value(src) {
        Ok(v) => v,
        Err(d) => panic!("eval failed: {}\n{src}", d.message),
    }
}

/// A scene value from helia code for its `items` (and optional params).
pub fn spec(params: &str, items: &str) -> Value {
    value(&format!("(scene: 1, width: 8, height: 4.5, unit: 40, params: ({params}), items: ({items}))"))
}

pub fn compile(params: &str, items: &str) -> Scene {
    helia_scene::compile(&spec(params, items), &TypstHost).unwrap_or_else(|e| panic!("compile failed: {e}"))
}

pub fn compile_err(params: &str, items: &str) -> String {
    match helia_scene::compile(&spec(params, items), &TypstHost) {
        Ok(_) => panic!("expected a compile error"),
        Err(e) => e.0,
    }
}

/// Object constructors in raw dictionary form (what @base/scene builds).
pub fn circle(extra: &str) -> String {
    format!("(scene-obj: \"circle\", {extra})")
}
pub fn anim(kind: &str, target: &str, extra: &str) -> String {
    format!("(scene-anim: \"{kind}\", target: {target}, {extra})")
}

pub fn workspace() -> camino::Utf8PathBuf {
    camino::Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
