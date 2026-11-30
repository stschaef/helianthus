//! CLI and daemon API, per `docs/manual/cli.md`, `crates/helia-cli/README.md`
//! and `crates/helia-daemon/README.md`. Test IDs: `S12-NN`, `Rcli-NN`,
//! `Rdaemon-NN`, T14, T15.
//!
//! Every CLI command and flag is driven black-box through the `helia` binary
//! (exit code, stdout shape, filesystem effects); every daemon method goes
//! through a spawned `helia daemon` with untyped `call()`; the HTTP API through
//! a spawned `helia serve`.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

const T1: &str = "#helia.meta(title: [One], tags: (\"math\",))\n\nHello @t-0002.\n";
const T2: &str =
    "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Two], status: \"pending\")\n\nA todo.\n";
const T3: &str = "#helia.meta(title: [Three], visibility: \"private\")\n\nLinks to @t-0001 and @t-0002.\n";

fn small() -> TempProject {
    TestProject::new().entry("t-0001", T1).entry("t-0002", T2).entry("t-0003", T3).build()
}

/// A background `helia` process whose stdout lines arrive on a channel.
struct Bg {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Bg {
    fn spawn(mut cmd: std::process::Command) -> Bg {
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().expect("spawn helia");
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Bg { child, lines: rx, seen: vec![] }
    }

