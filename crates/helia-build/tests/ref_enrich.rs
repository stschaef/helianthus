//! `helia ref add` finishing an entry (mock endpoints): authors linked to
//! person entries (by ORCID, alias, name) or created from the person kind's
//! skeleton, the venue linked (a PACMPL issue) or created (a conference's
//! acronym), pldb preferred and its disagreements reported, a missing
//! abstract from OpenAlex, the bibliography written, the report.

use camino::Utf8PathBuf;
use helia_build::{Project, ProjectOptions};
use helia_external::mock::{MockServer, Route};
use helia_external::refs::{AddOpts, Endpoints, Existing, Importer};

const PERSON_KIND: &str = r#"#helia.meta(title: [Person kind])
#let person = helia.kind(
  name: "person",
  extends: "note",
  fields: (
    orcid: (type: "string", optional: true),
    cite-as: (type: "string", optional: true),
    aliases: (type: "list", of: "string", optional: true),
    position: (type: "string", optional: true),
  ),
  skeletons: (
    default: ```
      #import "person-kind": person
      #show: person
      #helia.meta(title: [$TITLE], position: "")
      ```,
  ),
)
"#;

const VENUE_KIND: &str = r#"#helia.meta(title: [Venue kind])
#let venue = helia.kind(
  name: "venue",
  extends: "note",
  fields: (
    name: (type: "string", optional: true),
    type: (type: "string", optional: true),
    publisher: (type: "string", optional: true),
    aliases: (type: "list", of: "string", optional: true),
  ),
  relations: (venue-alias: ("aliases",)),
  skeletons: (
    default: ```
      #import "venue-kind": venue
      #show: venue
      #helia.meta(title: [$TITLE], name: "", type: "conference")
      ```,
  ),
)
"#;

fn person(title: &str, extra: &str) -> String {
    format!("#import \"person-kind\": person\n#show: person\n#helia.meta(title: [{title}]{extra})\n")
}

fn project() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::pin_time();
    let t = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    let w = |rel: &str, text: &str| {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    w(
        "helia.toml",
        "[project]\nid-prefix = \"t\"\n[references]\ndir = \"refs\"\nkey-scheme = \"{author}-{year}-{firstword}\"\n",
    );
    w("entries/kinds/person-kind.hel", PERSON_KIND);
    w("entries/kinds/venue-kind.hel", VENUE_KIND);
    // by ORCID (under another name), by an alias, by name
    w("entries/people/adaking.hel", &person("Augusta Ada King", ", orcid: \"0000-0002-1825-0097\""));
    w(
        "entries/people/neelakantankrishnaswami.hel",
        &person("Neelakantan R. Krishnaswami", ", aliases: (\"Neel Krishnaswami\",)"),
    );
    w("entries/people/maxsnew.hel", &person("Max S. New", ""));
    w(
        "entries/venues/popl.hel",
        "#import \"venue-kind\": venue\n#show: venue\n#helia.meta(title: [POPL], name: \"Symposium on Principles of Programming Languages\", type: \"conference\")\n",
    );
    (t, root)
}

const PACMPL: &str = r#"{"message": {
  "title": ["Graded Lambek Calculi"],
  "type": "journal-article",
  "DOI": "10.1145/9999001",
  "container-title": ["Proceedings of the ACM on Programming Languages"],
  "issue": "POPL", "volume": "7",
  "published": {"date-parts": [[2023, 1]]},
  "author": [
    {"given": "Ada", "family": "Lovelace", "ORCID": "http://orcid.org/0000-0002-1825-0097"},
    {"given": "Neel", "family": "Krishnaswami"},
    {"given": "Max S.", "family": "New"},
    {"given": "Grace", "family": "Hopper"}
  ],
  "reference": [{"key": "r1", "DOI": "10.1145/1111111", "article-title": "An Earlier Paper", "year": "2019"}]
}}"#;

const PLDB: &str = r#"{
  "title": "Graded Lambek calculi", "year": 2022, "venue": "popl", "venue_name": "POPL",
  "authors": ["Ada Lovelace", "Neel Krishnaswami", "Max New", "Grace Hopper 0001"],
  "abstract": "We grade the Lambek calculus.", "awards": ["Distinguished Paper"],
  "key": "journals/pacmpl/LovelaceKNH23", "page": "https://pldb.example/p/journals/pacmpl/LovelaceKNH23",
  "open_access_url": "https://oa.example/graded.pdf", "open_access_kind": "pdf"
}"#;

const ESOP: &str = r#"{"message": {
  "title": ["Parsing with Derivatives, Again"],
  "type": "proceedings-article",
  "DOI": "10.1007/esop-1",
  "container-title": ["Lecture Notes in Computer Science"],
  "event": {"name": "33rd European Symposium on Programming", "acronym": "ESOP 2024"},
  "published": {"date-parts": [[2024, 4]]},
  "author": [{"given": "Grace", "family": "Hopper"}]
}}"#;

