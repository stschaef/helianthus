//! Determinism (clean builds are byte-identical; an incremental
//! build after a random edit sequence equals a clean build) and effects
//! scheduling (pages not needing a slow extern are written before it
//! finishes).

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{Event, Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn files(dir: &Utf8Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Utf8Path, d: &Utf8Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = d.read_dir_utf8() else { return };
        for e in rd.flatten() {
            if e.path().is_dir() {
                walk(root, e.path(), out);
            } else {
                out.insert(e.path().strip_prefix(root).unwrap().to_string(), std::fs::read(e.path()).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(dir, dir, &mut m);
    m
}

#[track_caller]
fn assert_same(a: &Utf8Path, b: &Utf8Path) {
    let fa = files(a);
    let fb = files(b);
    assert!(!fa.is_empty());
    assert_eq!(fa.keys().collect::<Vec<_>>(), fb.keys().collect::<Vec<_>>(), "same file list");
    for (k, v) in &fa {
        assert!(
            v == &fb[k],
            "{k} differs:\n--- a\n{}\n--- b\n{}",
            String::from_utf8_lossy(v),
            String::from_utf8_lossy(&fb[k])
        );
    }
}

fn clean_build(src: &Utf8Path, profile: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    for e in src.read_dir_utf8().unwrap().flatten() {
        let name = e.file_name();
        if name == "output" || name == ".store" {
            continue;
        }
        if e.path().is_dir() {
            helia_testing::copy_dir(e.path(), &root.join(name));
        } else {
            std::fs::copy(e.path(), root.join(name)).unwrap();
        }
    }
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some(profile));
    (tmp, root)
}

#[test]
fn clean_builds_are_byte_identical() {
    helia_testing::pin_time();
    for (fixture, profile) in [("minimal", "private"), ("minimal", "public"), ("build/incr", "public")] {
        let src = helia_testing::fixture_dir(fixture);
        let (_a, ra) = clean_build(&src, profile);
        let (_b, rb) = clean_build(&src, profile);
        let out = format!("output/{profile}");
        assert_same(&ra.join(&out), &rb.join(&out));
    }
}

/// xorshift for a reproducible edit sequence.
struct Rng(u32);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % n
    }
}

#[test]
fn incremental_equals_clean_after_random_edits() {
    helia_testing::pin_time();
    let (_tmp, root) = helia_testing::temp_fixture("build/incr");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let mut rng = Rng(0x2545f491);
    let notes: Vec<String> = (1..=12).map(|i| format!("entries/inc-{i:04}.hel")).collect();
    let mut next_new = 20;
    for step in 0..40 {
        let mut changed: Vec<Utf8PathBuf> = Vec::new();
        match rng.next(8) {
            0 => {
                let p = root.join(&notes[rng.next(notes.len())]);
                if p.exists() {
                    let s = std::fs::read_to_string(&p).unwrap();
                    std::fs::write(&p, s + &format!("\nStep {step} prose.\n")).unwrap();
                    changed.push(p);
                }
            }
            1 => {
                let p = root.join(&notes[rng.next(notes.len())]);
                if p.exists() {
                    let s = std::fs::read_to_string(&p).unwrap();
                    let tag = ["alpha", "beta", "gamma"][rng.next(3)];
                    let s = if s.contains("tags:") {
                        s.replacen("tags: (", &format!("tags: (\"{tag}\", "), 1)
                    } else {
                        s.replacen("#helia.meta(", &format!("#helia.meta(tags: (\"{tag}\",), "), 1)
                    };
                    std::fs::write(&p, s).unwrap();
                    changed.push(p);
                }
            }
            2 => {
                let p = root.join(&notes[rng.next(notes.len())]);
                let target = format!("inc-{:04}", 1 + rng.next(12));
                if p.exists() && root.join(format!("entries/{target}.hel")).exists() {
                    let s = std::fs::read_to_string(&p).unwrap();
                    std::fs::write(&p, s + &format!("\nSee #helia.link(\"{target}\").\n")).unwrap();
                    changed.push(p);
                }
            }
            3 => {
                let p = root.join("entries/inc-macros.hel");
                let s = std::fs::read_to_string(&p).unwrap();
                std::fs::write(
                    &p,
                    s.replace("[Hello, #name!]", &format!("[Hello {step}, #name!]"))
                        .replace(&format!("[Hello {}, #name!]", step.max(1) - 1), &format!("[Hello {step}, #name!]")),
                )
                .unwrap();
                changed.push(p);
            }
            4 => {
                let id = format!("inc-{next_new:04}");
                next_new += 1;
                let p = root.join(format!("entries/{id}.hel"));
                let target = format!("inc-{:04}", 1 + rng.next(9));
                std::fs::write(
                    &p,
                    format!("#helia.meta(title: [New {id}], tags: (\"beta\",))\n\nLinks #helia.link(\"{target}\").\n"),
                )
                .unwrap();
                changed.push(p);
            }
            5 => {
                let p = root.join("assets/pic.svg");
                let s = std::fs::read_to_string(&p).unwrap();
                std::fs::write(&p, s.replace("width=\"10\"", &format!("width=\"1{step}\""))).unwrap();
                changed.push(p);
            }
            6 => {
                let p = root.join("refs/refs.bib");
                let s = std::fs::read_to_string(&p).unwrap();
                std::fs::write(&p, s.replace("year = {2021}", "year = {2022}")).unwrap();
                changed.push(p);
            }
            _ => {
                let p = root.join("entries/inc-query.hel");
                let s = std::fs::read_to_string(&p).unwrap();
                let s = if s.contains("desc") {
                    s.replace(" desc", "")
                } else {
                    s.replace("order by ?X", "order by ?X desc")
                };
                std::fs::write(&p, s).unwrap();
                changed.push(p);
            }
        }
        f.apply_changes(&changed);
        if rng.next(3) == 0 {
            f.build(Some("public"));
        }
    }
    f.build(Some("public"));
    let (_c, clean) = clean_build(&root, "public");
    assert_same(&root.join("output/public"), &clean.join("output/public"));
}

#[test]
fn effects_scheduling_with_a_slow_extern() {
    helia_testing::pin_time();
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    std::fs::create_dir_all(root.join("entries")).unwrap();
    std::fs::write(
        root.join("helia.toml"),
        "[project]\nid-prefix = \"eff\"\ndefault-visibility = \"public\"\n[externs]\nconcurrency = 2\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/eff-ext.hel"),
        r#"#helia.meta(title: [Externs])
#let slow = helia.extern(name: "slow", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "sleep:1500"), stdin: (src) => src, stdout: "svg", timeout: 30))
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("entries/eff-slow.hel"),
        "#import \"eff-ext\": slow\n#helia.meta(title: [Slow])\n\nA slow island: #slow(\"x\")\n",
    )
    .unwrap();
    for n in ["eff-a", "eff-b"] {
        std::fs::write(root.join(format!("entries/{n}.hel")), format!("#helia.meta(title: [{n}])\n\nFast page.\n"))
            .unwrap();
    }
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    assert_eq!(r.externs_run, 1);
    let ev = f.take_events();
    let pos = |pred: &dyn Fn(&Event) -> bool| ev.iter().position(pred).unwrap_or_else(|| panic!("{ev:#?}"));
    let done = pos(&|e| matches!(e, Event::ExternDone(_)));
    let start = pos(&|e| matches!(e, Event::ExternStart(_)));
    let fast = pos(&|e| matches!(e, Event::Write(p) if p == "eff-a.html"));
    let slow = pos(&|e| matches!(e, Event::Write(p) if p == "eff-slow.html"));
    assert!(fast < start && start < done && done < slow, "{ev:#?}");
    let html = std::fs::read_to_string(root.join("output/eff-slow.html")).unwrap();
    assert!(html.contains("helia-island helia-svg") && !html.contains("helia-pending"), "{html}");
    // Second build: the result is cached, nothing runs.
    let r = f.build(None);
    assert_eq!(r.externs_run, 0);
    let mut g = Project::open_with(&root, opts()).unwrap();
    assert_eq!(g.build(None).externs_run, 0, "cached in the store across processes");
}

#[test]
fn deleted_output_is_rewritten_by_a_resident_project() {
    helia_testing::pin_time();
    let (_tmp, root) = helia_testing::temp_fixture("minimal");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("private"));
    let out = root.join("output/private");
    let before = files(&out);
    std::fs::remove_dir_all(&out).unwrap();
    f.build(Some("private"));
    let after = files(&out);
    assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
    assert!(before == after);
}
