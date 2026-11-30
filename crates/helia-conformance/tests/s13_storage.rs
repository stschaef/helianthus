//! Storage and history (`docs/manual/storage.md`). Unit tests of the store itself:
//! `crates/helia-store/src/lib.rs` (`roundtrip_and_idempotent`, `keyed`,
//! `gc_keeps_referenced_only`, `lfs_threshold`).

use helia_conformance::*;

/// Path of a store object, relative to the project root.
fn obj(store: &str, bytes: &[u8]) -> String {
    let hex = helia_core::Hash::of(bytes).to_hex();
    format!("{store}/objects/{}/{}", &hex[..2], &hex[2..])
}

/// Files under `<store>/keys/<ns>`.
fn keyed(t: &TempProject, ns: &str) -> Vec<String> {
    t.list(&format!(".store/keys/{ns}"))
}

const EXT: &str = r#"#let ext = helia.extern(name: "ext", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "svg"), stdin: (src) => src, stdout: "svg", timeout: 30))
"#;

/// S13-01 / Mstorage-01: the store (`.store/` by default) holds assets
/// addressed by their BLAKE3 hash.
#[test]
fn s13_01_assets_in_store_by_blake3() {
    let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/></svg>";
    let t = TestProject::new()
        .file("assets/c.svg", bytes)
        .entry("t-0001", "#helia.meta(title: [One])\n\n#image(\"c.svg\", alt: \"c\")\n")
        .build();
    t.build(&[]).ok();
    let o = obj(".store", bytes);
    assert_eq!(t.read_bytes(&o), bytes, "{o}");
}

/// S13-02 / Mstorage-02: extern results live in the store and travel with
/// it: a second machine (a copy of sources + store, no output) does not
/// rerun the extern.
#[test]
fn s13_02_extern_results_in_store_shared() {
    let src = format!("#helia.meta(title: [E])\n{EXT}#ext(\"diagram\")\n");
    let t = TestProject::new().entry("t-0001", &src).build();
    let (r, v) = t.build_json(&[]);
    r.ok();
    assert_eq!(v["externs_run"], 1);
    assert!(!keyed(&t, "extern").is_empty(), "extern result keyed in the store");
    // The "second machine": sources and the committed store, no output.
    let t2 = TestProject::new().entry("t-0001", &src).build();
    for rel in t.list(".store") {
        t2.write(&format!(".store/{rel}"), t.read_bytes(&format!(".store/{rel}")));
    }
    let (r, v) = t2.build_json(&[]);
    r.ok();
    assert_eq!(v["externs_run"], 0, "cold build on a second machine reuses the stored result: {v}");
    assert_eq!(t.read("output/t-0001.html"), t2.read("output/t-0001.html"));
}

/// S13-03 / Mstorage-03: capture snapshots are stored (namespace
/// `capture`); PDF exports too (namespace `pdf`).
#[test]
fn s13_03_capture_snapshots_and_pdfs_in_store() {
    let t = TestProject::new()
        .file("code/a.txt", "alpha\nbeta\n")
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let c = helia.capture(\"code\", \"a.txt\")\n#c.code()\n")
        .build();
    t.build(&[]).ok();
    assert!(!keyed(&t, "capture").is_empty(), "{:?}", t.list(".store"));
    assert!(t.exists(&obj(".store", b"alpha\nbeta\n")), "snapshot stored by content hash: {:?}", t.list(".store"));
    let out = t.path("x.pdf");
    t.helia(&["pdf", "t-0001", "--out", out.as_str()]).ok();
    assert!(!keyed(&t, "pdf").is_empty(), "{:?}", t.list(".store"));
    assert!(t.exists(&obj(".store", &std::fs::read(&out).unwrap())), "the exported PDF is a store object");
}

/// S13-04 / Mstorage-04: the store is committed except `mirrors/` (the
/// store's `.gitignore`).
#[test]
fn s13_04_store_committed_except_mirrors() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\n$x$\n").build();
    t.build(&[]).ok();
    let gi = t.read(".store/.gitignore");
    assert!(gi.lines().any(|l| l.trim() == "mirrors/"), "{gi}");
    assert!(!gi.lines().any(|l| l.trim() == "objects/" || l.trim() == "keys/" || l.trim() == "*"), "{gi}");
    // And git agrees.
    if std::process::Command::new("git").arg("--version").output().is_err() {
        return;
    }
    let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&t.root).output().unwrap();
    git(&["init", "-q"]);
    std::fs::create_dir_all(t.path(".store/mirrors/repo")).unwrap();
    t.write(".store/mirrors/repo/HEAD", "ref: x\n");
    let ignored = git(&["check-ignore", ".store/mirrors/repo/HEAD"]);
    assert!(ignored.status.success(), "mirrors/ is ignored");
    let objects = t.list(".store/objects");
    let first = format!(".store/objects/{}", objects[0]);
    assert!(!git(&["check-ignore", &first]).status.success(), "objects are committed");
}