    /// Wait for a stdout line satisfying `pred`.
    fn wait(&mut self, timeout: Duration, pred: impl Fn(&str) -> bool) -> Option<String> {
        let t0 = Instant::now();
        loop {
            let left = timeout.checked_sub(t0.elapsed())?;
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    self.seen.push(l.clone());
                    if pred(&l) {
                        return Some(l);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// Wait for a JSON line with `"event": name`.
    fn event(&mut self, name: &str) -> Value {
        let l = self
            .wait(Duration::from_secs(60), |l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["event"] == name))
            .unwrap_or_else(|| panic!("no {name} event; saw {:?}", self.seen));
        serde_json::from_str(&l).unwrap()
    }

    fn terminate(&mut self) -> Option<i32> {
        let _ = std::process::Command::new("kill").arg("-TERM").arg(self.child.id().to_string()).status();
        let t0 = Instant::now();
        loop {
            if let Ok(Some(st)) = self.child.try_wait() {
                return st.code();
            }
            if t0.elapsed() > Duration::from_secs(20) {
                let _ = self.child.kill();
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Remaining stdout after exit.
    fn rest(&mut self) -> Vec<String> {
        let mut v = vec![];
        while let Ok(l) = self.lines.recv_timeout(Duration::from_secs(5)) {
            v.push(l);
        }
        v
    }
}

impl Drop for Bg {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `helia daemon ARGS` on the default socket (daemon routing enabled).
fn daemon_default(f: &TempProject, extra: &[&str]) -> Bg {
    let mut args = vec!["daemon", "--print-json"];
    args.extend_from_slice(extra);
    let mut c = f.cmd(&args);
    c.env_remove("HELIA_NO_DAEMON");
    Bg::spawn(c)
}

/// `helia ARGS` with daemon routing enabled (`HELIA_NO_DAEMON` unset) and
/// `HELIA_VERBOSE=1`.
fn helia_routed(f: &TempProject, args: &[&str]) -> Run {
    let mut c = f.cmd(args);
    c.env_remove("HELIA_NO_DAEMON").env("HELIA_VERBOSE", "1");
    let o = c.output().unwrap();
    Run {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn rpc_err(r: Result<Value, helia_daemon::ClientError>) -> helia_daemon::protocol::RpcError {
    match r {
        Err(helia_daemon::ClientError::Rpc(e)) => e,
        other => panic!("expected an RPC error, got {other:?}"),
    }
}

fn ids_of(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap().to_string()).collect()
}

/// `built N pages (W written, U unchanged, R removed) in T ms -> OUT; E errors, W warnings`.
fn parse_summary(s: &str) -> (u64, u64, u64, u64, String, u64, u64) {
    let line = s.lines().find(|l| l.starts_with("built ")).unwrap_or_else(|| panic!("no summary in {s:?}"));
    let num = |after: &str, l: &str| -> u64 {
        let i = l.find(after).unwrap_or_else(|| panic!("{after:?} in {l:?}")) + after.len();
        l[i..].trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap()
    };
    let pages = num("built", line);
    let written = num("pages (", line);
    let unchanged = num("written,", line);
    let removed = num("unchanged,", line);
    assert!(line.contains(" ms -> "), "{line}");
    let out = line.split(" -> ").nth(1).unwrap().split(';').next().unwrap().to_string();
    let tail = line.rsplit(';').next().unwrap();
    let errors: u64 = tail.split_whitespace().next().unwrap().parse().unwrap();
    assert!(tail.contains(" errors, ") && tail.trim_end().ends_with("warnings"), "{line}");
    let warnings: u64 = tail.split(',').nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    (pages, written, unchanged, removed, out, errors, warnings)
}

// ------------------------------------------------------------------ help, version, exit codes

/// S12-01, Rcli-01: `helia --help` lists every command of the CLI manual; `--version`
/// prints the version; each command's `--help` lists its flags.
#[test]
fn s12_01_help_version_and_every_flag() {
    let f = small();
    let r = f.helia(&["--help"]);
    r.ok();
    for c in ["build", "serve", "check", "new", "query", "set", "get", "capture", "pdf", "gc", "typst", "daemon", "lsp"]
    {
        assert!(r.stdout.lines().any(|l| l.trim_start().starts_with(c)), "{c} in {}", r.stdout);
    }
    assert!(r.stdout.contains("--root") && r.stdout.contains("--no-daemon"), "{}", r.stdout);
    let v = f.helia(&["--version"]);
    v.ok();
    assert!(v.stdout.starts_with("helia ") && v.stdout.trim().split(' ').nth(1).unwrap().contains('.'), "{}", v.stdout);
    let flags: &[(&[&str], &[&str])] = &[
        (&["build"], &["--profile", "--watch", "--pdf", "--json"]),
        (&["serve"], &["--profile", "--port", "--no-server", "--print-json", "--allow-edit"]),
        (&["check"], &["--strict", "--json"]),
        (&["new"], &["--kind", "--skeleton", "--title", "--field", "--print-path", "--json"]),
        (&["query"], &["--json"]),
        (&["set"], &["--expr"]),
        (&["get"], &[]),
        (&["capture", "refresh"], &[]),
        (&["pdf"], &["--out", "--depth", "--profile"]),
        (&["gc"], &[]),
        (&["typst", "fetch"], &[]),
        (&["daemon"], &["--socket", "--profile", "--no-watch", "--no-build", "--print-json"]),
        (&["lsp"], &[]),
    ];
    for (cmd, fl) in flags {
        let mut a = cmd.to_vec();
        a.push("--help");
        let h = f.helia(&a);
        h.ok();
        for x in *fl {
            assert!(h.stdout.contains(x), "{x} in `helia {} --help`:\n{}", cmd.join(" "), h.stdout);
        }
    }
}

/// S12-02, Rcli-02: usage errors (unknown command, unknown flag, missing
/// argument) exit 2.
#[test]
fn s12_02_usage_errors_exit_2() {
    let f = small();
    f.helia(&["frobnicate"]).code(2);
    f.helia(&["build", "--nonsense"]).code(2);
    f.helia(&["new"]).code(2); // --kind is required
    f.helia(&["set", "t-0001"]).code(2);
    f.helia(&["pdf"]).code(2);
}

/// Rcli-03: no `helia.toml` in the directory or any parent is exit 2; so is
/// `--root DIR` without one.
#[test]
fn rcli_03_no_project_is_fatal() {
    let f = TestProject::new().no_config().build();
    let r = f.helia(&["build"]);
    r.code(2);
    assert!(r.stderr.contains("helia.toml"), "{}", r.stderr);
    f.helia(&["check"]).code(2);
    let g = small();
    let r = g.helia(&["--root", f.root.as_str(), "check"]);
    r.code(2);
    assert!(r.stderr.contains("no helia.toml"), "{}", r.stderr);
}

/// Rcli-04: the root is the nearest ancestor with `helia.toml`; `--root`
/// selects another project from anywhere.
#[test]
fn rcli_04_root_discovery_and_global_root() {
    let f = small();
    std::fs::create_dir_all(f.root.join("entries/deep/er")).unwrap();
    let mut c = f.cmd(&["get", "t-0001", "title"]);
    c.current_dir(f.root.join("entries/deep/er"));
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "One");
    // `--root` from an unrelated directory (another project's root).
    let other = TestProject::new().entry("t-0001", "#helia.meta(title: [Other])\n").build();
    let r = other.helia(&["--root", f.root.as_str(), "get", "t-0001", "title"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "One");
    // `--root` is global: accepted after the subcommand too.
    let r = other.helia(&["get", "t-0001", "title", "--root", f.root.as_str()]);
    r.ok();
    assert_eq!(r.stdout.trim(), "One");
    // Relative `--root`.
    let mut c = other.cmd(&["--root", "..", "get", "t-0001", "title"]);
    c.current_dir(f.root.join("entries"));
    let o = c.output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "One");
}

// ------------------------------------------------------------------ build

/// S12-03, Mcli-01, Rcli-05: `helia build` writes the output directory, prints
/// the summary line, and a second build writes nothing.
#[test]
fn s12_03_build_writes_output_and_summary() {
    let f = small();
    let r = f.build(&[]);
    r.ok();
    let (pages, written, _u, removed, out, errors, _w) = parse_summary(&r.stdout);
    assert!(pages >= 3, "{}", r.stdout);
    assert!(written >= 3 && removed == 0 && errors == 0, "{}", r.stdout);
    assert!(out.trim().ends_with("output"), "{out}");
    for id in ["t-0001", "t-0002", "t-0003"] {
        assert!(f.exists(&format!("output/{id}.html")), "{:?}", f.list("output"));
        assert!(f.exists(&format!("output/{id}.json")), "sidecar {id}");
    }
    let r2 = f.build(&[]);
    r2.ok();
    let (p2, w2, u2, _, _, _, _) = parse_summary(&r2.stdout);
    assert_eq!((p2, w2), (pages, 0), "{}", r2.stdout);
    assert!(u2 >= 3);
    // Removing an entry removes its page.
    f.remove("entries/t-0003.hel");
    let r3 = f.build(&[]);
    let (_, _, _, rm, _, _, _) = parse_summary(&r3.stdout);
    assert!(rm >= 1 && !f.exists("output/t-0003.html"), "{}", r3.stdout);
}

/// S12-04, Rcli-06: errors make `helia build` exit 1 with human diagnostics on
/// stderr (`error[CODE]: ..` then `  --> path:line:col (id)`); the rest of
/// the project is still written.
#[test]
fn s12_04_build_errors_exit_1_with_human_diagnostics() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0404.\n").build();
    let r = f.build(&[]);
    r.code(1);
    assert!(r.stderr.contains("error[E-DANGLING-LINK]"), "{}", r.stderr);
    assert!(r.stderr.contains("--> entries/t-0001.hel:3:5 (t-0001)"), "{}", r.stderr);
    let (_, _, _, _, _, errors, _) = parse_summary(&r.stdout);
    assert_eq!(errors, 1);
    assert!(f.exists("output/t-0001.html"));
}

/// S12-05: `helia build --profile NAME` writes that profile's output directory
/// with only its visibilities; an unknown profile is an error.
#[test]
fn s12_05_build_profile() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n\
             [profiles.private]\nvisibilities = [\"public\", \"private\"]\noutput = \"out/priv\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [Pub])\n")
        .entry("t-0002", "#helia.meta(title: [Priv], visibility: \"private\")\n")
        .build();
    let r = f.build(&["--profile", "public"]);
    r.ok();
    assert!(f.exists("out/pub/t-0001.html") && !f.exists("out/pub/t-0002.html"), "{:?}", f.list("out"));
    assert!(!f.exists("out/priv"));
    let r = f.build(&["--profile", "private"]);
    r.ok();
    assert!(f.exists("out/priv/t-0002.html"));
}

/// S12-05b: `--profile NAME` naming no configured profile is an error (it
/// must not silently build the catch-all default profile, which publishes
/// private entries into `output/`).
#[test]
fn s12_05b_unknown_profile_is_an_error() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [Pub])\n")
        .entry("t-0002", "#helia.meta(title: [Priv], visibility: \"private\")\n")
        .build();
    let r = f.build(&["--profile", "pubic"]);
    assert_ne!(r.code, 0, "unknown profile: {}\n{}", r.stdout, r.stderr);
    assert!(!f.exists("output/t-0002.html"), "private entry published under a typo'd profile");
}

/// S12-06, Rcli-07: `helia build --json` prints one JSON report with
/// diagnostics in editor JSON.
#[test]
fn s12_06_build_json() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0404.\n").build();
    let (r, v) = f.build_json(&[]);
    r.code(1);
    assert_eq!(v["pages"], 1);
    assert!(v["written"].is_number() && v["timings"]["total_ms"].is_number(), "{v}");
    assert_eq!(v["errors"], 1);
    let d = &v["diagnostics"][0];
    for k in ["entry", "path", "code", "severity", "message", "range", "line", "column", "end_line", "end_column"] {
        assert!(d.get(k).is_some(), "{k} in {d}");
    }
    assert_eq!(d["code"], "E-DANGLING-LINK");
    assert_eq!((d["line"].as_u64(), d["column"].as_u64()), (Some(3), Some(5)));
    assert_eq!(r.stdout.trim().lines().count(), 1, "one JSON document");
}

/// S12-07, Mcli-02: `helia build --pdf` also exports PDFs of entries whose kind
/// sets `pdf.export` (into the store / output), and is otherwise a build.
#[test]
fn s12_07_build_pdf() {
    let f = TestProject::new()
        .entry(
            "t-kind",
            "#let paper = helia.kind(name: \"paper\", fields: (:), pdf: (export: true))\n#helia.meta(title: [Kind])\n",
        )
        .entry("t-0001", "#import \"t-kind\": paper\n#show: paper\n#helia.meta(title: [A paper])\n\nText.\n")
        .entry("t-0002", "#helia.meta(title: [Plain])\n")
        .build();
    let (r, v) = f.build_json(&["--pdf"]);
    r.ok();
    let files = f.list("output");
    let pdfs: Vec<&String> = files.iter().filter(|p| p.ends_with(".pdf")).collect();
    println!("report: {v}\nfiles: {files:?}");
    assert!(pdfs.iter().any(|p| p.contains("t-0001")), "t-0001 exported: {files:?}");
    assert!(!pdfs.iter().any(|p| p.contains("t-0002")), "plain notes not exported: {files:?}");
    // Without --pdf nothing is exported.
    let g = TestProject::new()
        .entry(
            "t-kind",
            "#let paper = helia.kind(name: \"paper\", fields: (:), pdf: (export: true))\n#helia.meta(title: [Kind])\n",
        )
        .entry("t-0001", "#import \"t-kind\": paper\n#show: paper\n#helia.meta(title: [A paper])\n")
        .build();
    g.build(&[]).ok();
    assert!(!g.list("output").iter().any(|p| p.ends_with(".pdf")));
}

/// S12-08, Rcli-08: `helia build --watch` keeps rebuilding and prints a summary
/// per build; with `--json` the events are JSON lines (`ready`, `rebuilt`
/// with `ids` and `changed`).
#[test]
fn s12_08_build_watch() {
    let f = small();
    let mut b = Bg::spawn(f.cmd(&["build", "--watch"]));
    b.wait(Duration::from_secs(60), |l| l.starts_with("built ")).expect("initial summary");
    f.write("entries/t-0001.hel", format!("{T1}\nEdited.\n"));
    let l = b.wait(Duration::from_secs(60), |l| l.starts_with("built ")).expect("summary after edit");
    let (_, written, ..) = parse_summary(&l);
    assert!(written >= 1, "{l}");
    assert!(f.read("output/t-0001.html").contains("Edited."));
    drop(b);

    let mut j = Bg::spawn(f.cmd(&["build", "--watch", "--json"]));
    let ready = j.event("ready");
    assert!(ready["pages"].is_number());
    f.write("entries/t-0002.hel", format!("{T2}\nEdited too.\n"));
    let reb = j.event("rebuilt");
    assert!(reb["ids"].as_array().unwrap().iter().any(|x| x == "t-0002"), "{reb}");
    assert!(reb["changed"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("t-0002")), "{reb}");
}

// ------------------------------------------------------------------ check

/// S12-09, Mcli-03, Rcli-09: `helia check` reports without writing; exit 0 when
/// clean, 1 on errors; human diagnostics on stdout; `--json` is an array.
#[test]
fn s12_09_check_human_and_json() {
    let f = small();
    let r = f.helia(&["check"]);
    r.ok();
    assert!(r.stdout.trim().ends_with("checked 3 entries: 0 errors, 0 warnings"), "{}", r.stdout);
    assert!(!f.exists("output"), "check writes nothing");
    let (r, d) = f.check_with(&[]);
    r.ok();
    d.assert_clean();
    assert_eq!(r.stdout.trim(), "[]");

    f.write("entries/t-0004.hel", "#helia.meta(title: [Bad])\n\nSee @t-0404.\n");
    let r = f.helia(&["check"]);
    r.code(1);
    assert!(
        r.stdout.contains("error[E-DANGLING-LINK]") && r.stdout.contains("--> entries/t-0004.hel:3:5"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("1 errors"), "{}", r.stdout);
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect_at("E-DANGLING-LINK", "error", "t-0004", "#helia.meta(title: [Bad])\n\nSee @t-0404.\n", "@t-0404");
    assert!(!f.exists("output"));
}

/// S12-10, Rcli-10: `helia check --strict` fails on warnings (and reports
/// unknown metadata fields); plain `check` does not.
#[test]
fn s12_10_check_strict() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One], colour: \"blue\")\n").build();
    let (r, d) = f.check_with(&[]);
    r.ok();
    d.assert_no_errors();
    let (r, d) = f.check_with(&["--strict"]);
    r.code(1);
    assert!(!d.0.is_empty(), "strict reports the unknown field");
    assert!(d.errors().is_empty(), "as warnings: {:#?}", d.0);
}

// ------------------------------------------------------------------ new

