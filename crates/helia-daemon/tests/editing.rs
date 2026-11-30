//! `entry.set` through the daemon preserves formatting (the
//! helia-build `set` fixture: comments and unusual spacing round-trip with
//! only the target field changed), and the unsaved-buffer overlay never
//! touches the disk.

use crate::common;

use common::*;
use helia_daemon::DaemonOptions;

#[test]
fn entry_set_preserves_formatting() {
    let t = start("build/set", DaemonOptions::default());
    let expected = helia_testing::fixture_dir("build/set/expected");
    let mut c = t.client();
    let e1 = t.file("entries/set-0001.hel");
    let original = std::fs::read_to_string(&e1).unwrap();

    let r = c.entry_set("set-0001", "status", "done").unwrap();
    assert_eq!(r.path, e1.as_str());
    assert!(r.changed);
    assert_eq!(
        std::fs::read_to_string(&e1).unwrap(),
        std::fs::read_to_string(expected.join("set-0001.status.hel")).unwrap()
    );

    // Restore the file behind the daemon's back; the next set reads it.
    std::fs::write(&e1, &original).unwrap();
    // As an expression: independent of how the base library types `author`.
    c.entry_set_expr("set-0001", "author", "\"Someone\"").unwrap();
    assert_eq!(
        std::fs::read_to_string(&e1).unwrap(),
        std::fs::read_to_string(expected.join("set-0001.author.hel")).unwrap()
    );

    let e2 = t.file("entries/set-0002.hel");
    c.entry_set("set-0002", "status", "x").unwrap();
    assert_eq!(
        std::fs::read_to_string(&e2).unwrap(),
        std::fs::read_to_string(expected.join("set-0002.status.hel")).unwrap()
    );
    c.entry_set_expr("set-0002", "status", "none").unwrap();
    assert!(std::fs::read_to_string(&e2).unwrap().contains("status: none"));

    // The daemon's view follows: metadata reflects the edit.
    let got = c.entry_get("set-0001").unwrap();
    assert!(got.source.as_deref().unwrap_or_default().contains("author: \"Someone\""));
}

#[test]
fn source_overlay_is_in_memory_only() {
    let t = start("minimal", DaemonOptions::default());
    let mut c = t.client();
    let p = t.file("entries/min-0007.hel");
    let disk = std::fs::read_to_string(&p).unwrap();
    let edited = disk.replace("The mathematics of pancakes", "Overlay title");
    assert_ne!(edited, disk);
    let r = c.source_set("min-0007", &edited).unwrap();
    assert!(r.overlay);
    // Queries and listings see the overlay; the disk does not change.
    let list = c.entries_list(None, None).unwrap();
    assert_eq!(list.iter().find(|e| e.id == "min-0007").unwrap().title, "Overlay title");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), disk);
    assert_eq!(c.daemon_stats().unwrap().overlays, vec!["min-0007".to_string()]);
    let r = c.source_clear("min-0007").unwrap();
    assert!(!r.overlay);
    let list = c.entries_list(None, None).unwrap();
    assert_eq!(list.iter().find(|e| e.id == "min-0007").unwrap().title, "The mathematics of pancakes");
    assert!(c.daemon_stats().unwrap().overlays.is_empty());
}
