//! fixtures/minimal: all six entries elaborate in both passes without errors.

use crate::common;

use common::*;
use helia_core::*;

#[test]
fn minimal_entries_elaborate_without_errors() {
    helia_testing::pin_time();
    let h = minimal_host();
    let mut failures = Vec::new();
    for (id, _, src) in helia_testing::load_fixture("minimal") {
        for pass in [Pass::Facts, Pass::Render { target: Target::Html }, Pass::Render { target: Target::Pdf }] {
            let m = helia_elab::elaborate(&h, &id, &src, pass);
            let e = errors(&m);
            if !e.is_empty() {
                failures.push(format!("{id} {pass:?}:\n{}", e.join("\n")));
            }
            if std::env::var("HELIA_DUMP").is_ok() && pass == Pass::Facts {
                eprintln!("==== {id}\n{:#?}\nFACTS:", m.body);
                for f in &m.facts {
                    eprintln!("  {f}");
                }
                eprintln!("DIAGS: {:#?}", m.diagnostics);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
