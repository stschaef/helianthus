//! Citation data of reference entries: BibTeX (from `helia_core::bibtex`)
//! and the hayagriva YAML typst's `#bibliography` reads, produced by
//! hayagriva's own BibLaTeX reader and YAML serializer from that BibTeX, so
//! both forms describe the same item. Also the reverse direction (a
//! hayagriva [`Entry`] to [`CiteFields`]) for bibliography virtual entries.

use hayagriva::types::EntryType;
use hayagriva::{Entry, Library};
use helia_core::bibtex::{CiteFields, bibtex_of};
use helia_core::{CiteData, Value};

/// BibTeX and hayagriva YAML of a reference entry (see
/// [`helia_core::Host::cite_data`]).
pub fn cite_data(key: &str, get: &dyn Fn(&str) -> Option<Value>) -> CiteData {
    let bibtex = bibtex_of(key, get);
    let hayagriva = hayagriva_yaml(&bibtex)
        // A verbatim `bibtex` field hayagriva cannot read: use the fields.
        .or_else(|| hayagriva_yaml(&CiteFields::from_meta(get).to_bibtex(key)))
        .unwrap_or_default();
    CiteData { key: key.to_string(), bibtex, hayagriva }
}

/// Parse BibTeX/BibLaTeX with hayagriva.
pub fn parse_bibtex(bibtex: &str) -> Option<Library> {
    hayagriva::io::from_biblatex_str(bibtex).ok().filter(|l| !l.is_empty())
}

/// The hayagriva YAML of a BibTeX text (`None` when hayagriva cannot read
/// it).
pub fn hayagriva_yaml(bibtex: &str) -> Option<String> {
    hayagriva::io::to_yaml_str(&parse_bibtex(bibtex)?).ok()
}

/// A `.bib` file of several items (in the given order).
pub fn bib_file(items: &[CiteData]) -> String {
    let mut s = String::new();
    for c in items {
        s.push_str(c.bibtex.trim());
        s.push_str("\n\n");
    }
    s
}

/// A hayagriva `.yml` file of several items (one library; unreadable items
/// are skipped).
pub fn hayagriva_file(items: &[CiteData]) -> String {
    let mut lib = Library::new();
    for c in items {
        if let Some(l) = parse_bibtex(&c.bibtex) {
            for e in l.iter() {
                if lib.get(e.key()).is_none() {
                    lib.push(e);
                }
            }
        }
    }
    if lib.is_empty() {
        return String::new();
    }
    hayagriva::io::to_yaml_str(&lib).unwrap_or_default()
}

fn person(p: &hayagriva::types::Person) -> String {
    p.given_first(false)
}

/// The citation fields of a hayagriva entry.
pub fn fields_from_entry(e: &Entry) -> CiteFields {
    let parent = e.parents().first();
    let pty = parent.map(|p| p.entry_type());
    let entry_type = match e.entry_type() {
        EntryType::Article if matches!(pty, Some(EntryType::Proceedings | EntryType::Conference)) => "inproceedings",
        EntryType::Article => "article",
        EntryType::Book | EntryType::Anthology | EntryType::Proceedings => "book",
        EntryType::Chapter | EntryType::Anthos => "chapter",
        EntryType::Thesis => "thesis",
        EntryType::Report => "report",
        EntryType::Web => "web",
        _ => "misc",
    };
    let either = |f: &dyn Fn(&Entry) -> Option<String>| f(e).or_else(|| parent.and_then(f));
    let organization = either(&|x| x.organization().map(|o| o.to_string()));
    let mut container = parent.and_then(|p| p.title()).map(|t| t.to_string());
    let note = e.note().map(|n| n.to_string());
    let mut out_note = note.clone();
    match entry_type {
        "thesis" | "report" => container = organization.clone().or(container),
        "misc" | "web" if container.is_none() => {
            // BibTeX `howpublished` is read into hayagriva's `note`.
            container = note;
            out_note = None;
        }
        _ => {}
    }
    let date = e.date_any();
    CiteFields {
        entry_type: entry_type.to_string(),
        title: e.title().map(|t| t.to_string()).unwrap_or_default(),
        author: e.authors().map(|a| a.iter().map(person).collect()).unwrap_or_default(),
        editor: e.editors().map(|a| a.iter().map(person).collect()).unwrap_or_default(),
        year: date.map(|d| d.year),
        month: date.and_then(|d| d.month).map(|m| m + 1),
        container,
        publisher: either(&|x| x.publisher().and_then(|p| p.name()).map(|n| n.to_string())),
        volume: either(&|x| x.volume().map(|v| v.to_string())),
        number: either(&|x| x.issue().map(|v| v.to_string()))
            .or_else(|| e.keyed_serial_number("serial").map(str::to_string)),
        pages: e.page_range().map(|p| p.to_string()),
        doi: e.doi().map(str::to_string),
        url: e.url_any().map(|u| u.value.to_string()),
        eprint: e.arxiv().map(str::to_string),
        note: out_note,
    }
}
