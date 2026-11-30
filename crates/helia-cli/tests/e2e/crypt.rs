//! `helia encrypt`, `helia decrypt`, `helia encryption status|rekey|check|keygen`,
//! `helia hook install pre-commit` (docs/manual/storage.md, "Encryption").

use std::io::Write;
use std::process::Stdio;

use camino::Utf8Path;

use crate::{cmd, code, helia, minimal, stderr, stdout};

const SECRET: &str = "#helia.meta(title: [Diary QQCANARY], encrypt: true)\n\nDear diary QQCANARY.\n";

fn run(root: &Utf8Path, key: &Utf8Path, args: &[&str]) -> std::process::Output {
    cmd(root, args).env("HELIA_AGE_IDENTITY", key.as_str()).env("HELIA_NO_DAEMON", "1").output().unwrap()
}

fn git(root: &Utf8Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root.as_str())
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn encrypt_decrypt_status_rekey_hook() {
    let (_t, root) = minimal();
    let k = tempfile::tempdir().unwrap();
    let key = camino::Utf8PathBuf::from_path_buf(k.path().join("me.key")).unwrap();
    // keygen writes the identity (0600) and prints the public key.
    let o = helia(&root, &["encryption", "keygen", "--out", key.as_str()]);
    code(&o, 0);
    let public = stdout(&o).trim().to_string();
    assert!(public.starts_with("age1"), "{public}");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[encryption]\nrecipients = [\"{public}\"]\n")).unwrap();
    std::fs::write(root.join("entries/min-0100.hel"), SECRET).unwrap();

    // status warns about the marked plaintext entry.
    let o = run(&root, &key, &["encryption", "status", "--json"]);
    code(&o, 0);
    let st: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(st["identity_ok"], true);
    assert_eq!(st["marked_plaintext"], serde_json::json!(["min-0100"]));

    // encrypt --marked
    let o = run(&root, &key, &["encrypt", "--marked"]);
    code(&o, 0);
    assert!(stdout(&o).contains("entries/min-0100.hel.age"), "{}", stdout(&o));
    assert!(!root.join("entries/min-0100.hel").exists());
    let enc = root.join("entries/min-0100.hel.age");
    assert!(!String::from_utf8_lossy(&std::fs::read(&enc).unwrap()).contains("QQCANARY"));

    // decrypt --stdout (by path and by ID) prints the plaintext, writes nothing.
    for target in [enc.as_str(), "min-0100"] {
        let o = run(&root, &key, &["decrypt", "--stdout", target]);
        code(&o, 0);
        assert_eq!(stdout(&o), SECRET);
    }
    assert!(!root.join("entries/min-0100.hel").exists());

    // Without the identity: a clear error, exit 1.
    let o = cmd(&root, &["decrypt", "--stdout", "min-0100"]).env_remove("HELIA_AGE_IDENTITY").output().unwrap();
    code(&o, 1);
    assert!(stderr(&o).contains("no age identity"), "{}", stderr(&o));

    // encrypt --stdin FILE (editor save).
    let edited = SECRET.replace("Dear", "Hello");
    let mut c = cmd(&root, &["encrypt", "--stdin", enc.as_str()])
        .env("HELIA_AGE_IDENTITY", key.as_str())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(edited.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    code(&o, 0);
    let o = run(&root, &key, &["decrypt", "--stdout", "min-0100"]);
    assert_eq!(stdout(&o), edited);

    // helia set edits the encrypted entry in place.
    let o = run(&root, &key, &["set", "min-0100", "status", "done"]);
    code(&o, 0);
    let o = run(&root, &key, &["decrypt", "--stdout", "min-0100"]);
    assert!(stdout(&o).contains("status: \"done\"") && stdout(&o).contains("Hello diary"), "{}", stdout(&o));

    // Builds: public has no canary, and neither does a keyless private build.
    let o = run(&root, &key, &["build", "--profile", "public"]);
    assert!(!walk_contains(&root.join("output/public"), "QQCANARY"));
    let _ = o;
    let o = cmd(&root, &["build", "--profile", "private"]).env("HELIA_NO_DAEMON", "1").output().unwrap();
    assert!(
        format!("{}{}", stdout(&o), stderr(&o)).contains("encrypted entry skipped"),
        "{}{}",
        stdout(&o),
        stderr(&o)
    );
    assert!(!walk_contains(&root.join("output/private"), "QQCANARY"));

    // rekey
    let o = run(&root, &key, &["encryption", "rekey"]);
    code(&o, 0);
    assert!(stdout(&o).contains("re-encrypted 1 entries"));

    // Pre-commit hook: refuses plaintext of a marked entry.
    assert!(git(&root, &["init", "-q"]).status.success());
    let o = run(&root, &key, &["hook", "install", "pre-commit"]);
    code(&o, 0);
    std::fs::write(root.join("entries/min-0101.hel"), "#helia.meta(title: [X], encrypt: true)\nsecret\n").unwrap();
    assert!(git(&root, &["add", "entries/min-0101.hel", "entries/min-0100.hel.age"]).status.success());
    let bin = Utf8Path::new(crate::helia_bin());
    let commit = std::process::Command::new("git")
        .arg("-C")
        .arg(root.as_str())
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "x"])
        .env("HELIA", bin.as_str())
        .env("HELIA_AGE_IDENTITY", key.as_str())
        .output()
        .unwrap();
    assert!(!commit.status.success(), "the hook refuses");
    assert!(
        String::from_utf8_lossy(&commit.stderr).contains("encrypt: true"),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );
    // After encrypting it, the commit goes through.
    code(&run(&root, &key, &["encrypt", "min-0101"]), 0);
    git(&root, &["rm", "-q", "--cached", "entries/min-0101.hel"]);
    git(&root, &["add", "entries/min-0101.hel.age"]);
    let commit = std::process::Command::new("git")
        .arg("-C")
        .arg(root.as_str())
        .args(["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "x"])
        .env("HELIA", bin.as_str())
        .env("HELIA_AGE_IDENTITY", key.as_str())
        .output()
        .unwrap();
    assert!(commit.status.success(), "{}", String::from_utf8_lossy(&commit.stderr));
}

fn walk_contains(dir: &Utf8Path, needle: &str) -> bool {
    let Ok(rd) = dir.read_dir_utf8() else { return false };
    rd.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            walk_contains(p, needle)
        } else {
            std::fs::read(p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes()))
        }
    })
}
