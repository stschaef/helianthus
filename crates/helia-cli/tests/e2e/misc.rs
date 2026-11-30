//! `helia capture refresh`, `helia pdf`, `helia gc`, `helia typst fetch`, help
//! (`helia daemon` is covered by `daemon.rs`).

use crate::*;

#[test]
fn capture_refresh_without_remotes() {
    let (_t, root) = minimal();
    let o = helia(&root, &["capture", "refresh"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "0 branch resolutions changed");
}

#[test]
fn pdf_export() {
    let (_t, root) = minimal();
    let o = helia(&root, &["pdf", "min-0005", "--out", "out.pdf"]);
    code(&o, 0);
    assert!(stdout(&o).trim().ends_with("out.pdf"));
    let bytes = std::fs::read(root.join("out.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF"), "a PDF");
    // Default output path and depth option; re-export is served from the store.
    let o = helia(&root, &["pdf", "min-0002", "--depth", "1"]);
    code(&o, 0);
    assert!(root.join("min-0002.pdf").is_file());
    let o = helia(&root, &["pdf", "min-0002", "--depth", "1", "--out", "again.pdf"]);
    code(&o, 0);
    assert_eq!(std::fs::read(root.join("again.pdf")).unwrap(), std::fs::read(root.join("min-0002.pdf")).unwrap());
    code(&helia(&root, &["pdf", "no-such-entry"]), 1);
}

#[test]
fn gc_keeps_referenced_objects() {
    let (_t, root) = minimal();
    code(&helia(&root, &["build"]), 0);
    // An unreferenced object.
    let store = helia_store::Store::open(root.join(".store")).unwrap();
    let h = store.put(b"nobody references this").unwrap();
    let o = helia(&root, &["gc"]);
    code(&o, 0);
    assert!(stdout(&o).starts_with("removed "), "{}", stdout(&o));
    assert!(!store.contains(&h), "unreferenced object removed");
    // Referenced assets survive: a rebuild copies them without errors.
    std::fs::remove_dir_all(root.join("output")).unwrap();
    let o = helia(&root, &["build"]);
    code(&o, 0);
    assert!(root.join("output/private/assets").read_dir().unwrap().count() >= 1);
}

#[test]
fn typst_fetch_without_packages() {
    let (_t, root) = minimal();
    let o = helia(&root, &["typst", "fetch"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "no typst packages referenced");
}

/// `helia` does not convert Forester forests: `helia convert` is not a
/// subcommand, and the error points at the separate `forester-convert`.
#[test]
fn convert_is_not_provided() {
    let (_t, root) = minimal();
    let o = helia(&root, &["convert", "--from", "forester", "a", "b"]);
    code(&o, 2);
    let err = stderr(&o);
    assert!(err.contains("forester-convert"), "{err}");
    let o = helia(&root, &["--help"]);
    assert!(!stdout(&o).contains("Forester"), "{}", stdout(&o));
}

#[test]
fn help_lists_every_command() {
    let (_t, root) = minimal();
    let o = helia(&root, &["--help"]);
    code(&o, 0);
    let out = stdout(&o);
    for c in ["build", "serve", "check", "new", "query", "set", "get", "capture", "pdf", "gc", "typst", "daemon", "lsp"]
    {
        assert!(out.contains(c), "{c} in {out}");
    }
}

#[test]
fn legacy_fx_entries_are_read_and_migrated() {
    let (_t, root) = minimal();
    let ids = entry_ids(&root);
    for id in &ids {
        std::fs::rename(root.join(format!("entries/{id}.hel")), root.join(format!("entries/{id}.fx"))).unwrap();
    }
    std::fs::create_dir_all(root.join(".fx")).unwrap();
    std::fs::write(root.join(".fx/marker"), "state").unwrap();
    // Still a project: every entry is read, with one info diagnostic.
    let o = helia(&root, &["--no-daemon", "check", "--json"]);
    code(&o, 0);
    let out = stdout(&o);
    assert_eq!(out.matches("I-LEGACY-EXT").count(), 1, "{out}");
    assert!(out.contains("helia migrate-ext"), "{out}");
    // Opening the project carried the state directory over.
    assert_eq!(std::fs::read_to_string(root.join(".helia/marker")).unwrap(), "state");
    assert!(!root.join(".fx").exists());
    // A dry run changes nothing.
    let o = helia(&root, &["migrate-ext", "--dry-run"]);
    code(&o, 0);
    assert!(
        stdout(&o).contains(&format!("would mv entries/{}.fx -> entries/{}.hel", ids[0], ids[0])),
        "{}",
        stdout(&o)
    );
    assert!(root.join(format!("entries/{}.fx", ids[0])).is_file());
    let o = helia(&root, &["migrate-ext"]);
    code(&o, 0);
    assert!(stdout(&o).contains(&format!("renamed {} entries to .hel", ids.len())), "{}", stdout(&o));
    assert_eq!(entry_ids(&root), ids);
    assert!(
        !std::fs::read_dir(root.join("entries"))
            .unwrap()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "fx"))
    );
    let o = helia(&root, &["--no-daemon", "check", "--json"]);
    code(&o, 0);
    assert!(!stdout(&o).contains("I-LEGACY-EXT"));
}

