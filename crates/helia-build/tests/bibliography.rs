//! A reference's bibliography file (`refs/<id>/<id>.bib`, what the paper
//! cites): its items are matched to the project's references by identity key
//! (helia_core::works) however each identifier is written, give `cites` facts
//! and so backlinks, and a change to the file alone updates them.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn reference(title: &str, fields: &str) -> String {
    format!("#import \"@base/reference\": reference\n#show: reference\n#helia.meta(title: [{title}], {fields})\n")
}

fn col(f: &mut Project, prog: &str) -> Vec<String> {
    let mut v: Vec<String> = f
        .query(prog)
        .unwrap()
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(|t| t.as_text()).map(str::to_string))
        .collect();
    v.sort();
    v
}

const BIB: &str = "\
@misc{c1, doi = {HTTPS://DOI.ORG/10.1000/B}}
@misc{c2, eprint = {2301.00002v3}, archiveprefix = {arXiv}}
@misc{c3, title = {A Work Known Only By Its Title}, year = {2019}}
@misc{c4, doi = {10.48550/arXiv.2301.00005}}
@misc{c5, title = {Something Not In This Project}, year = {2001}, doi = {10.1000/elsewhere}}
";

#[test]
fn bibliography_items_match_references_in_any_form() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let w = |rel: &str, s: &str| {
        let p = root.join("entries").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w("refs/paper/paper.hel", &reference("The Paper", "doi: \"10.1000/paper\", year: 2024"));
    w("refs/paper/paper.bib", BIB);
    w("refs/bee/bee.hel", &reference("Bee", "doi: \"10.1000/b\", year: 2010"));
    w("refs/cee/cee.hel", &reference("Cee", "eprint: \"2301.00002\", year: 2023"));
    w("refs/dee/dee.hel", &reference("A work known only by its title!", "year: 2019"));
    w("refs/eee/eee.hel", &reference("Eee", "eprint: \"2301.00005v1\", year: 2023"));
    // same title, other year: not the cited work
    w("refs/decoy/decoy.hel", &reference("A Work Known Only By Its Title", "year: 1990"));
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(None);
    assert_eq!(
        col(&mut f, "?B -: cites \"paper\" ?B"),
        ["bee", "cee", "dee", "eee"],
        "DOI URL in capitals, versioned arXiv ID, title and year, arXiv DOI"
    );
    assert_eq!(col(&mut f, "?A -: backlink \"bee\" ?A"), ["paper"], "the citing paper is a backlink");
    let unmatched = f.query("?N -: bibliography-unmatched \"paper\" ?N").unwrap().rows.len();
    assert_eq!(unmatched, 1, "the work not in the project");
    let items = f.query("?N -: bibliography-item \"paper\" ?N _ _ _ _").unwrap().rows.len();
    assert_eq!(items, 5);

    // the file alone changes: the citations follow on the next build
    w("refs/paper/paper.bib", "@misc{c1, doi = {10.1000/b}}\n");
    assert!(f.apply_changes(&[root.join("entries/refs/paper/paper.bib")]));
    f.build(None);
    assert_eq!(col(&mut f, "?B -: cites \"paper\" ?B"), ["bee"]);
    assert_eq!(col(&mut f, "?A -: backlink \"cee\" ?A"), Vec::<String>::new());
}
