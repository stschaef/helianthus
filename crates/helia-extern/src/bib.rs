//! Bibliographies through hayagriva: loading BibTeX/BibLaTeX and hayagriva
//! YAML sources, formatting citations and reference lists with a CSL style
//! from hayagriva's bundled archive, and producing the `reference` virtual
//! entries.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use camino::Utf8PathBuf;
use hayagriva::archive::ArchivedStyle;
use hayagriva::citationberg::{FontStyle, FontWeight, IndependentStyle, Locale, Style};
use hayagriva::{
    BibliographyDriver, BibliographyRequest, CitationItem, CitationRequest, ElemChild, ElemChildren, Entry, Library,
};
use helia_core::{
    Content, Date, Diagnostic, EntryId, Fact, FormattedCitations, Inline, Module, Symbol, Term, Value, codes,
};

/// A loaded bibliography (the union of every configured source).
pub struct Bibliography {
    library: Library,
    styles: Mutex<HashMap<String, Arc<IndependentStyle>>>,
}

impl std::fmt::Debug for Bibliography {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bibliography").field("entries", &self.library.len()).finish()
    }
}

fn locales() -> &'static [Locale] {
    static L: OnceLock<Vec<Locale>> = OnceLock::new();
    L.get_or_init(hayagriva::archive::locales)
}

/// Names of every bundled CSL style (for `helia` help and config validation).
pub fn style_names() -> Vec<&'static str> {
    ArchivedStyle::all().iter().flat_map(|s| s.names().iter().copied()).collect()
}

impl Bibliography {
    /// Load `.bib` (BibTeX/BibLaTeX) and `.yml`/`.yaml` (hayagriva) files.
    /// Every problem is reported (`E-IO` for unreadable files, `E-CITE` for
    /// parse errors and keys defined twice).
    pub fn load(paths: &[Utf8PathBuf]) -> Result<Self, Vec<Diagnostic>> {
        let mut diags = Vec::new();
        let mut library = Library::new();
        let mut origin: BTreeMap<String, Utf8PathBuf> = BTreeMap::new();
        for p in paths {
            let text = match std::fs::read_to_string(p) {
                Ok(t) => t,
                Err(e) => {
                    diags.push(Diagnostic::error(codes::E_IO, format!("{p}: {e}")));
                    continue;
                }
            };
            let parsed = match p.extension().map(str::to_ascii_lowercase).as_deref() {
                Some("bib" | "bibtex" | "biblatex") => hayagriva::io::from_biblatex_str(&text)
                    .map_err(|errs| errs.iter().map(|e| format!("{p}: {e:?}")).collect::<Vec<_>>()),
                Some("yml" | "yaml") => hayagriva::io::from_yaml_str(&text).map_err(|e| vec![format!("{p}: {e}")]),
                _ => Err(vec![format!("{p}: unknown bibliography format (expected .bib or .yml)")]),
            };
            match parsed {
                Ok(lib) => {
                    for entry in lib.iter() {
                        if let Some(prev) = origin.get(entry.key()) {
                            diags.push(Diagnostic::error(
                                codes::E_CITE,
                                format!("bibliography key {:?} defined in both {prev} and {p}", entry.key()),
                            ));
                            continue;
                        }
                        origin.insert(entry.key().to_string(), p.clone());
                        library.push(entry);
                    }
                }
                Err(msgs) => diags.extend(msgs.into_iter().map(|m| Diagnostic::error(codes::E_CITE, m))),
            }
        }
        if diags.is_empty() { Ok(Self::from_library(library)) } else { Err(diags) }
    }

    /// Parse BibTeX text directly (tests, stdin).
    pub fn from_bibtex(text: &str) -> Result<Self, Vec<Diagnostic>> {
        hayagriva::io::from_biblatex_str(text)
            .map(Self::from_library)
            .map_err(|errs| errs.iter().map(|e| Diagnostic::error(codes::E_CITE, format!("{e:?}"))).collect())
    }

    /// Parse hayagriva YAML text directly.
    pub fn from_yaml(text: &str) -> Result<Self, Vec<Diagnostic>> {
        hayagriva::io::from_yaml_str(text)
            .map(Self::from_library)
            .map_err(|e| vec![Diagnostic::error(codes::E_CITE, e.to_string())])
    }

    fn from_library(library: Library) -> Self {
        Bibliography { library, styles: Mutex::new(HashMap::new()) }
    }

    /// Every citation key, in source order.
    pub fn keys(&self) -> Vec<EntryId> {
        self.library.keys().map(EntryId::new).collect()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.library.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.library.len()
    }

    pub fn is_empty(&self) -> bool {
        self.library.is_empty()
    }