/// S12-11, Mcli-04, Rcli-11: `helia new --kind KIND` allocates the next ID,
/// writes the skeleton with placeholders filled, prints the ID; `--title`,
/// `--field K=V` (repeatable), `--skeleton`, `--print-path`, `--json`.
#[test]
fn s12_11_new_all_flags() {
    let f = small();
    let r = f.helia(&[
        "new",
        "--kind",
        "todo",
        "--title",
        "Buy milk",
        "--field",
        "due=2026-10-01",
        "--field",
        "priority=high",
    ]);
    r.ok();
    assert_eq!(r.stdout.trim(), "t-0004");
    let src = f.read("entries/t-0004.hel");
    assert!(src.contains("#show: todo") && src.contains("title: [Buy milk]"), "{src}");
    assert!(src.contains("due: \"2026-10-01\"") && src.contains("priority: \"high\""), "{src}");
    assert!(!src.contains("$TITLE") && !src.contains("$CURSOR"), "{src}");
    let r = f.helia(&["new", "--kind", "todo", "--skeleton", "with-due", "--title", "Dated"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "t-0005");
    assert!(f.read("entries/t-0005.hel").contains(&format!("due: \"{TODAY}\"")), "$DATE is today");
    let r = f.helia(&["new", "--kind", "note", "--title", "P", "--print-path"]);
    r.ok();
    assert_eq!(r.stdout.trim(), f.root.join("entries/t-0006.hel").as_str());
    let r = f.helia(&["new", "--kind", "note", "--json"]);
    r.ok();
    let v = r.json();
    assert_eq!(v["id"], "t-0007");
    assert!(v["path"].as_str().unwrap().ends_with("entries/t-0007.hel"));
    let cur = v["cursor"].as_u64().expect("cursor offset") as usize;
    assert!(cur <= f.read("entries/t-0007.hel").len());
    f.helia(&["check"]).ok();
    // Failures: unknown kind / skeleton exit 1 and write nothing; a
    // malformed --field is a usage error.
    let r = f.helia(&["new", "--kind", "nonsense"]);
    r.code(1);
    assert!(r.stderr.contains("E-UNKNOWN-KIND"), "{}", r.stderr);
    f.helia(&["new", "--kind", "todo", "--skeleton", "nope"]).code(1);
    f.helia(&["new", "--kind", "note", "--field", "novalue"]).code(2);
    assert!(!f.exists("entries/t-0008.hel"));
}

// ------------------------------------------------------------------ query

/// S12-12, Rcli-12: `helia query 'PROGRAM'` prints a table; `--json` an array
/// of objects keyed by column with entry refs as `{id, title}`; a bad
/// program exits 1.
#[test]
fn s12_12_query_text_and_json() {
    let f = small();
    let r = f.helia(&["query", "?X -: tag ?X \"math\""]);
    r.ok();
    assert!(r.stdout.contains("@t-0001") && r.stdout.trim_end().ends_with("(1 row)"), "{}", r.stdout);
    let r = f.helia(&["query", "?X -: tag ?X \"math\"", "--json"]);
    r.ok();
    assert_eq!(r.json(), json!([{"X": {"id": "t-0001", "title": "One"}}]));
    let r = f.helia(&["query", "?X -: ("]);
    r.code(1);
    assert!(r.stderr.contains("error["), "{}", r.stderr);
}

// ------------------------------------------------------------------ set / get

/// S12-13, T14 (entry.set formatting), Mcli-05, Rcli-13: `helia set ID FIELD
/// VALUE` edits the `helia.meta` call by syntax tree: comments and
/// spacing survive, only the target field changes; VALUE is printed by the
/// field's type; `--expr` inserts verbatim; prints the file path.
#[test]
fn s12_13_set_preserves_formatting() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n// comment before\n#helia.meta(\n    title   : [Odd   *spacing*],   // keep this\n  status:\"pending\" ,  /* and this */\n\tpriority:   \"low\",\n)\n\nBody   with  #strong[markup].\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let r = f.helia(&["set", "t-0001", "status", "done"]);
    r.ok();
    assert_eq!(r.stdout.trim(), f.root.join("entries/t-0001.hel").as_str());
    assert_eq!(f.read("entries/t-0001.hel"), src.replace("status:\"pending\"", "status:\"done\""));
    // A number field is printed verbatim, a list split on commas, content in brackets.
    f.write("entries/t-0002.hel", "#helia.meta(title: [X])\n");
    f.helia(&["set", "t-0002", "tags", "a, b"]).ok();
    assert!(f.read("entries/t-0002.hel").contains("tags: (\"a\", \"b\")"), "{}", f.read("entries/t-0002.hel"));
    f.helia(&["set", "t-0002", "title", "New *title*"]).ok();
    let s = f.read("entries/t-0002.hel");
    assert!(s.contains("title: [New \\*title\\*]") || s.contains("title: [New *title*]"), "{s}");
    // --expr: verbatim.
    f.helia(&["set", "t-0001", "priority", "--expr", "none"]).ok();
    assert!(f.read("entries/t-0001.hel").contains("priority:   none"), "{}", f.read("entries/t-0001.hel"));
    f.helia(&["get", "t-0001", "status"]).ok();
    // Failures exit 1 and print nothing on stdout.
    let r = f.helia(&["set", "t-0404", "status", "done"]);
    r.code(1);
    assert!(r.stdout.is_empty());
}

