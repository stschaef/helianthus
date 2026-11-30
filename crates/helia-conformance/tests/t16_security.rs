//! T16: the security checklist (release gate), end to end.
//! Test IDs: `T16-NN`.
//!
//! Deeper coverage elsewhere: sanitizer corpus `crates/helia-render/tests/sanitize.rs`
//! and `tests/s07_externs.rs::s7_15_sanitization_unless_trusted`; sandbox
//! `crates/helia-extern/tests/runner.rs` and `tests/s07_externs.rs::s7_17_sandbox_path_discipline`;
//! remote captures `crates/helia-capture/tests/t7_captures.rs` and
//! `tests/s08_captures.rs::s8_11_remote_sources_and_refresh`; HTTP API
//! `tests/s12_cli_daemon.rs::s12_39..s12_44`.

use std::io::{Read, Write};
use std::time::Duration;

use helia_conformance::*;

const PUBLIC_PRIVATE: &str = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\nallow-html = false\n\
[profiles.private]\nvisibilities = [\"public\", \"private\"]\noutput = \"out/priv\"\nallow-html = true\n";

/// T16-01: an untrusted `html` extern result containing `<script>`,
/// `onload=` and `javascript:` URLs comes out inert; a `trusted` extern's
/// result is kept verbatim.
#[test]
fn t16_01_extern_html_is_sanitized_unless_trusted() {
    let payload = r#"<script>alert('x1')</script><img src=\"a.png\" onload=\"alert('x2')\"><a href=\"javascript:alert('x3')\">ok</a><svg><script>alert('x4')</script></svg>"#;
    let decl = |trusted: &str| {
        format!(
            "#let h = helia.extern(name: \"h\", args: (src: \"string\"), returns: \"html\"{trusted},\n  run: (command: (\"fake-extern\", \"html\"), stdin: (src) => src))\n"
        )
    };
    let f = TestProject::new()
        .entry("t-0001", &format!("#helia.meta(title: [Untrusted])\n{}#h(\"{payload}\")\n", decl("")))
        .entry("t-0002", &format!("#helia.meta(title: [Trusted])\n{}#h(\"{payload}\")\n", decl(", trusted: true")))
        .build();
    f.build(&[]).ok();
    let a = f.read("output/t-0001.html");
    let body = &a[a.find("<body").unwrap()..];
    for bad in ["alert('x1')", "alert('x2')", "alert('x3')", "alert('x4')", "onload", "javascript:"] {
        assert!(!body.contains(bad), "{bad} survived sanitizing: {body}");
    }
    assert!(body.contains(">ok<"), "harmless content kept: {body}");
    let b = f.read("output/t-0002.html");
    assert!(b.contains("<script>alert('x1')</script>"), "trusted output verbatim: {b}");
}

/// T16-02: externs run with declared inputs only: an argv naming a path
/// outside the scratch directory is `E-SANDBOX` (not spawned, nothing
/// leaks into the page); declaring it under `read` allows it.
#[test]
fn t16_02_externs_see_declared_inputs_only() {
    let f = TestProject::new().file("secret/key.txt", "TOPSECRET-4242").build();
    let secret = f.path("secret/key.txt");
    let log = f.path("spawns.log");
    f.write(
        "entries/t-0001.hel",
        format!(
            "#helia.meta(title: [Leak])\n#let r = helia.extern(name: \"r\", args: (src: \"string\"), returns: \"text\",\n  run: (command: (\"fake-extern\", \"read:{secret}\"), stdin: (src) => src))\nGot: #r(\"x\")\n"
        ),
    );
    let (run, diags) = f.check_with(&[]);
    run.code(1);
    diags.expect("E-SANDBOX", "error");
    let b = f.helia_env(&["build"], &[("FAKE_EXTERN_LOG", log.as_str())]);
    assert_ne!(b.code, 0);
    assert!(!f.read("output/t-0001.html").contains("TOPSECRET"), "secret leaked");
    assert!(!log.exists(), "rejected before spawning");
    // Declared read path: allowed.
    f.write(
        "entries/t-0001.hel",
        format!(
            "#helia.meta(title: [Leak])\n#let r = helia.extern(name: \"r\", args: (src: \"string\"), returns: \"text\",\n  run: (command: (\"fake-extern\", \"read:{secret}\"), stdin: (src) => src, read: (\"{}\",)))\nGot: #r(\"x\")\n",
            f.path("secret")
        ),
    );
    f.build(&[]).ok();
    assert!(f.read("output/t-0001.html").contains("TOPSECRET-4242"));
}

/// T16-03: `helia.html` is refused (`E-HTML-DISALLOWED`, an error) under a
/// public profile with `allow-html = false`, allowed under a profile that
/// allows it; the page is still written without the raw element.
#[test]
fn t16_03_helia_html_refused_under_public_profile() {
    let src = "#helia.meta(title: [Raw])\n\n#helia.html(\"aside\", (class: \"x\"), [Raw aside.])\n";
    let f = TestProject::new().config(PUBLIC_PRIVATE).entry("t-0001", src).build();
    let r = f.build(&["--profile", "public"]);
    r.code(1);
    assert!(r.stderr.contains("error[E-HTML-DISALLOWED]"), "{}", r.stderr);
    assert!(r.stderr.contains("--> entries/t-0001.hel:3:"), "{}", r.stderr);
    let page = f.read("out/pub/t-0001.html");
    assert!(!page.contains("<aside"), "raw element not emitted: {page}");
    let r = f.build(&["--profile", "private"]);
    r.ok();
    assert!(f.read("out/priv/t-0001.html").contains("<aside class=\"x\">"));
    // Configured: a public profile may allow HTML explicitly.
    let g = TestProject::new()
        .config(&PUBLIC_PRIVATE.replace("out/pub\"\nallow-html = false", "out/pub\"\nallow-html = true"))
        .entry("t-0001", src)
        .build();
    g.build(&["--profile", "public"]).ok();
    assert!(g.read("out/pub/t-0001.html").contains("<aside"));
}

/// T16-03b: `helia.html` is refused under the `public`
/// profile *unless configured*: a `[profiles.public]` without an
/// `allow-html` key refuses it.
#[test]
fn t16_03b_public_profile_refuses_html_by_default() {
    let cfg = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/pub\"\n";
    let f = TestProject::new()
        .config(cfg)
        .entry("t-0001", "#helia.meta(title: [Raw])\n\n#helia.html(\"aside\", (:), [Raw.])\n")
        .build();
    let r = f.build(&["--profile", "public"]);
    assert!(r.stderr.contains("E-HTML-DISALLOWED"), "{}\n{}", r.stdout, r.stderr);
}

/// T16-04: widgets cannot read the daemon socket unless served by the
/// daemon: the socket is created mode 0600 in `<root>/.helia/`; built pages
/// and the widget runtime carry no socket path, token or daemon handle
/// (the runtime calls `mount(element, props, slot, api)`; `api` is the
/// widget-persistence object: device-local storage
/// and, only under `helia serve --allow-edit`, same-origin POSTs to `/api`).
#[test]
fn t16_04_widgets_get_no_daemon_handle() {
    use std::os::unix::fs::PermissionsExt;
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\nText.\n").build();
    let d = f.daemon(&[]);
    let mode = std::fs::metadata(&d.socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "daemon socket is owner-only");
    // Let the daemon's build finish, then inspect every output file.
    let _ = wait_for(Duration::from_secs(60), || f.exists("output/t-0001.html").then_some(()));
    drop(d);
    f.build(&[]).ok();
    for p in f.list("output") {
        let s = String::from_utf8_lossy(&f.read_bytes(&format!("output/{p}"))).into_owned();
        assert!(
            !s.contains("daemon.sock") && !s.contains(".helia/d.sock") && !s.contains(f.root.as_str()),
            "{p} leaks the socket or root"
        );
    }
    let rt = std::fs::read_to_string(base_dir().join("widgets/runtime.js")).unwrap();
    assert!(!rt.contains("daemon.sock") && !rt.contains("WebSocket"), "runtime has no daemon channel");
    assert!(rt.contains("await mount(el, props, slot, api)"), "mount gets element, props, slot, api only");
    assert!(rt.contains("\"helia-api\""), "the edit API is gated on the served <meta name=helia-api> marker");
    let calls: Vec<&str> = rt.lines().filter(|l| l.contains("mount(") && !l.trim_start().starts_with("//")).collect();
    assert!(calls.iter().all(|l| !l.contains("fetch(")), "{calls:?}");
}

fn git(dir: &Utf8Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "helia")
        .env("GIT_AUTHOR_EMAIL", "helia@example.net")
        .env("GIT_COMMITTER_NAME", "helia")
        .env("GIT_COMMITTER_EMAIL", "helia@example.net")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// T16-05, S12-15 (with a remote): remote captures never fetch during
/// `helia build` (or `helia check`): a never-refreshed `file://` remote is
/// `E-CAPTURE` and no mirror is created; `helia capture refresh [SOURCE]`
/// fetches and reports the branch; a later push is invisible to `helia build`
/// until the next refresh.
#[test]
fn t16_05_remote_captures_never_fetch_during_build() {
    if std::process::Command::new("git").arg("--version").output().is_err() {
        eprintln!("git unavailable; skipping");
        return;
    }
    let f = TestProject::new().build();
    let work = f.path("work");
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    std::fs::write(work.join("a.txt"), "first version\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "one"]);
    let c1 = git(&work, &["rev-parse", "HEAD"]);
    let bare = f.path("bare.git");
    git(&f.root, &["clone", "-q", "--bare", work.as_str(), bare.as_str()]);
    let url = format!("file://{bare}");
    f.write(
        "entries/t-0001.hel",
        format!("#helia.meta(title: [Remote])\n#let c = helia.capture(\"{url}\", \"a.txt\", rev: \"main\")\nTEXT=#c.text|COMMIT=#c.commit|\n"),
    );
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect("E-CAPTURE", "error");
    let b = f.build(&[]);
    b.code(1);
    assert!(b.stderr.contains("error[E-CAPTURE]") && b.stderr.contains("helia capture refresh"), "{}", b.stderr);
    assert!(!f.list(".store").iter().any(|p| p.starts_with("mirrors/")), "build cloned: {:?}", f.list(".store"));
    // Refresh (bare, then by SOURCE): fetches and resolves the branch.
    let r = f.helia(&["capture", "refresh"]);
    r.ok();
    assert!(r.stdout.contains(&format!("{url} main: (new) -> {c1}")), "{}", r.stdout);
    assert!(r.stdout.trim_end().ends_with("branch resolutions changed"), "{}", r.stdout);
    assert!(f.list(".store").iter().any(|p| p.starts_with("mirrors/")));
    f.build(&[]).ok();
    let t = html_text(&f.read("output/t-0001.html"));
    assert!(t.contains("TEXT=first version") && t.contains(&format!("COMMIT={c1}")), "{t}");
    // Push: builds keep the old commit until refreshed.
    std::fs::write(work.join("a.txt"), "second version\n").unwrap();
    git(&work, &["commit", "-qam", "two"]);
    git(&work, &["push", "-q", bare.as_str(), "main"]);
    let c2 = git(&work, &["rev-parse", "HEAD"]);
    f.build(&[]).ok();
    assert!(html_text(&f.read("output/t-0001.html")).contains("first version"), "helia build fetched");
    let r = f.helia(&["capture", "refresh", &url]);
    r.ok();
    assert!(r.stdout.contains(&format!("{url} main: {c1} -> {c2}")), "{}", r.stdout);
    f.build(&[]).ok();
    assert!(html_text(&f.read("output/t-0001.html")).contains("second version"));
}

/// T16-06: the HTTP API binds to loopback and refuses mutating methods
/// without `--allow-edit` (details in s12_cli_daemon.rs).
#[test]
fn t16_06_http_api_loopback_and_read_only() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n").build();
    let s = f.serve(&[]);
    assert!(s.url.starts_with("http://127.0.0.1:"), "{}", s.url);
    let before = f.read("entries/t-0001.hel");
    let r = rpc_http(&s.addr(), "entry.set", json!({"id": "t-0001", "field": "title", "value": "Pwned"}));
    assert_eq!(r.json()["error"]["code"], -32001, "{}", r.body);
    let r = rpc_http(&s.addr(), "entry.create", json!({"kind": "note", "title": "Pwned"}));
    assert_eq!(r.json()["error"]["code"], -32001, "{}", r.body);
    assert_eq!(f.read("entries/t-0001.hel"), before);
    // DNS rebinding and cross-origin requests are refused outright.
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"entries.list"}"#;
    let r =
        http(&s.addr(), "POST", "/api", &[("Host", "attacker.example:80"), ("Content-Type", "application/json")], body);
    assert_eq!(r.status, 403);
    let r = http(
        &s.addr(),
        "POST",
        "/api",
        &[("Content-Type", "application/json"), ("Origin", "http://attacker.example")],
        body,
    );
    assert_eq!(r.status, 403);
    let r = http(&s.addr(), "POST", "/api", &[("Content-Type", "text/plain")], body);
    assert_eq!(r.status, 415, "no CORS simple requests");
    // The event stream is guarded too.
    let mut st = std::net::TcpStream::connect(s.addr()).unwrap();
    write!(st, "GET /api/events HTTP/1.1\r\nHost: attacker.example\r\nConnection: close\r\n\r\n").unwrap();
    st.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut buf = [0u8; 64];
    let n = st.read(&mut buf).unwrap_or(0);
    assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 403"), "{}", String::from_utf8_lossy(&buf[..n]));
}