/// S13-05 / Mstorage-05: git LFS is recommended above a size threshold:
/// the store records large objects in `lfs.txt` (1 MiB by default; the
/// threshold is not exposed in helia.toml).
#[test]
fn s13_05_large_objects_listed_for_lfs() {
    let big: Vec<u8> = (0..1_100_000u32).map(|i| (i % 251) as u8).collect();
    let t = TestProject::new()
        .file("assets/big.bin", &big)
        .file("assets/small.txt", "small")
        .entry("t-0001", "#helia.meta(title: [One])\n#let a = helia.asset(\"big.bin\")\n#let b = helia.asset(\"small.txt\")\n#a.size #b.size\n")
        .build();
    t.build(&[]).ok();
    let lfs = t.read(".store/lfs.txt");
    assert!(lfs.contains(&helia_core::Hash::of(&big).to_hex()), "{lfs}");
    assert!(!lfs.contains(&helia_core::Hash::of(b"small").to_hex()), "{lfs}");
}

/// S13-06 / Mstorage-06: `helia gc` removes store objects no fact references
/// and keeps referenced ones (assets, extern results, capture snapshots);
/// a rebuild after gc runs no extern again.
#[test]
fn s13_06_gc_removes_unreferenced_keeps_referenced() {
    let pic = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>";
    let old = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><old/></svg>";
    let t = TestProject::new()
        .file("assets/pic.svg", pic)
        .file("assets/old.svg", old)
        .file("code/a.txt", "captured text\n")
        .entry(
            "t-0001",
            &format!("#helia.meta(title: [One])\n{EXT}#ext(\"kept\")\n#image(\"pic.svg\", alt: \"p\")\n#let c = helia.capture(\"code\", \"a.txt\")\n#c.code()\n"),
        )
        .entry("t-0002", &format!("#helia.meta(title: [Two])\n{EXT}#ext(\"dropped\")\n#image(\"old.svg\", alt: \"o\")\n"))
        .build();
    t.build(&[]).ok();
    // Stop referencing t-0002's extern result and asset.
    t.write("entries/t-0002.hel", "#helia.meta(title: [Two])\n\nNothing stored.\n");
    t.build(&[]).ok();
    let before = t.list(".store/objects").len();
    let r = t.helia(&["gc"]);
    r.ok();
    assert!(r.stdout.starts_with("removed "), "{}", r.stdout);
    let after = t.list(".store/objects").len();
    assert!(after < before, "{before} -> {after}");
    assert!(t.exists(&obj(".store", pic)), "referenced asset kept");
    assert!(!t.exists(&obj(".store", old)), "unreferenced asset removed");
    assert!(t.exists(&obj(".store", b"captured text\n")), "capture snapshot kept");
    // The kept extern result is still there; the dropped one is gone.
    std::fs::remove_dir_all(t.path("output")).unwrap();
    let (r, v) = t.build_json(&[]);
    r.ok();
    assert_eq!(v["externs_run"], 0, "referenced extern result survived gc: {v}");
    t.write("entries/t-0002.hel", format!("#helia.meta(title: [Two])\n{EXT}#ext(\"dropped\")\n"));
    let (_, v) = t.build_json(&[]);
    assert_eq!(v["externs_run"], 1, "unreferenced extern result was collected: {v}");
}

/// S13-06: `helia gc` keeps nothing it should not: a second gc right after the
/// first removes nothing.
#[test]
fn s13_06_gc_is_idempotent() {
    let t = TestProject::new()
        .file("assets/p.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .entry(
            "t-0001",
            &format!("#helia.meta(title: [One])\n{EXT}#ext(\"x\")\n#image(\"p.svg\", alt: \"p\")\n$x^2$\n"),
        )
        .build();
    t.build(&[]).ok();
    t.helia(&["gc"]).ok();
    let r = t.helia(&["gc"]);
    r.ok();
    assert!(r.stdout.starts_with("removed 0 objects"), "{}", r.stdout);
}