/// S12-14, Rcli-14: `helia get ID` prints metadata as pretty JSON (id, kind,
/// path, visibility, meta); `get ID FIELD` a string raw, anything else as
/// JSON, `null` when absent; unknown ID exits 1.
#[test]
fn s12_14_get() {
    let f = small();
    let r = f.helia(&["get", "t-0002"]);
    r.ok();
    assert!(r.stdout.contains("\n  \""), "pretty-printed: {}", r.stdout);
    let v = r.json();
    assert_eq!(v["id"], "t-0002");
    assert_eq!(v["kind"], "todo");
    assert_eq!(v["path"], "entries/t-0002.hel");
    assert_eq!(v["visibility"], "public");
    assert_eq!(v["meta"]["status"], "pending");
    let r = f.helia(&["get", "t-0002", "status"]);
    r.ok();
    assert_eq!(r.stdout, "pending\n");
    let r = f.helia(&["get", "t-0001", "tags"]);
    r.ok();
    assert_eq!(r.json(), json!(["math"]));
    let r = f.helia(&["get", "t-0001", "nothing"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "null");
    f.helia(&["get", "t-0404"]).code(1);
}

// ------------------------------------------------------------------ capture, pdf, gc, typst

/// S12-15, Rcli-15: `helia capture refresh [SOURCE]` with no remote sources
/// changes nothing (remote refresh: see t16_security.rs).
#[test]
fn s12_15_capture_refresh_without_remotes() {
    let f = small();
    let r = f.helia(&["capture", "refresh"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "0 branch resolutions changed");
    let r = f.helia(&["capture", "refresh", "./somewhere"]);
    println!("{r:?}");
    assert!(r.code == 0 || r.code == 1, "{r:?}");
}

/// S12-16, Rcli-16: `helia pdf ID [--out PATH] [--depth N] [--profile NAME]`
/// writes a PDF (default `./ID.pdf`), prints its path; unknown ID exits 1.
#[test]
fn s12_16_pdf() {
    let f = small();
    let r = f.helia(&["pdf", "t-0001", "--out", "one.pdf"]);
    r.ok();
    assert!(r.stdout.trim().ends_with("one.pdf"), "{}", r.stdout);
    assert!(f.read_bytes("one.pdf").starts_with(b"%PDF"));
    let r = f.helia(&["pdf", "t-0001"]);
    r.ok();
    assert!(f.read_bytes("t-0001.pdf").starts_with(b"%PDF"));
    f.helia(&["pdf", "t-0003", "--depth", "0", "--out", "d0.pdf"]).ok();
    f.helia(&["pdf", "t-0003", "--depth", "2", "--profile", "default", "--out", "d2.pdf"]);
    assert!(f.exists("d0.pdf"));
    f.helia(&["pdf", "t-0404"]).code(1);
}

/// S12-17, Rcli-17, S13 (`helia gc`): removes store objects no fact references
/// and prints the counts.
#[test]
fn s12_17_gc() {
    let f = TestProject::new()
        .file("assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .entry("t-0001", "#helia.meta(title: [One])\n\n#link(helia.asset(\"pic.svg\").url)[pic]\n")
        .build();
    f.build(&[]).ok();
    // An unreferenced object planted next to the referenced ones.
    let objs_before = f.list(".store");
    assert!(!objs_before.is_empty(), "the build stored something: {objs_before:?}");
    let sample = objs_before.iter().find(|p| p.starts_with("objects/")).cloned();
    let planted = match &sample {
        Some(s) => {
            let dir = Utf8Path::new(s).parent().unwrap().parent().unwrap();
            let p = format!(".store/{dir}/ff/{}", "f".repeat(62));
            f.write(&p, "nobody references this");
            Some(p)
        }
        None => None,
    };
    let r = f.helia(&["gc"]);
    r.ok();
    assert!(
        r.stdout.starts_with("removed ") && r.stdout.contains(" objects (") && r.stdout.contains("kept "),
        "{}",
        r.stdout
    );
    if let Some(p) = planted {
        assert!(!f.exists(&p), "unreferenced object removed: {:?}", f.list(".store"));
    }
    assert!(f.list(".store").iter().any(|p| p.starts_with("objects/")), "referenced object kept");
    // Referenced assets survive: a clean rebuild still copies the asset.
    std::fs::remove_dir_all(f.root.join("output")).unwrap();
    f.build(&[]).ok();
    assert!(f.list("output").iter().any(|p| p.starts_with("assets/") && p.ends_with(".svg")), "{:?}", f.list("output"));
}

/// S12-18, Rcli-18: `helia typst fetch` with nothing referenced; an already
/// cached package is found without network; invalid and non-`@preview`
/// specs exit 1 (no network access in any case).
#[test]
fn s12_18_typst_fetch() {
    let f = small();
    let r = f.helia(&["typst", "fetch"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "no typst packages referenced");
    let r = f.helia(&["typst", "fetch", "@local/thing:0.1.0"]);
    r.code(1);
    assert!(r.stderr.contains("E-PACKAGE") && r.stderr.contains("@preview"), "{}", r.stderr);
    let r = f.helia(&["typst", "fetch", "not a spec:"]);
    r.code(1);
    // A referenced package already in the cache: no download.
    let g = TestProject::new()
        .file(
            ".store/typst-packages/preview/fxconf/0.1.0/typst.toml",
            "[package]\nname = \"fxconf\"\nversion = \"0.1.0\"\nentrypoint = \"lib.typ\"\n",
        )
        .file(".store/typst-packages/preview/fxconf/0.1.0/lib.typ", "#let x = 1\n")
        .entry("t-0001", "#helia.meta(title: [One])\n#let pkg = \"@preview/fxconf:0.1.0\"\n")
        .build();
    let r = g.helia(&["typst", "fetch"]);
    r.ok();
    assert!(
        r.stdout.contains("@preview/fxconf:0.1.0 -> ") && r.stdout.contains("typst-packages/preview/fxconf/0.1.0"),
        "{}",
        r.stdout
    );
}

// ------------------------------------------------------------------ daemon process

/// S12-20, Mcli-06, Rdaemon-01..03: `helia daemon` listens on
/// `<root>/.helia/daemon.sock` (mode 0600), builds (`ready`), stops on SIGTERM
/// removing the socket; a second daemon is refused (exit 2); `--socket`.
#[test]
fn s12_20_daemon_lifecycle() {
    use std::os::unix::fs::PermissionsExt;
    let f = small();
    let mut d = daemon_default(&f, &[]);
    let l = d.event("listening");
    let sock = f.root.join(".helia/daemon.sock");
    assert_eq!(l["socket"], json!(sock.as_str()));
    assert!(l["pid"].is_number());
    d.event("ready");
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "socket is private");
    let r = f.helia(&["daemon"]);
    r.code(2);
    assert!(r.stderr.contains("already running"), "{}", r.stderr);
    assert_eq!(d.terminate(), Some(0));
    assert!(d.rest().iter().any(|l| l.contains("\"stopped\"")));
    assert!(!sock.exists(), "socket removed");
    // Human output and --socket (relative to cwd).
    let mut c = f.cmd(&["daemon", "--socket", ".helia/x.sock"]);
    c.env_remove("HELIA_NO_DAEMON");
    let mut h = Bg::spawn(c);
    let line = h.wait(Duration::from_secs(60), |l| l.starts_with("helia daemon listening on")).expect("listening line");
    assert!(line.contains(f.root.join(".helia/x.sock").as_str()), "{line}");
    assert_eq!(h.terminate(), Some(0));
    assert!(h.rest().iter().any(|l| l.starts_with("helia daemon stopped")));
    assert!(!f.root.join(".helia/x.sock").exists());
}

/// Rdaemon-04: `--no-build` skips the initial build; `--no-watch` ignores
/// edits on disk; `--profile` selects the profile the daemon builds.
#[test]
fn rdaemon_04_no_build_no_watch_profile() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n\
             [profiles.private]\nvisibilities = [\"public\", \"private\"]\noutput = \"out/priv\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .entry("t-0002", "#helia.meta(title: [Two], visibility: \"private\")\n")
        .build();
    let mut d = f.daemon(&["--no-build", "--no-watch"]);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!f.exists("out"), "--no-build: nothing written");
    let st = d.call("build.status", json!({})).unwrap();
    assert_eq!(st["daemon"]["watching"], false, "{st}");
    drop(d);
    let mut d = f.daemon(&["--profile", "private", "--no-watch"]);
    wait_for(Duration::from_secs(60), || f.exists("out/priv/t-0002.html").then_some(()))
        .expect("private profile built");
    let st = d.call("build.status", json!({})).unwrap();
    assert_eq!(st["daemon"]["profile"], "private", "{st}");
    // --no-watch: an edit on disk is not rebuilt.
    let before = f.read("out/priv/t-0001.html");
    f.write("entries/t-0001.hel", "#helia.meta(title: [One])\n\nChanged on disk.\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(f.read("out/priv/t-0001.html"), before);
}

/// S12-21, Mcli-07, Rdaemon-05: CLI commands use a running daemon (same
/// output and exit codes); `--no-daemon` / `HELIA_NO_DAEMON=1` force
/// in-process; `HELIA_VERBOSE` reports the choice.
#[test]
fn s12_21_cli_routes_through_daemon() {
    let f = small();
    let mut d = daemon_default(&f, &[]);
    d.event("listening");
    d.event("ready");
    let r = helia_routed(&f, &["build"]);
    r.ok();
    assert!(r.stderr.contains("helia: using the daemon at"), "{}", r.stderr);
    assert!(r.stdout.starts_with("built "), "{}", r.stdout);
    for args in [
        vec!["check"],
        vec!["check", "--json"],
        vec!["check", "--strict"],
        vec!["query", "?X -: tag ?X \"math\""],
        vec!["query", "?X -: tag ?X \"math\"", "--json"],
        vec!["get", "t-0002"],
        vec!["get", "t-0002", "status"],
        vec!["get", "t-0404"],
        vec!["query", "?X -: ("],
        vec!["capture", "refresh"],
    ] {
        let a = helia_routed(&f, &args);
        assert!(a.stderr.contains("using the daemon"), "{args:?}: {}", a.stderr);
        let mut nd = vec!["--no-daemon"];
        nd.extend(args.iter().copied());
        let b = helia_routed(&f, &nd);
        assert!(!b.stderr.contains("using the daemon"), "{args:?}");
        assert_eq!(a.code, b.code, "{args:?}\n{a:?}\n{b:?}");
        assert_eq!(a.stdout, b.stdout, "{args:?}");
    }
    // HELIA_NO_DAEMON=1 also forces in-process.
    let r = f.helia_env(&["get", "t-0001", "title"], &[("HELIA_VERBOSE", "1")]);
    assert!(!r.stderr.contains("using the daemon"));
    // Mutations through the daemon: new, set, pdf, gc.
    let r = helia_routed(&f, &["new", "--kind", "note", "--title", "Via daemon", "--json"]);
    r.ok();
    assert!(r.stderr.contains("using the daemon"));
    assert_eq!(r.json()["id"], "t-0004");
    assert!(f.read("entries/t-0004.hel").contains("Via daemon"));
    helia_routed(&f, &["set", "t-0002", "status", "done"]).ok();
    assert!(f.read("entries/t-0002.hel").contains("status: \"done\""));
    helia_routed(&f, &["set", "t-0404", "status", "done"]).code(1);
    helia_routed(&f, &["new", "--kind", "nonsense"]).code(1);
    let r = helia_routed(&f, &["pdf", "t-0001", "--out", "via.pdf"]);
    r.ok();
    assert!(f.read_bytes("via.pdf").starts_with(b"%PDF"));
    let r = helia_routed(&f, &["gc"]);
    r.ok();
    assert!(r.stdout.starts_with("removed "));
    // Commands the daemon does not answer run in-process.
    let r = helia_routed(&f, &["typst", "fetch"]);
    r.ok();
    assert_eq!(d.terminate(), Some(0));
    let r = helia_routed(&f, &["get", "t-0001", "title"]);
    assert!(r.stderr.contains("no daemon at"), "{}", r.stderr);
}

// ------------------------------------------------------------------ lsp

fn lsp_send(w: &mut impl Write, v: &Value) {
    let s = v.to_string();
    write!(w, "Content-Length: {}\r\n\r\n{}", s.len(), s).unwrap();
    w.flush().unwrap();
}

fn lsp_recv(r: &mut impl BufRead) -> Value {
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        assert!(r.read_line(&mut line).unwrap() > 0, "lsp closed");
        let t = line.trim();
        if t.is_empty() {
            break;
        }
        if let Some(n) = t.strip_prefix("Content-Length:") {
            len = n.trim().parse().unwrap();
        }
    }
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).unwrap();
    serde_json::from_slice(&buf).unwrap()
}

/// S12-22, T15: `helia lsp` speaks LSP over stdio with Content-Length framing:
/// `initialize` gets a response advertising the language-server features of the manual; a
/// dangling link is published as a diagnostic; `shutdown`/`exit` end it.
#[test]
fn s12_22_lsp_initialize() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0404.\n").build();
    for extra in [&["--no-daemon"][..], &[][..]] {
        let mut args = extra.to_vec();
        args.push("lsp");
        let mut c = f.cmd(&args);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().unwrap();
        let mut w = child.stdin.take().unwrap();
        let mut r = BufReader::new(child.stdout.take().unwrap());
        let root_uri = format!("file://{}", f.root);
        lsp_send(
            &mut w,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {"processId": null, "rootUri": root_uri, "capabilities": {}}}),
        );
        let resp = loop {
            let m = lsp_recv(&mut r);
            if m["id"] == 1 {
                break m;
            }
        };
        let caps = &resp["result"]["capabilities"];
        for k in [
            "definitionProvider",
            "hoverProvider",
            "completionProvider",
            "documentSymbolProvider",
            "codeActionProvider",
            "renameProvider",
        ] {
            assert!(!caps[k].is_null() && caps[k] != false, "{k} in {caps}");
        }
        lsp_send(&mut w, &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
        let uri = format!("file://{}/entries/t-0001.hel", f.root);
        lsp_send(
            &mut w,
            &json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {
                "uri": uri, "languageId": "typst", "version": 1, "text": f.read("entries/t-0001.hel")}}}),
        );
        let t0 = Instant::now();
        loop {
            assert!(t0.elapsed() < Duration::from_secs(60), "no diagnostics");
            let m = lsp_recv(&mut r);
            if m["method"] == "textDocument/publishDiagnostics"
                && m["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|d| d["code"] == "E-DANGLING-LINK"))
            {
                break;
            }
        }
        lsp_send(&mut w, &json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}));
        loop {
            if lsp_recv(&mut r)["id"] == 2 {
                break;
            }
        }
        lsp_send(&mut w, &json!({"jsonrpc": "2.0", "method": "exit"}));
        let st = wait_for(Duration::from_secs(20), || child.try_wait().ok().flatten());
        assert_eq!(st.and_then(|s| s.code()), Some(0));
    }
}