const OPENALEX: &str = r#"{"title": "Parsing with derivatives, again",
  "abstract_inverted_index": {"Derivatives": [0], "parse": [1], "again.": [2]}}"#;

#[test]
fn ref_add_links_people_and_venues_and_fills_in() {
    let (_t, root) = project();
    let m = MockServer::start();
    m.route("/crossref/works/10.1145/9999001", Route::ok("application/json", PACMPL));
    m.route("/pldb/doi/10.1145/9999001", Route::ok("application/json", PLDB));
    m.route("/crossref/works/10.1007/esop-1", Route::ok("application/json", ESOP));
    m.route("/openalex/works/doi:10.1007/esop-1?*", Route::ok("application/json", OPENALEX));
    let mut f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    let cfg = f.config().clone();
    let client = helia_external::HttpClient::new(helia_external::HttpOpts {
        rate_limit: std::time::Duration::ZERO,
        ..Default::default()
    });
    let mut imp = Importer::with(&cfg, client, Endpoints::all_at(m.url()), Existing::default());
    let opts = AddOpts { no_pdf: true, ..Default::default() };
    let out = f.ref_add_with(&mut imp, &["doi:10.1145/9999001".into(), "doi:10.1007/esop-1".into()], &opts);
    assert!(out.iter().all(|a| a.status == "created"), "{out:#?}");

    // the PACMPL paper: people by ORCID, alias and name, one new; POPL by its issue; pldb preferred
    let a = &out[0];
    let ids: Vec<(&str, bool)> = a.authors.iter().map(|x| (x.id.as_str(), x.created)).collect();
    assert_eq!(
        ids,
        [("adaking", false), ("neelakantankrishnaswami", false), ("maxsnew", false), ("gracehopper", true)]
    );
    assert_eq!((a.venue.as_deref(), a.venue_created), (Some("popl"), false));
    assert_eq!(a.abstract_source.as_deref(), Some("pldb"));
    assert_eq!(a.pldb.as_deref(), Some("https://pldb.example/p/journals/pacmpl/LovelaceKNH23"));
    assert!(a.mismatches.iter().any(|x| x == "year: 2023 vs pldb 2022"), "{:?}", a.mismatches);
    assert_eq!(a.bibliography.as_deref(), Some("1 works"), "{a:#?}");
    let id = a.id.clone().unwrap();
    let src = std::fs::read_to_string(root.join(format!("entries/refs/{id}/{id}.hel"))).unwrap();
    for want in [
        "author: (\"adaking\", \"neelakantankrishnaswami\", \"maxsnew\", \"gracehopper\")",
        "venue: \"popl\"",
        "number: \"POPL\"",
        "pldb: \"https://pldb.example/p/journals/pacmpl/LovelaceKNH23\"",
        "pdf-url: \"https://oa.example/graded.pdf\"",
        "awards: (\"Distinguished Paper\",)",
        "abstract: [We grade the Lambek calculus.]",
        "author = {Ada Lovelace and Neel Krishnaswami and Max S. New and Grace Hopper}", // the BibTeX item keeps names
    ] {
        assert!(src.contains(want), "missing {want} in\n{src}");
    }
    assert!(root.join(format!("entries/refs/{id}/{id}.bib")).exists());

    // the new person: the kind's skeleton, in the people directory, no empty placeholders
    let gh = std::fs::read_to_string(root.join("entries/people/gracehopper.hel")).unwrap();
    assert!(gh.contains("#show: person") && gh.contains("title: [Grace Hopper]"), "{gh}");
    assert!(!gh.contains("position: \"\"") && gh.contains("// Created by `helia ref add`"), "{gh}");

    // the ESOP paper: the same new person (planned once), a new venue from the event, OpenAlex's abstract
    let b = &out[1];
    assert_eq!(b.authors.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["gracehopper"]);
    assert_eq!((b.venue.as_deref(), b.venue_created), (Some("esop"), true));
    assert_eq!(b.abstract_source.as_deref(), Some("openalex"));
    let esop = std::fs::read_to_string(root.join("entries/venues/esop.hel")).unwrap();
    assert!(esop.contains("title: [ESOP]") && esop.contains("name: \"European Symposium on Programming\""), "{esop}");
    let bid = b.id.clone().unwrap();
    let bsrc = std::fs::read_to_string(root.join(format!("entries/refs/{bid}/{bid}.hel"))).unwrap();
    assert!(bsrc.contains("abstract: [Derivatives parse again.]"), "{bsrc}");

    // and the project is clean
    let errs: Vec<String> = f
        .check(false)
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| format!("{:?}: {}", d.entry, d.diagnostic.message))
        .collect();
    assert!(errs.is_empty(), "{errs:#?}");
}
