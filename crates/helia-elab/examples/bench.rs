//! Elaborate a whole fixture project (both passes, cold) and report timings.
//!
//! `cargo run --release -p helia-elab --example bench -- synthetic-700`

#[path = "../tests/common/project_host.rs"]
mod project_host;

use helia_core::{Pass, Target};

fn main() {
    let name = std::env::args().nth(1).unwrap_or_else(|| "synthetic-700".into());
    let rounds: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(3);
    if std::env::var("HELIA_BENCH_ERRORS").is_ok() {
        let host = project_host::ProjectHost::for_fixture(&name);
        show_errors(&host);
        return;
    }
    if let Ok(entry) = std::env::var("HELIA_BENCH_ENTRY") {
        let host = project_host::ProjectHost::for_fixture(&name);
        let id = helia_core::EntryId::new(&entry);
        let src = host.sources[&id].clone();
        let _ = host.pass1(&id);
        for check_types in [true, false] {
            let opts = helia_elab::ElabOptions { check_types, ..Default::default() };
            let n = 2000;
            let t = std::time::Instant::now();
            for _ in 0..n {
                let _ = helia_elab::elaborate_with(&host, &id, &src, Pass::Facts, &opts);
            }
            println!("{entry} check_types={check_types}: {:?}/elab", t.elapsed() / n);
        }
        let t = std::time::Instant::now();
        for _ in 0..2000 {
            let _ = helia_elab::infer(&host, &id, &src);
        }
        println!("infer alone: {:?}", t.elapsed() / 2000);
        return;
    }
    for round in 0..rounds {
        let host = project_host::ProjectHost::for_fixture(&name);
        let ids: Vec<_> = host.ids().into_iter().filter(|i| !i.is_base()).collect();
        let t0 = std::time::Instant::now();
        let mut errors = 0;
        for id in &ids {
            let m = host.pass1(id).unwrap();
            errors += m.diagnostics.iter().filter(|d| d.is_error()).count();
        }
        let t1 = t0.elapsed();
        let t2s = std::time::Instant::now();
        for id in &ids {
            let src = host.sources[id].clone();
            let m = helia_elab::elaborate(&host, id, &src, Pass::Render { target: Target::Html });
            errors += m.diagnostics.iter().filter(|d| d.is_error()).count();
        }
        let t2 = t2s.elapsed();
        println!(
            "round {round}: {} entries: pass 1 {:?} ({:?}/entry), pass 2 {:?} ({:?}/entry), total {:?}, {errors} errors",
            ids.len(),
            t1,
            t1 / ids.len() as u32,
            t2,
            t2 / ids.len() as u32,
            t1 + t2
        );
    }
}

/// Print the first few error diagnostics of the project (debugging aid).
#[allow(dead_code)]
pub fn show_errors(host: &project_host::ProjectHost) {
    for id in host.ids() {
        let m = host.pass1(&id).unwrap();
        for d in m.diagnostics.iter().filter(|d| d.is_error()).take(2) {
            println!("{id}: {}", d.render_human(Some(&host.sources[&id])));
        }
    }
}