// ------------------------------------------------------------------ daemon methods

/// S12-23, Rdaemon-06: `entries.list(filter?, sort?)` returns IDs with
/// title, kind, mtime, visibility (plus path, tags, date); filters by kind,
/// tag, visibility, text; sorts by id/title/date/mtime; bad sort is -32602.
#[test]
fn s12_23_entries_list() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entries.list", json!({})).unwrap();
    assert_eq!(ids_of(&v), ["t-0001", "t-0002", "t-0003"]);
    let e = &v[0];
    for k in ["id", "title", "kind", "visibility", "mtime", "path", "tags"] {
        assert!(e.get(k).is_some(), "{k} in {e}");
    }
    assert_eq!((e["title"].as_str(), e["kind"].as_str()), (Some("One"), Some("note")));
    assert_eq!(v[2]["visibility"], "private");
    let k = d.call("entries.list", json!({"filter": {"kind": "todo"}})).unwrap();
    assert_eq!(ids_of(&k), ["t-0002"]);
    let t = d.call("entries.list", json!({"filter": {"tag": "math"}})).unwrap();
    assert_eq!(ids_of(&t), ["t-0001"]);
    let p = d.call("entries.list", json!({"filter": {"visibility": "private"}})).unwrap();
    assert_eq!(ids_of(&p), ["t-0003"]);
    let x = d.call("entries.list", json!({"filter": {"text": "thr"}})).unwrap();
    assert_eq!(ids_of(&x), ["t-0003"]);
    let s = d.call("entries.list", json!({"sort": "title"})).unwrap();
    assert_eq!(ids_of(&s), ["t-0001", "t-0003", "t-0002"]);
    d.call("entries.list", json!({"sort": "mtime"})).unwrap();
    d.call("entries.list", json!({"sort": "date"})).unwrap();
    let b = d.call("entries.list", json!({"filter": {"include_base": true}})).unwrap();
    assert!(ids_of(&b).iter().any(|i| i.starts_with("@base/")));
    // Positional params.
    let pos = d.call("entries.list", json!([{"kind": "todo"}, "id"])).unwrap();
    assert_eq!(ids_of(&pos), ["t-0002"]);
    assert_eq!(rpc_err(d.call("entries.list", json!({"sort": "sideways"}))).code, -32602);
}

/// S12-24: `entry.get(id)` returns source text and parsed metadata; unknown
/// ID is -32002; missing id is -32602.
#[test]
fn s12_24_entry_get() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entry.get", json!({"id": "t-0002"})).unwrap();
    assert_eq!(v["source"], T2);
    assert_eq!(v["meta"]["status"], "pending");
    assert_eq!(v["kind"], "todo");
    assert_eq!(v["overlay"], false);
    let e = rpc_err(d.call("entry.get", json!({"id": "t-0404"})));
    assert_eq!(e.code, -32002);
    assert_eq!(e.data.unwrap()["id"], "t-0404");
    assert_eq!(rpc_err(d.call("entry.get", json!({}))).code, -32602);
}

/// S12-25: `entry.facts(id)` returns the facts the entry emits (entry refs
/// as `{id, title}`).
#[test]
fn s12_25_entry_facts() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entry.facts", json!({"id": "t-0001"})).unwrap();
    let facts = Facts::from_json(&v);
    assert!(facts.has("tag", &["t-0001", "math"]), "{v}");
    assert!(facts.has("link", &["t-0001", "t-0002"]), "{v}");
    let link = v.as_array().unwrap().iter().find(|x| x["relation"] == "link").unwrap();
    assert_eq!(link["args"][1], json!({"id": "t-0002", "title": "Two"}));
    assert_eq!(rpc_err(d.call("entry.facts", json!({"id": "t-0404"}))).code, -32002);
}

/// S12-26: `entry.backlinks(id)` from the backlink relation.
#[test]
fn s12_26_entry_backlinks() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    assert_eq!(d.call("entry.backlinks", json!({"id": "t-0002"})).unwrap(), json!(["t-0001", "t-0003"]));
    assert_eq!(d.call("entry.backlinks", json!({"id": "t-0003"})).unwrap(), json!([]));
    assert_eq!(rpc_err(d.call("entry.backlinks", json!({"id": "t-0404"}))).code, -32002);
}

/// S12-27: `entry.render(id, profile?)` returns body HTML for preview.
#[test]
fn s12_27_entry_render() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entry.render", json!({"id": "t-0001"})).unwrap();
    let html = v["html"].as_str().unwrap();
    assert!(html_text(html).contains("Hello"), "{html}");
    assert!(!html.contains("<html"), "body only: {html}");
    let v = d.call("entry.render", json!({"id": "t-0003", "profile": null})).unwrap();
    assert!(html_text(v["html"].as_str().unwrap()).contains("Links to"));
    assert_eq!(rpc_err(d.call("entry.render", json!({"id": "t-0404"}))).code, -32002);
}

/// S12-28: `entry.pdf(id, depth?, profile?)` returns the path of the
/// exported PDF in the store.
#[test]
fn s12_28_entry_pdf() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entry.pdf", json!({"id": "t-0001", "depth": 1})).unwrap();
    let path = v["path"].as_str().unwrap();
    assert!(Utf8Path::new(path).starts_with(f.root.join(".store")), "in the store: {path}");
    assert!(std::fs::read(path).unwrap().starts_with(b"%PDF"));
    assert!(v["hash"].is_string() && v["size"].as_u64().unwrap() > 0 && v["cached"].is_boolean(), "{v}");
    let again = d.call("entry.pdf", json!({"id": "t-0001", "depth": 1})).unwrap();
    assert_eq!(again["cached"], true, "{again}");
    assert_eq!(rpc_err(d.call("entry.pdf", json!({"id": "t-0404"}))).code, -32002);
}

/// S12-29, Rdaemon-07: `entry.create(kind, skeleton?, fields)` allocates an
/// ID, writes the skeleton, returns `{id, path, cursor}`; unknown kind is
/// -32000 with the helia code.
#[test]
fn s12_29_entry_create() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d
        .call(
            "entry.create",
            json!({"kind": "todo", "skeleton": "with-due", "fields": {"title": "Created", "priority": "high"}}),
        )
        .unwrap();
    assert_eq!(v["id"], "t-0004");
    assert_eq!(v["path"], f.root.join("entries/t-0004.hel").as_str());
    assert!(v["cursor"].is_number());
    let s = f.read("entries/t-0004.hel");
    assert!(s.contains("title: [Created]") && s.contains("priority: \"high\"") && s.contains(TODAY), "{s}");
    let v = d.call("entry.create", json!({"kind": "note", "fields": [["title", "Pairs"]]})).unwrap();
    assert_eq!(v["id"], "t-0005");
    let e = rpc_err(d.call("entry.create", json!({"kind": "nonsense"})));
    assert_eq!(e.code, -32000);
    assert_eq!(e.data.unwrap()["code"], "E-UNKNOWN-KIND");
    // The daemon knows the new entry at once.
    let g = d.call("entry.get", json!({"id": "t-0005"})).unwrap();
    assert_eq!(g["meta"]["title"], "Pairs");
}

/// S12-30, T14: `entry.set(id, field, value)` is the only source-editing
/// method and edits by syntax tree: comments and spacing survive, only the
/// target field changes; `{path, changed}`.
#[test]
fn s12_30_entry_set_by_syntax_tree() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(\n  title :  [Keep   me],  // c1\n  status:\"pending\",/* c2 */\n)\n// tail comment\nBody.\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("entry.set", json!({"id": "t-0001", "field": "status", "value": "done"})).unwrap();
    assert_eq!(v["changed"], true);
    assert_eq!(v["path"], f.root.join("entries/t-0001.hel").as_str());
    assert_eq!(f.read("entries/t-0001.hel"), src.replace("status:\"pending\"", "status:\"done\""));
    let v = d.call("entry.set", json!({"id": "t-0001", "field": "status", "value": "done"})).unwrap();
    assert_eq!(v["changed"], false);
    // A new field is inserted, the rest kept.
    d.call("entry.set", json!({"id": "t-0001", "field": "due", "value": "2026-12-01"})).unwrap();
    let s = f.read("entries/t-0001.hel");
    assert!(
        s.contains("due: \"2026-12-01\"")
            && s.contains("// c1")
            && s.contains("/* c2 */")
            && s.contains("// tail comment"),
        "{s}"
    );
    d.call("entry.set", json!({"id": "t-0001", "field": "priority", "value": "none", "expr": true})).unwrap();
    assert!(f.read("entries/t-0001.hel").contains("priority: none"));
    assert_eq!(rpc_err(d.call("entry.set", json!({"id": "t-0404", "field": "a", "value": "b"}))).code, -32002);
    assert_eq!(rpc_err(d.call("entry.set", json!({"id": "t-0001"}))).code, -32602);
    // No other method changes the file.
    let before = f.read("entries/t-0001.hel");
    for (m, p) in [
        ("entries.list", json!({})),
        ("entry.get", json!({"id": "t-0001"})),
        ("entry.render", json!({"id": "t-0001"})),
        ("entry.diagnostics", json!({})),
        ("build.run", json!({})),
        ("check.run", json!({})),
        ("entry.source.set", json!({"id": "t-0001", "text": "overlay"})),
        ("entry.source.clear", json!({"id": "t-0001"})),
    ] {
        d.call(m, p).unwrap();
        assert_eq!(f.read("entries/t-0001.hel"), before, "{m} touched the source");
    }
}

