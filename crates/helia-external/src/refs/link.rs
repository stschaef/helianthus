//! Linking a new reference to the project: its authors to person entries
//! and its venue to a venue entry, planning new entries for what nothing
//! matches. The caller (helia-build) supplies what the project has
//! ([`PersonInfo`], [`VenueInfo`]) and writes the planned entries
//! ([`Linker::planned_people`], [`Linker::planned_venues`]).
//!
//! People: the same ORCID, else the same name (an alias first maps a name
//! a source writes to the one the project uses) against each person's
//! title, `cite-as` and `aliases`, else the only person with the same first
//! and last name (initials dropped). A new person's ID is their name's
//! ASCII letters, lowercased (`maxsnew`).
//!
//! Venues: a PACMPL paper's conference (its issue: POPL, PLDI, OOPSLA,
//! ICFP); else the conference (Crossref's event: acronym, name) or the
//! container, against each venue's title (its short name), `name` and
//! `aliases`: equal, or naming it (the short name as a word, the full name
//! inside); an arXiv preprint without a container is at `arXiv`. A new
//! venue is made for a known acronym or a journal's name.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::RefRecord;

/// A person entry: its ID, the names it goes by (title, `cite-as`,
/// `aliases`) and its ORCID.
#[derive(Clone, Debug, Default)]
pub struct PersonInfo {
    pub id: String,
    pub names: Vec<String>,
    pub orcid: Option<String>,
}

/// A venue entry: its ID, title (the short name), `name` and `aliases`.
#[derive(Clone, Debug, Default)]
pub struct VenueInfo {
    pub id: String,
    pub short: String,
    pub name: Option<String>,
    pub aliases: Vec<String>,
}

/// A person to create.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewPerson {
    pub id: String,
    pub name: String,
    pub orcid: Option<String>,
    /// The reference that named them.
    pub reference: String,
}

/// A venue to create.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewVenue {
    pub id: String,
    /// Its short name (the title).
    pub short: String,
    pub name: Option<String>,
    /// `conference` or `journal`.
    pub kind: String,
    pub publisher: Option<String>,
    /// The container string that named it (an alias).
    pub alias: Option<String>,
    pub reference: String,
}

/// One author, as linked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuthorLink {
    pub name: String,
    pub id: String,
    /// A new person entry (planned in this run).
    pub created: bool,
}

/// What the importer links against, and what it plans to create.
#[derive(Clone, Debug, Default)]
pub struct Linker {
    pub link_people: bool,
    pub create_people: bool,
    pub link_venues: bool,
    pub create_venues: bool,
    by_orcid: BTreeMap<String, String>,
    by_name: BTreeMap<String, String>,
    by_first_last: BTreeMap<String, BTreeSet<String>>,
    aliases: BTreeMap<String, String>,
    venues: Vec<VenueInfo>,
    taken: BTreeSet<String>,
    people_planned: BTreeMap<String, NewPerson>,
    venues_planned: BTreeMap<String, NewVenue>,
}

/// A name's ASCII letters, lowercased (`"Max S. New"` -> `maxsnew`): a
/// person's key and new ID.
pub fn person_key(name: &str) -> String {
    ascii(name).chars().filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_lowercase()).collect()
}

/// First and last name without initials (`"Daniel R. Licata"` ->
/// `daniellicata`).
pub fn first_last(name: &str) -> String {
    let words: Vec<String> = ascii(name)
        .split_whitespace()
        .filter(|w| {
            let w = w.trim_end_matches('.');
            !(w.chars().count() == 1 && w.chars().all(|c| c.is_ascii_alphabetic()))
        })
        .map(str::to_string)
        .collect();
    match (words.first(), words.last()) {
        (Some(f), Some(l)) if words.len() >= 2 => person_key(&format!("{f}{l}")),
        _ => person_key(name),
    }
}

/// Diacritics dropped, other non-ASCII letters too.
pub fn ascii(s: &str) -> String {
    s.nfkd().filter(char::is_ascii).collect()
}

