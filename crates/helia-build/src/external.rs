//! External sources and reference import on the resident project
//! (`helia external refresh|status`, `helia build --fetch`, `helia ref add|import`,
//! and the daemon methods of the same names). The work is done by
//! `helia-external`; this module feeds it the project's store, configuration
//! and entry set, and invalidates what a refresh or import changed.

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, EntryId, Term, codes};
use helia_external::refs::{AddOpts, Added, Existing, Importer};
use helia_external::{RefreshItem, RefreshOpts, Request, StatusItem};

use crate::build::BuildOptions;

/// Options of [`Project::ref_fetch_pdf`].
#[derive(Clone, Debug, Default)]
pub struct FetchPdfOpts {
    /// Fetch again for an entry that has a PDF.
    pub force: bool,
    /// Take this local file as the PDF instead of fetching.
    pub from: Option<Utf8PathBuf>,
    /// Unpaywall's address, instead of `[references] unpaywall-email`.
    pub email: Option<String>,
}

/// A `%PDF-` header in the first kilobyte.
fn is_pdf(b: &[u8]) -> bool {
    b[..b.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

/// [`Project::ref_fetch_pdf`] under way (see there).
#[derive(Debug)]
pub struct PdfJob {
    id: EntryId,
    asset: Utf8PathBuf,
    file: Utf8PathBuf,
    email: Option<String>,
    /// The work to look for, when the PDF is to be fetched.
    rec: Option<helia_external::refs::RefRecord>,
    bytes: Option<Vec<u8>>,
    out: FetchedPdf,
}

/// [`Project::ref_add`] under way: what the project had when it began, and
/// what [`RefAddJob::fetch`] found without the project (the daemon lets go
/// of its lock meanwhile; [`Project::ref_add_finish`] writes it under the
/// lock again).
pub struct RefAddJob {
    inputs: Vec<String>,
    opts: AddOpts,
    existing: Existing,
    fetched: Vec<helia_external::refs::Fetched>,
}

impl RefAddJob {
    /// An importer to [`RefAddJob::fetch`] with: over `cfg` (the project's
    /// configuration) and the project's references when the job began.
    pub fn importer<'a>(&self, cfg: &'a helia_core::Config) -> Importer<'a> {
        Importer::new(cfg, self.existing.clone())
    }

    /// The network step: resolve each input, fill it in, fetch its PDF and
    /// bibliography. Writes nothing.
    pub fn fetch(&mut self, imp: &Importer<'_>) {
        self.fetched = self.inputs.iter().map(|i| imp.fetch(i, &self.opts)).collect();
    }
}

impl PdfJob {
    /// The configuration to fetch with: the project's, with the job's
    /// Unpaywall address.
    pub fn config(&self, project: &helia_core::Config) -> helia_core::Config {
        let mut cfg = project.clone();
        if let Some(e) = &self.email {
            cfg.references.unpaywall_email = Some(e.trim().to_string());
        }
        cfg
    }

    /// The network step: look for the PDF (nothing when the job needs none).
    pub fn fetch(&mut self, imp: &Importer<'_>) {
        let Some(rec) = self.rec.take() else { return };
        let (b, note) = imp.find_pdf(rec);
        match b {
            Some(b) => {
                self.out.source = Some(note);
                self.bytes = Some(b);
            }
            None => {
                self.out.status = "none".into();
                self.out.notes = note.split("; ").filter(|n| !n.is_empty()).map(str::to_string).collect();
                self.out.pdf = None;
                self.out.path = None;
            }
        }
    }
}

/// The answer of [`Project::ref_fetch_pdf`].
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct FetchedPdf {
    /// `fetched` (written, or taken from the file there, and the field set),
    /// `exists` (the entry has a PDF; nothing done) or `none` (nothing found).
    pub status: String,
    /// The asset name (`pdfs/<id>.pdf`).
    pub pdf: Option<String>,
    /// The PDF's file.
    pub path: Option<String>,
    /// Where it came from.
    pub source: Option<String>,
    /// What was tried, when nothing was found.
    pub notes: Vec<String>,
    /// The page to look for the PDF on by hand (DOI or URL), when nothing was found.
    pub landing: Option<String>,
}
use crate::project::Project;
use crate::types::BuildReport;

impl Project {
    /// `helia external refresh [SOURCE] [PAGE]`: fetch the pages builds asked
    /// for (those older than their source's `refresh` policy, or all with
    /// `force`), snapshot them into the store, and invalidate the entries
    /// that read them. The only network access of external sources.
    pub fn external_refresh(&mut self, opts: &RefreshOpts) -> Result<Vec<RefreshItem>, Diagnostic> {
        let items = helia_external::refresh(&self.store, &self.config.external, opts)?;
        if items.iter().any(|i| i.status != "fresh" && i.status != "failed") {
            self.external.clear();
            self.revision += 1;
        }
        Ok(items)
    }

    /// Snapshot status of every page builds asked for.
    pub fn external_status(&self) -> Vec<StatusItem> {
        helia_external::status(&self.store, &self.config.external)
    }

    /// Pages referenced without a snapshot since the last call (a build
    /// reports them as `E-EXTERNAL-MISSING`, or links them by name).
    pub fn external_missing(&self) -> Vec<Request> {
        self.external.take_missing()
    }

