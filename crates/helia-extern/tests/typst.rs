//! T6: the persistent typst world — math corpus, fragments, packages,
//! diagnostics, PDF compilation.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use helia_core::{DateTime, codes};
use helia_extern::svg::strip_ids;
use helia_extern::{TypstOpts, TypstWorld};

fn world() -> &'static TypstWorld {
    static W: OnceLock<TypstWorld> = OnceLock::new();
    W.get_or_init(|| TypstWorld::new(TypstOpts::default()))
}

/// `(formula, block)` pairs from `fixtures/externs/math-corpus.txt`.
pub fn corpus() -> Vec<(String, bool)> {
    let text = std::fs::read_to_string(helia_testing::fixture_dir("externs").join("math-corpus.txt")).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix("block:") {
            Some(b) => (b.to_string(), true),
            None => (l.to_string(), false),
        })
        .collect()
}

fn check_svg(svg: &str, block: bool) {
    assert!(svg.starts_with("<svg class=\"helia-math-svg helia-math-"), "{svg}");
    assert!(svg.contains(if block { "helia-math-block" } else { "helia-math-inline" }));
    assert!(svg.contains("fill=\"currentColor\""), "class-based colouring: {svg}");
    assert!(!svg.contains("#000000"), "no fixed black: {svg}");
    // Glyphs are outlines: no fonts, styles, raster images or text nodes.
    for banned in ["@font-face", "<style", "<image", "<text", "<font", "data:"] {
        assert!(!svg.contains(banned), "{banned} in {svg}");
    }
    let root = &svg[..svg.find('>').unwrap()];
    assert!(root.contains("em\" height=\"") && root.contains("width=\""), "{root}");
    assert_eq!(root.contains("vertical-align"), !block, "{root}");
}