/// S12-31: `entry.diagnostics(id?)` returns the current diagnostics (items
/// with code, severity, rendered text, 1-based positions).
#[test]
fn s12_31_entry_diagnostics() {
    let f = small();
    f.write("entries/t-0004.hel", "#helia.meta(title: [Bad])\n\nSee @t-0404.\n");
    let mut d = f.daemon(&["--no-watch"]);
    let all = d.call("entry.diagnostics", json!({})).unwrap();
    let dl = all.as_array().unwrap().iter().find(|x| x["code"] == "E-DANGLING-LINK").expect("dangling link");
    assert_eq!(dl["entry"], "t-0004");
    assert_eq!(dl["severity"], "error");
    assert_eq!((dl["line"].as_u64(), dl["column"].as_u64()), (Some(3), Some(5)));
    assert!(dl["rendered"].as_str().unwrap().contains("error[E-DANGLING-LINK]"));
    assert_eq!(d.call("entry.diagnostics", json!({"id": "t-0001"})).unwrap(), json!([]));
    let one = d.call("entry.diagnostics", json!({"id": "t-0004"})).unwrap();
    assert_eq!(one.as_array().unwrap().len(), 1);
    assert_eq!(rpc_err(d.call("entry.diagnostics", json!({"id": "t-0404"}))).code, -32002);
}

/// S12-32: `link.resolve(text, from?)` resolves as the compiler would.
#[test]
fn s12_32_link_resolve() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\n\n= Intro <intro>\n\nText.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("link.resolve", json!({"text": "t-0001"})).unwrap();
    assert_eq!(
        (v["id"].as_str(), v["exists"].as_bool(), v["title"].as_str()),
        (Some("t-0001"), Some(true), Some("One"))
    );
    assert_eq!(v["path"], "entries/t-0001.hel");
    let v = d.call("link.resolve", json!({"text": "t-0001:intro", "from": "t-0002"})).unwrap();
    assert_eq!((v["label"].as_str(), v["label_exists"].as_bool()), (Some("intro"), Some(true)), "{v}");
    let v = d.call("link.resolve", json!({"text": "t-0001:nope"})).unwrap();
    assert_eq!(v["label_exists"], false);
    let v = d.call("link.resolve", json!({"text": "t-0404"})).unwrap();
    assert_eq!(v["exists"], false);
}

/// S12-33, Mcli-08: `kinds.list()` returns kinds with fields and skeletons;
/// a project kind appears there at once (API extension is by kinds only).
#[test]
fn s12_33_kinds_list() {
    let f = TestProject::new()
        .entry(
            "t-kind",
            "#let recipe = helia.kind(name: \"recipe\", fields: (servings: \"number\"), skeletons: (default: ```\n#import \"t-kind\": recipe\n#show: recipe\n#helia.meta(title: [$TITLE], servings: 2)\n```))\n#helia.meta(title: [Kinds])\n",
        )
        .build();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("kinds.list", json!({})).unwrap();
    let find = |n: &str| {
        v.as_array().unwrap().iter().find(|k| k["name"] == n).cloned().unwrap_or_else(|| panic!("{n} in {v}"))
    };
    let todo = find("todo");
    let status = todo["fields"].as_array().unwrap().iter().find(|f| f["name"] == "status").unwrap();
    assert!(status["values"].as_array().unwrap().iter().any(|x| x == "done"), "{status}");
    assert!(todo["skeletons"]["default"].is_string() && todo["skeletons"]["with-due"].is_string());
    let recipe = find("recipe");
    assert_eq!(recipe["defined_in"], "t-kind");
    assert!(
        recipe["fields"].as_array().unwrap().iter().any(|f| f["name"] == "servings" && f["type"] == "number"),
        "{recipe}"
    );
    // Usable by entry.create and entry.set at once.
    let c = d.call("entry.create", json!({"kind": "recipe", "title": "Soup"})).unwrap();
    let id = c["id"].as_str().unwrap().to_string();
    d.call("entry.set", json!({"id": id, "field": "servings", "value": "4"})).unwrap();
    assert!(f.read(&format!("entries/{id}.hel")).contains("servings: 4"), "{}", f.read(&format!("entries/{id}.hel")));
}

/// S12-34: `query.run(program, shape?)` returns rows; `format: "text"` the
/// CLI table; a bad program is -32000.
#[test]
fn s12_34_query_run() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let v = d.call("query.run", json!({"program": "?X -: tag ?X \"math\""})).unwrap();
    assert_eq!(v, json!([{"X": {"id": "t-0001", "title": "One"}}]));
    let v =
        d.call("query.run", json!({"program": "?X, ?S -: meta ?X \"status\" ?S", "shape": {"S": "string"}})).unwrap();
    assert_eq!(v, json!([{"X": {"id": "t-0002", "title": "Two"}, "S": "pending"}]));
    let t = d.call("query.run", json!({"program": "?X -: tag ?X \"math\"", "format": "text"})).unwrap();
    assert!(t.as_str().unwrap().contains("(1 row)"), "{t}");
    let e = rpc_err(d.call("query.run", json!({"program": "?X -: ("})));
    assert_eq!(e.code, -32000);
    assert_eq!(rpc_err(d.call("query.run", json!({}))).code, -32602);
}

/// S12-35: `capture.refresh(source?)` with no remotes returns no changes.
#[test]
fn s12_35_capture_refresh_method() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    assert_eq!(d.call("capture.refresh", json!({})).unwrap(), json!([]));
}

/// S12-36, T14 golden: `watch.subscribe()` then an edit on disk arrives as a
/// `rebuilt` notification (with the edited ID); mutating requests publish
/// `rebuilt` with `cause: "request"`.
#[test]
fn s12_36_watch_subscribe_rebuilt() {
    let f = small();
    let mut d = f.daemon(&[]);
    let _ = wait_for(Duration::from_secs(60), || {
        d.call("build.status", json!({})).ok().filter(|s| s["daemon"]["ready"] == true)
    })
    .expect("ready");
    let s = d.call("watch.subscribe", json!({})).unwrap();
    assert_eq!(s["subscribed"], true);
    assert_eq!(s["ready"], true);
    f.write("entries/t-0003.hel", format!("{T3}\nEdited on disk.\n"));
    let t0 = Instant::now();
    let n = loop {
        assert!(t0.elapsed() < Duration::from_secs(60), "no rebuilt notification");
        if let Some(n) = d.client.next_notification(Some(Duration::from_secs(5))).unwrap()
            && n.method == "rebuilt"
        {
            break n;
        }
    };
    assert!(n.params["ids"].as_array().unwrap().iter().any(|x| x == "t-0003"), "{:?}", n.params);
    assert_eq!(n.params["cause"], "watch");
    d.call("entry.set", json!({"id": "t-0002", "field": "status", "value": "done"})).unwrap();
    let t0 = Instant::now();
    let n = loop {
        assert!(t0.elapsed() < Duration::from_secs(60), "no rebuilt after entry.set");
        if let Some(n) = d.client.next_notification(Some(Duration::from_secs(5))).unwrap()
            && n.method == "rebuilt"
        {
            break n;
        }
    };
    assert_eq!(n.params["cause"], "request");
    let u = d.call("watch.unsubscribe", json!({})).unwrap();
    assert_eq!(u["subscribed"], false);
}

/// S12-37, Rdaemon-08: `build.status()` returns graph statistics, the last
/// build's timings and daemon counters.
#[test]
fn s12_37_build_status() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let _ = wait_for(Duration::from_secs(60), || {
        d.call("build.status", json!({})).ok().filter(|s| s["daemon"]["ready"] == true)
    })
    .expect("ready");
    let v = d.call("build.status", json!({})).unwrap();
    assert!(v["last_build"].is_object(), "{v}");
    let dm = &v["daemon"];
    for k in
        ["version", "pid", "socket", "profile", "watching", "ready", "uptime_ms", "requests", "subscribers", "overlays"]
    {
        assert!(dm.get(k).is_some(), "{k} in {dm}");
    }
    assert_eq!(dm["socket"], d.socket.as_str());
}

/// Rdaemon-09: extensions `build.run`, `check.run`, `gc` answer like the
/// CLI commands.
#[test]
fn rdaemon_09_build_check_gc_extensions() {
    let f = small();
    f.write("entries/t-0004.hel", "#helia.meta(title: [Bad])\n\nSee @t-0404.\n");
    let mut d = f.daemon(&["--no-watch", "--no-build"]);
    let b = d.call("build.run", json!({})).unwrap();
    assert_eq!(b["pages"], 4);
    assert_eq!(b["errors"], 1);
    assert!(f.exists("output/t-0001.html"));
    let c = d.call("check.run", json!({"strict": false})).unwrap();
    assert_eq!(
        (c["entries"].as_u64(), c["errors"].as_u64(), c["failed"].as_bool()),
        (Some(4), Some(1), Some(true)),
        "{c}"
    );
    assert!(c["diagnostics"].as_array().unwrap().iter().any(|x| x["code"] == "E-DANGLING-LINK"));
    let g = d.call("gc", json!({})).unwrap();
    for k in ["kept", "removed", "removed_keys", "freed_bytes"] {
        assert!(g[k].is_number(), "{k} in {g}");
    }
}