    /// `helia build --fetch`: build; if pages had no snapshot and
    /// `[externs] allow-network` is set, fetch exactly those and build
    /// again. Without `allow-network` this is a plain build.
    pub fn build_fetching(
        &mut self,
        profile: Option<&str>,
        opts: &BuildOptions,
    ) -> Result<(BuildReport, Vec<RefreshItem>), Diagnostic> {
        let _ = self.external.take_missing();
        let report = self.build_with(profile, opts);
        let missing = self.external.take_missing();
        if missing.is_empty() {
            return Ok((report, vec![]));
        }
        if !self.config.externs.allow_network {
            return Err(Diagnostic::error(
                codes::E_CONFIG,
                "`helia build --fetch` needs `[externs] allow-network = true` in helia.toml",
            )
            .with_note("or run `helia external refresh`, then `helia build`"));
        }
        let mut items = Vec::new();
        for r in missing {
            let o = RefreshOpts {
                source: Some(r.source.name.clone()),
                page: Some(r.url.clone()),
                force: false,
                missing_only: true,
            };
            items.extend(helia_external::refresh(&self.store, &self.config.external, &o)?);
        }
        self.external.clear();
        self.revision += 1;
        let report = self.build_with(profile, opts);
        Ok((report, items))
    }

    /// Entry IDs, bibliography keys, and the DOIs / arXiv IDs of existing
    /// references (for `ref add` collision and duplicate checks).
    pub fn ref_existing(&mut self) -> Existing {
        self.analyze();
        let mut ex = Existing { ids: self.slots.keys().map(|k| k.to_string()).collect(), ..Default::default() };
        for (field, map) in [("doi", &mut ex.dois), ("eprint", &mut ex.eprints)] {
            let prog = format!("?X, ?V -: meta ?X \"{field}\" ?V");
            if let Ok(rows) = self.query(&prog) {
                for r in &rows.rows {
                    let (Some(id), Some(v)) = (r.first().and_then(Term::as_text), r.get(1).and_then(Term::as_text))
                    else {
                        continue;
                    };
                    let v = if field == "doi" {
                        v.to_ascii_lowercase()
                    } else {
                        helia_external::refs::arxiv::unversioned(v).to_string()
                    };
                    map.insert(v, id.to_string());
                }
            }
        }
        ex
    }

    /// `ref.fetch_pdf`: the open-access PDF of reference entry `id`, written
    /// to `<first asset dir>/<[references] pdf-dir>/<id>.pdf`, and the entry's
    /// `pdf` field set to its asset. In three steps, so that a caller holding
    /// the project behind a lock can fetch without it:
    /// [`Project::ref_pdf_job`], [`PdfJob::fetch`], [`Project::ref_pdf_finish`].
    pub fn ref_fetch_pdf(&mut self, id: &EntryId, opts: &FetchPdfOpts) -> Result<FetchedPdf, Diagnostic> {
        let mut job = self.ref_pdf_job(id, opts)?;
        let cfg = job.config(self.config());
        job.fetch(&Importer::new(&cfg, Existing::default()));
        self.ref_pdf_finish(job)
    }

    /// The first step of [`Project::ref_fetch_pdf`]: check the entry and
    /// decide what to do. An entry with a PDF is left alone unless `force`;
    /// a PDF already at the target file is taken without fetching; `from`
    /// takes a local file (a PDF the user's browser saved) instead.
    pub fn ref_pdf_job(&mut self, id: &EntryId, opts: &FetchPdfOpts) -> Result<PdfJob, Diagnostic> {
        let meta = self.get(id, None)?;
        if !self.is_project_entry(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no project entry `{id}`")));
        }
        let kind = meta["kind"].as_str().unwrap_or_default().to_string();
        if kind != "reference" {
            return Err(Diagnostic::error(
                codes::E_SCHEMA,
                format!("`{id}` is not a reference ({kind}): only references have PDFs"),
            ));
        }
        let field = |name: &str| {
            meta["meta"].get(name).and_then(|v| match v {
                serde_json::Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                serde_json::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
        };
        let asset_root =
            self.config.asset_roots().into_iter().next().unwrap_or_else(|| self.config.root.join("assets"));
        let asset = self.config.references.pdf_dir.join(format!("{id}.pdf"));
        let below = |p: &Utf8Path| p.components().all(|c| matches!(c, camino::Utf8Component::Normal(_)));
        if !below(&asset) || id.as_str().contains(['/', '\\']) {
            return Err(Diagnostic::error(codes::E_CONFIG, format!("{asset} is outside the asset directory")));
        }
        let file = asset_root.join(&asset);
        let mut job = PdfJob {
            id: id.clone(),
            email: opts.email.clone().filter(|e| !e.trim().is_empty()),
            out: FetchedPdf { pdf: Some(asset.to_string()), path: Some(file.to_string()), ..Default::default() },
            asset,
            file,
            rec: None,
            bytes: None,
        };
        // The field names an asset that is there: nothing to do.
        let named = match meta["meta"].get("pdf") {
            Some(serde_json::Value::Object(a)) if a.get("missing") != Some(&serde_json::Value::Bool(true)) => {
                a.get("name").and_then(|n| n.as_str()).map(str::to_string)
            }
            _ => None,
        };
        if let (Some(name), false) = (named, opts.force) {
            job.out.status = "exists".into();
            job.out.path = Some(asset_root.join(&name).to_string());
            job.out.pdf = Some(name);
            return Ok(job);
        }
        if let Some(from) = &opts.from {
            let b = std::fs::read(from).map_err(|e| Diagnostic::error(codes::E_IO, format!("{from}: {e}")))?;
            if !is_pdf(&b) {
                return Err(Diagnostic::error(codes::E_IO, format!("{from} is not a PDF (no %PDF- header)")));
            }
            job.out.source = Some("the file given".into());
            job.bytes = Some(b);
            return Ok(job);
        }
        if std::fs::read(&job.file).is_ok_and(|b| is_pdf(&b)) {
            job.out.source = Some("the file already in the project".into());
            return Ok(job);
        }
        let doi = field("doi").map(|d| helia_external::refs::crossref::parse_doi(&d).unwrap_or(d));
        let url = field("url");
        let eprint = field("eprint")
            .or_else(|| field("arxiv"))
            .or_else(|| url.as_deref().and_then(helia_external::refs::arxiv::parse_id))
            .map(|a| a.trim_start_matches("arXiv:").to_string());
        if doi.is_none() && eprint.is_none() && url.is_none() {
            return Err(Diagnostic::error(
                codes::E_SCHEMA,
                format!("`{id}` has no DOI, arXiv ID or URL to look for a PDF by"),
            ));
        }
        job.out.landing = doi.as_ref().map(|d| format!("https://doi.org/{d}")).or_else(|| url.clone());
        job.rec = Some(helia_external::refs::RefRecord {
            title: field("title").or_else(|| meta["title"].as_str().map(str::to_string)).unwrap_or_default(),
            doi,
            url,
            eprint,
            ..Default::default()
        });
        Ok(job)
    }

    /// The last step of [`Project::ref_fetch_pdf`]: write the PDF (whole,
    /// before the field names it) and set the entry's `pdf` field.
    pub fn ref_pdf_finish(&mut self, job: PdfJob) -> Result<FetchedPdf, Diagnostic> {
        let mut out = job.out;
        if !out.status.is_empty() {
            return Ok(out);
        }
        if let Some(b) = &job.bytes {
            let file = &job.file;
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| Diagnostic::error(codes::E_IO, format!("{dir}: {e}")))?;
            }
            helia_store::atomic_write(file, b).map_err(|e| Diagnostic::error(codes::E_IO, format!("{file}: {e}")))?;
            if let Ok(store) = helia_store::Store::open(self.config.store_dir()) {
                let _ = store.put(b);
            }
        }
        let expr = format!("helia.asset({})", crate::edit::str_lit(job.asset.as_str()));
        self.set(&job.id, "pdf", crate::types::FieldValue::Expr(expr))?;
        out.status = "fetched".into();
        out.landing = None;
        Ok(out)
    }

