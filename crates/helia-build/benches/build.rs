//! Criterion benchmarks (see `bench/README.md`):
//! cold build of synthetic-700 with a warm store, one prose edit, one tag
//! edit affecting query pages, and a cold build of `fixtures/minimal`.

use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use helia_build::Project;

fn synthetic() -> Option<(tempfile::TempDir, camino::Utf8PathBuf)> {
    helia_testing::pin_time();
    let src = helia_testing::fixture_dir("synthetic-700/project");
    if !src.join("entries").is_dir() {
        eprintln!("run `node fixtures/synthetic-700/generate.mjs` first");
        return None;
    }
    let (tmp, root) = helia_testing::temp_fixture("synthetic-700/project");
    // Warm the store (math results).
    Project::open(&root).unwrap().build(Some("public"));
    Some((tmp, root))
}

fn benches(c: &mut Criterion) {
    let mut g = c.benchmark_group("build");
    g.sample_size(10).measurement_time(Duration::from_secs(10));
    if let Some((_tmp, root)) = synthetic() {
        g.bench_function("synthetic-700/cold-warm-store", |b| {
            b.iter(|| {
                let _ = std::fs::remove_dir_all(root.join("output"));
                let mut f = Project::open(&root).unwrap();
                f.build(Some("public"))
            })
        });
        let mut f = Project::open(&root).unwrap();
        f.build(Some("public"));
        let p = root.join("entries/syn-00A0.hel");
        let base = std::fs::read_to_string(&p).unwrap();
        let mut i = 0u64;
        g.bench_function("synthetic-700/prose-edit", |b| {
            b.iter(|| {
                i += 1;
                std::fs::write(&p, format!("{base}\nEdit {i}.\n")).unwrap();
                f.apply_changes(&[&p]);
                f.build(Some("public"))
            })
        });
        let q = root.join("entries/syn-00B0.hel");
        let base_q = std::fs::read_to_string(&q).unwrap();
        let tagged = base_q.replacen("tags: (", "tags: (\"parsing\", ", 1);
        let mut on = false;
        g.bench_function("synthetic-700/tag-edit", |b| {
            b.iter(|| {
                on = !on;
                std::fs::write(&q, if on { &tagged } else { &base_q }).unwrap();
                f.apply_changes(&[&q]);
                f.build(Some("public"))
            })
        });
    }
    let (_t, min) = helia_testing::temp_fixture("minimal");
    let fake = helia_testing::fake_extern_path();
    let opts =
        helia_build::ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() };
    Project::open_with(&min, opts.clone()).unwrap().build(Some("private"));
    g.bench_function("minimal/cold-warm-store", |b| {
        b.iter(|| {
            let _ = std::fs::remove_dir_all(min.join("output"));
            Project::open_with(&min, opts.clone()).unwrap().build(Some("private"))
        })
    });
    g.finish();
}

criterion_group!(build, benches);
criterion_main!(build);
