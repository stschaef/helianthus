//! Literate runners with the base helper scripts in fake mode
//! (`HELIA_FAKE_TOOLS=1`, base/README.md): deterministic and tool-free. Checks
//! that runner build steps are `asset` externs cached by content (a second
//! build, and a fresh process on the same store, never recompile), that
//! artifacts are copied to the output and linked relatively, and that
//! checker errors map back to chunk lines.

use helia_build::{Event, Project};
use helia_core::EntryId;

/// Pins the time and holds fake mode for the rest of the test.
fn setup() -> crate::tools::Fake {
    helia_testing::pin_time();
    crate::tools::fake()
}

fn extern_starts(f: &Project) -> usize {
    f.take_events().iter().filter(|e| matches!(e, Event::ExternStart(_))).count()
}

#[test]
fn runner_build_steps_are_cached_assets() {
    let _tools = setup();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let errs: Vec<_> = r.diagnostics.iter().filter(|d| d.is_error()).map(|d| f.render_diagnostic(d)).collect();
    assert!(errs.is_empty(), "{errs:#?}");
    // agda-js (Greet.agda) and c-wasm (shout.c) ran once each.
    assert_eq!(extern_starts(&f), 2);
    let out = root.join("output/public");
    let assets: Vec<String> = std::fs::read_dir(out.join("assets"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let wasm = assets.iter().find(|a| a.ends_with(".wasm")).expect("wasm artifact");
    let js = assets.iter().find(|a| a.ends_with(".js")).expect("js artifact");
    assert_eq!(std::fs::read(out.join("assets").join(wasm)).unwrap(), b"\0asm\x01\0\0\0");
    assert!(
        std::fs::read_to_string(out.join("assets").join(js)).unwrap().starts_with("console.log(\"fake-agda-js: Greet ")
    );
    let p4 = std::fs::read_to_string(out.join("lit-0004.html")).unwrap();
    assert!(p4.contains(&format!("href=\"assets/{wasm}\"")), "relative artifact link inside the runner slot");

    // Rebuild: nothing recompiles.
    let r = f.build(Some("public"));
    assert_eq!(r.errors, 0);
    assert_eq!(extern_starts(&f), 0);
    // A fresh process on the same store: still cached.
    drop(f);
    let mut f = Project::open(&root).unwrap();
    f.build(Some("public"));
    assert_eq!(extern_starts(&f), 0);

    // Changing the program recompiles exactly that artifact.
    let p = root.join("entries/lit-0004.hel");
    std::fs::write(&p, std::fs::read_to_string(&p).unwrap().replace("toupper", "tolower")).unwrap();
    f.apply_changes(&[&p]);
    f.build(Some("public"));
    assert_eq!(extern_starts(&f), 1);
}

#[test]
fn failed_build_step_is_a_diagnostic_and_the_chunk_renders() {
    let _tools = setup();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let p = root.join("entries/lit-0004.hel");
    std::fs::write(&p, std::fs::read_to_string(&p).unwrap().replace("return 0;", "return 0; /* FAKE-COMPILE-ERROR */"))
        .unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let d: Vec<_> = r.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].diagnostic.code, "E-EXTERN");
    assert_eq!(d[0].entry.as_ref().map(EntryId::as_str), Some("lit-0004"));
    let page = std::fs::read_to_string(root.join("output/public/lit-0004.html")).unwrap();
    assert!(
        page.contains("helia-chunk-code") && page.contains("helia-island helia-error"),
        "code and error placeholder"
    );
}

#[test]
fn checker_errors_map_to_chunk_lines() {
    let _tools = setup();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let p = root.join("entries/lit-0002.hel");
    let src =
        std::fs::read_to_string(&p).unwrap().replace("double zero = zero", "double zero = zero -- FAKE-TYPE-ERROR");
    std::fs::write(&p, &src).unwrap();
    let mut f = Project::open(&root).unwrap();
    let c = f.check(false);
    let d: Vec<_> = c.diagnostics.iter().filter(|d| d.diagnostic.code == "E-CHUNK-CHECK").collect();
    assert_eq!(d.len(), 1, "{:#?}", c.diagnostics);
    assert_eq!(d[0].entry.as_ref().map(EntryId::as_str), Some("lit-0002"));
    let r = d[0].diagnostic.span.as_ref().unwrap().range.clone();
    assert_eq!(&src[r], "double zero = zero -- FAKE-TYPE-ERROR");
    assert!(d[0].diagnostic.message.contains("[FakeError]"), "{}", d[0].diagnostic.message);
}