    /// `helia ref add INPUT...`: resolve each input (arXiv, DOI, landing page,
    /// DBLP), write a `reference` entry with its open PDF and abstract, link
    /// its authors and venue to entries (creating those nothing matches), and
    /// fetch its bibliography ([`Project::ref_add_with`]).
    pub fn ref_add(&mut self, inputs: &[String], opts: &AddOpts) -> Vec<Added> {
        let existing = self.ref_existing();
        let cfg = self.config.clone();
        let mut imp = Importer::new(&cfg, existing);
        self.ref_add_with(&mut imp, inputs, opts)
    }

    /// The linker over the project's people and venues (`[references]
    /// link-people`, `link-venues`; off for a kind the project does not
    /// have), and the entry the project declares its `reference` kind in.
    pub fn ref_linker(&mut self) -> (Option<helia_external::refs::link::Linker>, Option<String>) {
        use helia_external::refs::link::{Linker, PersonInfo, VenueInfo};
        use std::collections::BTreeMap;
        let rc = self.config.references.clone();
        let kinds = self.kinds();
        let has = |k: &str| kinds.iter().any(|x| x.name == k);
        let kind_from = kinds
            .iter()
            .find(|k| k.name == "reference")
            .and_then(|k| k.defined_in.as_ref())
            .map(|d| d.to_string())
            .filter(|d| !d.starts_with("@base/"));
        let people_on = rc.link_people && has(&rc.person_kind);
        let venues_on = rc.link_venues && has(&rc.venue_kind);
        if !people_on && !venues_on {
            return (None, kind_from);
        }
        let titles: BTreeMap<String, String> = pairs(self, "?X, ?T -: title ?X ?T").into_iter().collect();
        let of_kind = |p: &mut Self, k: &str| -> Vec<String> {
            pairs(p, &format!("?X, ?K -: is-kind ?X {k:?}, kind ?X ?K")).into_iter().map(|(x, _)| x).collect()
        };
        // an entry's metadata field as text(s) (a declared list field has no `meta` facts)
        let meta = |p: &Self, id: &str, field: &str| -> Vec<String> {
            let Some(v) =
                p.slots.get(&EntryId::new(id)).and_then(|s| s.p1()).and_then(|p1| p1.module.meta.get(field).cloned())
            else {
                return vec![];
            };
            let text = |v: &helia_core::Value| match v {
                helia_core::Value::Str(s) => Some(s.to_string()),
                helia_core::Value::Content(c) => Some(c.plain_text()),
                _ => None,
            };
            match &v {
                helia_core::Value::Array(a) => a.iter().filter_map(text).collect(),
                v => text(v).into_iter().collect(),
            }
        };
        let mut people = Vec::new();
        if people_on {
            for id in of_kind(self, &rc.person_kind) {
                let mut names: Vec<String> = titles.get(&id).cloned().into_iter().collect();
                names.extend(meta(self, &id, "cite-as"));
                names.extend(meta(self, &id, "aliases"));
                let orcid =
                    meta(self, &id, "orcid").first().and_then(|o| helia_external::refs::crossref::bare_orcid(o));
                people.push(PersonInfo { id, names, orcid });
            }
        }
        let mut venues = Vec::new();
        if venues_on {
            let mut rel_aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (x, a) in pairs(self, "?X, ?A -: venue-alias ?X ?A") {
                rel_aliases.entry(x).or_default().push(a);
            }
            for id in of_kind(self, &rc.venue_kind) {
                let mut aliases = meta(self, &id, "aliases");
                aliases.extend(rel_aliases.get(&id).cloned().unwrap_or_default());
                venues.push(VenueInfo {
                    short: titles.get(&id).cloned().unwrap_or_else(|| id.clone()),
                    name: meta(self, &id, "name").into_iter().next(),
                    aliases,
                    id,
                });
            }
        }
        let alias_map: BTreeMap<String, String> = rc
            .person_aliases
            .as_ref()
            .map(|p| if p.is_absolute() { p.clone() } else { self.config.root.join(p) })
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let taken = self.slots.keys().map(|k| k.to_string()).collect();
        let mut l = Linker::new(people, venues, taken, alias_map);
        l.link_people = people_on;
        l.create_people = rc.create_people;
        l.link_venues = venues_on;
        l.create_venues = rc.create_venues;
        (Some(l), kind_from)
    }

