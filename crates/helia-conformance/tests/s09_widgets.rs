//! Widgets: docs/manual/widgets.md, crates/helia-widgets/README.md.
//!
//! Test IDs: S9-NN, Mwidgets-NN, Rwidgets-NN. Widget persistence and
//! the calendar widget are being built elsewhere and are not tested here.

use std::os::unix::fs::PermissionsExt;

use helia_conformance::*;

const NIX_ESBUILD: &str = "/nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild";

/// The esbuild binary, or `None` (tests skip).
fn esbuild() -> Option<String> {
    let cands = [std::env::var("HELIA_ESBUILD").ok(), Some(NIX_ESBUILD.to_string()), Some("esbuild".to_string())];
    cands
        .into_iter()
        .flatten()
        .find(|c| std::process::Command::new(c).arg("--version").output().map(|o| o.status.success()).unwrap_or(false))
}

macro_rules! need_esbuild {
    () => {
        match esbuild() {
            Some(e) => e,
            None => {
                eprintln!("esbuild not available: skipping");
                return;
            }
        }
    };
}

const COUNTER_JS: &str =
    "export default function mount(el, props, slot) { el.textContent = 'count ' + props.start; }\n";

const WIDGET_ENTRY: &str = r#"#import "@base/widget": widget
#show: widget
#helia.meta(title: [Counter], widget: "counter", source: helia.asset("counter.js"))
#let counter(start: 0) = helia.widget("counter", (start: start))
"#;

fn project() -> TestProject {
    TestProject::new()
        .file("assets/counter.js", COUNTER_JS)
        .entry("t-0001", WIDGET_ENTRY)
        .entry(
            "t-0002",
            "#import \"t-0001\": counter\n#helia.meta(title: [Uses])\n#counter(start: 12)\n\n#helia.widget(\"counter\", (start: 3, s: \"<a&b>\"), [Fallback *text*.])\n",
        )
        .entry("t-0003", "#helia.meta(title: [Plain])\nNo widgets.\n")
}

fn build(f: &TempProject, esb: &str) -> Value {
    f.helia_env(&["build", "--json"], &[("HELIA_ESBUILD", esb)]).json()
}

/// An esbuild wrapper that logs each run to `<root>/esbuild.log`.
fn counting_esbuild(f: &TempProject, real: &str) -> (String, Utf8PathBuf) {
    let log = f.path("esbuild.log");
    let p = f.path("tools/esbuild");
    f.write("tools/esbuild", format!("#!/bin/sh\necho run >> '{log}'\nexec '{real}' \"$@\"\n"));
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    (p.to_string(), log)
}

fn runs(log: &Utf8Path) -> usize {
    std::fs::read_to_string(log).map(|s| s.lines().count()).unwrap_or(0)
}

// ------------------------------------------------------------------ mount element

