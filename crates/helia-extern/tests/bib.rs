//! T6: hayagriva bibliographies.

use camino::Utf8PathBuf;
use helia_core::{Content, Date, EntryId, Fact, Term, codes};
use helia_extern::Bibliography;

fn fixture(name: &str) -> Utf8PathBuf {
    helia_testing::fixture_dir("externs").join(name)
}

fn bib() -> Bibliography {
    Bibliography::load(&[fixture("refs.bib"), fixture("refs.yml")]).unwrap()
}

fn ids(v: &[&str]) -> Vec<EntryId> {
    v.iter().map(|s| EntryId::new(*s)).collect()
}

fn listing(b: &Bibliography, style: &str) -> String {
    let keys = ids(&["maclane71", "knuth84", "lawvere69", "hottbook", "riehl16"]);
    let f = b.format(&keys, style).unwrap();
    let mut s = String::from("labels:\n");
    for k in &keys {
        s.push_str(&format!("  {k}: {}\n", f.labels[k]));
    }
    s.push_str("references:\n");
    for (k, c) in &f.references {
        s.push_str(&format!("  {k}: {}\n", c.plain_text()));
    }
    s
}

#[test]
fn loads_bibtex_and_yaml() {
    let b = bib();
    assert_eq!(b.keys(), ids(&["knuth84", "maclane71", "lawvere69", "hottbook", "riehl16"]));
    assert!(b.contains("riehl16") && !b.contains("nobody"));
}

#[test]
fn reference_list_ieee() {
    insta::assert_snapshot!(listing(&bib(), "ieee"));
}

#[test]
fn reference_list_apa() {
    insta::assert_snapshot!(listing(&bib(), "apa"));
}

#[test]
fn author_date_labels() {
    let f = bib().format(&ids(&["knuth84"]), "chicago-author-date").unwrap();
    assert_eq!(f.labels[&EntryId::new("knuth84")], "(Knuth 1984)");
}

#[test]
fn ieee_numbers_in_citation_order() {
    let f = bib().format(&ids(&["lawvere69", "knuth84", "lawvere69"]), "ieee").unwrap();
    assert_eq!(f.labels[&EntryId::new("lawvere69")], "[1]");
    assert_eq!(f.labels[&EntryId::new("knuth84")], "[2]");
    assert_eq!(f.references.len(), 2);
    assert_eq!(f.references[0].0, EntryId::new("lawvere69"));
    // Titles are formatted content, links stay links.
    let f = bib().format(&ids(&["hottbook"]), "ieee").unwrap();
    let Content::Inline(inl) = &f.references[0].1 else { panic!() };
    assert!(
        inl.iter().any(|i| matches!(i, helia_core::Inline::Link { url, .. } if url.contains("homotopytypetheory"))),
        "{inl:?}"
    );
}

#[test]
fn unknown_key_and_style_are_e_cite() {
    let b = bib();
    let d = b.format(&ids(&["knuth84", "nobody"]), "ieee").unwrap_err();
    assert_eq!(d.code, codes::E_CITE);
    assert!(d.message.contains("nobody"));
    assert_eq!(b.format(&ids(&["knuth84"]), "no-such-style").unwrap_err().code, codes::E_CITE);
}

#[test]
fn load_errors() {
    let t = tempfile::tempdir().unwrap();
    let dir = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    // Duplicate keys across sources.
    std::fs::write(dir.join("dup.bib"), "@misc{knuth84, title={Other}, year={2000}}").unwrap();
    let errs = Bibliography::load(&[fixture("refs.bib"), dir.join("dup.bib")]).unwrap_err();
    assert!(errs.iter().any(|d| d.code == codes::E_CITE && d.message.contains("knuth84")), "{errs:?}");
    // Missing files and unknown formats.
    let errs = Bibliography::load(&[dir.join("missing.bib"), dir.join("x.txt")]).unwrap_err();
    assert_eq!(errs[0].code, codes::E_IO);
    std::fs::write(dir.join("x.txt"), "").unwrap();
    let errs = Bibliography::load(&[dir.join("x.txt")]).unwrap_err();
    assert_eq!(errs[0].code, codes::E_CITE);
    // Broken YAML.
    std::fs::write(dir.join("bad.yml"), "key: [unclosed").unwrap();
    assert_eq!(Bibliography::load(&[dir.join("bad.yml")]).unwrap_err()[0].code, codes::E_CITE);
}

#[test]
fn reference_modules_are_virtual_entries() {
    let mods = bib().reference_modules("ieee");
    assert_eq!(mods.len(), 5);
    let m = mods.iter().find(|m| m.id.as_str() == "knuth84").unwrap();
    assert_eq!(m.kind.as_ref().unwrap().as_str(), "reference");
    let id = || Term::Entry(EntryId::new("knuth84"));
    let has = |f: Fact| assert!(m.facts.contains(&f), "missing {f} in {:#?}", m.facts);
    has(Fact::new("entry", [id()]));
    has(Fact::new("kind", [id(), Term::str("reference")]));
    has(Fact::new("title", [id(), Term::Content(Content::text("Literate Programming").into())]));
    has(Fact::new("author", [id(), Term::str("Donald E. Knuth")]));
    has(Fact::new("date", [id(), Term::Date(Date::new(1984, 1, 1).unwrap())]));
    has(Fact::new("meta", [id(), Term::str("container"), Term::str("The Computer Journal")]));
    assert!(m.facts.windows(2).all(|w| w[0] < w[1]), "facts sorted and deduplicated");
    assert!(m.body.plain_text().contains("Literate Programming"));
    assert_eq!(m.page.as_ref(), Some(&m.body));
    assert_eq!(m.transcluded.as_ref(), Some(&m.body));
    assert_eq!(m.meta["title"], helia_core::Value::content(Content::text("Literate Programming")));
    let l = mods.iter().find(|m| m.id.as_str() == "lawvere69").unwrap();
    assert!(l.facts.contains(&Fact::new(
        "meta",
        [Term::Entry(l.id.clone()), Term::str("doi"), Term::str("10.1111/j.1746-8361.1969.tb01194.x")]
    )));
}