/// Rdaemon-10: `entry.source.set` / `entry.source.clear` overlay the
/// entry's source in memory (diagnostics reflect it) and never touch the
/// disk.
#[test]
fn rdaemon_10_source_overlay_never_touches_disk() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let before = f.read("entries/t-0001.hel");
    let r = d
        .call(
            "entry.source.set",
            json!({"id": "t-0001", "text": "#helia.meta(title: [Over])\n\n#no-such-function()\n"}),
        )
        .unwrap();
    assert_eq!(r["overlay"], true);
    assert!(r["diagnostics"].as_array().unwrap().iter().any(|x| x["severity"] == "error"), "{r}");
    assert_eq!(f.read("entries/t-0001.hel"), before);
    let g = d.call("entry.get", json!({"id": "t-0001"})).unwrap();
    assert_eq!((g["overlay"].as_bool(), g["meta"]["title"].as_str()), (Some(true), Some("Over")), "{g}");
    let r = d.call("entry.source.clear", json!({"id": "t-0001"})).unwrap();
    assert_eq!(r["overlay"], false);
    assert_eq!(r["diagnostics"], json!([]));
    assert_eq!(d.call("entry.get", json!({"id": "t-0001"})).unwrap()["meta"]["title"], "One");
    assert_eq!(f.read("entries/t-0001.hel"), before);
}

/// S12-38, Rdaemon-11: JSON-RPC error codes: -32601 unknown method, -32602
/// invalid params, -32002 no such entry, -32700 parse error (raw socket),
/// -32600 invalid request; notifications get no answer; batches.
#[test]
fn s12_38_jsonrpc_error_codes() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    assert_eq!(rpc_err(d.call("no.such.method", json!({}))).code, -32601);
    assert_eq!(rpc_err(d.call("entry.get", json!({"id": {"not": "a string"}}))).code, -32602);
    assert_eq!(rpc_err(d.call("entry.get", json!({"id": "t-0404"}))).code, -32002);
    // Raw socket: parse error, invalid request, batch, notification.
    let mut s = std::os::unix::net::UnixStream::connect(&d.socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut rd = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    s.write_all(b"{this is not json\n").unwrap();
    rd.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["error"]["code"], -32700, "{v}");
    assert!(v["id"].is_null());
    s.write_all(b"{\"jsonrpc\":\"1.0\",\"id\":7,\"method\":\"kinds.list\"}\n").unwrap();
    line.clear();
    rd.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["error"]["code"], -32600, "{v}");
    // A notification (no id) gets no answer; the next request does.
    s.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"kinds.list\"}\n").unwrap();
    s.write_all(b"[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"entry.get\",\"params\":{\"id\":\"t-0001\"}},{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"nope\"}]\n").unwrap();
    line.clear();
    rd.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    let arr = v.as_array().unwrap_or_else(|| panic!("batch answer: {v}"));
    assert_eq!(arr.len(), 2);
    let by_id = |i: i64| arr.iter().find(|x| x["id"] == i).unwrap();
    assert_eq!(by_id(1)["result"]["id"], "t-0001");
    assert_eq!(by_id(2)["error"]["code"], -32601);
    // Content-Length framing on the same socket.
    let body = r#"{"jsonrpc":"2.0","id":9,"method":"entry.backlinks","params":["t-0002"]}"#;
    write!(s, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    let mut len = 0;
    loop {
        line.clear();
        rd.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.trim().strip_prefix("Content-Length:") {
            len = n.trim().parse().unwrap();
        }
    }
    let mut buf = vec![0; len];
    rd.read_exact(&mut buf).unwrap();
    let v: Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(v["result"], json!(["t-0001", "t-0003"]));
}

/// Rdaemon-12: every method in the manual's daemon API table and the README table is
/// dispatched (none answers -32601), except the in-progress `render.*`.
#[test]
fn rdaemon_12_every_method_is_known() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    for m in [
        "entries.list",
        "entry.get",
        "entry.facts",
        "entry.backlinks",
        "entry.render",
        "entry.pdf",
        "entry.create",
        "entry.set",
        "entry.diagnostics",
        "entry.source.set",
        "entry.source.clear",
        "link.resolve",
        "kinds.list",
        "query.run",
        "capture.refresh",
        "watch.subscribe",
        "watch.unsubscribe",
        "build.status",
        "build.run",
        "check.run",
        "gc",
    ] {
        // Missing required params are -32602, never -32601.
        if let Err(helia_daemon::ClientError::Rpc(e)) = d.call(m, json!({"id": "t-0404"})) {
            assert_ne!(e.code, -32601, "{m}");
        }
    }
}

// ------------------------------------------------------------------ HTTP (helia serve)

/// S12-39, Mcli-09, Rcli-20: `helia serve` binds loopback only; the URL is
/// `http://127.0.0.1:PORT/`; connecting through a non-loopback address of
/// the machine fails.
#[test]
fn s12_39_serve_binds_loopback_only() {
    let f = small();
    let s = f.serve(&[]);
    s.wait_event("ready", Duration::from_secs(60)).expect("ready");
    assert!(s.url.starts_with("http://127.0.0.1:"), "{}", s.url);
    let port: u16 = s.addr().rsplit(':').next().unwrap().parse().unwrap();
    // Find a non-loopback IPv4 address of this machine by routing a UDP
    // socket (no packet is sent).
    let ext = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|u| u.connect("192.0.2.1:9").map(|_| u))
        .and_then(|u| u.local_addr())
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    match ext {
        Some(ip) => {
            let r = std::net::TcpStream::connect_timeout(&(ip, port).into(), Duration::from_secs(3));
            assert!(r.is_err(), "helia serve reachable on {ip}:{port}");
        }
        None => eprintln!("no non-loopback interface address found; only the URL was checked"),
    }
    // Static pages are served.
    let r = http(&s.addr(), "GET", "/t-0001.html", &[], "");
    assert_eq!(r.status, 200);
}

/// S12-40, Rcli-21: served HTML gets the live-reload script (`/_helia/live`
/// server-sent events); the event stream answers.
#[test]
fn s12_40_serve_live_reload_script() {
    let f = small();
    let s = f.serve(&[]);
    s.wait_event("ready", Duration::from_secs(60)).expect("ready");
    let r = http(&s.addr(), "GET", "/t-0001.html", &[], "");
    assert_eq!(r.status, 200);
    assert!(r.body.contains("EventSource('/_helia/live')"), "{}", r.body);
    // Non-HTML is not modified.
    let css = f.list("output").into_iter().find(|p| p.ends_with(".css"));
    if let Some(css) = css {
        let r = http(&s.addr(), "GET", &format!("/{css}"), &[], "");
        assert!(!r.body.contains("EventSource"));
    }
    // /_helia/live is an SSE stream.
    let mut st = std::net::TcpStream::connect(s.addr()).unwrap();
    write!(st, "GET /_helia/live HTTP/1.1\r\nHost: {}\r\n\r\n", s.addr()).unwrap();
    st.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut buf = [0u8; 512];
    let n = st.read(&mut buf).unwrap();
    let head = String::from_utf8_lossy(&buf[..n]);
    assert!(head.starts_with("HTTP/1.1 200") && head.to_lowercase().contains("text/event-stream"), "{head}");
    // An edit is rebuilt and reported.
    f.write("entries/t-0001.hel", format!("{T1}\nLive.\n"));
    let reb = s.wait_event("rebuilt", Duration::from_secs(60)).expect("rebuilt");
    assert!(reb["ids"].as_array().unwrap().iter().any(|x| x == "t-0001"));
    let r = http(&s.addr(), "GET", "/t-0001.html", &[], "");
    assert!(r.body.contains("Live."));
}

/// S12-41, Rdaemon-13: `/api` answers JSON-RPC; mutating methods are refused
/// (-32001) without `--allow-edit` and nothing changes on disk.
#[test]
fn s12_41_http_api_refuses_mutations_without_allow_edit() {
    let f = small();
    let s = f.serve(&[]);
    let r = rpc_http(&s.addr(), "entries.list", json!({}));
    assert_eq!(r.status, 200);
    assert_eq!(ids_of(&r.json()["result"]), ["t-0001", "t-0002", "t-0003"]);
    let before = f.read("entries/t-0002.hel");
    for (m, p) in [
        ("entry.set", json!({"id": "t-0002", "field": "status", "value": "done"})),
        ("entry.create", json!({"kind": "note", "title": "No"})),
        ("capture.refresh", json!({})),
        ("gc", json!({})),
        ("build.run", json!({})),
        ("entry.source.set", json!({"id": "t-0002", "text": "x"})),
        ("entry.source.clear", json!({"id": "t-0002"})),
    ] {
        let r = rpc_http(&s.addr(), m, p);
        assert_eq!(r.json()["error"]["code"], -32001, "{m}: {}", r.body);
    }
    assert_eq!(f.read("entries/t-0002.hel"), before);
    assert!(!f.exists("entries/t-0004.hel"));
    // Read-only methods work.
    for (m, p) in [
        ("entry.get", json!({"id": "t-0001"})),
        ("kinds.list", json!({})),
        ("query.run", json!({"program": "?X -: tag ?X \"math\""})),
        ("check.run", json!({})),
        ("build.status", json!({})),
    ] {
        let r = rpc_http(&s.addr(), m, p);
        assert!(r.json()["result"].is_object() || r.json()["result"].is_array(), "{m}: {}", r.body);
    }
    // Over HTTP, query.run sees the served profile's facts only.
    let r = rpc_http(&s.addr(), "query.run", json!({"program": "?X -: entry ?X, not tag ?X \"base\""}));
    println!("{}", r.body);
}

/// S12-42: with `--allow-edit` mutating methods are allowed over HTTP.
#[test]
fn s12_42_http_api_allows_mutations_with_allow_edit() {
    let f = small();
    let s = f.serve(&["--allow-edit"]);
    let r = rpc_http(&s.addr(), "entry.set", json!({"id": "t-0002", "field": "status", "value": "done"}));
    assert_eq!(r.json()["result"]["changed"], true, "{}", r.body);
    assert!(f.read("entries/t-0002.hel").contains("status: \"done\""));
    let r = rpc_http(&s.addr(), "entry.create", json!({"kind": "note", "title": "Over HTTP"}));
    assert_eq!(r.json()["result"]["id"], "t-0004", "{}", r.body);
    assert!(f.exists("entries/t-0004.hel"));
}