/// S9-01, Mwidgets-01, Rwidgets-01: `helia.widget(name, props, body?)` emits a mount
/// element `<div class="helia-widget" data-widget=NAME data-props=JSON>` with the body
/// rendered as a slot child, and records `uses-widget(entry, name)`. (No esbuild needed.)
#[test]
fn s9_01_mount_element_and_uses_widget() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [W])\n#helia.widget(\"tetris\", (size: 12))\n\n#helia.widget(\"counter\", (start: 3), [Fallback *text*.])\n\nInline #helia.widget(\"dot\", (:)) here.\n",
        )
        .build();
    f.build(&[]);
    let html = f.read("output/t-0001.html");
    assert!(
        html.contains(r#"<div class="helia-widget" data-widget="tetris" data-props="{&quot;size&quot;:12}"></div>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"data-widget="counter" data-props="{&quot;start&quot;:3}">Fallback <strong>text</strong>."#),
        "{html}"
    );
    assert!(html.contains(r#"<span class="helia-widget" data-widget="dot""#), "inline position uses <span>: {html}");
    let facts = f.sidecar_facts("output", "t-0001");
    for n in ["tetris", "counter", "dot"] {
        assert!(facts.has("uses-widget", &["t-0001", n]), "{:?}", facts.rel("uses-widget"));
    }
}

/// Rwidgets-02: widget props must be JSON-representable; a function is E-WIDGET.
#[test]
fn rwidgets_02_props_must_be_json() {
    let src = "#helia.meta(title: [W])\n#helia.widget(\"x\", (f: x => x))\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-WIDGET", "error", "t-0001", src, "helia.widget");
}

/// S9-02, Mwidgets-02: a widget entry (base kind `widget`, fields `widget` and `source`)
/// emits `widget-source(name, asset-hash)`.
#[test]
fn s9_02_widget_source_fact() {
    let f = project().build();
    f.build(&[]);
    let facts = f.sidecar_facts("output", "t-0001");
    let h = helia_core::Hash::of(COUNTER_JS.as_bytes()).to_hex();
    assert!(facts.has("widget-source", &["counter", &h]), "{:?}", facts.rel("widget-source"));
    assert!(facts.has("kind", &["t-0001", "widget"]));
}

// ------------------------------------------------------------------ bundling

/// S9-03, Mwidgets-03, Rwidgets-03: the host bundles the widget's source with esbuild and
/// includes the bundle (manifest, modulepreload and runtime script) only on pages whose
/// `uses-widget` facts need it.
#[test]
fn s9_03_bundle_and_script_tags_only_where_used() {
    let esb = need_esbuild!();
    let f = project().build();
    let rep = build(&f, &esb);
    assert!(Diags::from_json(&rep["diagnostics"]).errors().is_empty(), "{rep}");
    let bundles: Vec<String> =
        f.list("output/widgets").into_iter().filter(|p| p.starts_with("counter-") && p.ends_with(".js")).collect();
    assert_eq!(bundles.len(), 1, "{:?}", f.list("output/widgets"));
    assert!(f.exists("output/widgets/runtime.js"));
    let bundle = f.read(&format!("output/widgets/{}", bundles[0]));
    assert!(bundle.contains("count "), "{bundle}");
    let user = f.read("output/t-0002.html");
    assert!(
        user.contains(&format!(
            r#"<script type="application/json" id="helia-widgets">{{"counter":"widgets/{}"}}</script>"#,
            bundles[0]
        )),
        "{user}"
    );
    assert!(user.contains(&format!(r#"<link rel="modulepreload" href="widgets/{}">"#, bundles[0])));
    assert!(user.contains(r#"<script type="module" src="widgets/runtime.js"></script>"#));
    let plain = f.read("output/t-0003.html");
    assert!(!plain.contains("widgets/runtime.js") && !plain.contains("helia-widgets"), "{plain}");
}

/// S9-04, Rwidgets-04: bundles are produced once per source hash: a second build does not
/// run esbuild, and two widgets with the same source share one esbuild run.
#[test]
fn s9_04_bundle_once_per_source_hash() {
    let real = need_esbuild!();
    let f = project()
        .file("assets/counter2.js", COUNTER_JS)
        .entry(
            "t-0004",
            "#import \"@base/widget\": widget\n#show: widget\n#helia.meta(title: [C2], widget: \"counter2\", source: helia.asset(\"counter2.js\"))\n",
        )
        .entry("t-0005", "#helia.meta(title: [U2])\n#helia.widget(\"counter2\", (start: 1))\n")
        .build();
    let (esb, log) = counting_esbuild(&f, &real);
    build(&f, &esb);
    assert_eq!(runs(&log), 1, "same source bytes: one esbuild run");
    assert!(f.list("output/widgets").iter().any(|p| p.starts_with("counter2-")), "{:?}", f.list("output/widgets"));
    build(&f, &esb);
    assert_eq!(runs(&log), 1, "second build: cached");
    // A fresh process after deleting the output: still cached (in the store).
    std::fs::remove_dir_all(f.path("output")).unwrap();
    build(&f, &esb);
    assert_eq!(runs(&log), 1);
    // Changing the source re-bundles.
    f.write("assets/counter.js", "export default function mount(el) { el.textContent = 'v2'; }\n");
    build(&f, &esb);
    assert_eq!(runs(&log), 2);
}

/// S9-05, Rwidgets-05: bundling errors are E-WIDGET diagnostics (on the declaring entry);
/// other pages are still written.
#[test]
fn s9_05_bundling_error_is_e_widget() {
    let esb = need_esbuild!();
    let f = project().build();
    f.write("assets/counter.js", "export default function mount( {{{ syntax error\n");
    let rep = build(&f, &esb);
    let d = Diags::from_json(&rep["diagnostics"]);
    let e = d.expect("E-WIDGET", "error");
    assert_eq!(e.entry.as_deref(), Some("t-0001"), "{:?}", e.raw);
    assert!(f.exists("output/t-0002.html") && f.exists("output/t-0003.html"));
}

/// Rwidgets-06: a missing esbuild binary is E-WIDGET.
#[test]
fn rwidgets_06_missing_esbuild_is_e_widget() {
    let f = project().build();
    let rep = build(&f, "/nonexistent/helia-no-esbuild");
    Diags::from_json(&rep["diagnostics"]).expect("E-WIDGET", "error");
}

/// Rwidgets-07: a used widget with no bundle is left out of the manifest (its mount
/// element stays, and the runtime shows an inline error).
#[test]
fn rwidgets_07_unbundled_widget_left_out_of_manifest() {
    let esb = need_esbuild!();
    let f = project()
        .entry(
            "t-0006",
            "#import \"t-0001\": counter\n#helia.meta(title: [G])\n#counter()\n#helia.widget(\"ghost\", (:))\n",
        )
        .build();
    build(&f, &esb);
    let html = f.read("output/t-0006.html");
    let start = html.find("id=\"helia-widgets\">").expect("manifest") + "id=\"helia-widgets\">".len();
    let manifest = &html[start..start + html[start..].find("</script>").unwrap()];
    assert!(manifest.contains("\"counter\"") && !manifest.contains("ghost"), "{manifest}");
    assert!(html.contains("data-widget=\"ghost\""));
}