    /// The directory most entries of `kind` live in (the first entries root
    /// when there are none).
    fn kind_dir(&mut self, kind: &str) -> Option<Utf8PathBuf> {
        let ids: Vec<String> =
            pairs(self, &format!("?X, ?K -: is-kind ?X {kind:?}, kind ?X ?K")).into_iter().map(|(x, _)| x).collect();
        let mut count: std::collections::BTreeMap<Utf8PathBuf, usize> = Default::default();
        for id in ids {
            if let Some(d) = self.slots.get(&EntryId::new(&id)).and_then(|s| s.path()).and_then(|p| p.parent()) {
                *count.entry(d.to_owned()).or_default() += 1;
            }
        }
        count.into_iter().max_by_key(|(_, n)| *n).map(|(d, _)| d)
    }

    /// Write the people and venues a linker planned, each from its kind's
    /// default skeleton (empty placeholder fields dropped), private like any
    /// new entry unless the skeleton says otherwise.
    fn write_planned(&mut self, l: &helia_external::refs::link::Linker, out: &mut [Added]) {
        let rc = self.config.references.clone();
        let today = self.today;
        let mut created = Vec::new();
        let people_dir = self.kind_dir(&rc.person_kind);
        for p in l.planned_people() {
            let mut fields = Vec::new();
            if let Some(o) = &p.orcid {
                fields.push(("orcid".to_string(), o.clone()));
            }
            let note = format!("// Created by `helia ref add` for {} ({today}).", p.reference);
            match self.new_entry_at(
                &rc.person_kind,
                None,
                &fields,
                Some(&p.name),
                &[],
                Some(&p.id),
                people_dir.as_deref(),
            ) {
                Ok(n) => created.push((n.path, note)),
                Err(d) => mark(out, &p.reference, format!("person `{}` not created: {}", p.name, d.message)),
            }
        }
        let venues_dir = self.kind_dir(&rc.venue_kind);
        for v in l.planned_venues() {
            let mut fields = vec![("type".to_string(), v.kind.clone())];
            if let Some(n) = &v.name {
                fields.push(("name".to_string(), n.clone()));
            }
            if let Some(pb) = &v.publisher {
                fields.push(("publisher".to_string(), pb.clone()));
            }
            if let Some(a) = &v.alias {
                fields.push(("aliases".to_string(), format!("({a:?},)")));
            }
            let note = format!("// Created by `helia ref add` for {} ({today}).", v.reference);
            match self.new_entry_at(
                &rc.venue_kind,
                None,
                &fields,
                Some(&v.short),
                &[],
                Some(&v.id),
                venues_dir.as_deref(),
            ) {
                Ok(n) => created.push((n.path, note)),
                Err(d) => mark(out, &v.reference, format!("venue `{}` not created: {}", v.short, d.message)),
            }
        }
        let mut changed = Vec::new();
        for (path, note) in created {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let tidy = drop_empty_fields(&text);
            let tidy = match tidy.find("#helia.meta(") {
                Some(i) => format!("{}{note}\n{}", &tidy[..i], &tidy[i..]),
                None => format!("{note}\n{tidy}"),
            };
            if tidy != text && std::fs::write(&path, tidy).is_ok() {
                changed.push(path);
            }
        }
        if !changed.is_empty() {
            self.apply_changes(&changed);
        }
    }

    /// `helia ref bibliography`: fetch the bibliography (the full list of
    /// works it cites) of each reference named in `ids` (every reference with
    /// a DOI or arXiv ID when empty) that has none yet (every one, with
    /// `refresh`), and write it beside the entry as `<id>.bib`
    /// (`refs/<id>/<id>.hel` has `refs/<id>/<id>.bib`). The entry itself is not
    /// edited; the next build reads the file.
    pub fn ref_bibliography(&mut self, ids: &[String], refresh: bool, force: bool, dry_run: bool) -> Vec<BibReport> {
        let cfg = self.config.clone();
        let imp = Importer::new(&cfg, Existing::default());
        self.ref_bibliography_with(&imp, ids, refresh, force, dry_run)
    }