    /// Resolve a CSL style by hayagriva name (`ieee`, `apa`,
    /// `chicago-author-date`, ...) or CSL id, following dependent styles to
    /// their parent. Unknown styles are `E-CITE`.
    pub fn style(&self, name: &str) -> Result<Arc<IndependentStyle>, Diagnostic> {
        if let Some(s) = self.styles.lock().unwrap().get(name) {
            return Ok(s.clone());
        }
        let s = Arc::new(resolve_style(name)?);
        self.styles.lock().unwrap().insert(name.to_string(), s.clone());
        Ok(s)
    }

    /// Format citations (one per key, in the given first-citation order) and
    /// the reference list for `keys` in `style`. Unknown keys are `E-CITE`.
    pub fn format(&self, keys: &[EntryId], style: &str) -> Result<FormattedCitations, Diagnostic> {
        let unknown: Vec<_> = keys.iter().filter(|k| self.library.get(k.as_str()).is_none()).collect();
        if !unknown.is_empty() {
            let list: Vec<_> = unknown.iter().map(|k| k.as_str()).collect();
            return Err(Diagnostic::error(codes::E_CITE, format!("unknown citation key(s): {}", list.join(", "))));
        }
        let style = self.style(style)?;
        let mut seen = Vec::new();
        for k in keys {
            if !seen.contains(k) {
                seen.push(k.clone());
            }
        }
        let entries: Vec<&Entry> = seen.iter().map(|k| self.library.get(k.as_str()).unwrap()).collect();
        let mut driver: BibliographyDriver<'_, Entry> = BibliographyDriver::new();
        for e in &entries {
            driver.citation(CitationRequest::from_items(vec![CitationItem::with_entry(*e)], &style, locales()));
        }
        let rendered = driver.finish(BibliographyRequest::new(&style, None, locales()));
        let mut labels = BTreeMap::new();
        for (k, c) in seen.iter().zip(rendered.citations.iter()) {
            labels.insert(k.clone(), plain(&c.citation));
        }
        let references = match rendered.bibliography {
            Some(b) => b
                .items
                .iter()
                .map(|item| {
                    let mut inl = Vec::new();
                    if let Some(first) = &item.first_field {
                        child_inlines(first, &mut inl);
                        inl.push(Inline::text(" "));
                    }
                    children_inlines(&item.content, &mut inl);
                    (EntryId::new(&item.key), Content::Inline(merge_text(inl)))
                })
                .collect(),
            // Note styles without a bibliography: list the citation texts.
            None => {
                seen.iter().map(|k| (k.clone(), Content::text(labels.get(k).cloned().unwrap_or_default()))).collect()
            }
        };
        Ok(FormattedCitations { labels, references })
    }

    /// The `reference` virtual entries: one [`Module`] per bibliography item
    /// with metadata, facts (`entry`, `kind`, `title`, `author`, `date`,
    /// `visibility`, `meta`), and the formatted reference as body, page and
    /// transcluded content.
    pub fn reference_modules(&self, style: &str) -> Vec<Module> {
        let keys = self.keys();
        let formatted = self.format(&keys, style).ok();
        let refs: BTreeMap<EntryId, Content> =
            formatted.map(|f| f.references.into_iter().collect()).unwrap_or_default();
        self.library
            .iter()
            .map(|e| {
                let id = EntryId::new(e.key());
                let body_inl = refs.get(&id).cloned().unwrap_or_else(|| Content::text(e.key()));
                reference_module(e, id, body_inl)
            })
            .collect()
    }
}

fn resolve_style(name: &str) -> Result<IndependentStyle, Diagnostic> {
    let archived = ArchivedStyle::by_name(name)
        .or_else(|| ArchivedStyle::by_id(name))
        .ok_or_else(|| Diagnostic::error(codes::E_CITE, format!("unknown citation style {name:?}")))?;
    match archived.get() {
        Style::Independent(s) => Ok(s),
        Style::Dependent(d) => match ArchivedStyle::by_id(&d.parent_link.href).map(|a| a.get()) {
            Some(Style::Independent(s)) => Ok(s),
            _ => Err(Diagnostic::error(
                codes::E_CITE,
                format!("citation style {name:?} depends on unavailable style {}", d.parent_link.href),
            )),
        },
    }
}

fn plain(c: &ElemChildren) -> String {
    let mut inl = Vec::new();
    children_inlines(c, &mut inl);
    let mut s = String::new();
    helia_core::content::inlines_text(&inl, &mut s);
    s
}

fn children_inlines(c: &ElemChildren, out: &mut Vec<Inline>) {
    for ch in &c.0 {
        child_inlines(ch, out);
    }
}

fn formatted(text: &str, f: &hayagriva::Formatting) -> Inline {
    let mut i = Inline::text(text);
    if f.font_weight == FontWeight::Bold {
        i = Inline::Strong(vec![i]);
    }
    if f.font_style == FontStyle::Italic {
        i = Inline::Emph(vec![i]);
    }
    i
}

