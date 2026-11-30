//! Encryption at rest (`<id>.hel.age`, work queue item 10): round trips,
//! builds with and without the identity, the public-profile canary leak
//! test over every output file type, the store leak test, syntax-tree edits
//! of encrypted entries, wrong identities, rekey, marked entries and the
//! pre-commit check.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{FieldValue, Project, ProjectOptions};
use helia_core::EntryId;

const CANARY: &str = "ZQXCANARY";

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const SECRET: &str = r#"#helia.meta(
  title: [Secret ZQXCANARY-title],
  tags: ("shared",),
  date: "2026-09-01",
  visibility: "public",
  encrypt: true,
)

Body ZQXCANARY-body.

#let h = helia.extern(name: "h", args: (src: "string"), returns: "html",
  run: (command: ("fake-extern", "html"), stdin: (src) => src))
#let j = helia.extern(name: "j", args: (src: "string"), returns: "json",
  run: (command: ("fake-extern", "json"), stdin: (src) => src))
#h("island ZQXCANARY-island") and #j("data ZQXCANARY-data").stdin

#let secret-value = "ZQXCANARY-export"
"#;

// A public page may not link to or transclude an encrypted (so private)
// entry (E-VISIBILITY, see `public_dependency_on_encrypted_entry_is_an_error`),
// but its queries still run over every entry.
const OPEN: &str = r#"#helia.meta(title: [Open page], tags: ("shared",), date: "2026-09-02", visibility: "public")

