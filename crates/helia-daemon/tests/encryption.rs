//! Encryption at rest through the daemon: `entry.set` on an encrypted entry
//! re-encrypts and preserves formatting (the helia-build `set` fixture),
//! `entry.get` and `entry.source.set` see the decrypted text, and nothing
//! plaintext reaches the disk.

use crate::common;

use common::*;
use helia_daemon::DaemonOptions;
use serde_json::json;

#[test]
fn entry_set_on_encrypted_entry_reencrypts_and_preserves_formatting() {
    let t = start("build/set", DaemonOptions::default());
    let expected = helia_testing::fixture_dir("build/set/expected");
    let k = tempfile::tempdir().unwrap();
    let key = k.path().join("id.txt");
    let (key_text, public) = helia_crypt::generate_identity();
    std::fs::write(&key, &key_text).unwrap();
    let toml = std::fs::read_to_string(t.file("helia.toml")).unwrap();
    std::fs::write(
        t.file("helia.toml"),
        format!("{toml}\n[encryption]\nrecipients = [\"{public}\"]\nidentity = \"{}\"\n", key.display()),
    )
    .unwrap();
    let mut c = t.client();
    let plain = t.file("entries/set-0001.hel");
    let original = std::fs::read_to_string(&plain).unwrap();
    let ch = c.call("encryption.encrypt", json!({ "ids": ["set-0001"] })).unwrap();
    assert_eq!(ch[0]["to"], "entries/set-0001.hel.age");
    let enc = t.file("entries/set-0001.hel.age");
    assert!(!plain.exists() && enc.exists());

    // entry.get: decrypted source, path of the encrypted file.
    let e = c.entry_get("set-0001").unwrap();
    assert_eq!(e.source.as_deref(), Some(original.as_str()));
    assert_eq!(e.path.as_deref(), Some("entries/set-0001.hel.age"));

    // entry.set: syntax-tree edit on the decrypted text, re-encrypted.
    let r = c.entry_set("set-0001", "status", "done").unwrap();
    assert_eq!(r.path, enc.as_str());
    assert!(!plain.exists(), "no plaintext written");
    let kr = helia_crypt::Keyring::from_identity_text(&key_text).unwrap();
    let bytes = std::fs::read(&enc).unwrap();
    assert!(bytes.starts_with(b"age-encryption.org/v1"));
    assert_eq!(
        kr.decrypt_text(&bytes).unwrap(),
        std::fs::read_to_string(expected.join("set-0001.status.hel")).unwrap()
    );

    // entry.source.set: an in-memory overlay, the file is untouched.
    let before = std::fs::read(&enc).unwrap();
    c.call("entry.source.set", json!({ "id": "set-0001", "text": "#helia.meta(title: [Draft])\n" })).unwrap();
    assert_eq!(std::fs::read(&enc).unwrap(), before);
    assert_eq!(c.entry_get("set-0001").unwrap().source.as_deref(), Some("#helia.meta(title: [Draft])\n"));
    c.call("entry.source.clear", json!({ "id": "set-0001" })).unwrap();

    // encryption.save (editor save) and decrypt.
    c.call("encryption.save", json!({ "path": enc.as_str(), "text": "#helia.meta(title: [Saved])\n" })).unwrap();
    let d = c.call("encryption.decrypt", json!({ "id": "set-0001" })).unwrap();
    assert_eq!(d["text"], "#helia.meta(title: [Saved])\n");
    assert_eq!(c.entry_get("set-0001").unwrap().source.as_deref(), Some("#helia.meta(title: [Saved])\n"));
    // Status lists it with its title; entries.list has the encrypted path.
    let st = c.call("encryption.status", json!({})).unwrap();
    assert_eq!(st["entries"][0]["title"], "Saved");
    let list = c.call("entries.list", json!({})).unwrap();
    let item = list.as_array().unwrap().iter().find(|e| e["id"] == "set-0001").unwrap().clone();
    assert_eq!(item["path"], "entries/set-0001.hel.age");
    assert_eq!(item["title"], "Saved");
    // Wrong identity: a clear error.
    let (other, _) = helia_crypt::generate_identity();
    std::fs::write(&key, other).unwrap();
    let e = c.call("encryption.decrypt", json!({ "id": "set-0001" })).unwrap_err();
    assert!(e.to_string().contains("none of the identities"), "{e}");
}
