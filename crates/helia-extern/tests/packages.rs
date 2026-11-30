//! T6: typst packages in typst islands: offline behaviour, fetching
//! (with dependencies) and rendering real packages from the registry.
//!
//! The tests that need the network download into a cache shared between
//! runs (`<workspace>/target/typst-packages-test`, or
//! `HELIA_TEST_PACKAGE_CACHE`), so only the first run downloads. They skip
//! (with a message) when the registry cannot be reached or `HELIA_OFFLINE=1`.

use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use helia_core::{ExternRequest, ExternResult, ExternSpec, Value, codes};
use helia_extern::svg::strip_ids;
use helia_extern::{ExternRunner, RunnerConfig, TypstOpts, TypstWorld, fetch_package};
use helia_store::Store;

const CETZ: &str = "@preview/cetz:0.4.2";
const FLETCHER: &str = "@preview/fletcher:0.5.8";
const PHYSICA: &str = "@preview/physica:0.9.8";

/// A commutative square in fletcher (the base library's documentation
/// example).
pub const SQUARE: &str = r#"#import "@preview/fletcher:0.5.8": diagram, node, edge
#diagram(cell-size: 14mm, $
  A edge(f, ->) edge("d", g, ->) & B edge("d", h, ->) \
  C edge(k, ->) & D
$)"#;

/// An adjunction F ⊣ G between categories C and D.
pub const ADJUNCTION: &str = r#"#import "@preview/fletcher:0.5.8": diagram, node, edge
#diagram(spacing: 18mm, $
  cal(C) edge(F, "->", bend: #35deg) edge(G, "<-", bend: #(-35deg), label-side: #right) & cal(D)
$, node((0.5, 0), $bot$, stroke: none))"#;

/// A small cetz drawing: axes, a circle and a labelled point.
pub const CETZ_DRAWING: &str = r#"#import "@preview/cetz:0.4.2": canvas, draw
#canvas({
  import draw: *
  line((-1.5, 0), (1.5, 0), mark: (end: ">"))
  line((0, -1.5), (0, 1.5), mark: (end: ">"))
  circle((0, 0), radius: 1)
  line((0, 0), (0.7071, 0.7071))
  content((0.9, 0.9), $e^(i theta)$)
})"#;

/// Package math (physica) is available inside an island.
pub const PHYSICA_MATH: &str = r#"#import "@preview/physica:0.9.8": *
$ dv(f, x) = lim_(h -> 0) (f(x + h) - f(x)) / h, quad pdv(g, x, y) $"#;

fn shared_cache() -> Utf8PathBuf {
    let dir = match std::env::var("HELIA_TEST_PACKAGE_CACHE") {
        Ok(d) => Utf8PathBuf::from(d),
        Err(_) => Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/typst-packages-test"),
    };
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Fetch the test packages into the shared cache; `None` (skip) when the
/// registry is unreachable.
fn fetched() -> Option<Utf8PathBuf> {
    if std::env::var("HELIA_OFFLINE").is_ok_and(|v| v == "1") {
        eprintln!("HELIA_OFFLINE=1: skipping registry test");
        return None;
    }
    let cache = shared_cache();
    for p in [CETZ, FLETCHER, PHYSICA] {
        if let Err(d) = fetch_package(p, &cache) {
            eprintln!("cannot fetch {p} ({d}); skipping registry test");
            return None;
        }
    }
    Some(cache)
}

fn offline_world(cache: Utf8PathBuf) -> TypstWorld {
    TypstWorld::new(TypstOpts { package_cache: Some(cache), allow_network: false, ..Default::default() })
}

/// A stable summary of a rendered island: root attributes and element counts.
fn summary(svg: &str) -> String {
    let svg = strip_ids(svg);
    let head_end = svg.find('>').unwrap();
    let head = &svg[..head_end];
    let attr = |k: &str| {
        let pat = format!(" {k}=\"");
        head.find(&pat).map(|i| {
            let rest = &head[i + pat.len()..];
            rest[..rest.find('"').unwrap()].to_string()
        })
    };
    // Sizes to 0.1em: sub-percent drift (glyph metrics, the cetz version
    // fletcher resolves) is not what this snapshot is about.
    let dim = |k: &str| {
        attr(k).map(|v| {
            v.strip_suffix("em").and_then(|n| n.parse::<f64>().ok()).map_or(v.clone(), |n| format!("{n:.1}em"))
        })
    };
    let count = |tag: &str| svg.matches(&format!("<{tag}")).count();
    format!(
        "class={:?} width={:?} height={:?} role={:?}\npaths={} groups={} uses={} currentColor={} black={}",
        attr("class"),
        dim("width"),
        dim("height"),
        attr("role"),
        count("path"),
        count("g"),
        count("use"),
        svg.matches("currentColor").count() > 0,
        svg.contains("#000000"),
    )
}

fn check_themed(name: &str, svg: &str) {
    assert!(svg.starts_with("<svg class=\"helia-typst-svg\""), "{name}: {}", &svg[..svg.len().min(200)]);
    assert!(svg.contains("currentColor"), "{name}: black should follow the text colour");
    assert!(!svg.contains("#000000"), "{name}: black left in the SVG");
    let s = summary(svg);
    assert!(s.contains("em\""), "{name}: size in em: {s}");
}

#[test]
fn missing_package_offline_is_e_package_with_fetch_hint() {
    let t = tempfile::tempdir().unwrap();
    let cache = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    let w = offline_world(cache);
    let start = Instant::now();
    let d = w.render_fragment(&format!("#import \"{CETZ}\": canvas\n#canvas({{}})")).unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(5), "must fail fast, took {:?}", start.elapsed());
    assert_eq!(d.code, codes::E_PACKAGE, "{d:?}");
    let notes = d.notes.join("\n");
    assert!(notes.contains("helia typst fetch"), "{notes}");
    assert!(notes.contains(CETZ), "names the package: {notes}");
}