fn child_inlines(c: &ElemChild, out: &mut Vec<Inline>) {
    match c {
        ElemChild::Text(t) => out.push(formatted(&t.text, &t.formatting)),
        ElemChild::Elem(e) => children_inlines(&e.children, out),
        ElemChild::Markup(m) => out.push(Inline::text(m)),
        ElemChild::Link { text, url } => {
            out.push(Inline::Link { url: url.clone(), body: vec![formatted(&text.text, &text.formatting)] })
        }
        ElemChild::Transparent { .. } => {}
    }
}

/// Merge adjacent plain text runs (and adjacent emph/strong runs).
fn merge_text(v: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(v.len());
    for i in v {
        match (out.last_mut(), i) {
            (Some(Inline::Text(a)), Inline::Text(b)) => *a = format!("{a}{b}").into(),
            (Some(Inline::Emph(a)), Inline::Emph(b)) => {
                a.extend(b);
                *a = merge_text(std::mem::take(a));
            }
            (Some(Inline::Strong(a)), Inline::Strong(b)) => {
                a.extend(b);
                *a = merge_text(std::mem::take(a));
            }
            (_, i) => out.push(i),
        }
    }
    out
}

fn person_name(p: &hayagriva::types::Person) -> String {
    p.given_first(false)
}

fn reference_module(e: &Entry, id: EntryId, body: Content) -> Module {
    let mut meta: BTreeMap<Symbol, Value> = BTreeMap::new();
    let mut facts = vec![
        Fact::new("entry", [Term::Entry(id.clone())]),
        Fact::new("kind", [Term::Entry(id.clone()), Term::str("reference")]),
        Fact::new("visibility", [Term::Entry(id.clone()), Term::str("public")]),
    ];
    let scalar = |meta: &mut BTreeMap<Symbol, Value>, facts: &mut Vec<Fact>, k: &str, v: String| {
        facts.push(Fact::new("meta", [Term::Entry(id.clone()), Term::str(k), Term::str(&v)]));
        meta.insert(Symbol::new(k), Value::str(v));
    };
    let cf = crate::cite::fields_from_entry(e);
    scalar(&mut meta, &mut facts, "key", e.key().to_string());
    scalar(&mut meta, &mut facts, "entry-type", cf.entry_type.clone());
    if let Some(t) = e.title() {
        let title = Content::text(t.to_string());
        facts.push(Fact::new("title", [Term::Entry(id.clone()), Term::Content(Arc::new(title.clone()))]));
        meta.insert(Symbol::new("title"), Value::content(title));
    }
    if let Some(authors) = e.authors() {
        let names: Vec<String> = authors.iter().map(person_name).collect();
        for n in &names {
            facts.push(Fact::new("author", [Term::Entry(id.clone()), Term::str(n)]));
        }
        meta.insert(Symbol::new("author"), Value::array(names.into_iter().map(Value::str)));
    }
    if !cf.editor.is_empty() {
        meta.insert(Symbol::new("editor"), Value::array(cf.editor.iter().map(|n| Value::str(n.as_str()))));
    }
    if let Some(d) = e.date_any() {
        if let Some(date) = Date::new(d.year, d.month.map(|m| m + 1).unwrap_or(1), d.day.map(|x| x + 1).unwrap_or(1)) {
            facts.push(Fact::new("date", [Term::Entry(id.clone()), Term::Date(date)]));
            meta.insert(Symbol::new("date"), Value::Date(date));
        }
        meta.insert(Symbol::new("year"), Value::Int(d.year as i64));
        facts.push(Fact::new("meta", [Term::Entry(id.clone()), Term::str("year"), Term::Int(d.year as i64)]));
        if let Some(m) = d.month {
            meta.insert(Symbol::new("month"), Value::Int(m as i64 + 1));
            facts.push(Fact::new("meta", [Term::Entry(id.clone()), Term::str("month"), Term::Int(m as i64 + 1)]));
        }
    }
    for (k, v) in [
        ("url", &cf.url),
        ("doi", &cf.doi),
        ("container", &cf.container),
        ("publisher", &cf.publisher),
        ("volume", &cf.volume),
        ("number", &cf.number),
        ("pages", &cf.pages),
        ("eprint", &cf.eprint),
    ] {
        if let Some(v) = v {
            scalar(&mut meta, &mut facts, k, v.clone());
        }
    }
    // The item as BibTeX (regenerated from the parsed fields, keyed by the
    // citation key), shown on the reference page and copied by the library.
    scalar(&mut meta, &mut facts, "bibtex", cf.to_bibtex(e.key()));
    facts.sort();
    facts.dedup();
    let body = Content::Block(body.into_blocks());
    Module {
        id,
        kind: Some(Symbol::new("reference")),
        meta,
        facts,
        body: body.clone(),
        page: Some(body.clone()),
        transcluded: Some(body),
        ..Default::default()
    }
}
