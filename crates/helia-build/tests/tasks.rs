//! Richer tasks and clocking (crates/helia-build/src/tasks.rs, clock.rs): the
//! derived facts and base rules, completing repeating todos through
//! `Project::set` and the edit outbox with formatting preserved, the
//! calendar's VTODOs, the clock lifecycle (including a stale clock left by
//! a crash), clock reports, repeater arithmetic properties and Rust/JS
//! agreement of the agenda widget's repeater code.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::clock::{ReportBy, named_range};
use helia_build::tasks::{Repeater, TaskDate, add_months, add_units};
use helia_build::{ApplyOptions, CalendarOptions, FieldValue, Project, ProjectOptions};
use helia_core::{Date, EntryId, Term};
use proptest::prelude::*;
use serde_json::json;

const HEAD: &str = "#import \"@base/todo\": todo\n#show: todo\n";

fn project_with(entries: &[(&str, String)]) -> (tempfile::TempDir, Utf8PathBuf, Project) {
    helia_testing::pin_time(); // 2026-09-24, now 12:00
    let (t, root) = helia_testing::temp_fixture("minimal");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[time]\nzone = \"+02:00\"\n")).unwrap();
    for (id, src) in entries {
        std::fs::write(root.join(format!("entries/{id}.hel")), src).unwrap();
    }
    let f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    (t, root, f)
}

fn todo(meta: &str) -> String {
    format!("{HEAD}#helia.meta({meta})\n\nBody.\n")
}

fn ids(f: &mut Project, program: &str) -> Vec<String> {
    let rows = f.query(program).unwrap_or_else(|d| panic!("{program}: {}", d.message));
    rows.rows.iter().map(|r| r[0].as_text().unwrap_or_default().to_string()).collect()
}