#[test]
fn fetch_brings_dependencies() {
    let Some(cache) = fetched() else { return };
    // fletcher imports cetz (a version of its own choosing): fetching
    // fletcher alone must make it render offline.
    let deps = helia_extern::packages::package_imports(&cache.join("preview/fletcher/0.5.8"));
    assert!(deps.iter().any(|d| d.name == "cetz"), "fletcher depends on cetz: {deps:?}");
    for d in deps.iter().filter(|d| d.namespace == "preview") {
        assert!(cache.join(format!("preview/{}/{}", d.name, d.version)).is_dir(), "dependency {d} fetched");
    }
}

#[test]
fn real_packages_render_offline_from_the_cache() {
    let Some(cache) = fetched() else { return };
    let w = offline_world(cache);
    let mut snap = String::new();
    for (name, src) in [
        ("cetz-drawing", CETZ_DRAWING),
        ("fletcher-square", SQUARE),
        ("fletcher-adjunction", ADJUNCTION),
        ("physica-math", PHYSICA_MATH),
    ] {
        let svg = w.render_fragment(src).unwrap_or_else(|d| panic!("{name}: {d}\n{:?}", d.notes));
        check_themed(name, &svg);
        snap.push_str(&format!("{name}: {}\n", summary(&svg)));
    }
    insta::assert_snapshot!("package_islands", snap);
}

#[test]
fn cached_second_render_is_fast() {
    let Some(cache) = fetched() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(Utf8PathBuf::from_path_buf(tmp.path().join("store")).unwrap()).unwrap();
    let cfg = RunnerConfig {
        typst: TypstOpts { package_cache: Some(cache), allow_network: false, ..Default::default() },
        ..Default::default()
    };
    let runner = ExternRunner::new(store.clone(), cfg.clone());
    let req = ExternRequest::new(ExternSpec::typst_fragment(), vec![("src".into(), Value::str(SQUARE))], None);
    let t0 = Instant::now();
    let first = runner.run(&req).unwrap();
    let cold = t0.elapsed();
    assert!(matches!(first, ExternResult::Svg(_)));
    // Same runner: in-memory memo.
    let t1 = Instant::now();
    assert_eq!(runner.run(&req).unwrap(), first);
    let warm = t1.elapsed();
    // A new runner on the same store (a later build): store hit, no typst.
    let again = ExternRunner::new(store, cfg);
    let t2 = Instant::now();
    assert_eq!(again.cached(&req), Some(first));
    let stored = t2.elapsed();
    eprintln!("fletcher square: cold {cold:?}, memo {warm:?}, store {stored:?}");
    assert!(warm < Duration::from_millis(50), "memoized render took {warm:?}");
    assert!(stored < Duration::from_millis(50), "store lookup took {stored:?}");
    assert!(warm * 5 < cold.max(Duration::from_millis(10)), "cached {warm:?} vs cold {cold:?}");
}

/// `$...$` in an entry is plain typst math without imports: package math
/// functions only work inside an island (documented in @base/typst).
#[test]
fn package_functions_are_not_available_in_plain_math() {
    let w = TypstWorld::new(TypstOpts::default());
    let d = w.render_math("dv(f, x)", false).unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
    assert!(d.message.contains("unknown variable"), "{d}");
}