/// S13-07 / Mstorage-07: the build copies assets to `assets/<hash>.<ext>`
/// in the output; `helia.asset(name)` is a record with `name`, `url`,
/// `hash`, `mime` and `size`.
#[test]
fn s13_07_asset_record_and_output_copy() {
    let bytes = b"hello asset\n";
    let t = TestProject::new()
        .file("assets/notes/hello.txt", bytes)
        .entry(
            "t-0001",
            "#helia.meta(title: [A])\n#let a = helia.asset(\"notes/hello.txt\")\nNAME=#a.name URL=#a.url HASH=#a.hash MIME=#a.mime SIZE=#a.size END\n",
        )
        .build();
    t.build(&[]).ok();
    let hex = helia_core::Hash::of(bytes).to_hex();
    let text = html_text(&t.read("output/t-0001.html"));
    let expect = format!("NAME=notes/hello.txt URL=assets/{hex}.txt HASH={hex} MIME=text/plain SIZE=12 END");
    assert!(text.contains(&expect), "{text}\nexpected {expect}");
    assert_eq!(t.read_bytes(&format!("output/assets/{hex}.txt")), bytes);
}

/// S13-07b / Mconfig: `[profiles.NAME] withhold-assets` keeps assets out of
/// a profile's output and `publish-assets` makes exceptions, so
/// `withhold-assets = ["**/*.pdf"]` with an allowlist publishes only the
/// listed PDFs wherever others are saved; `helia.withheld` agrees, and an
/// allowlist pattern naming no asset is `W-PUBLISH-ASSET`.
#[test]
fn s13_07b_withhold_and_publish_assets() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.pub]\nvisibilities = [\"public\"]\noutput = \"out\"\n\
         withhold-assets = [\"**/*.pdf\"]\npublish-assets = [\"mine.pdf\", \"talks/*.pdf\", \"gone.pdf\"]\n"
    );
    let files = [("mine.pdf", "MINE"), ("talks/t.pdf", "TALK"), ("pdfs/theirs.pdf", "THEIRS"), ("stray.pdf", "STRAY")];
    let mut t = TestProject::new().config(&cfg);
    let mut src = String::from("#helia.meta(title: [A])\n");
    for (name, body) in files {
        t = t.file(&format!("assets/{name}"), body);
        src.push_str(&format!("{body}=#helia.withheld(helia.asset(\"{name}\")) #helia.asset(\"{name}\").url\n\n"));
    }
    let t = t.entry("t-0001", &src).build();
    let (r, v) = t.build_json(&["--profile", "pub"]);
    r.ok();
    let d = Diags::from_json(&v["diagnostics"]);
    let w = d.expect("W-PUBLISH-ASSET", "warning");
    assert!(w.message.contains("gone.pdf"), "{w:?}");
    assert_eq!(d.with_code("W-PUBLISH-ASSET").len(), 1, "matching patterns are quiet: {:?}", d.0);
    let text: String = html_text(&t.read("out/t-0001.html")).split_whitespace().collect();
    for (name, body) in files {
        let hex = helia_core::Hash::of(body.as_bytes()).to_hex();
        let published = matches!(name, "mine.pdf" | "talks/t.pdf");
        assert!(text.contains(&format!("{body}={}", !published)), "{name}: {text}");
        assert_eq!(t.exists(&format!("out/assets/{hex}.pdf")), published, "{name}");
    }
}