    /// `helia ref bibliography --offline`: bring the bibliographies already
    /// written (of `ids`, or all) up to the current cleaning and merging rules
    /// (`bibliography::tidy`), without the network.
    pub fn ref_bibliography_offline(&mut self, ids: &[String], force: bool, dry_run: bool) -> Vec<BibReport> {
        use helia_external::refs::bibliography as b;
        self.analyze();
        let meta = |f: &mut Self, field: &str| -> std::collections::BTreeMap<String, String> {
            pairs(f, &format!("?X, ?V -: meta ?X \"{field}\" ?V")).into_iter().collect()
        };
        let (dois, eprints, years) = (meta(self, "doi"), meta(self, "eprint"), meta(self, "year"));
        let titles: std::collections::BTreeMap<String, String> =
            pairs(self, "?X, ?T -: title ?X ?T").into_iter().collect();
        let sidecars: Vec<(String, Utf8PathBuf, std::sync::Arc<str>)> = self
            .slots
            .values()
            .filter(|s| ids.is_empty() || ids.iter().any(|i| i == s.id.as_str()))
            .filter_map(|s| Some((s.id.to_string(), s.path()?.with_extension("bib"), s.bibliography.clone()?)))
            .collect();
        let mut out = Vec::new();
        let mut written = Vec::new();
        for (id, path, text) in sidecars {
            let mut r = BibReport { id: id.clone(), ..Default::default() };
            if !force && b::validated(&text) {
                r.skipped = true;
                r.kept = true;
                out.push(r);
                continue;
            }
            match b::from_bib(&text) {
                Err(e) => r.error = Some(e),
                Ok(items) => {
                    let mut own = helia_core::works::work_keys(
                        dois.get(&id).map(String::as_str),
                        eprints.get(&id).map(String::as_str),
                        None,
                        None,
                    );
                    if let Some(t) = titles.get(&id).and_then(|t| helia_core::works::title_words(t)) {
                        own.push(format!("title:{t}"));
                    }
                    r.counts = vec![("before".into(), items.len())];
                    let year = years.get(&id).and_then(|y| y.parse().ok());
                    let tidied = b::tidy(items, &own, year);
                    r.items = tidied.len();
                    let new = b::to_bib(&tidied);
                    if !dry_run && new != *text {
                        match std::fs::write(&path, new) {
                            Ok(()) => {
                                r.path = Some(path.to_string());
                                written.push(path);
                            }
                            Err(e) => r.error = Some(format!("{path}: {e}")),
                        }
                    }
                }
            }
            out.push(r);
        }
        if !written.is_empty() {
            self.apply_changes(&written);
        }
        out
    }