#let rows = helia.query(```
?X -: tag ?X "shared"
order by ?X
```)
#for r in rows [
  - ROW-#r.X
]
"#;

struct Setup {
    _t: tempfile::TempDir,
    _k: tempfile::TempDir,
    root: Utf8PathBuf,
    key: Utf8PathBuf,
    public_key: String,
    base_toml: String,
}

fn setup() -> Setup {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    let k = tempfile::tempdir().unwrap();
    let key = Utf8PathBuf::from_path_buf(k.path().join("identity.txt")).unwrap();
    let (text, public_key) = helia_crypt::generate_identity();
    std::fs::write(&key, text).unwrap();
    let mut toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    toml.push_str("\n[build]\nfeed = true\n\n[calendar]\nquery = \"?X -: tag ?X \\\"shared\\\"\"\n");
    let base_toml = toml.clone();
    std::fs::write(root.join("helia.toml"), with_keys(&toml, &[&public_key], Some(&key))).unwrap();
    std::fs::write(root.join("entries/enc-secret.hel"), SECRET).unwrap();
    std::fs::write(root.join("entries/enc-open.hel"), OPEN).unwrap();
    Setup { _t: t, _k: k, root, key, public_key, base_toml }
}

fn with_keys(base: &str, recipients: &[&str], identity: Option<&Utf8Path>) -> String {
    let rs: Vec<String> = recipients.iter().map(|r| format!("\"{r}\"")).collect();
    let mut s = format!("{base}\n[encryption]\nrecipients = [{}]\n", rs.join(", "));
    if let Some(i) = identity {
        s.push_str(&format!("identity = \"{i}\"\n"));
    }
    s
}

fn id(s: &str) -> EntryId {
    EntryId::new(s)
}

/// Every file under `dir` (relative path → bytes), skipping `skip`.
fn files(dir: &Utf8Path, skip: Option<&Utf8Path>) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = d.read_dir_utf8() else { continue };
        for e in rd.flatten() {
            let p = e.path().to_owned();
            if skip.is_some_and(|s| p.starts_with(s)) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_string(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

fn contains(b: &[u8], needle: &str) -> bool {
    b.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn leaks(files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    files.iter().filter(|(_, b)| contains(b, CANARY)).map(|(p, _)| p.clone()).collect()
}

fn encrypt(f: &mut Project) {
    let ch = f.encrypt_entries(&[id("enc-secret")], false).unwrap();
    assert_eq!(ch.len(), 1);
    assert_eq!(ch[0].to, "entries/enc-secret.hel.age");
}

#[test]
fn round_trip_encrypt_decrypt() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let plain = s.root.join("entries/enc-secret.hel");
    let enc = s.root.join("entries/enc-secret.hel.age");
    assert!(!plain.exists() && enc.exists());
    let bytes = std::fs::read(&enc).unwrap();
    assert!(bytes.starts_with(b"age-encryption.org/v1"));
    assert!(!contains(&bytes, CANARY));
    // Same ID, same (decrypted) source in memory.
    assert_eq!(f.source(&id("enc-secret")).unwrap().as_ref(), SECRET);
    assert!(f.is_encrypted(&id("enc-secret")));
    assert_eq!(f.decrypt_entry(&id("enc-secret"), false).unwrap(), SECRET);
    assert_eq!(f.decrypt_file(&enc).unwrap(), SECRET);
    // Encrypting again is a no-op.
    assert!(f.encrypt_entries(&[id("enc-secret")], false).unwrap().is_empty());
    // `helia decrypt` (write): back to the identical plaintext file.
    f.decrypt_entry(&id("enc-secret"), true).unwrap();
    assert!(plain.exists() && !enc.exists());
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), SECRET);
    assert!(!f.is_encrypted(&id("enc-secret")));
}

#[test]
fn encrypt_refuses_without_identity_and_keeps_plaintext() {
    let s = setup();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], None)).unwrap();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    let e = f.encrypt_entries(&[id("enc-secret")], false).unwrap_err();
    assert!(e.message.contains("no age identity"), "{e:?}");
    assert!(s.root.join("entries/enc-secret.hel").exists());
    assert!(!s.root.join("entries/enc-secret.hel.age").exists());
    // An identity that is not a recipient cannot verify the round trip.
    let (other, _) = helia_crypt::generate_identity();
    let other_path = s.key.with_file_name("other.txt");
    std::fs::write(&other_path, other).unwrap();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], Some(&other_path))).unwrap();
    f.apply_changes(&[s.root.join("helia.toml")]);
    let e = f.encrypt_entries(&[id("enc-secret")], false).unwrap_err();
    assert!(e.message.contains("could not be decrypted with your identity"), "{e:?}");
    assert!(s.root.join("entries/enc-secret.hel").exists());
}

#[test]
fn public_profile_and_store_contain_no_canary() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);

    // Private build first, so every extern result exists in the store.
    let r = f.build(Some("private"));
    assert_eq!(errors(&r), 0, "{:#?}", r.diagnostics);
    let private = files(&s.root.join("output/private"), None);
    let page = String::from_utf8(private["enc-secret.html"].clone()).unwrap();
    assert!(page.contains("ZQXCANARY-body") && page.contains("ZQXCANARY-island") && page.contains("ZQXCANARY-data"));
    assert!(contains(&private["enc-open.html"], "ROW-enc-secret"), "private queries see encrypted entries");

    let r = f.build(Some("public"));
    assert_eq!(errors(&r), 0, "{:#?}", r.diagnostics);
    let public = files(&s.root.join("output/public"), None);
    // Every output file type is present, so the leak check covers it.
    for must in [
        "enc-open.html",
        "enc-open.json",
        "enc-open.content.json",
        "graph.json",
        "facts.json",
        "calendar.ics",
        "feed.json",
        "search/index.js",
    ] {
        assert!(public.contains_key(must), "missing {must}: {:?}", public.keys().collect::<Vec<_>>());
    }
    assert!(public.keys().any(|k| k.starts_with("search/d/")) && public.keys().any(|k| k.starts_with("search/t/")));
    assert!(!public.keys().any(|k| k.contains("enc-secret")), "no page or sidecar of the encrypted entry");
    for (k, v) in &public {
        if contains(v, CANARY) {
            let s = String::from_utf8_lossy(v);
            let i = s.find(CANARY).unwrap();
            eprintln!("LEAK {k}: ...{}...", &s[i.saturating_sub(300)..(i + 300).min(s.len())]);
        }
    }
    assert_eq!(leaks(&public), Vec::<String>::new(), "canary in public output");
    let open = String::from_utf8(public["enc-open.html"].clone()).unwrap();
    assert!(!open.contains("ROW-enc-secret") && !open.contains("href=\"enc-secret"), "{open}");
    // The public calendar only has the open entry.
    let cal = String::from_utf8(public["calendar.ics"].clone()).unwrap();
    assert!(cal.contains("Open page") && !cal.contains("enc-secret"), "{cal}");

    // Store: nothing derived from the encrypted entry is committed.
    let store = s.root.join(".store");
    let committed = files(&store, Some(&store.join("private")));
    assert_eq!(leaks(&committed), Vec::<String>::new(), "canary in committed store objects");
    let private_store = files(&store.join("private"), None);
    assert!(!leaks(&private_store).is_empty(), "extern results moved to the private overlay");
    let gi = std::fs::read_to_string(store.join(".gitignore")).unwrap();
    assert!(gi.lines().any(|l| l == "private/"), "{gi}");

    // Reads fall back to the overlay: a fresh project reruns no extern.
    drop(f);
    let mut g = Project::open_with(&s.root, opts()).unwrap();
    let r = g.build(Some("private"));
    assert_eq!(r.externs_run, 0, "cached in the private overlay");
    assert_eq!(leaks(&files(&store, Some(&store.join("private")))), Vec::<String>::new());
}

#[test]
fn public_output_does_not_depend_on_the_identity() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    f.build(Some("public"));
    let with_key = files(&s.root.join("output/public"), None);
    drop(f);
    std::fs::remove_dir_all(s.root.join("output")).unwrap();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], None)).unwrap();
    let mut g = Project::open_with(&s.root, opts()).unwrap();
    g.build(Some("public"));
    let without = files(&s.root.join("output/public"), None);
    assert_eq!(with_key.keys().collect::<Vec<_>>(), without.keys().collect::<Vec<_>>());
    for (k, v) in &with_key {
        assert!(without[k] == *v, "{k} differs between builds with and without the identity");
    }
}

#[test]
fn build_without_identity_skips_with_one_info_diagnostic() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    // A second encrypted entry: still one diagnostic.
    std::fs::write(s.root.join("entries/enc-two.hel"), "#helia.meta(title: [Two ZQXCANARY])\nx\n").unwrap();
    f.apply_changes(&[s.root.join("entries/enc-two.hel")]);
    f.encrypt_entries(&[id("enc-two")], false).unwrap();
    drop(f);
    std::fs::remove_dir_all(s.root.join(".store/private")).ok();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], None)).unwrap();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    for profile in ["public", "private"] {
        let r = f.build(Some(profile));
        assert_eq!(errors(&r), 0, "{profile}: {:#?}", r.diagnostics);
        let info: Vec<_> = r.diagnostics.iter().filter(|d| d.diagnostic.code == "I-ENCRYPTED-SKIPPED").collect();
        assert_eq!(info.len(), 1, "{:#?}", r.diagnostics);
        assert_eq!(info[0].diagnostic.severity, helia_core::Severity::Info);
        assert!(info[0].diagnostic.message.starts_with("2 encrypted entries skipped"), "{:?}", info[0]);
        let out = files(&s.root.join(format!("output/{profile}")), None);
        assert!(!out.keys().any(|k| k.contains("enc-secret") || k.contains("enc-two")));
        assert_eq!(leaks(&out), Vec::<String>::new());
        // The link renders as plain text (like a hidden entry), not an error.
        let open = String::from_utf8(out["enc-open.html"].clone()).unwrap();
        assert!(!open.contains("href=\"enc-secret"), "{open}");
    }
    assert!(f.entry_facts(&id("enc-secret")).is_none_or(|v| v.is_empty()));
    // Listed (for helia-find) without a title.
    let list = f.entries_list(&Default::default(), helia_build::SortKey::Id);
    let e = list.iter().find(|e| e.id.as_str() == "enc-secret").expect("listed");
    assert!(!e.title.contains(CANARY), "{:?}", e.title);
    let st = f.encryption_status();
    assert!(!st.identity_ok);
    assert_eq!(st.entries.len(), 2);
    assert!(st.entries.iter().all(|e| !e.decryptable && e.title.is_none()));
    // `helia check` (non-strict) passes too.
    let c = f.check(false);
    assert!(
        !c.diagnostics.iter().any(|d| d.is_error() && d.diagnostic.code != "E-HTML-DISALLOWED"),
        "{:#?}",
        c.diagnostics
    );
}

#[test]
fn wrong_identity_is_a_clear_error() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let (other, _) = helia_crypt::generate_identity();
    let other_path = s.key.with_file_name("other.txt");
    std::fs::write(&other_path, other).unwrap();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], Some(&other_path))).unwrap();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    let r = f.build(Some("private"));
    let d = r.diagnostics.iter().find(|d| d.diagnostic.code == "E-DECRYPT").expect("E-DECRYPT");
    assert_eq!(d.path.as_deref(), Some("entries/enc-secret.hel.age"));
    assert!(d.diagnostic.message.contains("enc-secret.hel.age"));
    assert!(d.diagnostic.message.contains("wrong key"), "{}", d.diagnostic.message);
    let e = f.decrypt_entry(&id("enc-secret"), false).unwrap_err();
    assert!(e.message.contains("none of the identities") && e.message.contains("other.txt"), "{}", e.message);
    // A corrupted file is reported as such.
    std::fs::write(s.root.join("entries/enc-secret.hel.age"), b"garbage").unwrap();
    let e = f.decrypt_file(&s.root.join("entries/enc-secret.hel.age")).unwrap_err();
    assert!(e.message.contains("not a valid age file"), "{}", e.message);
}

#[test]
fn set_on_encrypted_entry_reencrypts_and_preserves_formatting() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let enc = s.root.join("entries/enc-secret.hel.age");
    let before = std::fs::read(&enc).unwrap();
    let path = f.set(&id("enc-secret"), "status", FieldValue::Auto("done".into())).unwrap();
    assert_eq!(path, enc);
    assert!(!s.root.join("entries/enc-secret.hel").exists(), "no plaintext written");
    let after = std::fs::read(&enc).unwrap();
    assert_ne!(before, after);
    assert!(!contains(&after, CANARY));
    let expected = helia_build::edit::set_meta_field(SECRET, "status", "\"done\"").unwrap();
    assert_eq!(f.decrypt_entry(&id("enc-secret"), false).unwrap(), expected);
    assert_eq!(f.source(&id("enc-secret")).unwrap().as_ref(), expected);
    // Still private no matter what the metadata says.
    assert_eq!(f.get(&id("enc-secret"), Some("status")).unwrap(), serde_json::json!("done"));
    // Editor save path: `save_encrypted` writes ciphertext only.
    let text = expected.replace("Body", "Edited body");
    f.save_encrypted(&enc, &text).unwrap();
    assert_eq!(f.source(&id("enc-secret")).unwrap().as_ref(), text);
    assert!(!contains(&std::fs::read(&enc).unwrap(), CANARY));
    // Refuses a new encrypted file next to a plaintext one.
    let e = f.save_encrypted(&s.root.join("entries/enc-open.hel.age"), "x").unwrap_err();
    assert!(e.message.contains("plaintext"), "{}", e.message);
}

#[test]
fn rekey_to_new_recipients() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let (other, other_pub) = helia_crypt::generate_identity();
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key, &other_pub], Some(&s.key)))
        .unwrap();
    f.apply_changes(&[s.root.join("helia.toml")]);
    let other_kr = helia_crypt::Keyring::from_identity_text(&other).unwrap();
    let enc = s.root.join("entries/enc-secret.hel.age");
    assert!(other_kr.decrypt(&std::fs::read(&enc).unwrap()).is_err());
    let ch = f.encryption_rekey().unwrap();
    assert_eq!(ch.len(), 1);
    assert_eq!(other_kr.decrypt_text(&std::fs::read(&enc).unwrap()).unwrap(), SECRET);
    assert_eq!(f.decrypt_entry(&id("enc-secret"), false).unwrap(), SECRET);
}

#[test]
fn encrypted_entries_cannot_be_imported_by_plain_entries() {
    let s = setup();
    std::fs::write(
        s.root.join("entries/enc-importer.hel"),
        "#import \"enc-secret\": secret-value\n#helia.meta(title: [Importer], visibility: \"public\")\nV=#secret-value\n",
    )
    .unwrap();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let r = f.build(Some("public"));
    assert!(r.diagnostics.iter().any(|d| d.diagnostic.code == "E-ENCRYPTED-IMPORT"), "{:#?}", r.diagnostics);
    assert_eq!(leaks(&files(&s.root.join("output/public"), None)), Vec::<String>::new());
}

#[test]
fn public_dependency_on_encrypted_entry_is_an_error() {
    let s = setup();
    std::fs::write(
        s.root.join("entries/enc-linker.hel"),
        "#helia.meta(title: [Linker], visibility: \"public\")\nSee #helia.link(\"enc-secret\").\n#helia.transclude(\"enc-secret\")\n",
    )
    .unwrap();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    encrypt(&mut f);
    let r = f.build(Some("public"));
    let vis: Vec<_> = r.diagnostics.iter().filter(|d| d.diagnostic.code == "E-VISIBILITY").collect();
    assert_eq!(vis.len(), 2, "a link and a transclusion: {:#?}", r.diagnostics);
    // The error names the entry, never its (encrypted) content.
    assert!(vis.iter().all(|d| !d.diagnostic.message.contains(CANARY)), "{vis:#?}");
}

fn git(root: &Utf8Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .arg("-C")
        .arg(root.as_str())
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
}

#[test]
fn marked_entries_status_and_pre_commit_check() {
    let s = setup();
    let mut f = Project::open_with(&s.root, opts()).unwrap();
    // enc-secret carries `encrypt: true` but is plaintext.
    let st = f.encryption_status();
    assert_eq!(st.marked_plaintext, vec![id("enc-secret")]);
    assert!(st.warnings.iter().any(|w| w.contains("marked `encrypt: true`")), "{:?}", st.warnings);
    assert!(st.identity_ok);

    git(&s.root, &["init", "-q"]);
    let hook = f.install_pre_commit_hook(false).unwrap();
    assert!(std::fs::read_to_string(&hook).unwrap().contains("encryption check --staged"));
    assert!(f.install_pre_commit_hook(false).is_ok(), "reinstalling helia's own hook is fine");
    git(&s.root, &["add", "entries/enc-secret.hel", "entries/enc-open.hel"]);
    let ck = f.encryption_check_staged();
    assert_eq!(ck.violations.len(), 1, "{:?}", ck.violations);
    assert!(ck.violations[0].contains("enc-secret.hel") && ck.violations[0].contains("encrypt: true"));

    // `helia encrypt --marked`, stage the ciphertext: clean.
    let ch = f.encrypt_entries(&[], true).unwrap();
    assert_eq!(ch.len(), 1);
    assert!(f.encryption_status().marked_plaintext.is_empty());
    git(&s.root, &["rm", "-q", "--cached", "entries/enc-secret.hel"]);
    git(&s.root, &["add", "entries/enc-secret.hel.age"]);
    let ck = f.encryption_check_staged();
    assert!(ck.violations.is_empty(), "{:?}", ck.violations);

    // Store objects derived from the encrypted entry: simulate a stale
    // committed copy (e.g. produced by a preview between builds).
    f.build(Some("private"));
    let store = s.root.join(".store");
    let private_files = files(&store.join("private"), None);
    assert!(!private_files.is_empty());
    for (rel, bytes) in &private_files {
        let p = store.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
    }
    std::fs::remove_dir_all(store.join("private")).unwrap();
    git(&s.root, &["add", "-f", ".store"]);
    let ck = f.encryption_check_staged();
    assert!(
        ck.violations.iter().any(|v| v.contains("store object derived from an encrypted entry")),
        "{:?}",
        ck.violations
    );
    assert!(ck.quarantined > 0);
    assert_eq!(leaks(&files(&store, Some(&store.join("private")))), Vec::<String>::new());

    // Identity files are refused.
    let key_in_project = s.root.join("my.key");
    std::fs::copy(&s.key, &key_in_project).unwrap();
    git(&s.root, &["add", "my.key"]);
    let ck = f.encryption_check_staged();
    assert!(ck.violations.iter().any(|v| v.contains("my.key") && v.contains("secret key")), "{:?}", ck.violations);
    std::fs::write(s.root.join("helia.toml"), with_keys(&s.base_toml, &[&s.public_key], Some(&key_in_project)))
        .unwrap();
    f.apply_changes(&[s.root.join("helia.toml")]);
    let st = f.encryption_status();
    assert!(st.warnings.iter().any(|w| w.contains("inside the project and not gitignored")), "{:?}", st.warnings);
}

/// Errors of a build, except the fixture's own `helia.html` under the
/// public profile (min-0001, expected).
fn errors(r: &helia_build::BuildReport) -> usize {
    r.diagnostics.iter().filter(|d| d.is_error() && d.diagnostic.code != "E-HTML-DISALLOWED").count()
}