#[test]
fn legacy_forest_toml_is_read_and_migrated() {
    let (_t, root) = minimal();
    // A project from before the rename: `forest.toml` with a `[forest]` table.
    let text = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    assert!(text.contains("[project]"));
    std::fs::write(root.join("forest.toml"), text.replace("[project]", "[forest]")).unwrap();
    std::fs::remove_file(root.join("helia.toml")).unwrap();
    // Still a project (found from a subdirectory too), with one info diagnostic.
    let o = helia(&root.join("entries"), &["--no-daemon", "check", "--json"]);
    code(&o, 0);
    let out = stdout(&o);
    assert_eq!(out.matches("I-LEGACY-CONFIG").count(), 1, "{out}");
    assert!(out.contains("helia migrate-ext"), "{out}");
    // Under git, migrate-ext uses `git mv` and renames the table.
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.org"])
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    let tracked = git(&["init", "-q"]) && git(&["add", "forest.toml"]);
    let o = helia(&root, &["migrate-ext", "--dry-run"]);
    code(&o, 0);
    let how = if tracked { "git mv" } else { "mv" };
    assert!(stdout(&o).contains(&format!("would {how} forest.toml -> helia.toml")), "{}", stdout(&o));
    assert!(root.join("forest.toml").is_file());
    let o = helia(&root, &["migrate-ext"]);
    code(&o, 0);
    assert!(stdout(&o).contains(&format!("{how} forest.toml -> helia.toml")), "{}", stdout(&o));
    assert!(!root.join("forest.toml").exists());
    let text = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    assert!(text.contains("[project]") && !text.contains("[forest]"), "{text}");
    if tracked {
        let o = std::process::Command::new("git").current_dir(&root).args(["ls-files"]).output().unwrap();
        let files = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(files.contains("helia.toml") && !files.contains("forest.toml"), "{files}");
    }
    let o = helia(&root, &["--no-daemon", "check", "--json"]);
    code(&o, 0);
    assert!(!stdout(&o).contains("I-LEGACY-CONFIG"));
}

#[test]
fn deprecated_forest_namespace_warns_only_under_strict() {
    let (_t, root) = minimal();
    std::fs::write(
        root.join("entries/old-0001.hel"),
        "#forest.meta(title: [Old spelling])\n\nSee #forest.link(\"old-0001\")[itself].\n",
    )
    .unwrap();
    let o = helia(&root, &["--no-daemon", "check", "--json"]);
    code(&o, 0);
    assert!(!stdout(&o).contains("W-DEPRECATED-FOREST"), "{}", stdout(&o));
    let o = helia(&root, &["--no-daemon", "check", "--strict", "--json"]);
    let out = stdout(&o);
    // One warning for the entry (not one per use), which fails --strict.
    assert_eq!(out.matches("W-DEPRECATED-FOREST").count(), 1, "{out}");
    code(&o, 1);
    // The alias produces the same page as `helia.*`.
    code(&helia(&root, &["build"]), 0);
}