/// S12-43, Rdaemon-14: non-loopback `Host` (DNS rebinding) and foreign
/// `Origin` are 403; non-JSON content type is 415; notification-only
/// requests are 204.
#[test]
fn s12_43_http_guards() {
    let f = small();
    let s = f.serve(&[]);
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"kinds.list"}"#;
    let r = http(&s.addr(), "POST", "/api", &[("Host", "evil.example"), ("Content-Type", "application/json")], body);
    assert_eq!(r.status, 403);
    let r = http(
        &s.addr(),
        "POST",
        "/api",
        &[("Content-Type", "application/json"), ("Origin", "https://evil.example")],
        body,
    );
    assert_eq!(r.status, 403);
    let r = http(&s.addr(), "POST", "/api", &[("Content-Type", "text/plain")], body);
    assert_eq!(r.status, 415);
    let r = http(&s.addr(), "POST", "/api", &[("Host", "localhost:1"), ("Content-Type", "application/json")], body);
    assert_eq!(r.status, 200, "localhost is loopback");
    let r = http(
        &s.addr(),
        "POST",
        "/api",
        &[("Content-Type", "application/json")],
        r#"{"jsonrpc":"2.0","method":"kinds.list"}"#,
    );
    assert_eq!(r.status, 204);
    let r = http(&s.addr(), "POST", "/api", &[("Content-Type", "application/json")], "{nope");
    assert_eq!(r.json()["error"]["code"], -32700);
    // watch.subscribe is refused over HTTP (use /api/events).
    assert_eq!(rpc_http(&s.addr(), "watch.subscribe", json!({})).json()["error"]["code"], -32001);
}

/// S12-44, Rdaemon-15: `GET /api/events` is an SSE stream whose first
/// event is `subscribed`; an edit arrives as `rebuilt`.
#[test]
fn s12_44_http_events_sse() {
    let f = small();
    let s = f.serve(&[]);
    s.wait_event("ready", Duration::from_secs(60)).expect("ready");
    let mut st = std::net::TcpStream::connect(s.addr()).unwrap();
    write!(st, "GET /api/events HTTP/1.1\r\nHost: {}\r\n\r\n", s.addr()).unwrap();
    st.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut rd = BufReader::new(st);
    let mut line = String::new();
    rd.read_line(&mut line).unwrap();
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");
    let first_event = loop {
        line.clear();
        assert!(rd.read_line(&mut line).unwrap() > 0);
        if let Some(e) = line.trim().strip_prefix("event: ") {
            break e.to_string();
        }
    };
    assert_eq!(first_event, "subscribed");
    f.write("entries/t-0003.hel", format!("{T3}\nSSE.\n"));
    let data = loop {
        line.clear();
        assert!(rd.read_line(&mut line).unwrap() > 0, "stream closed");
        if line.trim() == "event: rebuilt" {
            line.clear();
            rd.read_line(&mut line).unwrap();
            break line.trim().strip_prefix("data: ").unwrap().to_string();
        }
    };
    let v: Value = serde_json::from_str(&data).unwrap();
    assert!(v["ids"].as_array().unwrap().iter().any(|x| x == "t-0003"), "{v}");
}

/// S12-45, Mcli-10: `helia serve --no-server --print-json` watches without
/// serving (JSON events on stdout); `helia serve` also answers the project
/// socket so CLI commands route to it.
#[test]
fn s12_45_serve_no_server_and_socket() {
    let f = small();
    let mut b = Bg::spawn(f.cmd(&["serve", "--no-server", "--print-json"]));
    let ready = b.event("ready");
    assert!(ready["pages"].is_number());
    assert!(!b.seen.iter().any(|l| l.contains("\"serving\"")), "{:?}", b.seen);
    f.write("entries/t-0001.hel", format!("{T1}\nNo server.\n"));
    let reb = b.event("rebuilt");
    assert!(reb["ids"].as_array().unwrap().iter().any(|x| x == "t-0001"));
    drop(b);
    // Human `serving URL` line, and the socket.
    let mut c = f.cmd(&["serve", "--port", "0"]);
    c.env_remove("HELIA_NO_DAEMON");
    let mut h = Bg::spawn(c);
    let l = h.wait(Duration::from_secs(60), |l| l.starts_with("serving ")).expect("serving line");
    assert!(l.starts_with("serving http://127.0.0.1:"), "{l}");
    let _ = wait_for(Duration::from_secs(30), || f.exists(".helia/daemon.sock").then_some(()));
    let r = helia_routed(&f, &["get", "t-0001", "title"]);
    r.ok();
    assert!(r.stderr.contains("using the daemon"), "{}", r.stderr);
    assert_eq!(h.terminate(), Some(0));
}

/// S12-46: `helia serve --profile NAME` serves that profile's output.
#[test]
fn s12_46_serve_profile() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n\
             [profiles.private]\nvisibilities = [\"public\", \"private\"]\noutput = \"out/priv\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [Pub])\n")
        .entry("t-0002", "#helia.meta(title: [Priv], visibility: \"private\")\n")
        .build();
    let s = f.serve(&["--profile", "public"]);
    s.wait_event("ready", Duration::from_secs(60)).expect("ready");
    assert_eq!(http(&s.addr(), "GET", "/t-0001.html", &[], "").status, 200);
    assert_eq!(http(&s.addr(), "GET", "/t-0002.html", &[], "").status, 404);
    assert!(f.exists("out/pub/t-0001.html"));
}

// ------------------------------------------------------------------ more daemon README claims

/// Rdaemon-03: SIGINT and SIGHUP also stop the daemon cleanly and remove
/// the socket (SIGTERM: s12_20).
#[test]
fn rdaemon_03_sigint_and_sighup_stop_the_daemon() {
    for sig in ["-INT", "-HUP"] {
        let f = small();
        let mut d = f.daemon(&["--no-watch"]);
        d.call("kinds.list", json!({})).unwrap();
        let _ = std::process::Command::new("kill").arg(sig).arg(d.child.id().to_string()).status();
        let st = wait_for(Duration::from_secs(20), || d.child.try_wait().ok().flatten());
        assert_eq!(st.and_then(|s| s.code()), Some(0), "{sig}");
        assert!(!d.socket.exists(), "{sig}: socket removed");
    }
}

/// Rdaemon-05b: `HELIA_DAEMON_SOCKET` overrides the socket the CLI routes to.
#[test]
fn rdaemon_05b_helia_daemon_socket_override() {
    let f = small();
    let d = f.daemon(&["--no-watch"]);
    let mut c = f.cmd(&["get", "t-0001", "title"]);
    c.env_remove("HELIA_NO_DAEMON").env("HELIA_VERBOSE", "1").env("HELIA_DAEMON_SOCKET", d.socket.as_str());
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains(&format!("using the daemon at {}", d.socket)), "{err}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "One");
}

/// Rdaemon-16: in Content-Length framing, response bodies are pure ASCII
/// (non-ASCII escaped as `\uXXXX`) so the declared length is exact.
#[test]
fn rdaemon_16_content_length_bodies_are_ascii() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [Größe → ∞])\n").build();
    let d = f.daemon(&["--no-watch"]);
    let mut s = std::os::unix::net::UnixStream::connect(&d.socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"entry.get","params":{"id":"t-0001"}}"#;
    write!(s, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    let mut rd = BufReader::new(s);
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        rd.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.trim().strip_prefix("Content-Length:") {
            len = n.trim().parse().unwrap();
        }
    }
    let mut buf = vec![0; len];
    rd.read_exact(&mut buf).unwrap();
    assert!(buf.is_ascii(), "{}", String::from_utf8_lossy(&buf));
    let v: Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(v["result"]["meta"]["title"], "Größe → ∞");
}

/// Rdaemon-19: over HTTP, `query.run` defaults to the served profile's fact
/// view (private entries are invisible to a public server).
#[test]
fn rdaemon_19_http_query_sees_served_profile() {
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n\
             [profiles.private]\nvisibilities = [\"public\", \"private\"]\noutput = \"out/priv\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [Pub], tags: (\"x\",))\n")
        .entry("t-0002", "#helia.meta(title: [Priv], tags: (\"x\",), visibility: \"private\")\n")
        .build();
    let s = f.serve(&["--profile", "public"]);
    let r = rpc_http(&s.addr(), "query.run", json!({"program": "?X -: tag ?X \"x\""}));
    assert_eq!(r.json()["result"], json!([{"X": {"id": "t-0001", "title": "Pub"}}]), "{}", r.body);
    let r = rpc_http(&s.addr(), "query.run", json!({"program": "?X -: tag ?X \"x\"", "profile": "private"}));
    assert_eq!(r.json()["result"].as_array().unwrap().len(), 2, "{}", r.body);
}

/// Rdaemon-20: for optional scalar params, `null`, `{}` and `""` mean absent.
#[test]
fn rdaemon_20_null_empty_object_and_empty_string_mean_absent() {
    let f = small();
    let mut d = f.daemon(&["--no-watch"]);
    let want = d.call("entry.render", json!({"id": "t-0001"})).unwrap();
    for absent in [json!(null), json!({}), json!("")] {
        let v = d.call("entry.render", json!({"id": "t-0001", "profile": absent.clone()})).unwrap();
        assert_eq!(v, want, "profile = {absent}");
        let all = d.call("entry.diagnostics", json!({"id": absent.clone()})).unwrap();
        assert!(all.is_array(), "id = {absent}");
    }
}