/// Lowercase ASCII words separated by single spaces (punctuation, TeX and
/// HTML markup dropped): titles and venue names for comparison.
pub fn norm(s: &str) -> String {
    let s = regex_lite::Regex::new(r"<[^>]+>|\\[a-zA-Z]+|\\.|[{}$]").unwrap().replace_all(s, "");
    let a: String = s.nfkd().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    ascii(&a).to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Two titles of one work: equal, one a prefix of the other, or 80% of
/// words shared.
pub fn titles_agree(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b || a.starts_with(&b) || b.starts_with(&a) {
        return true;
    }
    let wa: BTreeSet<&str> = a.split(' ').collect();
    let wb: BTreeSet<&str> = b.split(' ').collect();
    wa.intersection(&wb).count() * 5 >= wa.len().max(wb.len()) * 4
}

/// The URL-safe ID of a venue's short name (`"CPP"` -> `cpp`).
pub fn slug(s: &str) -> String {
    let a = ascii(s).to_ascii_lowercase();
    let mut out = String::new();
    for c in a.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

pub(crate) const SERIES: &str = r"(?i)^(lecture notes in computer science|lncs|lipics|leibniz international proceedings in informatics.*|ifip advances.*|epic series.*)$";

impl Linker {
    /// A linker over the project's people and venues; `taken` is every
    /// entry ID (new IDs avoid them); `aliases` maps names sources write to
    /// the names the project uses.
    pub fn new(
        people: Vec<PersonInfo>,
        venues: Vec<VenueInfo>,
        taken: BTreeSet<String>,
        aliases: BTreeMap<String, String>,
    ) -> Linker {
        let mut l = Linker {
            link_people: true,
            create_people: true,
            link_venues: true,
            create_venues: true,
            aliases,
            venues,
            taken,
            ..Default::default()
        };
        for p in people {
            if let Some(o) = &p.orcid {
                l.by_orcid.insert(o.to_ascii_uppercase(), p.id.clone());
            }
            for n in &p.names {
                l.by_name.entry(person_key(n)).or_insert_with(|| p.id.clone());
                l.by_first_last.entry(first_last(n)).or_default().insert(p.id.clone());
            }
        }
        l
    }

    /// The person entry for an author: an existing one, one planned in this
    /// run, or (when creating) a new one; `None` when linking is off or
    /// nothing matches and creating is off.
    pub fn author(&mut self, name: &str, orcid: Option<&str>, reference: &str) -> Option<AuthorLink> {
        if !self.link_people {
            return None;
        }
        let canonical = self.aliases.get(name.trim()).cloned().unwrap_or_else(|| name.trim().to_string());
        let orcid = orcid.map(str::to_ascii_uppercase);
        let found = |id: &String| AuthorLink { name: name.to_string(), id: id.clone(), created: false };
        if let Some(id) = orcid.as_ref().and_then(|o| self.by_orcid.get(o)) {
            return Some(found(id));
        }
        let key = person_key(&canonical);
        if key.is_empty() {
            return None;
        }
        if let Some(id) = self.by_name.get(&key) {
            return Some(found(id));
        }
        let fl = first_last(&canonical);
        if let Some(ids) = self.by_first_last.get(&fl)
            && ids.len() == 1
        {
            return Some(found(ids.iter().next().unwrap()));
        }
        // planned earlier in this run
        if let Some(p) = self
            .people_planned
            .values_mut()
            .find(|p| orcid.is_some() && p.orcid == orcid || person_key(&p.name) == key || first_last(&p.name) == fl)
        {
            if p.orcid.is_none() {
                p.orcid.clone_from(&orcid);
            }
            return Some(AuthorLink { name: name.to_string(), id: p.id.clone(), created: true });
        }
        if !self.create_people {
            return None;
        }
        let mut id = key.clone();
        while self.taken.contains(&id) || self.people_planned.contains_key(&id) {
            id.push('x');
        }
        self.taken.insert(id.clone());
        self.people_planned.insert(
            id.clone(),
            NewPerson { id: id.clone(), name: canonical, orcid: orcid.clone(), reference: reference.to_string() },
        );
        if let Some(o) = orcid {
            self.by_orcid.insert(o, id.clone());
        }
        Some(AuthorLink { name: name.to_string(), id, created: true })
    }

    /// The venue entry for a work: `(id, created)`, or a note saying why
    /// there is none.
    pub fn venue(&mut self, r: &RefRecord, reference: &str) -> Result<(String, bool), String> {
        if !self.link_venues {
            return Err("venue linking is off".into());
        }
        let series = regex_lite::Regex::new(SERIES).unwrap();
        let container = r.container.clone().filter(|c| !series.is_match(c.trim()));
        // a venue another source names (pldb's ID and short name)
        if let Some((hid, hshort)) = &r.venue_hint
            && let Some(v) = self.venues.iter().find(|v| v.id == *hid || norm(&v.short) == norm(hshort))
        {
            return Ok((v.id.clone(), false));
        }
        // a PACMPL paper is at its conference
        if let Some(c) = &r.container
            && norm(c).contains("proceedings of the acm on programming languages")
        {
            let re = regex_lite::Regex::new(r"\b(POPL|PLDI|OOPSLA\d?|ICFP)\b").unwrap();
            for x in [r.number.as_deref().unwrap_or(""), c] {
                if let Some(m) = re.captures(x) {
                    let short = if m[1].starts_with("OOPSLA") { "OOPSLA" } else { &m[1] }.to_string();
                    return self.by_short_or_new(&short, None, "conference", r, reference, None);
                }
            }
        }
        let mut cands: Vec<String> = r.event.clone();
        cands.extend(container.clone());
        // equal to a venue's short name, full name or an alias
        for c in &cands {
            let n = norm(c);
            if let Some(v) = self.venues.iter().find(|v| {
                norm(&v.short) == n
                    || v.name.as_deref().is_some_and(|x| norm(x) == n)
                    || v.aliases.iter().any(|a| norm(a) == n)
            }) {
                return Ok((v.id.clone(), false));
            }
        }
        // naming one: its full name inside, or its short name as a word
        for c in &cands {
            let n = format!(" {} ", norm(c));
            let mut best: Option<(&VenueInfo, usize)> = None;
            for v in &self.venues {
                if let Some(name) = &v.name {
                    let nn = norm(name);
                    if nn.split(' ').count() >= 3
                        && n.contains(&format!(" {nn} "))
                        && best.is_none_or(|(_, l)| nn.len() > l)
                    {
                        best = Some((v, nn.len()));
                    }
                }
            }
            if best.is_none() {
                for v in &self.venues {
                    let s = v.short.trim();
                    // an acronym, as written ("POPL '23", "ESOP 2024")
                    if s.chars().count() >= 3
                        && s.chars().filter(|ch| ch.is_alphabetic()).all(char::is_uppercase)
                        && regex_lite::Regex::new(&format!(r"(^|[^A-Za-z]){}([^A-Za-z]|$)", regex_lite::escape(s)))
                            .unwrap()
                            .is_match(c)
                    {
                        best = Some((v, s.len()));
                        break;
                    }
                }
            }
            if let Some((v, _)) = best {
                return Ok((v.id.clone(), false));
            }
        }
        // a preprint
        if container.is_none() && r.eprint.is_some() {
            if let Some(v) = self.venues.iter().find(|v| v.id == "arxiv" || norm(&v.short) == "arxiv") {
                return Ok((v.id.clone(), false));
            }
            return Err("an arXiv preprint (no arXiv venue entry)".into());
        }
        // a new venue: the one another source names, the conference's
        // acronym, or a journal
        if let Some((_, hshort)) = &r.venue_hint {
            let kind = if r.entry_type == "article" { "journal" } else { "conference" };
            return self.by_short_or_new(hshort, None, kind, r, reference, container.clone());
        }
        if let Some(acr) = r.event.first().filter(|a| a.chars().count() <= 20 && a.split_whitespace().count() <= 3) {
            let short = regex_lite::Regex::new(r"\s*'?\d{2,4}$").unwrap().replace(acr.trim(), "").trim().to_string();
            if !short.is_empty() {
                let name = r.event.get(1).map(|n| clean_event_name(n));
                return self.by_short_or_new(&short, name, "conference", r, reference, container.clone());
            }
        }
        if r.entry_type == "article"
            && let Some(c) = &container
            && !regex_lite::Regex::new(r"(?i)\d|proceedings|handbook").unwrap().is_match(c)
        {
            return self.by_short_or_new(c, Some(c.clone()), "journal", r, reference, None);
        }
        Err(match (&container, cands.is_empty()) {
            (Some(c), _) => format!("no venue entry matches `{c}`"),
            (None, true) => "the source names no venue".into(),
            (None, false) => format!("no venue entry matches `{}`", cands.join("` / `")),
        })
    }

    fn by_short_or_new(
        &mut self,
        short: &str,
        name: Option<String>,
        kind: &str,
        r: &RefRecord,
        reference: &str,
        alias: Option<String>,
    ) -> Result<(String, bool), String> {
        let n = norm(short);
        if let Some(v) = self.venues.iter().find(|v| norm(&v.short) == n || v.id == slug(short)) {
            return Ok((v.id.clone(), false));
        }
        if let Some(v) = self.venues_planned.values().find(|v| norm(&v.short) == n) {
            return Ok((v.id.clone(), true));
        }
        if !self.create_venues {
            return Err(format!("no venue entry for {short}"));
        }
        let mut id = slug(short);
        if id.is_empty() {
            return Err(format!("no venue entry for {short}"));
        }
        let base = id.clone();
        let mut i = 2;
        while self.taken.contains(&id) || self.venues_planned.contains_key(&id) {
            id = format!("{base}-{i}");
            i += 1;
        }
        self.taken.insert(id.clone());
        let publisher = if kind == "journal" { r.publisher.clone() } else { None };
        self.venues_planned.insert(
            id.clone(),
            NewVenue {
                id: id.clone(),
                short: short.to_string(),
                name: name.filter(|x| norm(x) != n),
                kind: kind.to_string(),
                publisher,
                alias: alias.filter(|a| !regex_lite::Regex::new(r"\d").unwrap().is_match(a) && a.len() < 90),
                reference: reference.to_string(),
            },
        );
        Ok((id, true))
    }

    /// The people planned in this run.
    pub fn planned_people(&self) -> Vec<NewPerson> {
        self.people_planned.values().cloned().collect()
    }

    /// The venues planned in this run.
    pub fn planned_venues(&self) -> Vec<NewVenue> {
        self.venues_planned.values().cloned().collect()
    }
}

/// A conference's name without its ordinal, year and "Proceedings of the".
fn clean_event_name(n: &str) -> String {
    let t = regex_lite::Regex::new(
        r"(?i)^(proceedings of the\s+)?((\d+(st|nd|rd|th)|first|second|third|fourth|fifth|sixth|seventh|eighth|ninth|tenth)\s+)?(annual\s+)?",
    )
    .unwrap()
    .replace(n.trim(), "")
    .to_string();
    let t = regex_lite::Regex::new(r"\s*\((volume|vol\.).*?\)|\s*\([A-Z!+/@&\- ]+\)|,?\s*(19|20)\d\d\b.*$")
        .unwrap()
        .replace_all(&t, "")
        .trim_matches([' ', ','])
        .to_string();
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<PersonInfo> {
        vec![
            PersonInfo { id: "maxsnew".into(), names: vec!["Max S. New".into()], orcid: None },
            PersonInfo {
                id: "neelkrishnaswami".into(),
                names: vec!["Neelakantan R. Krishnaswami".into(), "Neel Krishnaswami".into()],
                orcid: Some("0000-0003-2838-5865".into()),
            },
            PersonInfo { id: "danielgratzer".into(), names: vec!["Daniel Gratzer".into()], orcid: None },
        ]
    }

    fn linker() -> Linker {
        let venues = vec![
            VenueInfo {
                id: "popl".into(),
                short: "POPL".into(),
                name: Some("Symposium on Principles of Programming Languages".into()),
                aliases: vec![],
            },
            VenueInfo {
                id: "jfp".into(),
                short: "JFP".into(),
                name: Some("Journal of Functional Programming".into()),
                aliases: vec![],
            },
            VenueInfo { id: "arxiv".into(), short: "arXiv".into(), name: None, aliases: vec![] },
        ];
        let taken = ["maxsnew", "popl", "jfp", "arxiv", "adalovelace"].iter().map(|s| s.to_string()).collect();
        let aliases = [("Matt Might".to_string(), "Matthew Might".to_string())].into();
        Linker::new(people(), venues, taken, aliases)
    }

    #[test]
    fn keys() {
        assert_eq!(person_key("Max S. New"), "maxsnew");
        assert_eq!(person_key("Émile Borel"), "emileborel");
        assert_eq!(first_last("Daniel R. Licata"), "daniellicata");
        assert_eq!(slug("ESOP"), "esop");
        assert!(titles_agree("Graded Monads: A Survey", "Graded monads -- a survey"));
        assert!(!titles_agree("Graded Monads", "Linear Logic"));
    }

    #[test]
    fn people_match_by_orcid_name_and_first_last() {
        let mut l = linker();
        let a = l.author("N. R. Krishnaswami", Some("0000-0003-2838-5865"), "k").unwrap();
        assert_eq!((a.id.as_str(), a.created), ("neelkrishnaswami", false));
        assert_eq!(l.author("Neel Krishnaswami", None, "k").unwrap().id, "neelkrishnaswami");
        assert_eq!(l.author("Max New", None, "k").unwrap().id, "maxsnew", "first and last name");
        let new = l.author("Ada Lovelace", None, "k").unwrap();
        assert_eq!((new.id.as_str(), new.created), ("adalovelacex", true), "a taken ID gets an x");
        assert_eq!(l.author("Ada  Lovelace", None, "k2").unwrap().id, "adalovelacex", "planned once");
        assert_eq!(l.author("Matt Might", None, "k").unwrap().id, "matthewmight", "an alias's canonical name");
        assert_eq!(l.planned_people().len(), 2);
    }

    #[test]
    fn venues_match_pacmpl_names_and_acronyms() {
        let mut l = linker();
        let pacmpl = RefRecord {
            container: Some("Proceedings of the ACM on Programming Languages".into()),
            number: Some("POPL".into()),
            ..Default::default()
        };
        assert_eq!(l.venue(&pacmpl, "k").unwrap(), ("popl".into(), false));
        let pldi = RefRecord {
            container: Some("Proceedings of the ACM on Programming Languages".into()),
            number: Some("PLDI".into()),
            ..Default::default()
        };
        assert_eq!(l.venue(&pldi, "k").unwrap(), ("pldi".into(), true), "a PACMPL conference the project lacks");
        let named = RefRecord {
            container: Some(
                "Proceedings of the 44th ACM SIGPLAN Symposium on Principles of Programming Languages".into(),
            ),
            ..Default::default()
        };
        assert_eq!(l.venue(&named, "k").unwrap().0, "popl");
        let acr = RefRecord { container: Some("POPL '23: Proceedings".into()), ..Default::default() };
        assert_eq!(l.venue(&acr, "k").unwrap().0, "popl");
        let journal = RefRecord {
            container: Some("Journal of Functional Programming".into()),
            entry_type: "article".into(),
            ..Default::default()
        };
        assert_eq!(l.venue(&journal, "k").unwrap(), ("jfp".into(), false));
        let pre = RefRecord { eprint: Some("2301.00001".into()), ..Default::default() };
        assert_eq!(l.venue(&pre, "k").unwrap().0, "arxiv");
        let ev = RefRecord {
            container: Some("Lecture Notes in Computer Science".into()),
            event: vec!["ESOP 2024".into(), "33rd European Symposium on Programming".into()],
            ..Default::default()
        };
        assert_eq!(l.venue(&ev, "k").unwrap(), ("esop".into(), true));
        let v = l.planned_venues().into_iter().find(|v| v.id == "esop").unwrap();
        assert_eq!((v.short.as_str(), v.name.as_deref()), ("ESOP", Some("European Symposium on Programming")));
        let none = RefRecord {
            container: Some("Proceedings of Something 2024".into()),
            entry_type: "inproceedings".into(),
            ..Default::default()
        };
        assert!(l.venue(&none, "k").is_err());
    }
}