/// S13-07c: a PDF asset's "PDF" link on a reference page and in a note's
/// metadata line is followed by a "Download" link to the same file that saves
/// it under its file name; a profile that withholds the PDF shows neither.
#[test]
fn s13_07c_pdf_download_link_unless_withheld() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.pub]\nvisibilities = [\"public\"]\noutput = \"out\"\n\
         withhold-assets = [\"**/*.pdf\"]\n"
    );
    let t = TestProject::new()
        .config(&cfg)
        .file("assets/pdfs/doe-2019-sample.pdf", "PAPER")
        .entry(
            "t-0001",
            "#import \"@base/reference\": reference\n#show: reference\n\
             #helia.meta(title: [F-ing modules], year: 2010, visibility: \"public\", \
             pdf: helia.asset(\"pdfs/doe-2019-sample.pdf\"))\n",
        )
        .entry(
            "t-0002",
            "#helia.meta(title: [Scan], visibility: \"public\", pdf: helia.asset(\"pdfs/doe-2019-sample.pdf\"))\n",
        )
        .build();
    t.check().assert_no_errors();
    let hex = helia_core::Hash::of(b"PAPER").to_hex();
    let download =
        format!("<a class=\"helia-download\" href=\"assets/{hex}.pdf\" download=\"doe-2019-sample.pdf\">Download</a>");
    t.build(&[]).ok();
    let r = t.read("output/t-0001.html");
    assert!(r.contains(&format!("<a class=\"helia-link\" href=\"assets/{hex}.pdf\">PDF</a>")), "{r}");
    assert!(
        r.contains(&format!("<span class=\"helia-entry-link\" data-field=\"pdf-download\">{download}</span>")),
        "{r}"
    );
    let n = t.read("output/t-0002.html");
    assert!(n.contains(&format!("<span class=\"helia-pdf-download\">{download}</span>")), "{n}");
    // Withheld: no link to the file at all, and the file is not written.
    t.build(&["--profile", "pub"]).ok();
    assert!(!t.exists(&format!("out/assets/{hex}.pdf")));
    for id in ["t-0001", "t-0002"] {
        let h = t.read(&format!("out/{id}.html"));
        assert!(h.contains("F-ing modules") || h.contains("Scan"), "{id} rendered: {h}");
        assert!(!h.contains("download="), "{id}: {h}");
        assert!(!h.contains(&hex), "{id}: {h}");
    }
}

/// S13-08 / Mstorage-08: PDFs (handwriting, scans) are assets embedded with
/// `helia.embed-pdf(asset, page: ..)`.
#[test]
fn s13_08_embed_pdf() {
    // A PDF produced by helia itself serves as the scanned document.
    let src = TestProject::new().entry("t-0001", "#helia.meta(title: [Scan])\n\nHandwritten.\n").build();
    let pdf = src.path("scan.pdf");
    src.helia(&["pdf", "t-0001", "--out", pdf.as_str()]).ok();
    let bytes = std::fs::read(&pdf).unwrap();
    let t = TestProject::new()
        .file("assets/scan.pdf", &bytes)
        .entry("t-0001", "#helia.meta(title: [Notes])\n\n#helia.embed-pdf(helia.asset(\"scan.pdf\"), page: 1)\n")
        .entry("t-0002", "#helia.meta(title: [By name])\n\n#helia.embed-pdf(\"scan.pdf\")\n")
        .build();
    t.check().assert_no_errors();
    t.build(&[]).ok();
    let hex = helia_core::Hash::of(&bytes).to_hex();
    let h = t.read("output/t-0001.html");
    assert!(h.contains(&format!("data=\"assets/{hex}.pdf#page=1\"")), "{h}");
    assert!(h.contains("type=\"application/pdf\""), "{h}");
    assert!(t.read("output/t-0002.html").contains(&format!("assets/{hex}.pdf")));
    assert_eq!(t.read_bytes(&format!("output/assets/{hex}.pdf")), bytes);
    // PDF export of the embedding entry works (typst reads PDFs natively).
    let out = t.path("notes.pdf");
    t.helia(&["pdf", "t-0001", "--out", out.as_str()]).ok();
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF-"));
}

/// S13-09: `helia.embed-pdf` of a missing asset is `E-ASSET`.
#[test]
fn s13_09_embed_missing_pdf_is_e_asset() {
    let src = "#helia.meta(title: [Notes])\n\n#helia.embed-pdf(helia.asset(\"nope.pdf\"))\n";
    let t = TestProject::new().entry("t-0001", src).build();
    t.check().expect("E-ASSET", "error");
}

/// S13-10 / Mstorage-09: history is git's: helia keeps no versioning of its
/// own (nothing but the store and the output is written into the project).
#[test]
fn s13_10_no_versioning_of_its_own() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n").build();
    t.build(&[]).ok();
    t.write("entries/t-0001.hel", "#helia.meta(title: [One, edited])\n");
    t.build(&[]).ok();
    let mut top: Vec<String> = t.root.read_dir_utf8().unwrap().flatten().map(|e| e.file_name().to_string()).collect();
    top.sort();
    assert_eq!(top, vec![".store", "entries", "helia.toml", "output"], "{top:?}");
    assert_eq!(t.list("entries"), vec!["t-0001.hel"]);
}