#[test]
fn corpus_renders_with_themable_svg() {
    let w = world();
    let corpus = corpus();
    assert!(corpus.len() >= 60);
    let mut failures = Vec::new();
    for (src, block) in &corpus {
        match w.render_math(src, *block) {
            Ok(svg) => check_svg(&svg, *block),
            Err(d) => failures.push(format!("{src}: {d}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn math_snapshot() {
    let w = world();
    let mut out = String::new();
    for (src, block) in corpus().iter().filter(|(s, _)| {
        ["x^2", "f: A -> B", "sum_(i=0)^n i = (n(n+1))/2"].contains(&s.as_str()) || s.starts_with("(a + b)^n")
    }) {
        out.push_str(&format!("== {src} (block: {block})\n{}\n\n", strip_ids(&w.render_math(src, *block).unwrap())));
    }
    insta::assert_snapshot!(out);
}

#[test]
fn ids_are_deterministic_and_unique_per_svg() {
    let w = world();
    let a = w.render_math("x + y", false).unwrap();
    assert_eq!(a, w.render_math("x + y", false).unwrap());
    let b = w.render_math("x + z", false).unwrap();
    let id = |s: &str| s.split("id=\"").nth(1).unwrap().split('-').next().unwrap().to_string();
    assert_ne!(id(&a), id(&b), "different formulas get different id prefixes");
}

#[test]
fn inline_baseline_alignment() {
    let w = world();
    let va = |s: &str| -> f64 {
        let svg = w.render_math(s, false).unwrap();
        let i = svg.find("vertical-align: ").unwrap() + "vertical-align: ".len();
        svg[i..].split("em").next().unwrap().parse().unwrap()
    };
    // `x` has no descender; `y` descends; a big fraction descends more.
    assert!(va("x").abs() < 0.05, "{}", va("x"));
    assert!(va("y") < -0.1, "{}", va("y"));
    assert!(va("1/(1 + 1/x)") < va("y"));
}

#[test]
fn typst_errors_are_diagnostics() {
    let w = world();
    let d = w.render_math("#undefined-function(1)", false).unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
    assert!(d.message.contains("unknown variable"), "{d}");
    assert!(d.message.contains("at 1:2"), "positions are relative to the user source: {d}");
    let d = w.render_fragment("#let x = ").unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
    let d = w.render_math("a $ b", false).unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
}

#[test]
fn missing_package_offline_is_a_diagnostic_not_a_hang() {
    let t = tempfile::tempdir().unwrap();
    let cache = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    let w = TypstWorld::new(TypstOpts { package_cache: Some(cache), allow_network: false, ..Default::default() });
    let start = Instant::now();
    let d = w.render_fragment("#import \"@preview/definitely-missing:0.1.0\": *\nhi").unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(d.code, codes::E_PACKAGE, "{d:?}");
    assert!(d.notes.iter().any(|n| n.contains("helia typst fetch")));
}

#[test]
fn packages_from_the_cache() {
    let t = tempfile::tempdir().unwrap();
    let cache = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    let dir = cache.join("preview/greet/0.1.0");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("typst.toml"),
        "[package]\nname = \"greet\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\nauthors = [\"x\"]\nlicense = \"MIT\"\ndescription = \"x\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("lib.typ"), "#let greet(n) = [Hello, #n!]\n#let sq(x) = $#x^2$").unwrap();
    let w = TypstWorld::new(TypstOpts { package_cache: Some(cache.clone()), ..Default::default() });
    let svg = w.render_fragment("#import \"@preview/greet:0.1.0\": greet\n#greet[world]").unwrap();
    assert!(svg.contains("helia-typst-svg"));
    // Also through package_dirs.
    let w2 = TypstWorld::new(TypstOpts { package_dirs: vec![cache], ..Default::default() });
    w2.render_math("#import \"@preview/greet:0.1.0\": sq\n sq(y)", false).unwrap();
}

#[test]
fn no_filesystem_access_from_typst() {
    let w = world();
    let d = w.render_fragment("#read(\"/etc/passwd\")").unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
    let d = w.render_fragment("#read(\"../../../../etc/passwd\")").unwrap_err();
    assert_eq!(d.code, codes::E_TYPST);
}

#[test]
fn virtual_files_and_pdf() {
    let w = TypstWorld::new(TypstOpts::default());
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\"/></svg>";
    w.add_file("img/a.svg", svg.as_bytes().to_vec());
    assert!(w.has_file("/img/a.svg"));
    let now: DateTime = "2026-09-24T12:00:00".parse().unwrap();
    let src = "#set document(title: [T])\n= Hello\n#image(\"img/a.svg\", width: 1cm)\n#datetime.today().display()";
    let a = w.compile_pdf(src, now).unwrap();
    let b = w.compile_pdf(src, now).unwrap();
    assert!(a.starts_with(b"%PDF"));
    assert_eq!(a, b, "deterministic with a pinned date");
    let later: DateTime = "2027-01-01T00:00:00".parse().unwrap();
    assert_ne!(a, w.compile_pdf(src, later).unwrap(), "the date is taken from `now`");
    let errs = w.compile_pdf("#image(\"missing.png\")", now).unwrap_err();
    assert!(errs.iter().all(|d| d.code == codes::E_TYPST));
}

#[test]
fn fragments_and_multiple_pages() {
    let w = world();
    let one = w.render_fragment("Some *strong* text and $x^2$.").unwrap();
    assert!(one.starts_with("<svg class=\"helia-typst-svg\""));
    assert!(one.contains("currentColor"));
    let two = w.render_fragment("A #pagebreak() B").unwrap();
    assert!(two.contains("helia-typst-svg"));
}

#[test]
fn shared_across_threads() {
    let w = world().clone();
    std::thread::scope(|s| {
        for t in 0..4 {
            let w = w.clone();
            s.spawn(move || {
                for i in 0..20 {
                    w.render_math(&format!("x_({t}) + y^({i})"), false).unwrap();
                }
            });
        }
    });
}

#[test]
fn fonts_are_the_configured_set() {
    let w = world();
    // Only the embedded typst-assets fonts unless font dirs are configured.
    let embedded = typst_assets::fonts().count();
    assert_eq!(w.font_count(), embedded);
    let fam = w.font_families();
    assert!(fam.iter().any(|f| f.contains("new computer modern math")), "{fam:?}");
}
