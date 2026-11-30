//! Citation data of reference entries: BibTeX generation per entry type
//! (with escaping), BibTeX → hayagriva → BibTeX round trips, hayagriva YAML
//! that hayagriva reads back, verbatim `bibtex` fields re-keyed, and
//! determinism.

use std::collections::BTreeMap;

use helia_core::Value;
use helia_core::bibtex::{CiteFields, bibtex_of};
use helia_extern::cite::{bib_file, cite_data, fields_from_entry, hayagriva_file, hayagriva_yaml, parse_bibtex};

fn fields(entry_type: &str) -> CiteFields {
    CiteFields {
        entry_type: entry_type.into(),
        title: "A Title".into(),
        author: vec!["Ada Lovelace".into(), "Charles Babbage".into()],
        year: Some(1843),
        ..Default::default()
    }
}

/// One fixture per BibTeX entry type the generator emits.
fn fixtures() -> Vec<(&'static str, CiteFields)> {
    vec![
        (
            "article",
            CiteFields {
                container: Some("Journal of Things".into()),
                volume: Some("12".into()),
                number: Some("3".into()),
                pages: Some("1-10".into()),
                doi: Some("10.1000/xyz".into()),
                month: Some(3),
                ..fields("article")
            },
        ),
        (
            "inproceedings",
            CiteFields {
                container: Some("Proceedings of the Conference on Stuff".into()),
                publisher: Some("ACM".into()),
                pages: Some("5--9".into()),
                ..fields("inproceedings")
            },
        ),
        ("book", CiteFields { publisher: Some("Princeton University Press".into()), ..fields("book") }),
        ("misc", CiteFields { url: Some("https://example.org/misc".into()), ..fields("misc") }),
        ("online", CiteFields { url: Some("https://example.org/page".into()), ..fields("web") }),
        ("thesis", CiteFields { container: Some("University of Michigan".into()), ..fields("thesis") }),
        ("techreport", CiteFields { container: Some("MIT".into()), number: Some("TR-7".into()), ..fields("report") }),
    ]
}

#[test]
fn bibtex_per_entry_type() {
    let got: Vec<String> = fixtures().iter().map(|(n, f)| f.to_bibtex(&format!("k-{n}"))).collect();
    let expected = [
        "@article{k-article,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  journal = {Journal of Things},\n  year = {1843},\n  month = {3},\n  volume = {12},\n  number = {3},\n  pages = {1--10},\n  doi = {10.1000/xyz}\n}",
        "@inproceedings{k-inproceedings,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  booktitle = {Proceedings of the Conference on Stuff},\n  publisher = {ACM},\n  year = {1843},\n  pages = {5--9}\n}",
        "@book{k-book,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  publisher = {Princeton University Press},\n  year = {1843}\n}",
        "@misc{k-misc,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  year = {1843},\n  url = {https://example.org/misc}\n}",
        "@online{k-online,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  year = {1843},\n  url = {https://example.org/page}\n}",
        "@phdthesis{k-thesis,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  school = {University of Michigan},\n  year = {1843}\n}",
        "@techreport{k-techreport,\n  author = {Ada Lovelace and Charles Babbage},\n  title = {A Title},\n  institution = {MIT},\n  year = {1843},\n  number = {TR-7}\n}",
    ];
    for (g, e) in got.iter().zip(expected) {
        assert_eq!(g, e);
    }
}

#[test]
fn bibtex_escapes_special_characters() {
    let f = CiteFields {
        entry_type: "article".into(),
        title: r"Types & Effects: 100% of $x_1$, #1 {braces} ~ ^ \ café".into(),
        author: vec!["Łukasz O'Brien".into()],
        container: Some("J. Funct. Program. & Friends".into()),
        url: Some("https://example.org/a b?q={x}".into()),
        ..Default::default()
    };
    let b = f.to_bibtex("esc");
    assert!(
        b.contains(r"title = {Types \& Effects: 100\% of \$x\_1\$, \#1 \{braces\} \textasciitilde{} \textasciicircum{} \textbackslash{} café}"),
        "{b}"
    );
    assert!(b.contains(r"journal = {J. Funct. Program. \& Friends}"), "{b}");
    assert!(b.contains("url = {https://example.org/a%20b?q=%7Bx%7D}"), "{b}");
    // Balanced braces: every field value parses.
    let lib = parse_bibtex(&b).expect("escaped BibTeX parses");
    let e = lib.get("esc").unwrap();
    let title = e.title().unwrap().to_string();
    assert!(title.contains("Types & Effects") && title.contains("100%") && title.contains('#'), "{title}");
    assert!(title.contains("café"), "{title}");
    assert_eq!(e.url_any().unwrap().value.as_str(), "https://example.org/a%20b?q=%7Bx%7D");
}

