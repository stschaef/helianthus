//! `[project] home`: every page opens with a top bar linking to the home
//! entry, the home page marks its own link current, and `index.html` sends
//! `/` to it. A profile that does not write the home entry gets neither.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn read(root: &camino::Utf8Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn set_home(root: &camino::Utf8Path, home: &str) {
    let toml = root.join("helia.toml");
    let s = read(root, "helia.toml").replacen("[project]\n", &format!("[project]\nhome = \"{home}\"\n"), 1);
    std::fs::write(toml, s).unwrap();
}

#[test]
fn home_link_on_every_page_and_index_redirect() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    set_home(&root, "min-0002");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));

    let other = read(&root, "output/public/min-0007.html");
    let bar = "<nav class=\"helia-topbar\"><a class=\"helia-home\" href=\"min-0002.html\">";
    assert!(other.contains(bar), "{other}");
    // The bar opens the body, before the page itself.
    assert!(other.find(bar).unwrap() < other.find("helia-page").unwrap());

    let home = read(&root, "output/public/min-0002.html");
    assert!(home.contains("href=\"min-0002.html\" aria-current=\"page\""), "{home}");

    let index = read(&root, "output/public/index.html");
    assert!(index.contains("http-equiv=\"refresh\" content=\"0; url=min-0002.html\""), "{index}");
}

#[test]
fn theme_scripts_are_copied_and_loaded_after_the_runtime() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::create_dir_all(root.join("theme")).unwrap();
    std::fs::write(root.join("theme/site.js"), "window.siteJs = 1;\n").unwrap();
    let toml = read(&root, "helia.toml").replacen("[theme]\n", "[theme]\njs = [\"theme/site.js\"]\n", 1);
    std::fs::write(root.join("helia.toml"), toml).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));

    assert_eq!(read(&root, "output/public/theme/site.js"), "window.siteJs = 1;\n");
    let page = read(&root, "output/public/min-0007.html");
    let (runtime, site) = (page.find("helia/runtime.js").unwrap(), page.find("theme/site.js").unwrap());
    assert!(runtime < site, "{page}");
}

#[test]
fn no_home_bar_without_config_or_when_home_is_hidden() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(!read(&root, "output/public/min-0007.html").contains("helia-home"));
    assert!(!root.join("output/public/index.html").exists());

    // A private home is linked in the private build only.
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/min-home.hel"), "#helia.meta(title: [Home], visibility: \"private\")\n").unwrap();
    set_home(&root, "min-home");
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(!read(&root, "output/public/min-0007.html").contains("helia-home"));
    assert!(!root.join("output/public/index.html").exists());
    f.build(Some("private"));
    assert!(read(&root, "output/private/min-0007.html").contains("href=\"min-home.html\""));
    assert!(root.join("output/private/index.html").exists());
}

#[test]
fn theme_site_name_and_nav_links() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    set_home(&root, "min-0002");
    let toml = root.join("helia.toml");
    let s = read(&root, "helia.toml").replacen(
        "[theme]\n",
        "[theme]\nsite-name = \"Minimal\"\nnav = [\"min-0007\", \"no-such-entry\", { label = \"Code\", url = \"https://example.org/\" }]\n",
        1,
    );
    std::fs::write(toml, s).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let page = read(&root, "output/public/min-0007.html");
    assert!(page.contains("<a class=\"helia-home\" href=\"min-0002.html\">Minimal</a>"), "{page}");
    assert!(page.contains("<li><a href=\"min-0007.html\" aria-current=\"page\">"), "{page}");
    assert!(page.contains("<li><a href=\"https://example.org/\">Code</a></li>"), "{page}");
    assert!(!page.contains("no-such-entry"), "{page}");

    // `[theme] topbar = false` drops the bar; a profile's own `topbar` wins.
    let s = read(&root, "helia.toml").replacen("[theme]\n", "[theme]\ntopbar = false\n", 1);
    std::fs::write(root.join("helia.toml"), &s).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(!read(&root, "output/public/min-0007.html").contains("helia-topbar"));
    let s = s.replacen("[profiles.public]\n", "[profiles.public]\ntopbar = true\n", 1);
    assert!(s.contains("topbar = true"), "{s}");
    std::fs::write(root.join("helia.toml"), s).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(read(&root, "output/public/min-0007.html").contains("<nav class=\"helia-topbar\">"));
}
