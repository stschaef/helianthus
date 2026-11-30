//! Feed arbitrary bytes through typst-syntax into elaboration (both passes)
//! with a StubHost. Invariant: no panic, termination within the step budget.
#![no_main]

use helia_core::{EntryId, Pass, Target};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let src = String::from_utf8_lossy(data);
    let host = helia_testing::StubHost::new();
    let opts = helia_elab::ElabOptions { step_limit: 100_000, ..Default::default() };
    for pass in [Pass::Facts, Pass::Render { target: Target::Html }] {
        let m = helia_elab::elaborate_with(&host, &EntryId::new("fuzz"), &src, pass, &opts);
        assert!(
            !m.diagnostics.iter().any(|d| d.message.contains("internal error")),
            "panic inside the elaborator for {src:?}"
        );
    }
    let _ = helia_elab::infer(&host, &EntryId::new("fuzz"), &src);
    let _ = helia_elab::eval_repr(&src);
});
