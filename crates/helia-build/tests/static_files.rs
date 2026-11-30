//! `[project] static`: files copied verbatim into every profile's output at
//! their relative paths (a prebuilt page keeps its relative and root-absolute
//! links), dotfiles skipped, generated files winning a name clash, and removed
//! from the output when the source file goes away.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn write(root: &camino::Utf8Path, rel: &str, s: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

#[test]
fn static_dirs_are_copied_verbatim() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), toml.replacen("[project]\n", "[project]\nstatic = [\"static\"]\n", 1))
        .unwrap();
    let deck = "<?xml version=\"1.0\"?>\n<?xml-stylesheet type=\"text/xsl\" href=\"/default.xsl\"?>\n<deck><script>x()</script></deck>\n";
    write(&root, "static/talk/index.xml", deck);
    write(&root, "static/default.xsl", "<xsl:stylesheet/>\n");
    write(&root, "static/fonts/a.woff2", "font");
    write(&root, "static/.DS_Store", "junk");
    write(&root, "static/.hidden/x.txt", "junk");
    // A generated page has this name: the page wins.
    write(&root, "static/min-0007.html", "<p>not the page</p>");

    let mut f = Project::open_with(&root, opts()).unwrap();
    for prof in ["public", "private"] {
        let r = f.build(Some(prof));
        let out = root.join(format!("output/{prof}"));
        assert_eq!(std::fs::read_to_string(out.join("talk/index.xml")).unwrap(), deck, "byte for byte, not sanitized");
        assert!(out.join("default.xsl").is_file() && out.join("fonts/a.woff2").is_file());
        assert!(!out.join(".DS_Store").exists() && !out.join(".hidden").exists());
        let page = std::fs::read_to_string(out.join("min-0007.html")).unwrap();
        assert!(!page.contains("not the page"), "{page}");
        let clash: Vec<_> = r.diagnostics.iter().filter(|d| d.diagnostic.message.contains("min-0007.html")).collect();
        assert_eq!(clash.len(), 1, "{:#?}", r.diagnostics);
        assert_eq!(clash[0].diagnostic.code, helia_core::codes::E_CONFIG);
        assert_eq!(clash[0].path.as_deref(), Some("static/min-0007.html"));
    }

    // Removing a static file removes its copy; changing one updates it.
    std::fs::remove_file(root.join("static/default.xsl")).unwrap();
    write(&root, "static/talk/index.xml", "<deck/>\n");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let out = root.join("output/public");
    assert!(!out.join("default.xsl").exists());
    assert_eq!(std::fs::read_to_string(out.join("talk/index.xml")).unwrap(), "<deck/>\n");
}