fn read(root: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

// ------------------------------------------------------------ facts, rules

fn task_project() -> (tempfile::TempDir, Utf8PathBuf, Project) {
    project_with(&[
        ("tsk-late", todo("title: [Late], status: \"pending\", deadline: \"2026-09-20\", effort: \"1h30m\"")),
        ("tsk-today", todo("title: [Today], due: \"2026-09-24T17:00\"")),
        ("tsk-sched", todo("title: [Carried over], scheduled: \"2026-09-22\"")),
        ("tsk-week", todo("title: [Week], scheduled: \"2026-09-28\", deadline: \"2026-10-10\"")),
        ("tsk-later", todo("title: [Later], scheduled: \"2026-11-01\"")),
        ("tsk-blocked", todo("title: [Blocked], blocked-by: (\"tsk-late\", \"tsk-done\")")),
        ("tsk-free", todo("title: [Free], blocked-by: (\"tsk-done\", \"tsk-cx\")")),
        ("tsk-typo", todo("title: [Typo blocker], blocked-by: (\"tsk-nope\",)")),
        ("tsk-done", todo("title: [Done], status: \"done\", deadline: \"2026-09-01\"")),
        ("tsk-cx", todo("title: [Cancelled], status: \"cancelled\"")),
        ("tsk-agenda", "#import \"@base/agenda\": agenda\n#helia.meta(title: [My agenda])\n\n#agenda()\n".to_string()),
        (
            "tsk-habit",
            todo(
                "title: [Stretch], scheduled: \"2026-09-24\", repeat: \".+1d\", habit: true, log: (\"2026-09-22T08:00\", \"2026-09-23\")",
            ),
        ),
    ])
}

#[test]
fn task_facts_and_base_rules() {
    let (_t, _root, mut f) = task_project();
    assert_eq!(ids(&mut f, "?X -: overdue ?X ?D\norder by ?X"), ["tsk-late"]);
    assert_eq!(ids(&mut f, "?X -: due-today ?X\norder by ?X"), ["tsk-habit", "tsk-sched", "tsk-today"]);
    assert_eq!(ids(&mut f, "?X -: due-this-week ?X\norder by ?X"), ["tsk-habit", "tsk-today", "tsk-week"]);
    assert_eq!(ids(&mut f, "?X -: blocked ?X\norder by ?X"), ["tsk-blocked", "tsk-typo"]);
    let actionable = ids(&mut f, "?X -: actionable ?X\norder by ?X");
    assert_eq!(
        actionable,
        ["tsk-free", "tsk-habit", "tsk-late", "tsk-sched", "tsk-today"],
        "open, unblocked, not scheduled later (tsk-week and tsk-later are)"
    );
    // `due` is an alias of `deadline`, in `deadline` and in `todo`'s column.
    assert_eq!(ids(&mut f, "?X -: deadline ?X 2026-09-20"), ["tsk-late"]);
    assert_eq!(ids(&mut f, "?X -: todo ?X ?S 2026-10-10"), ["tsk-week"]);
    assert_eq!(ids(&mut f, "?X -: effort ?X 90"), ["tsk-late"]);
    assert_eq!(ids(&mut f, "?X -: repeat ?X \".+1d\""), ["tsk-habit"]);
    assert_eq!(ids(&mut f, "?X -: habit ?X"), ["tsk-habit"]);
    assert_eq!(ids(&mut f, "?B -: blocks ?B \"tsk-blocked\"\norder by ?B"), ["tsk-done", "tsk-late"]);
    let days = f.query("?D -: done-on \"tsk-habit\" ?D\norder by ?D").unwrap();
    assert_eq!(days.rows.len(), 2);
    assert_eq!(days.rows[0][0], Term::Date("2026-09-22".parse().unwrap()));
}

#[test]
fn todo_pages_show_task_fields_and_habit_graph() {
    let (_t, root, mut f) = task_project();
    let _ = f.build(Some("public"));
    let out = root.join("output/public");
    let page = |id: &str| std::fs::read_to_string(out.join(format!("{id}.html"))).unwrap();
    let h = page("tsk-habit");
    assert!(h.contains("helia-habit-graph"), "habit graph group");
    assert_eq!(h.matches("helia-habit-day").count(), 21, "21 day cells");
    assert!(h.contains("data-done=\"true\" data-ago=\"1\"") || h.contains("data-ago=\"1\" data-done=\"true\""), "{h}");
    assert!(h.contains("repeats"));
    let b = page("tsk-blocked");
    assert!(b.contains("blocked by"), "blocker list");
    let l = page("tsk-late");
    assert!(l.contains("effort 1h30m"));
    assert!(l.contains("data-overdue=\"true\""));
    // The agenda widget gets the task fields; the no-JS slot lists urgent todos first.
    let a = page("tsk-agenda");
    let attr = |name: &str| {
        a.split(&format!("{name}=\""))
            .nth(1)
            .map(|s| s.split('"').next().unwrap().replace("&quot;", "\"").replace("&amp;", "&"))
    };
    let props = match attr("data-props-src") {
        Some(src) => std::fs::read_to_string(out.join(src.trim_start_matches('/'))).unwrap(),
        None => attr("data-props").unwrap_or_else(|| panic!("props: {a}")),
    };
    let v: serde_json::Value = serde_json::from_str(&props).unwrap_or_else(|e| panic!("{e}: {props}"));
    assert_eq!(v["view"], "today");
    let row = |id: &str| {
        v["rows"].as_array().unwrap().iter().find(|r| r["id"] == id).cloned().unwrap_or_else(|| panic!("no row {id}"))
    };
    assert_eq!(row("tsk-blocked")["blockedBy"], json!(["tsk-done", "tsk-late"]));
    assert_eq!(row("tsk-blocked")["blocked"], json!(true));
    assert_eq!(row("tsk-habit")["log"], json!(["2026-09-22", "2026-09-23"]));
    assert_eq!(row("tsk-habit")["repeat"], ".+1d");
    assert_eq!(row("tsk-today")["deadline"], "2026-09-24T17:00:00");
    assert!(a.contains("Today and overdue"), "fallback slot");
}

// -------------------------------------------------------------- completion

const REPEATING: &str = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(\n  title: [Water plants], // the balcony ones\n  status:  \"in-progress\" ,\n  scheduled: \"2026-09-20\",   /* keep */\n  deadline: \"2026-09-21\",\n  repeat: \"+1w\",\n  log: (\n    \"2026-09-13T09:00\",\n  ),\n)\n\nBody *stays*.\n";

#[test]
fn completing_a_repeating_todo_advances_and_logs_preserving_formatting() {
    let (_t, root, mut f) = project_with(&[("tsk-rep", REPEATING.to_string())]);
    let id = EntryId::new("tsk-rep");
    f.set(&id, "status", FieldValue::Auto("done".into())).unwrap();
    let want = REPEATING
        .replace("\"in-progress\"", "\"pending\"")
        .replace("\"2026-09-20\"", "\"2026-09-27\"")
        .replace("\"2026-09-21\"", "\"2026-09-28\"")
        .replace("    \"2026-09-13T09:00\",\n", "    \"2026-09-13T09:00\",\n    \"2026-09-24T12:00\",\n");
    assert_eq!(read(&root, "tsk-rep"), want);
    assert_eq!(ids(&mut f, "?X -: todo ?X \"pending\" 2026-09-28"), ["tsk-rep"]);
    assert_eq!(f.query("?D -: done-on \"tsk-rep\" ?D").unwrap().rows.len(), 2);
    // `++` from far in the past lands after today; `.+` restarts from today.
    for (rep, sched, want_sched) in [("++1w", "2026-08-01", "2026-09-26"), (".+3d", "2026-08-01", "2026-09-27")] {
        let src = todo(&format!("title: [R], scheduled: \"{sched}\", repeat: \"{rep}\""));
        std::fs::write(root.join("entries/tsk-r2.hel"), &src).unwrap();
        f.apply_changes(&[root.join("entries/tsk-r2.hel")]);
        let id = EntryId::new("tsk-r2");
        f.set(&id, "status", FieldValue::Auto("done".into())).unwrap();
        let got = read(&root, "tsk-r2");
        assert!(got.contains(&format!("scheduled: \"{want_sched}\"")), "{rep}: {got}");
        assert!(!got.contains("status"), "no status field was written: {got}");
        assert!(got.contains("log: (\"2026-09-24T12:00\",)"), "{got}");
    }
}

#[test]
fn non_repeating_and_cancelled_todos_are_set_as_before() {
    let (_t, root, mut f) = project_with(&[
        ("tsk-once", todo("title: [Once], status: \"pending\", due: \"2026-09-30\"")),
        ("tsk-rep", todo("title: [Rep], status: \"pending\", due: \"2026-09-30\", repeat: \"+1d\"")),
    ]);
    f.set(&EntryId::new("tsk-once"), "status", FieldValue::Auto("done".into())).unwrap();
    assert_eq!(read(&root, "tsk-once"), todo("title: [Once], status: \"done\", due: \"2026-09-30\""));
    // Cancelling ends the series; setting other fields is untouched.
    f.set(&EntryId::new("tsk-rep"), "status", FieldValue::Auto("cancelled".into())).unwrap();
    assert_eq!(
        read(&root, "tsk-rep"),
        todo("title: [Rep], status: \"cancelled\", due: \"2026-09-30\", repeat: \"+1d\"")
    );
    // An already-done repeating todo set to done again is unchanged.
    std::fs::write(root.join("entries/tsk-rep.hel"), todo("title: [Rep], status: \"done\", repeat: \"+1d\"")).unwrap();
    f.set(&EntryId::new("tsk-rep"), "status", FieldValue::Expr("\"done\"".into())).unwrap();
    assert_eq!(read(&root, "tsk-rep"), todo("title: [Rep], status: \"done\", repeat: \"+1d\""));
}

#[test]
fn outbox_edits_complete_repeating_todos() {
    let (_t, root, mut f) = project_with(&[(
        "tsk-rep",
        todo("title: [Pay rent], status: \"pending\", due: \"2026-01-31\", repeat: \"++1m\""),
    )]);
    let doc = json!({"edits": [{"op": "set", "id": "tsk-rep", "field": "status", "value": "done", "expected": "pending", "widget": "agenda"}]});
    let report = f.apply_edits_json(&doc, ApplyOptions::default()).unwrap();
    assert!(report.ok, "{}", report.render());
    assert_eq!(report.applied, 1);
    assert_eq!(
        read(&root, "tsk-rep"),
        todo(
            "title: [Pay rent], status: \"pending\", due: \"2026-09-30\", repeat: \"++1m\", log: (\"2026-09-24T12:00\",)"
        ),
        "month end clamped, then `++` until after today"
    );
    // Applying the same file again: the status is `pending` again, so the
    // expected value matches and it completes the next occurrence.
    let report = f.apply_edits_json(&doc, ApplyOptions::default()).unwrap();
    assert!(report.ok);
    assert!(read(&root, "tsk-rep").contains("due: \"2026-10-30\""), "{}", read(&root, "tsk-rep"));
}

// ---------------------------------------------------------------- calendar

#[test]
fn calendar_vtodos_with_dtstart_due_and_rrule() {
    let (_t, _root, mut f) = project_with(&[
        (
            "tsk-a",
            todo("title: [Weekly review], scheduled: \"2026-09-25T09:00\", deadline: \"2026-09-26\", repeat: \"+1w\""),
        ),
        ("tsk-b", todo("title: [Stretch], scheduled: \"2026-09-24\", repeat: \".+2d\", habit: true")),
        ("tsk-c", todo("title: [Only scheduled], scheduled: \"2026-09-30\"")),
        ("tsk-d", todo("title: [Habit without repeater], scheduled: \"2026-09-24\", habit: true")),
        ("tsk-e", todo("title: [Old due], due: \"2026-10-01\", priority: \"high\"")),
    ]);
    let cal = f.calendar(Some("public"), &CalendarOptions::default()).unwrap();
    let a = vtodo(&cal, "tsk-a");
    assert!(a.contains("DTSTART:20260925T090000\r\n"), "{a}");
    assert!(a.contains("DUE:20260926T235900\r\n"), "a date deadline with a timed start: end of that day\n{a}");
    assert!(a.contains("RRULE:FREQ=WEEKLY;INTERVAL=1\r\n"));
    let b = vtodo(&cal, "tsk-b");
    assert!(b.contains("DTSTART;VALUE=DATE:20260924\r\n"));
    assert!(b.contains("RRULE:FREQ=DAILY;INTERVAL=2\r\n"));
    assert!(b.contains("X-HELIA-REPEAT:.+2d\r\n"));
    assert!(b.contains("CATEGORIES:habit\r\n"), "{b}");
    assert!(!b.contains("DUE"));
    let c = vtodo(&cal, "tsk-c");
    assert!(c.contains("DTSTART;VALUE=DATE:20260930\r\n") && !c.contains("RRULE") && !c.contains("DUE"));
    assert!(vtodo(&cal, "tsk-d").contains("RRULE:FREQ=DAILY;INTERVAL=1\r\n"), "habits recur daily by default");
    let e = vtodo(&cal, "tsk-e");
    assert!(e.contains("DUE;VALUE=DATE:20261001\r\n") && e.contains("PRIORITY:1\r\n") && !e.contains("DTSTART"));
    // Order: by first date, deterministic.
    let order: Vec<&str> = cal.lines().filter_map(|l| l.strip_prefix("UID:")).collect();
    assert_eq!(
        order,
        ["tsk-b@example.net", "tsk-d@example.net", "tsk-a@example.net", "tsk-c@example.net", "tsk-e@example.net"]
    );
    assert_eq!(cal, f.calendar(Some("public"), &CalendarOptions::default()).unwrap(), "deterministic");
}

fn vtodo(cal: &str, id: &str) -> String {
    let uid = format!("UID:{id}@");
    let start = cal.find(&uid).unwrap_or_else(|| panic!("no VTODO for {id}:\n{cal}"));
    let begin = cal[..start].rfind("BEGIN:VTODO").unwrap();
    let end = start + cal[start..].find("END:VTODO").unwrap();
    cal[begin..end].to_string()
}

// ------------------------------------------------------------------- clock

fn stamp(s: &str) -> helia_build::tasks::Stamp {
    s.parse().unwrap()
}

#[test]
fn clock_lifecycle_report_and_facts() {
    let note = "#helia.meta(\n  title: [Writing],\n  tags: (\"paper\", \"helia\"),\n)\n\nText.\n";
    let (_t, root, mut f) = project_with(&[
        ("tsk-w", note.to_string()),
        ("tsk-t", todo("title: [Admin], tags: (\"admin\",)")),
        ("tsk-u", todo("title: [Untagged]")),
    ]);
    let w = EntryId::new("tsk-w");
    let t = EntryId::new("tsk-t");
    assert!(!f.clock_status().running);
    assert!(f.clock_out(None).is_err(), "nothing running");
    let r = f.clock_in(&w, Some(stamp("2026-09-24T09:00+02:00"))).unwrap();
    assert_eq!((r.start.as_str(), r.closed.is_none(), r.already), ("2026-09-24T09:00+02:00", true, false));
    assert!(root.join(".helia/clock.json").exists());
    let s = f.clock_status();
    assert_eq!((s.running, s.id.as_deref(), s.minutes, s.stale), (true, Some("tsk-w"), Some(180), false));
    assert_eq!(s.title.as_deref(), Some("Writing"));
    assert!(f.clock_in(&w, None).unwrap().already, "clocking in again is a no-op");
    // A crash: a new process sees the running clock from .helia/clock.json.
    drop(f);
    let mut f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    assert_eq!(f.clock_status().id.as_deref(), Some("tsk-w"));
    // Switching entries closes the running clock first.
    let r = f.clock_in(&t, Some(stamp("2026-09-24T10:30+02:00"))).unwrap();
    let closed = r.closed.unwrap();
    assert_eq!((closed.id.as_str(), closed.minutes), ("tsk-w", 90));
    assert_eq!(
        read(&root, "tsk-w"),
        "#helia.meta(\n  title: [Writing],\n  tags: (\"paper\", \"helia\"),\n  clock: ((\"2026-09-24T09:00+02:00\", \"2026-09-24T10:30+02:00\"),),\n)\n\nText.\n"
    );
    let out = f.clock_out(Some(stamp("2026-09-24T11:15+02:00"))).unwrap();
    assert_eq!((out.id.as_str(), out.minutes), ("tsk-t", 45));
    assert!(!root.join(".helia/clock.json").exists());
    // A second interval on tsk-w across midnight, in another offset.
    f.clock_in(&w, Some(stamp("2026-09-24T23:00+02:00"))).unwrap();
    f.clock_out(Some(stamp("2026-09-25T00:30+02:00"))).unwrap();
    assert_eq!(read(&root, "tsk-w").matches("2026-09-2").count(), 4, "{}", read(&root, "tsk-w"));
    // An interval with an offset change (DST): 60 real minutes.
    f.clock_in(&EntryId::new("tsk-u"), Some(stamp("2026-09-20T01:30-04:00"))).unwrap();
    f.clock_out(Some(stamp("2026-09-20T01:30-05:00"))).unwrap();

    let rows = f.query("?S, ?E, ?M -: clock \"tsk-w\" ?S ?E ?M\norder by ?S").unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(rows.rows[1][2], Term::Int(90));
    let days = f.query("?D, ?M -: clock-day \"tsk-w\" ?D ?M\norder by ?D").unwrap();
    let day = |s: &str| Term::Date(s.parse().unwrap());
    assert_eq!(days.rows, vec![vec![day("2026-09-24"), Term::Int(150)], vec![day("2026-09-25"), Term::Int(30)]]);

    let d = |s: &str| Some(s.parse::<Date>().unwrap());
    let by_entry = f.clock_report(None, None, ReportBy::Entry);
    let got: Vec<(&str, i64)> = by_entry.rows.iter().map(|r| (r.key.as_str(), r.minutes)).collect();
    assert_eq!(got, [("tsk-w", 180), ("tsk-u", 60), ("tsk-t", 45)]);
    assert_eq!(by_entry.total, 285);
    assert_eq!(by_entry.rows[0].title.as_deref(), Some("Writing"));
    let by_tag = f.clock_report(d("2026-09-24"), d("2026-09-24"), ReportBy::Tag);
    let got: Vec<(&str, i64)> = by_tag.rows.iter().map(|r| (r.key.as_str(), r.minutes)).collect();
    assert_eq!(got, [("helia", 150), ("paper", 150), ("admin", 45)]);
    assert_eq!(by_tag.total, 195, "an entry with two tags counts once in the total");
    let by_day = f.clock_report(d("2026-09-01"), d("2026-09-30"), ReportBy::Day);
    let got: Vec<(&str, i64)> = by_day.rows.iter().map(|r| (r.key.as_str(), r.minutes)).collect();
    assert_eq!(got, [("2026-09-20", 60), ("2026-09-24", 195), ("2026-09-25", 30)]);
    let (from, to) = named_range("week", "2026-09-24".parse().unwrap()).unwrap();
    assert_eq!(f.clock_report(from, to, ReportBy::Entry).total, 225);
    assert!(by_day.render().lines().any(|l| l.starts_with("Total") && l.ends_with(" 4:45")), "{}", by_day.render());

    // The clock table layout helper sums the same minutes.
    std::fs::write(
        root.join("entries/tsk-tbl.hel"),
        "#import \"@base/clock\": clock-table\n#helia.meta(title: [Time])\n\n#clock-table(range: \"week\", group-by: \"tag\")\n\n#clock-table(range: \"all\", group-by: \"entry\", title: [All])\n\n#clock-table(range: \"all\", group-by: \"tag\")\n\n#clock-table(range: (from: \"2026-09-20\", to: \"2026-09-20\"), group-by: \"day\")\n",
    )
    .unwrap();
    f.apply_changes(&[root.join("entries/tsk-tbl.hel")]);
    let _ = f.build(Some("public"));
    let html = std::fs::read_to_string(root.join("output/public/tsk-tbl.html")).unwrap();
    assert!(html.contains("data-total=\"225\""), "week by tag: {html}");
    assert!(html.contains("data-total=\"285\""), "all by entry");
    assert!(html.contains("data-total=\"60\""), "custom range by day");
    assert!(html.contains("3:45"), "week total 3:45");
    assert!(html.contains("(untagged)"), "untagged group");
}

#[test]
fn stale_and_broken_clocks_are_recoverable() {
    let (_t, root, mut f) = project_with(&[("tsk-a", todo("title: [A]")), ("tsk-b", todo("title: [B]"))]);
    let a = EntryId::new("tsk-a");
    // Left running since yesterday (now is 2026-09-24T12:00): stale.
    f.clock_in(&a, Some(stamp("2026-09-23T08:00+02:00"))).unwrap();
    let s = f.clock_status();
    assert!(s.running && s.stale, "{s:?}");
    assert!(s.reason.unwrap().contains("12 hours"));
    let e = f.clock_in(&EntryId::new("tsk-b"), None).unwrap_err();
    assert!(e.message.contains("helia clock out --at"), "{}", e.message);
    assert!(f.clock_out(Some(stamp("2026-09-23T07:00+02:00"))).is_err(), "end before start");
    let out = f.clock_out(Some(stamp("2026-09-23T17:00+02:00"))).unwrap();
    assert_eq!(out.minutes, 540);
    // The entry vanished while clocked in.
    f.clock_in(&a, Some(stamp("2026-09-24T11:00+02:00"))).unwrap();
    std::fs::remove_file(root.join("entries/tsk-a.hel")).unwrap();
    f.apply_changes(&[root.join("entries/tsk-a.hel")]);
    let s = f.clock_status();
    assert!(s.stale && s.reason.as_deref().unwrap().contains("no project entry"), "{s:?}");
    assert!(f.clock_out(None).unwrap_err().message.contains("helia clock cancel"));
    assert_eq!(f.clock_cancel().unwrap().unwrap().id, "tsk-a");
    assert!(!f.clock_status().running);
    // A corrupt state file.
    std::fs::write(root.join(".helia/clock.json"), "{not json").unwrap();
    let s = f.clock_status();
    assert!(s.running && s.stale);
    assert!(f.clock_in(&EntryId::new("tsk-b"), None).is_err());
    f.clock_cancel().unwrap();
    let r = f.clock_in(&EntryId::new("tsk-b"), None).unwrap();
    assert_eq!(r.start, "2026-09-24T12:00+02:00", "HELIA_NOW in the configured zone");
}

// ----------------------------------------------------- repeater properties

fn arb_date() -> impl Strategy<Value = Date> {
    (1990i32..2100, 1u8..=12, 1u8..=31).prop_map(|(y, m, d)| {
        let mut d = d;
        loop {
            if let Some(x) = Date::new(y, m, d) {
                return x;
            }
            d -= 1;
        }
    })
}

fn arb_rep() -> impl Strategy<Value = Repeater> {
    (0usize..3, 1u32..40, 0usize..4).prop_map(|(k, n, u)| {
        let p = ["+", "++", ".+"][k];
        let u = ["d", "w", "m", "y"][u];
        format!("{p}{n}{u}").parse().unwrap()
    })
}

fn noon(d: Date) -> helia_core::DateTime {
    helia_core::DateTime { date: d, hour: 12, minute: 0, second: 0 }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn months_clamp_to_the_month_end(d in arb_date(), n in -60i64..60) {
        let r = add_months(d, n);
        let months = |x: Date| x.year as i64 * 12 + x.month as i64;
        prop_assert_eq!(months(r) - months(d), n);
        prop_assert!(r.day <= d.day);
        if d.day <= 28 {
            prop_assert_eq!(r.day, d.day);
            prop_assert_eq!(add_months(r, -n), d);
        } else if r.day < d.day {
            // Clamped: r is the last day of its month.
            prop_assert_eq!(r.add_days(1).day, 1);
        }
    }

    #[test]
    fn repeaters_follow_org_semantics(rep in arb_rep(), old in arb_date(), today in arb_date()) {
        let now = noon(today);
        let o = TaskDate::Day(old);
        let (s, _) = rep.advance(Some(o), None, now);
        let s = s.unwrap();
        let n = rep.n as i64;
        let once = add_units(o, rep.unit, n);
        match rep.to_string().as_bytes() {
            [b'+', b'+', ..] => {
                prop_assert!(s.date() > today, "++ lands after today");
                prop_assert!(s >= once);
                if once.date() > today { prop_assert_eq!(s, once); }
                // One interval fewer would not be in the future (unless it is the first).
                let k = (1..).find(|k| add_units(o, rep.unit, k * n) == s).unwrap();
                if k > 1 { prop_assert!(add_units(o, rep.unit, (k - 1) * n).date() <= today); }
            }
            [b'.', ..] => prop_assert_eq!(s, add_units(TaskDate::Day(today), rep.unit, n)),
            _ => prop_assert_eq!(s, once),
        }
    }

    #[test]
    fn the_deadline_keeps_its_distance(rep in arb_rep(), old in arb_date(), gap in 0i64..30, today in arb_date()) {
        let s0 = TaskDate::Day(old);
        let d0 = TaskDate::Day(old.add_days(gap));
        let (s, d) = rep.advance(Some(s0), Some(d0), noon(today));
        let (s, d) = (s.unwrap(), d.unwrap());
        if matches!(rep.unit, helia_build::tasks::Unit::Day | helia_build::tasks::Unit::Week) || rep.to_string().starts_with(".+") {
            prop_assert_eq!(s.date().days_until(d.date()), gap);
        } else {
            prop_assert!(d >= s);
        }
    }
}

#[test]
fn leap_years_and_month_ends() {
    let r = |s: &str| s.parse::<Repeater>().unwrap();
    let day = |s: &str| TaskDate::Day(s.parse().unwrap());
    let now = noon("2026-09-24".parse().unwrap());
    assert_eq!(r("+1y").advance(Some(day("2024-02-29")), None, now).0, Some(day("2025-02-28")));
    assert_eq!(r("+4y").advance(Some(day("2024-02-29")), None, now).0, Some(day("2028-02-29")));
    assert_eq!(r("+1m").advance(Some(day("2026-01-31")), None, now).0, Some(day("2026-02-28")));
    assert_eq!(r("+1m").advance(Some(day("2028-01-31")), None, now).0, Some(day("2028-02-29")));
    // `++` counts whole intervals from the old date, so the 31st survives.
    assert_eq!(r("++1m").advance(Some(day("2026-01-31")), None, now).0, Some(day("2026-09-30")));
    assert_eq!(
        r("++1m").advance(Some(day("2025-12-31")), None, noon("2026-10-01".parse().unwrap())).0,
        Some(day("2026-10-31"))
    );
    // `.+` vs `++` on the same history.
    assert_eq!(r(".+1m").advance(Some(day("2026-01-31")), None, now).0, Some(day("2026-10-24")));
    assert_eq!(r("++1d").advance(Some(day("2026-09-24")), None, now).0, Some(day("2026-09-25")));
    assert_eq!(
        r(".+1d").advance(Some(day("2026-09-30")), None, now).0,
        Some(day("2026-09-25")),
        ".+ may move a date earlier"
    );
}

#[test]
fn widget_repeaters_agree_with_the_project() {
    if !Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipping: node not installed");
        return;
    }
    // Deterministic pseudo-random cases.
    let mut seed: u64 = 0x5eed;
    let mut next = |m: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % m
    };
    let mut cases = Vec::new();
    for _ in 0..500 {
        let rep = format!(
            "{}{}{}",
            ["+", "++", ".+"][next(3) as usize],
            1 + next(14),
            ["d", "w", "m", "y"][next(4) as usize]
        );
        let old = Date::from_days(Date::new(2020, 1, 1).unwrap().to_days() + next(3000) as i64);
        let today = Date::from_days(Date::new(2020, 1, 1).unwrap().to_days() + next(3500) as i64);
        let want = rep.parse::<Repeater>().unwrap().advance(Some(TaskDate::Day(old)), None, noon(today)).0.unwrap();
        cases.push(json!({"rep": rep, "old": old.to_string(), "today": today.to_string(), "want": want.to_string()}));
    }
    let dir = tempfile::tempdir().unwrap();
    let cases_path = dir.path().join("cases.json");
    std::fs::write(&cases_path, serde_json::to_string(&cases).unwrap()).unwrap();
    let agenda = helia_testing::workspace_root().join("base/assets/agenda.js");
    let script = format!(
        "const m = await import({:?}); const cases = JSON.parse(require('fs').readFileSync({:?}, 'utf8'));\n\
         let bad = cases.filter(c => m.advance(m.parseRepeat(c.rep), c.old, c.today).date !== c.want)\n\
           .map(c => [c, m.advance(m.parseRepeat(c.rep), c.old, c.today).date]);\n\
         console.log(JSON.stringify(bad.slice(0, 5))); process.exit(bad.length ? 1 : 0);",
        format!("file://{agenda}"),
        cases_path.to_str().unwrap()
    );
    let script_path = dir.path().join("t.cjs");
    std::fs::write(&script_path, format!("(async () => {{ {script} }})();")).unwrap();
    let out = Command::new("node").arg(&script_path).output().unwrap();
    assert!(
        out.status.success(),
        "JS disagrees: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn builds_are_deterministic_with_pinned_time() {
    let (_t, root, mut f) = task_project();
    let _ = f.build(Some("public"));
    let a = std::fs::read(root.join("output/public/tsk-habit.html")).unwrap();
    let cal_a = f.calendar(None, &CalendarOptions::default()).unwrap();
    let mut g = Project::open_with(&root, ProjectOptions::default()).unwrap();
    let _ = g.build(Some("public"));
    assert_eq!(a, std::fs::read(root.join("output/public/tsk-habit.html")).unwrap());
    assert_eq!(cal_a, g.calendar(None, &CalendarOptions::default()).unwrap());
}
