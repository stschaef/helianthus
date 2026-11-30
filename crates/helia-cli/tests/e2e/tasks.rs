//! `helia set` completing a repeating todo, `helia clock in|out|status|cancel|
//! report` (text and JSON, in-process), and `helia calendar export` VTODOs.

use serde_json::Value;

use crate::*;

const TODO: &str = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Stretch], status: \"pending\", scheduled: \"2026-09-20T07:30\", repeat: \".+1d\", habit: true, tags: (\"health\",))\n\nBody.\n";

#[test]
fn set_done_advances_a_repeating_todo() {
    let (_t, root) = minimal();
    std::fs::write(root.join("entries/min-00T1.hel"), TODO).unwrap();
    code(&helia(&root, &["set", "min-00T1", "status", "done"]), 0);
    let src = std::fs::read_to_string(root.join("entries/min-00T1.hel")).unwrap();
    assert_eq!(
        src,
        TODO.replace("\"2026-09-20T07:30\"", "\"2026-09-25T07:30\"")
            .replace("tags: (\"health\",))", "tags: (\"health\",), log: (\"2026-09-24T12:00\",))")
    );
    let o = helia(&root, &["query", "?D -: done-on \"min-00T1\" ?D", "--json"]);
    code(&o, 0);
    assert!(stdout(&o).contains("2026-09-24"), "{}", stdout(&o));
    let o = helia(&root, &["calendar", "export"]);
    code(&o, 0);
    let cal = stdout(&o);
    assert!(cal.contains("DTSTART:20260925T073000\r\n"), "{cal}");
    assert!(cal.contains("RRULE:FREQ=DAILY;INTERVAL=1\r\nX-HELIA-REPEAT:.+1d\r\n"), "{cal}");
    assert!(cal.contains("CATEGORIES:habit,health\r\n"), "{cal}");
}

#[test]
fn clock_commands() {
    let (_t, root) = minimal();
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[time]\nzone = \"-04:00\"\n")).unwrap();
    let o = helia(&root, &["clock", "status"]);
    code(&o, 0);
    assert_eq!(stdout(&o), "no clock running\n");
    let o = helia(&root, &["clock", "out"]);
    code(&o, 1);
    assert!(stderr(&o).contains("no clock is running"));
    let o = helia(&root, &["clock", "in", "min-0001", "--at", "09:15"]);
    code(&o, 0);
    assert_eq!(stdout(&o), "clocked in: min-0001 at 2026-09-24T09:15-04:00\n");
    assert!(root.join(".helia/clock.json").exists());
    let o = helia(&root, &["clock", "status", "--json"]);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(
        (v["id"].as_str(), v["minutes"].as_i64(), v["stale"].as_bool()),
        (Some("min-0001"), Some(165), Some(false))
    );
    let o = helia(&root, &["clock", "in", "min-0002"]);
    code(&o, 0);
    assert!(
        stdout(&o).starts_with("clocked out: min-0001 (2:45)\nclocked in: min-0002 at 2026-09-24T12:00-04:00"),
        "{}",
        stdout(&o)
    );
    let o = helia(&root, &["clock", "out", "--at", "2026-09-24T12:30-04:00"]);
    code(&o, 0);
    assert_eq!(stdout(&o), "clocked out: min-0002 2026-09-24T12:00-04:00 – 2026-09-24T12:30-04:00 (0:30)\n");
    assert!(
        std::fs::read_to_string(root.join("entries/min-0001.hel"))
            .unwrap()
            .contains("clock: ((\"2026-09-24T09:15-04:00\", \"2026-09-24T12:00-04:00\"),)")
    );
    let o = helia(&root, &["clock", "report", "--by", "day"]);
    code(&o, 0);
    assert_eq!(
        stdout(&o),
        "Clock report by day (2026-09-21 .. 2026-09-27)\n2026-09-24     3:15\nTotal          3:15\n"
    );
    let o = helia(&root, &["clock", "report", "--range", "all", "--json"]);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["total"], 195);
    assert_eq!(v["rows"][0]["key"], "min-0001");
    code(&helia(&root, &["clock", "report", "--by", "week"]), 1);
    // A clock left running since yesterday is stale and must be resolved.
    code(&helia(&root, &["clock", "in", "min-0001", "--at", "2026-09-23T08:00"]), 0);
    let o = helia(&root, &["clock", "status"]);
    assert!(stdout(&o).contains("stale: running for more than 12 hours"), "{}", stdout(&o));
    let o = helia(&root, &["clock", "in", "min-0002"]);
    code(&o, 1);
    assert!(stderr(&o).contains("helia clock cancel"));
    let o = helia(&root, &["clock", "cancel"]);
    code(&o, 0);
    assert_eq!(stdout(&o), "cancelled the clock on min-0001 (since 2026-09-23T08:00-04:00)\n");
    assert!(!root.join(".helia/clock.json").exists());
}