    /// `ref_bibliography` with an explicit importer (tests: mock endpoints).
    pub fn ref_bibliography_with(
        &mut self,
        imp: &Importer<'_>,
        ids: &[String],
        refresh: bool,
        force: bool,
        dry_run: bool,
    ) -> Vec<BibReport> {
        self.analyze();
        let refs: std::collections::BTreeSet<String> =
            pairs(self, "?X, ?K -: is-kind ?X \"reference\", kind ?X ?K").into_iter().map(|(x, _)| x).collect();
        let dois: std::collections::BTreeMap<String, String> =
            pairs(self, "?X, ?V -: meta ?X \"doi\" ?V").into_iter().collect();
        let years: std::collections::BTreeMap<String, i64> = pairs(self, "?X, ?V -: meta ?X \"year\" ?V")
            .into_iter()
            .chain(pairs(self, "?X, ?D -: date ?X ?D"))
            .filter_map(|(x, d)| d.get(..4).and_then(|y| y.parse().ok()).map(|y| (x, y)))
            .collect();
        let titles: std::collections::BTreeMap<String, String> =
            pairs(self, "?X, ?T -: title ?X ?T").into_iter().collect();
        let eprints: std::collections::BTreeMap<String, String> =
            pairs(self, "?X, ?V -: meta ?X \"eprint\" ?V").into_iter().collect();
        // entries with a sidecar, and where each entry's file is
        let have: std::collections::BTreeSet<String> =
            self.slots.values().filter(|s| s.bibliography.is_some()).map(|s| s.id.to_string()).collect();
        // validated against the paper: only `force` replaces them
        let validated: std::collections::BTreeSet<String> = self
            .slots
            .values()
            .filter(|s| s.bibliography.as_deref().is_some_and(helia_external::refs::bibliography::validated))
            .map(|s| s.id.to_string())
            .collect();
        let paths: std::collections::BTreeMap<String, Utf8PathBuf> =
            self.slots.values().filter_map(|s| s.path().map(|p| (s.id.to_string(), p.to_owned()))).collect();
        let wanted: Vec<String> = if ids.is_empty() { refs.iter().cloned().collect() } else { ids.to_vec() };
        let mut out = Vec::new();
        for id in wanted {
            let mut r = BibReport { id: id.clone(), ..Default::default() };
            if !refs.contains(&id) {
                r.error = Some("not a reference".into());
            } else if have.contains(&id) && !refresh {
                r.skipped = true;
            } else if !force && validated.contains(&id) {
                r.skipped = true;
                r.kept = true;
            } else {
                let doi = dois.get(&id).map(|d| d.to_lowercase());
                match imp.bibliography(
                    doi.as_deref(),
                    eprints.get(&id).map(String::as_str),
                    titles.get(&id).map(String::as_str),
                    years.get(&id).copied(),
                ) {
                    Err(e) => r.error = Some(e),
                    Ok(fetched) => {
                        let items = fetched.items;
                        r.items = items.len();
                        r.counts = fetched.counts;
                        r.expected = fetched.expected;
                        r.failed = fetched.failed;
                        // a partial merge does not replace a bibliography
                        let keep = !r.failed.is_empty() && have.contains(&id);
                        r.kept = keep;
                        if !items.is_empty() && !dry_run && !keep {
                            // beside the entry: refs/<id>/<id>.bib
                            match paths.get(&id) {
                                None => r.error = Some("the entry has no file".into()),
                                Some(p) => {
                                    let bib = p.with_extension("bib");
                                    let text = helia_external::refs::bibliography::to_bib(&items);
                                    match std::fs::write(&bib, text) {
                                        Ok(()) => r.path = Some(bib.to_string()),
                                        Err(e) => r.error = Some(format!("{bib}: {e}")),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            out.push(r);
        }
        out
    }

    /// `ref_add` with an explicit importer (tests: mock endpoints), which
    /// fetches and then writes.
    pub fn ref_add_with(&mut self, imp: &mut Importer<'_>, inputs: &[String], opts: &AddOpts) -> Vec<Added> {
        let mut job = RefAddJob {
            inputs: inputs.to_vec(),
            opts: opts.clone(),
            existing: Existing::default(),
            fetched: Vec::new(),
        };
        job.fetch(imp);
        self.ref_add_commit(imp, job)
    }

    /// The first step of [`Project::ref_add`] for a caller that lets go of
    /// the project meanwhile (the daemon): what the project has, for
    /// [`RefAddJob::fetch`] to tell a reference it has from a new one.
    pub fn ref_add_job(&mut self, inputs: &[String], opts: &AddOpts) -> RefAddJob {
        RefAddJob { inputs: inputs.to_vec(), opts: opts.clone(), existing: self.ref_existing(), fetched: Vec::new() }
    }

    /// The last step: write what [`RefAddJob::fetch`] found, checked again
    /// against the project as it is now. A reference another request added
    /// since the job began is `exists`, as it would have been had that one
    /// come first; keys are chosen from the IDs taken now.
    pub fn ref_add_finish(&mut self, job: RefAddJob) -> Vec<Added> {
        let existing = self.ref_existing();
        let cfg = self.config.clone();
        let mut imp = Importer::new(&cfg, existing);
        self.ref_add_commit(&mut imp, job)
    }

    /// Write each fetched reference through `imp` (which knows the project as
    /// it is), then the people and venues planned, then each new reference's
    /// bibliography beside it.
    fn ref_add_commit(&mut self, imp: &mut Importer<'_>, job: RefAddJob) -> Vec<Added> {
        self.prepare_importer(imp);
        let mut bibs = Vec::new();
        let mut out: Vec<Added> = Vec::new();
        for mut f in job.fetched {
            let bib = f.take_bibliography();
            let a = imp.commit(f, &job.opts);
            if a.status == "created"
                && let (Some(id), Some(bib)) = (a.id.clone(), bib)
            {
                bibs.push((id, a.path.clone(), bib));
            }
            out.push(a);
        }
        self.after_written(imp, &mut out);
        let reports: Vec<BibReport> = bibs.into_iter().map(|(id, path, got)| new_bibliography(id, path, got)).collect();
        self.note_bibliographies(reports, &mut out);
        out
    }

    /// Give the importer the project's linker and reference kind (unless
    /// the caller set them).
    fn prepare_importer(&mut self, imp: &mut Importer<'_>) {
        if imp.linker.is_none() || imp.kind_from.is_none() {
            let (l, k) = self.ref_linker();
            if imp.linker.is_none() {
                imp.linker = l;
            }
            if imp.kind_from.is_none() {
                imp.kind_from = k;
            }
        }
    }

    /// After the entries are written: the planned people and venues, the
    /// project update, and each new reference's bibliography (`[references]
    /// fetch-bibliography`; one without DOI or arXiv ID has none to fetch).
    fn after_import(&mut self, imp: &Importer<'_>, out: &mut [Added]) {
        self.after_written(imp, out);
        let created: Vec<String> = out.iter().filter(|a| a.status == "created").filter_map(|a| a.id.clone()).collect();
        if created.is_empty() || !self.config.references.fetch_bibliography {
            return;
        }
        let reports = self.ref_bibliography_with(imp, &created, false, false, false);
        self.note_bibliographies(reports, out);
    }

    /// After the entries are written: the planned people and venues, and the
    /// project update.
    fn after_written(&mut self, imp: &Importer<'_>, out: &mut [Added]) {
        if let Some(l) = &imp.linker {
            let l = l.clone();
            self.write_planned(&l, out);
        }
        self.note_written(out);
    }

    /// Each new reference's bibliography in its report, and the files
    /// written in the project.
    fn note_bibliographies(&mut self, reports: Vec<BibReport>, out: &mut [Added]) {
        let written: Vec<Utf8PathBuf> = reports.iter().filter_map(|r| r.path.clone().map(Utf8PathBuf::from)).collect();
        for r in reports {
            let Some(a) = out.iter_mut().find(|a| a.id.as_deref() == Some(r.id.as_str())) else { continue };
            match (&r.error, &r.path) {
                (Some(e), _) => {
                    a.bibliography = Some(format!("not fetched: {e}"));
                    a.todo.push(format!("no bibliography ({e}); retry with `helia ref bibliography {}`", r.id));
                }
                (None, Some(_)) => a.bibliography = Some(format!("{} works", r.items)),
                (None, None) => {
                    a.bibliography = Some("none found".into());
                    if !r.failed.is_empty() {
                        a.todo
                            .push(format!("bibliography sources failed; retry with `helia ref bibliography {}`", r.id));
                    }
                }
            }
        }
        if !written.is_empty() {
            self.apply_changes(&written);
        }
    }

    /// `helia ref import FILE.bib`: every item becomes a `reference` entry
    /// named by its key.
    pub fn ref_import(&mut self, path: &Utf8Path, opts: &AddOpts) -> Result<Vec<Added>, Diagnostic> {
        let text = std::fs::read_to_string(path).map_err(|e| Diagnostic::error(codes::E_IO, format!("{path}: {e}")))?;
        let existing = self.ref_existing();
        let cfg = self.config.clone();
        let mut imp = Importer::new(&cfg, existing);
        self.prepare_importer(&mut imp);
        let mut out = imp
            .import_bib(&text, opts)
            .map_err(|e| Diagnostic::error(helia_external::codes::E_REF, format!("{path}: {e}")))?;
        self.after_import(&imp, &mut out);
        Ok(out)
    }

    fn note_written(&mut self, out: &[Added]) {
        let mut paths: Vec<Utf8PathBuf> = out.iter().filter_map(|a| a.path.as_ref().map(Utf8PathBuf::from)).collect();
        if let Some(assets) = self.config.asset_roots().into_iter().next() {
            paths.extend(out.iter().filter_map(|a| a.pdf.as_ref().map(|p| assets.join(p))));
        }
        if !paths.is_empty() {
            self.apply_changes(&paths);
        }
    }
}

impl Project {
    /// Output path of an entry's content document.
    fn content_doc_rel(&self, id: &helia_core::EntryId) -> String {
        let safe = id.as_str().replace('/', "_");
        if self.config.build.pretty_urls { format!("{safe}/content.json") } else { format!("{safe}.content.json") }
    }

    /// `<id>.content.json` for every written entry (`[external]
    /// publish-content`): the transcluded content, title and kind, with
    /// extern islands replaced by their cached results, so other helia
    /// projects can transclude the entry (`external-site(format: "helia")`).
    pub(crate) fn content_docs(
        &self,
        w: &mut crate::output::Writer,
        ids: &[&helia_core::EntryId],
        files: &mut Vec<(String, std::sync::Arc<[u8]>)>,
    ) {
        if !self.config.external.publish_content {
            return;
        }
        let mut todo = Vec::new();
        // What a content document may name: the entries this output writes.
        let written: std::collections::HashSet<&helia_core::EntryId> = ids.iter().copied().collect();
        let vis_key = crate::deps::h(ids);
        for id in ids {
            let Some(slot) = self.slots.get(*id) else { continue };
            if slot.is_base() {
                continue;
            }
            let (Some(p1), Some(p2)) = (slot.p1(), slot.p2()) else { continue };
            let stamp = crate::deps::h(&(self.config_hash, self.today, vis_key));
            if w.reuse("content-doc", id, &p1, Some(&p2), stamp) {
                continue;
            }
            let rel = self.content_doc_rel(id);
            w.remember("content-doc", id, p1.clone(), Some(p2.clone()), stamp, vec![rel.clone()]);
            let kind = p1.module.kind.as_ref().map(|k| k.to_string()).unwrap_or_else(|| "note".into());
            let key = crate::deps::h(&(
                "content-doc",
                p2.transcluded_hash,
                p1.title_hash,
                &kind,
                self.config.build.pretty_urls,
                vis_key,
            ));
            if w.state.globals.get(&rel) == Some(&key) && w.keep(&rel) {
                continue;
            }
            w.state.globals.insert(rel.clone(), key);
            todo.push(((*id).clone(), p1, p2, kind, rel));
        }
        // Built in parallel.
        use rayon::prelude::*;
        let lookup = |req: &helia_core::ExternRequest| self.runner.cached(req);
        files.par_extend(todo.into_par_iter().map(|(id, p1, p2, kind, rel)| {
            let taxon = p1.module.meta.get("taxon").and_then(|v| match v {
                helia_core::Value::Str(s) => Some(s.to_string()),
                _ => None,
            });
            let url = self.config.entry_href(id.as_str()).trim_start_matches('/').to_string();
            let bytes = helia_external::publish::content_doc(
                id.as_str(),
                p1.title.clone(),
                &kind,
                taxon,
                &url,
                &scrub_unwritten(&p2.transcluded, &|e| {
                    written.contains(e) || self.slots.get(e).is_none_or(|s| s.is_base() || s.is_bib())
                }),
                &lookup,
            );
            (rel, std::sync::Arc::from(bytes))
        }));
    }
}

// ------------------------------------------------------------ wrapped pages

impl Project {
    /// Virtual entries of wrapped external pages (`source.page(..)`, or
    /// sources declared with `wrap: true`), added by `rebuild_slots`. An ID
    /// taken by a real entry is `E-ID-COLLISION` and the page is not
    /// wrapped.
    pub(crate) fn add_wrapped_slots(
        &self,
        slots: &mut std::collections::BTreeMap<EntryId, crate::project::Slot>,
        old: &mut std::collections::BTreeMap<EntryId, crate::project::Slot>,
        diags: &mut Vec<crate::types::EntryDiagnostic>,
    ) {
        use crate::project::{Origin, Slot};
        use parking_lot::Mutex;
        for (id, (src, hash)) in &self.wrapped {
            if slots.contains_key(id) {
                diags.push(crate::types::EntryDiagnostic {
                    entry: Some(id.clone()),
                    path: slots.get(id).and_then(|s| s.rel_path().map(str::to_string)),
                    diagnostic: Diagnostic::error(
                        codes::E_ID_COLLISION,
                        format!("the wrapped external page `{id}` collides with an existing entry ID"),
                    )
                    .with_note("the page is linked externally instead; rename the entry to wrap it"),
                });
                continue;
            }
            let slot = match old.remove(id) {
                Some(s) if s.origin == Origin::Wrapped && s.source_hash == *hash => s,
                prev => {
                    let (p1, p2, render) =
                        prev.map(|s| (s.p1.into_inner(), s.p2.into_inner(), s.render.into_inner())).unwrap_or_default();
                    Slot {
                        id: id.clone(),
                        origin: Origin::Wrapped,
                        prescan: crate::prescan::prescan(src),
                        source: src.clone(),
                        source_hash: *hash,
                        bibliography: None,
                        mtime: None,
                        p1: Mutex::new(p1),
                        p2: Mutex::new(p2),
                        render: Mutex::new(render),
                    }
                }
            };
            slots.insert(id.clone(), slot);
        }
    }

    /// After a first pass: collect the pages entries asked to wrap, keep
    /// those with a snapshot, and make them virtual entries (generated
    /// source, see `helia_external::wrap`). Tells the resolver the wrapped
    /// set, so links to wrapped pages become entry links. Returns whether
    /// anything changed (the caller runs the first pass again).
    pub(crate) fn sync_wrapped(&mut self) -> bool {
        use crate::deps::{Dep, ReqKey};
        use helia_external::wrap;
        let mut want: std::collections::BTreeMap<EntryId, Request> = std::collections::BTreeMap::new();
        for s in self.slots.values() {
            if s.origin == crate::project::Origin::Wrapped {
                continue;
            }
            let Some(p) = s.p1() else { continue };
            for (dep, _) in &p.deps {
                if let Dep::DataExtern(ReqKey(req)) = dep
                    && helia_external::is_external(req)
                    && let Ok(r) = Request::from_extern(req)
                    && wrap::wants_wrap(&r)
                {
                    want.entry(EntryId::new(wrap::virtual_id(&r.source.name, &r.page))).or_insert(r);
                }
            }
        }
        let mut next = std::collections::BTreeMap::new();
        for (id, r) in want {
            // Pages without a snapshot are not written: `page(..)` reports
            // E-EXTERNAL-MISSING at the call, links stay external.
            let Some((rec, title)) = self.external.snapshot_title(&r) else { continue };
            let src = wrap::virtual_source(&r, &title, &rec);
            let hash = helia_core::Hash::of(src.as_bytes());
            next.insert(id, (std::sync::Arc::<str>::from(src), hash));
        }
        let ids = next.keys().map(|k| k.to_string()).collect();
        let resolver_changed = self.external.set_wrapped(ids);
        if next == self.wrapped {
            if resolver_changed {
                self.revision += 1;
            }
            return resolver_changed;
        }
        self.wrapped = next;
        self.rebuild_slots();
        true
    }

    /// IDs of the virtual entries of wrapped external pages.
    pub fn wrapped_pages(&self) -> Vec<EntryId> {
        self.wrapped.keys().cloned().collect()
    }
}

/// What `helia ref bibliography` did for one reference.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct BibReport {
    pub id: String,
    /// Items written (or found, under --dry-run).
    pub items: usize,
    /// Works each source listed (before merging).
    pub counts: Vec<(String, usize)>,
    /// The number of references the publisher reports, when it does.
    pub expected: Option<usize>,
    /// Sources that could not be read.
    pub failed: Vec<(String, String)>,
    /// Some source failed, or the file was validated against the paper, so the existing
    /// bibliography was kept.
    pub kept: bool,
    /// It already had one (and --refresh was not given).
    pub skipped: bool,
    /// The bibliography file written.
    pub path: Option<String>,
    pub error: Option<String>,
}

/// A new reference's bibliography, fetched before it was written
/// ([`helia_external::refs::Importer::fetch`]), written beside its entry
/// (`refs/<id>/<id>.bib`) as [`Project::ref_bibliography_with`] writes one
/// for an entry that has none.
fn new_bibliography(
    id: String,
    path: Option<String>,
    got: Result<helia_external::refs::bibliography::Fetched, String>,
) -> BibReport {
    let mut r = BibReport { id, ..Default::default() };
    match got {
        Err(e) => r.error = Some(e),
        Ok(fetched) => {
            r.items = fetched.items.len();
            r.counts = fetched.counts;
            r.expected = fetched.expected;
            r.failed = fetched.failed;
            if !fetched.items.is_empty() {
                match path {
                    None => r.error = Some("the entry has no file".into()),
                    Some(p) => {
                        let bib = Utf8PathBuf::from(p).with_extension("bib");
                        let text = helia_external::refs::bibliography::to_bib(&fetched.items);
                        match std::fs::write(&bib, text) {
                            Ok(()) => r.path = Some(bib.to_string()),
                            Err(e) => r.error = Some(format!("{bib}: {e}")),
                        }
                    }
                }
            }
        }
    }
    r
}

/// The first two columns of a query's rows, as text.
/// Note `msg` as left to do on the report of the reference `id`.
fn mark(out: &mut [Added], id: &str, msg: String) {
    if let Some(a) = out.iter_mut().find(|a| a.id.as_deref() == Some(id)) {
        a.todo.push(msg);
    }
}

/// A skeleton's empty placeholder fields (`position: ""`) removed.
fn drop_empty_fields(text: &str) -> String {
    let re = regex_lite::Regex::new(r#",\s*[a-z][a-z0-9-]*:\s*""|[a-z][a-z0-9-]*:\s*"",\s*"#).unwrap();
    re.replace_all(text, "").into_owned()
}

fn pairs(p: &mut Project, prog: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(rows) = p.query(prog) {
        for r in &rows.rows {
            let text = |t: &Term| match t {
                Term::Content(c) => Some(c.plain_text()),
                t => t.as_text().map(str::to_string),
            };
            if let (Some(a), Some(b)) = (r.first().and_then(text), r.get(1).and_then(text)) {
                out.push((a, b));
            }
        }
    }
    out
}

/// `content` without the IDs of entries an output does not write (`keep`
/// false): links to them keep only their text, citations of them are
/// dropped, and transclusions of them removed, as the HTML pages render them.
pub(crate) fn scrub_unwritten(
    content: &helia_core::Content,
    keep: &dyn Fn(&helia_core::EntryId) -> bool,
) -> helia_core::Content {
    use helia_core::content::Walk;
    use helia_core::{Block, Inline};
    let mut c = content.clone();
    c.walk_blocks(&mut |b| {
        if let Block::Transclude { id, .. } = b
            && !keep(id)
        {
            *b = Block::Paragraph(vec![]);
        }
    });
    c.walk_inlines(&mut |i| match i {
        Inline::EntryLink { id, body, .. } if !keep(id) => {
            *i = Inline::Span {
                role: helia_core::Symbol::new(""),
                attrs: Default::default(),
                body: body.take().unwrap_or_default(),
            };
        }
        Inline::Cite { key, .. } if !keep(key) => *i = Inline::Text(std::sync::Arc::from("")),
        _ => {}
    });
    c
}