#[test]
fn bibtex_hayagriva_bibtex_round_trip() {
    for (name, f) in fixtures() {
        let key = format!("rt-{name}");
        let b1 = f.to_bibtex(&key);
        let lib = parse_bibtex(&b1).unwrap_or_else(|| panic!("{name}: hayagriva cannot read\n{b1}"));
        let back = fields_from_entry(lib.get(&key).unwrap());
        let b2 = back.to_bibtex(&key);
        assert_eq!(b1, b2, "{name}: round trip changed the item");
    }
}

#[test]
fn hayagriva_yaml_parses_back() {
    for (name, f) in fixtures() {
        let key = format!("y-{name}");
        let b = f.to_bibtex(&key);
        let yaml = hayagriva_yaml(&b).unwrap();
        assert!(yaml.starts_with(&format!("{key}:\n")), "{yaml}");
        let from_yaml = hayagriva::io::from_yaml_str(&yaml).unwrap_or_else(|e| panic!("{name}: {e}\n{yaml}"));
        let from_bib = parse_bibtex(&b).unwrap();
        assert_eq!(from_yaml.get(&key), from_bib.get(&key), "{name}");
        // And the YAML describes the same BibTeX.
        assert_eq!(fields_from_entry(from_yaml.get(&key).unwrap()).to_bibtex(&key), b, "{name}");
    }
}

fn meta(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

#[test]
fn cite_data_from_metadata_and_verbatim_bibtex() {
    let m = meta(&[
        ("title", Value::str("Literate Programming")),
        ("entry-type", Value::str("article")),
        ("author", Value::array([Value::str("Donald E. Knuth")])),
        ("year", Value::Int(1984)),
        ("container", Value::str("The Computer Journal")),
    ]);
    let c = cite_data("knuth84", &|k| m.get(k).cloned());
    assert_eq!(c.key, "knuth84");
    assert!(c.bibtex.starts_with("@article{knuth84,\n"), "{}", c.bibtex);
    assert!(c.hayagriva.contains("title: Literate Programming"), "{}", c.hayagriva);
    // A verbatim `bibtex` field wins and is re-keyed to the entry ID.
    let m2 = meta(&[
        ("title", Value::str("ignored")),
        ("bibtex", Value::str("@Book{Old_Key_1990,\n  title = {From the Source},\n  year = {1990}\n}")),
    ]);
    let c2 = cite_data("new-key", &|k| m2.get(k).cloned());
    assert_eq!(c2.bibtex, "@Book{new-key,\n  title = {From the Source},\n  year = {1990}\n}");
    assert!(c2.hayagriva.starts_with("new-key:\n") && c2.hayagriva.contains("From the Source"), "{}", c2.hayagriva);
    assert_eq!(bibtex_of("new-key", &|k| m2.get(k).cloned()), c2.bibtex);
}

#[test]
fn deterministic_and_files() {
    let items: Vec<_> = fixtures()
        .into_iter()
        .map(|(n, f)| {
            let b = f.to_bibtex(n);
            let m = meta(&[("bibtex", Value::str(b))]);
            cite_data(n, &|k| m.get(k).cloned())
        })
        .collect();
    let again: Vec<_> = fixtures()
        .into_iter()
        .map(|(n, f)| {
            let b = f.to_bibtex(n);
            let m = meta(&[("bibtex", Value::str(b))]);
            cite_data(n, &|k| m.get(k).cloned())
        })
        .collect();
    assert_eq!(items, again);
    let bib = bib_file(&items);
    assert_eq!(bib, bib_file(&again));
    assert_eq!(parse_bibtex(&bib).unwrap().len(), items.len());
    let yml = hayagriva_file(&items);
    assert_eq!(yml, hayagriva_file(&again));
    assert_eq!(hayagriva::io::from_yaml_str(&yml).unwrap().len(), items.len());
}
