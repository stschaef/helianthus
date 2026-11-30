//! `helia.toml` (a project with only the pre-rename `forest.toml` is still
//! read: see [`crate::naming::config_path`]).

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::diag::{Diagnostic, codes};

/// The whole configuration file. Every section has defaults, so an empty
/// file is valid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    /// `[project]`; `[forest]` is its pre-rename name (still accepted).
    #[serde(alias = "forest")]
    pub project: ProjectSection,
    /// `[visibilities.<name>]`: visibility levels beyond the built-in
    /// `public`, `draft` and `private`, and what each sits above.
    pub visibilities: BTreeMap<String, VisibilityLevel>,
    pub profiles: BTreeMap<String, Profile>,
    pub build: BuildSection,
    pub pdf: PdfSection,
    pub theme: ThemeSection,
    pub externs: ExternsSection,
    pub captures: CapturesSection,
    pub highlight: HighlightSection,
    pub serve: ServeSection,
    /// External sources (`@base/external`, `helia external refresh`).
    pub external: ExternalSection,
    /// Reference import (`helia ref add`, `helia ref import`).
    pub references: ReferencesSection,
    /// Site search (`search/` index, palette on every page).
    pub search: SearchSection,
    /// Markdown and LaTeX export (`helia export`).
    pub export: ExportSection,
    /// Custom link types (`link("doi:..")`): the entries whose exported
    /// `helia.link-type` values apply project-wide.
    pub links: LinksSection,
    /// Math rendering (`[math] html`).
    pub math: MathSection,
    /// Generated tag pages (`[tags] pages`).
    pub tags: TagsSection,
    /// Directory containing `helia.toml`. Not read from the file.
    #[serde(skip)]
    pub root: Utf8PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ProjectSection {
    pub entries: Vec<Utf8PathBuf>,
    pub assets: Vec<Utf8PathBuf>,
    /// `static`: directories whose files are copied verbatim into every
    /// profile's output, at the same relative path (a prebuilt page with its
    /// own scripts and stylesheets, e.g. an old slide deck). Trusted like
    /// `[theme] css`: nothing is sanitized or rewritten.
    #[serde(rename = "static")]
    pub static_dirs: Vec<Utf8PathBuf>,
    pub store: Utf8PathBuf,
    pub base_url: Option<String>,
    pub id_prefix: String,
    pub default_visibility: String,
    pub bibliography: Vec<Utf8PathBuf>,
    pub citation_style: String,
    pub author: Option<String>,
    /// Entry served at the site root (`index.html`) and linked from the top
    /// bar of every page.
    pub home: Option<String>,
    /// Entries with any of these tags are `unlisted`: built and reachable by
    /// link, but left out of listings (queries, related, backlinks, index
    /// pages) unless a listing asks for them (base/rules.dl).
    pub unlisted_tags: Vec<String>,
    /// Override location of the base library (default: the one shipped with
    /// the tool; a project-local `base/` directory takes precedence).
    pub base: Option<Utf8PathBuf>,
}

impl Default for ProjectSection {
    fn default() -> Self {
        Self {
            entries: vec!["entries".into()],
            assets: vec!["assets".into()],
            static_dirs: vec![],
            store: ".store".into(),
            base_url: None,
            id_prefix: "helia".into(),
            default_visibility: "private".into(),
            bibliography: vec![],
            citation_style: "ieee".into(),
            author: None,
            home: None,
            unlisted_tags: vec![],
            base: None,
        }
    }
}

/// The built-in visibility levels, lowest first: `public < draft < private`.
pub const BUILTIN_VISIBILITIES: &[&str] = &["public", "draft", "private"];

/// `[visibilities.<name>]`: a visibility level of the project's own. The
/// levels form a partial order: a level is above every level it names in
/// `above` (and whatever those are above), and `private` is above them all.
/// A profile with `visibility = "<name>"` writes the entries of that level
/// and of every level below it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct VisibilityLevel {
    /// The levels directly below this one (built-in or declared).
    pub above: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Profile {
    /// The level this profile is built for: it writes the entries of that
    /// level and of every level below it (`[visibilities]`).
    pub visibility: Option<String>,
    /// The visibilities written. In `helia.toml`, an exact list (no level is
    /// added to it); after [`Config::parse`], the resolved set: this list
    /// and the levels at or below `visibility`, or every level when the
    /// profile gives neither.
    pub visibilities: Vec<String>,
    pub output: Utf8PathBuf,
    pub allow_html: bool,
    /// Render links to unwritten entries as plain text (default true).
    pub unlink_hidden: bool,
    /// Assets this profile never publishes, as globs over asset names
    /// (`pdfs/**`, `private/*.pdf`): they are not copied to its output, and
    /// `helia.withheld(asset)` is true for them so layouts drop their links.
    /// For material that may be kept locally but not redistributed.
    pub withhold_assets: Vec<String>,
    /// Exceptions to `withhold_assets`, as globs over asset names: an asset
    /// matching one is published even when a withhold glob matches it. With
    /// `withhold-assets = ["**/*.pdf"]` this is an allowlist of the PDFs
    /// that may be published (your own papers and talks), so a PDF saved
    /// anywhere else is never published by accident.
    pub publish_assets: Vec<String>,
    /// Whether this profile's pages open with the top bar; `[theme] topbar`
    /// when not given.
    pub topbar: Option<bool>,
    /// Write the fact files, `<id>.json` beside each page and `facts.json`:
    /// the build's facts, for tools. No page loads them, so a site built for
    /// readers can leave them out (default true).
    pub fact_files: bool,
}

impl Profile {
    /// Whether this profile withholds the asset named `name`.
    pub fn withholds(&self, name: &str) -> bool {
        let name = name.trim_start_matches('/');
        let any = |ps: &[String]| ps.iter().any(|p| glob_match(p.trim_start_matches('/'), name));
        any(&self.withhold_assets) && !any(&self.publish_assets)
    }
}

/// Match `name` against a glob: `**` any run of characters (slashes too),
/// `*` any run within one path segment, `?` one character other than `/`.
pub fn glob_match(pat: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match p {
            [] => n.is_empty(),
            // `**/` : zero or more whole segments; a trailing `**`: anything
            [b'*', b'*', b'/', rest @ ..] => (0..=n.len()).any(|i| (i == 0 || n[i - 1] == b'/') && go(rest, &n[i..])),
            [b'*', b'*', rest @ ..] => (0..=n.len()).any(|i| go(rest, &n[i..])),
            [b'*', rest @ ..] => {
                let mut i = 0;
                loop {
                    if go(rest, &n[i..]) {
                        return true;
                    }
                    if i == n.len() || n[i] == b'/' {
                        return false;
                    }
                    i += 1;
                }
            }
            [b'?', rest @ ..] => !n.is_empty() && n[0] != b'/' && go(rest, &n[1..]),
            [c, rest @ ..] => !n.is_empty() && n[0] == *c && go(rest, &n[1..]),
        }
    }
    go(pat.as_bytes(), name.as_bytes())
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            visibility: None,
            visibilities: BUILTIN_VISIBILITIES.iter().map(|v| v.to_string()).collect(),
            output: "output".into(),
            allow_html: true,
            unlink_hidden: true,
            withhold_assets: vec![],
            publish_assets: vec![],
            topbar: None,
            fact_files: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct BuildSection {
    pub pretty_urls: bool,
    /// Write the feeds (Atom `feed.xml`, JSON Feed `feed.json`) of the
    /// newest dated entries. `rss` is accepted as an older name.
    #[serde(alias = "rss")]
    pub feed: bool,
    /// Kinds left out of the feeds (and anything extending them), e.g. a
    /// reference manager's `reference`, `person` and `venue` entries.
    pub feed_exclude_kinds: Vec<String>,
    /// The feed has one item per weekly reflection (`@base/weekly`): the
    /// reflection, then the notes it covers. Notes after the newest
    /// reflection wait for the next one.
    pub feed_digest: bool,
    /// Profile used when none is given (default: `private` if defined, else
    /// the built-in default profile).
    pub default_profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct PdfSection {
    /// Entry whose exported `preamble` is prepended to every export.
    pub preamble: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct ThemeSection {
    pub css: Vec<Utf8PathBuf>,
    /// Scripts loaded on every page after the base runtime (`<script src
    /// defer>`, in order; `.mjs` loads as a module), copied into the output
    /// at the same relative path. Trusted like `css`.
    pub js: Vec<Utf8PathBuf>,
    /// Scripts run in `<head>` before the page is drawn (`<script src>`,
    /// blocking, ahead of the stylesheets). Keep them tiny: for settings that
    /// must apply before the first paint (a saved colour scheme or reading
    /// preference set as an attribute on `<html>`), so the page never redraws
    /// on load. Copied like `js`.
    pub head_js: Vec<Utf8PathBuf>,
    /// Text of the top bar's home link (default "⌂ Home"), e.g. the site's or
    /// the author's name.
    pub site_name: Option<String>,
    /// Links after the home link in the top bar, in order: entry IDs (shown
    /// by title, omitted where the profile does not write the entry) or
    /// `{ label, url }` for anything else.
    pub nav: Vec<NavItem>,
    /// Whether pages open with the top bar (home link, `nav`, search button);
    /// default true. A profile's `topbar` overrides it, so a personal build
    /// can go without the bar the published site has.
    pub topbar: Option<bool>,
}

/// One `[theme] nav` item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NavItem {
    /// An entry, shown by its title.
    Entry(String),
    /// A fixed label and URL.
    Link { label: String, url: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ExternsSection {
    pub allow_network: bool,
    pub concurrency: usize,
}

impl Default for ExternsSection {
    fn default() -> Self {
        Self { allow_network: false, concurrency: 4 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct CapturesSection {
    /// Source (as written in `helia.capture`) -> URL template with
    /// `{commit}`, `{path}`, `{start}`, `{end}`.
    pub forge_url: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct HighlightSection {
    pub tree_sitter: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ServeSection {
    pub port: u16,
    pub edit_command: Option<String>,
}

impl Default for ServeSection {
    fn default() -> Self {
        Self { port: 1313, edit_command: None }
    }
}

/// `[external]`: fetching and snapshotting pages of external sources.
/// Builds never fetch; `helia external refresh` (or `helia build --fetch` with
/// `[externs] allow-network = true`) does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ExternalSection {
    /// `User-Agent` sent with every request (default names helia and its
    /// version; put a contact address here).
    pub user_agent: Option<String>,
    /// Minimum delay between two requests to the same host, in milliseconds.
    pub rate_limit_ms: u64,
    /// Per-request timeout in seconds.
    pub timeout_secs: u64,
    /// Refresh snapshots older than this many days when a source declares no
    /// `refresh` policy.
    pub refresh_days: u32,
    /// Honour `robots.txt` `Disallow` rules for the user agent.
    pub respect_robots: bool,
    /// Keep images of fetched pages as remote `<img>` links (hotlinking).
    /// Off: images become links to the remote file.
    pub allow_hotlink_images: bool,
    /// Publish `<id>.content.json` (the entry's transcluded content) next to
    /// every page, so other Helianthus projects can transclude it.
    pub publish_content: bool,
    /// Largest document fetched, in bytes.
    pub max_bytes: u64,
}

impl Default for ExternalSection {
    fn default() -> Self {
        Self {
            user_agent: None,
            rate_limit_ms: 1000,
            timeout_secs: 30,
            refresh_days: 30,
            respect_robots: true,
            allow_hotlink_images: false,
            publish_content: true,
            max_bytes: 20 << 20,
        }
    }
}

/// `[references]`: `helia ref add` / `helia ref import`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ReferencesSection {
    /// Directory (under the first entries root) for new reference entries.
    pub dir: Utf8PathBuf,
    /// Citation key scheme: placeholders `{author}` (first author's family
    /// name, lowercased ASCII), `{year}`, `{firstword}` (first title word
    /// that is not a stop word), `{title}` (first three such words).
    pub key_scheme: String,
    /// Directory (under the first assets root) for fetched PDFs.
    pub pdf_dir: Utf8PathBuf,
    /// Fetch open-access PDFs (arXiv, `citation_pdf_url`, Unpaywall).
    pub fetch_pdf: bool,
    /// Email for the Unpaywall API; Unpaywall is only asked when set.
    pub unpaywall_email: Option<String>,
    /// Link authors to entries of `person-kind`: matched by ORCID, then by
    /// name (title, `cite-as`, `aliases`), then by first and last name.
    pub link_people: bool,
    /// Create an entry (from the kind's default skeleton) for an author
    /// no person entry matches.
    pub create_people: bool,
    /// The kind of person entries.
    pub person_kind: String,
    /// A JSON object mapping names sources write to the names the project
    /// uses (`{"Matt Might": "Matthew Might"}`), relative to the project root.
    pub person_aliases: Option<Utf8PathBuf>,
    /// Set `venue` to an entry of `venue-kind`: matched by the container,
    /// the conference (Crossref's event, a PACMPL issue) or the venue's
    /// title, `name` and `aliases`.
    pub link_venues: bool,
    /// Create a venue entry when none matches but its short name is known
    /// (a conference acronym, a PACMPL issue, a journal's name).
    pub create_venues: bool,
    /// The kind of venue entries.
    pub venue_kind: String,
    /// Fetch a missing abstract (OpenAlex, then Semantic Scholar).
    pub fetch_abstract: bool,
    /// Fetch the bibliography (`helia ref bibliography`) of each new reference.
    pub fetch_bibliography: bool,
    /// Look the work up in pldb (pldb.kirancodes.me: the programming
    /// languages venues, with dblp's names), by DOI, dblp key or exact title;
    /// when found its authors, venue, abstract and awards are preferred, its
    /// page and open-access URL recorded (`pldb`, `pdf-url`), and where it
    /// disagrees with the primary source is reported.
    pub pldb_lookup: bool,
}

impl Default for ReferencesSection {
    fn default() -> Self {
        Self {
            dir: "references".into(),
            key_scheme: "{author}{year}{firstword}".into(),
            pdf_dir: "pdfs".into(),
            fetch_pdf: true,
            unpaywall_email: None,
            link_people: true,
            create_people: true,
            person_kind: "person".into(),
            person_aliases: None,
            link_venues: true,
            create_venues: true,
            venue_kind: "venue".into(),
            fetch_abstract: true,
            fetch_bibliography: true,
            pldb_lookup: true,
        }
    }
}

/// `[tags]`: a page for every tag. With `pages = true`, each tag some entry
/// carries and no entry `<prefix><tag>` describes gets a generated entry of
/// that ID, of the kind `kind` imported from `kind-module`, titled by the
/// tag and given `name: "<tag>"` (the kind lists what carries it). Its
/// visibility is the lowest among the entries carrying the tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct TagsSection {
    pub pages: bool,
    /// The entry exporting the tag kind.
    pub kind_module: String,
    /// The tag kind's name in that entry.
    pub kind: String,
    /// The page ID of tag `t` is `<prefix><t>`.
    pub prefix: String,
}

impl Default for TagsSection {
    fn default() -> Self {
        Self { pages: false, kind_module: "tag-kind".into(), kind: "tag".into(), prefix: "tag-".into() }
    }
}

/// `[search]`: the site search index (`search/` in every profile's output)
/// and the search palette on every page (`helia/search.js`, `helia/search.css`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SearchSection {
    /// Write the index and put the palette on pages (default true).
    pub enabled: bool,
    /// Kinds whose entries are left out of the index.
    pub exclude_kinds: Vec<String>,
    /// Entries carrying any of these tags are left out of the index.
    pub exclude_tags: Vec<String>,
    /// Longest result snippet, in characters.
    pub max_snippet_length: usize,
    /// Ranking weight of a kind's entries, in percent (others 100), e.g.
    /// `{ reference = 50 }` to list notes before references matching as well.
    pub kind_weights: BTreeMap<String, u32>,
}

impl Default for SearchSection {
    fn default() -> Self {
        Self {
            enabled: true,
            exclude_kinds: vec![],
            exclude_tags: vec![],
            max_snippet_length: 160,
            kind_weights: BTreeMap::new(),
        }
    }
}

/// `[links]`: entries whose exported link types (`helia.link-type`) are
/// registered for the whole project, in priority order (the first entry
/// declaring a scheme wins). Default: `["@base/links"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct LinksSection {
    pub types: Vec<String>,
}

impl Default for LinksSection {
    fn default() -> Self {
        Self { types: vec!["@base/links".into()] }
    }
}

/// `[export]`: defaults for `helia export` (command-line options win). Every
/// field is optional; `helia-export` supplies the defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct ExportSection {
    pub markdown: ExportMarkdownSection,
    pub latex: ExportLatexSection,
}

/// `[export.markdown]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct ExportMarkdownSection {
    /// `gfm` (default) or `pandoc`.
    pub flavor: Option<String>,
    /// `typst` (default) or `tex`.
    pub math: Option<String>,
    /// `pandoc` (`[@key]`) or `text` (formatted citations).
    pub citations: Option<String>,
    /// YAML front matter (default true).
    pub front_matter: Option<bool>,
}

/// `[export.latex]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct ExportLatexSection {
    /// File (relative to the project root) inserted after the packages.
    pub preamble: Option<Utf8PathBuf>,
    /// Document class (default `article`).
    pub documentclass: Option<String>,
    /// `natbib` (default), `biblatex` or `bibtex`.
    pub bibliography: Option<String>,
    /// Code blocks: `verbatim` (default), `listings` or `minted`.
    pub code: Option<String>,
}

/// `[math]`: how `$..$` math is rendered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "kebab-case")]
pub struct MathSection {
    /// Math on site pages: `mathml` (default; typst's MathML, falling back
    /// to SVG per formula where MathML cannot express it) or `svg` (always
    /// typst's SVG).
    pub html: MathHtml,
}

/// `[math] html`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MathHtml {
    #[default]
    Mathml,
    Svg,
}

impl Config {
    /// Parse `helia.toml` text; `root` is the project directory.
    pub fn parse(text: &str, root: &Utf8Path) -> Result<Config, Diagnostic> {
        let mut c: Config =
            toml::from_str(text).map_err(|e| Diagnostic::error(codes::E_CONFIG, format!("helia.toml: {e}")))?;
        c.root = root.to_owned();
        c.resolve_visibilities(text)?;
        // `helia.html` is disallowed under the `public` profile
        // unless the config allows it, so a profile named `public` without
        // an explicit `allow-html` defaults to `false` (others: `true`).
        if let Some(p) = c.profiles.get_mut("public") {
            let explicit = toml::from_str::<toml::Table>(text)
                .ok()
                .and_then(|t| t.get("profiles")?.get("public")?.get("allow-html").cloned())
                .is_some();
            if !explicit {
                p.allow_html = false;
            }
        }
        Ok(c)
    }

    /// Every visibility level, lowest first where the order says so: the
    /// built-in `public` and `draft`, the declared levels by name, `private`.
    pub fn visibility_levels(&self) -> Vec<String> {
        let mut v: Vec<String> = vec!["public".into(), "draft".into()];
        v.extend(self.visibilities.keys().filter(|k| !BUILTIN_VISIBILITIES.contains(&k.as_str())).cloned());
        v.push("private".into());
        v
    }

    /// The levels at or below `level` (itself included): what a profile
    /// built for it writes. `private` is above every level; `draft` is above
    /// `public`; a declared level is above what its `above` names.
    pub fn visibilities_below(&self, level: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut todo = vec![level.to_string()];
        while let Some(l) = todo.pop() {
            if !out.insert(l.clone()) {
                continue;
            }
            match l.as_str() {
                "private" => todo.extend(self.visibility_levels()),
                "draft" => todo.push("public".into()),
                _ => todo.extend(self.visibilities.get(&l).into_iter().flat_map(|d| d.above.iter().cloned())),
            }
        }
        out
    }

    /// `a <= b` in the order of the levels.
    pub fn visibility_le(&self, a: &str, b: &str) -> bool {
        self.visibilities_below(b).contains(a)
    }

    /// Check `[visibilities]` and every use of a level, and resolve each
    /// profile's `visibilities` (see [`Profile::visibilities`]). `text` is
    /// the file, to tell a profile's written list from the default.
    fn resolve_visibilities(&mut self, text: &str) -> Result<(), Diagnostic> {
        let err = |m: String| Diagnostic::error(codes::E_CONFIG, format!("helia.toml: {m}"));
        let builtin = |n: &str| BUILTIN_VISIBILITIES.contains(&n);
        let known = |n: &str| builtin(n) || self.visibilities.contains_key(n);
        let levels = || self.visibility_levels().iter().map(|l| format!("`{l}`")).collect::<Vec<_>>().join(", ");
        for (name, decl) in &self.visibilities {
            let ok = !name.is_empty()
                && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !name.starts_with('-');
            if !ok {
                return Err(err(format!("[visibilities.{name}]: a level's name is lowercase letters, digits and `-`")));
            }
            if builtin(name) && !decl.above.is_empty() {
                return Err(err(format!(
                    "[visibilities.{name}]: `{name}` is built in (public < draft < private) and takes no `above`"
                )));
            }
            for a in &decl.above {
                if a == "private" {
                    return Err(err(format!("[visibilities.{name}]: nothing is above `private`")));
                }
                if !known(a) {
                    return Err(err(format!(
                        "[visibilities.{name}]: unknown level `{a}` in `above` (levels: {})",
                        levels()
                    )));
                }
            }
        }
        // No cycles: a level is never strictly below itself.
        for name in self.visibilities.keys() {
            let below_it = self.visibilities[name].above.iter().any(|a| self.visibilities_below(a).contains(name));
            if below_it {
                return Err(err(format!("[visibilities.{name}]: the levels form a cycle through `{name}`")));
            }
        }
        if !known(&self.project.default_visibility) {
            return Err(err(format!(
                "[project] default-visibility: unknown level `{}` (levels: {})",
                self.project.default_visibility,
                levels()
            )));
        }
        let table = toml::from_str::<toml::Table>(text).ok();
        let all = self.visibility_levels();
        let mut resolved = BTreeMap::new();
        for (name, p) in &self.profiles {
            let listed =
                table.as_ref().and_then(|t| t.get("profiles")?.get(name)?.get("visibilities").cloned()).is_some();
            for v in p.visibility.iter().chain(if listed { p.visibilities.iter() } else { [].iter() }) {
                if !known(v) {
                    return Err(err(format!("[profiles.{name}]: unknown visibility `{v}` (levels: {})", levels())));
                }
            }
            let mut set: BTreeSet<String> = BTreeSet::new();
            if listed {
                set.extend(p.visibilities.iter().cloned());
            }
            if let Some(v) = &p.visibility {
                set.extend(self.visibilities_below(v));
            }
            // In the order of the levels, so the list reads lowest first.
            let list: Vec<String> = if listed || p.visibility.is_some() {
                all.iter().filter(|l| set.contains(*l)).cloned().collect()
            } else {
                all.clone()
            };
            resolved.insert(name.clone(), list);
        }
        for (name, list) in resolved {
            if let Some(p) = self.profiles.get_mut(&name) {
                p.visibilities = list;
            }
        }
        Ok(())
    }

    /// Load `<root>/helia.toml`, else the legacy `<root>/forest.toml`
    /// (missing file = defaults).
    pub fn load(root: &Utf8Path) -> Result<Config, Diagnostic> {
        let p = crate::naming::config_path(root);
        match std::fs::read_to_string(&p) {
            Ok(t) => Self::parse(&t, root),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(Config { root: root.to_owned(), ..Default::default() })
            }
            Err(e) => Err(Diagnostic::error(codes::E_IO, format!("{p}: {e}"))),
        }
    }

    /// A profile by name, falling back to the built-in default profile.
    pub fn profile(&self, name: Option<&str>) -> (String, Profile) {
        let name = name
            .map(str::to_string)
            .or_else(|| self.build.default_profile.clone())
            .unwrap_or_else(|| if self.profiles.contains_key("private") { "private".into() } else { "default".into() });
        // The built-in profile writes every level, the declared ones too.
        let p = self
            .profiles
            .get(&name)
            .cloned()
            .unwrap_or_else(|| Profile { visibilities: self.visibility_levels(), ..Default::default() });
        (name, p)
    }

    /// Check that `name` (or, when `None`, `[build] default-profile`) names a
    /// profile [`Config::profile`] may use. An unknown name is `E-CONFIG`
    /// listing the defined profiles: [`Config::profile`] would otherwise fall
    /// back to the built-in profile, which writes every visibility (private
    /// entries included) into `output/`. With no `[profiles.*]` at all, only
    /// the built-in profile's name, `default`, is accepted. With no name and
    /// no `default-profile`, the implicit choice (`private` if defined, else
    /// the built-in profile) is always valid.
    pub fn check_profile(&self, name: Option<&str>) -> Result<(), Diagnostic> {
        let (name, how) = match (name, self.build.default_profile.as_deref()) {
            (Some(n), _) => (n, "--profile"),
            (None, Some(n)) => (n, "[build] default-profile"),
            (None, None) => return Ok(()),
        };
        if self.profiles.contains_key(name) || (self.profiles.is_empty() && name == "default") {
            return Ok(());
        }
        let defined = if self.profiles.is_empty() {
            "no profiles are defined in helia.toml; the built-in profile is `default`".to_string()
        } else {
            let names: Vec<String> = self.profiles.keys().map(|k| format!("`{k}`")).collect();
            format!("defined profiles: {}", names.join(", "))
        };
        Err(Diagnostic::error(codes::E_CONFIG, format!("{how}: unknown profile `{name}` ({defined})")))
    }

    pub fn store_dir(&self) -> Utf8PathBuf {
        self.root.join(&self.project.store)
    }

    pub fn entry_roots(&self) -> Vec<Utf8PathBuf> {
        self.project.entries.iter().map(|e| self.root.join(e)).collect()
    }

    pub fn asset_roots(&self) -> Vec<Utf8PathBuf> {
        self.project.assets.iter().map(|e| self.root.join(e)).collect()
    }

    /// `[project] static` directories (absolute).
    pub fn static_roots(&self) -> Vec<Utf8PathBuf> {
        self.project.static_dirs.iter().map(|e| self.root.join(e)).collect()
    }

    /// URL path of an entry's page (relative to the site root).
    pub fn entry_href(&self, id: &str) -> String {
        if self.build.pretty_urls { format!("/{id}/") } else { format!("/{id}.html") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_asset_names() {
        assert!(glob_match("pdfs/**", "pdfs/a.pdf"));
        assert!(glob_match("pdfs/**", "pdfs/sub/a.pdf"));
        assert!(!glob_match("pdfs/**", "images/a.png"));
        assert!(glob_match("pdfs/*.pdf", "pdfs/a.pdf"));
        assert!(!glob_match("pdfs/*.pdf", "pdfs/sub/a.pdf"));
        assert!(glob_match("**/*.pdf", "a.pdf"));
        assert!(glob_match("**/*.pdf", "x/y/a.pdf"));
        assert!(!glob_match("**/b.pdf", "x/ab.pdf"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "a/c"));
    }

    #[test]
    fn profile_withholds_by_glob() {
        let c = Config::parse("[profiles.public]\nwithhold-assets = [\"pdfs/**\"]\n", Utf8Path::new("/f")).unwrap();
        let p = &c.profiles["public"];
        assert!(p.withholds("pdfs/paper.pdf"));
        assert!(p.withholds("/pdfs/paper.pdf"));
        assert!(!p.withholds("images/me.jpg"));
    }

    #[test]
    fn publish_assets_is_an_allowlist_over_withheld_globs() {
        let c = Config::parse(
            "[profiles.public]\nwithhold-assets = [\"**/*.pdf\"]\npublish-assets = [\"CV.pdf\", \"talks/*.pdf\"]\n",
            Utf8Path::new("/f"),
        )
        .unwrap();
        let p = &c.profiles["public"];
        assert!(p.withholds("paper.pdf") && p.withholds("pdfs/paper.pdf") && p.withholds("other/CV.pdf"));
        assert!(!p.withholds("CV.pdf") && !p.withholds("/CV.pdf") && !p.withholds("talks/pldi.pdf"));
        assert!(!p.withholds("images/me.jpg"));
    }

    #[test]
    fn legacy_forest_table_is_read_as_project() {
        let c = Config::parse("[forest]\nid-prefix = \"old\"\n", Utf8Path::new("/f")).unwrap();
        assert_eq!(c.project.id_prefix, "old");
        let c = Config::parse("[project]\nid-prefix = \"new\"\n", Utf8Path::new("/f")).unwrap();
        assert_eq!(c.project.id_prefix, "new");
    }

    #[test]
    fn spec_example_parses() {
        let text = r#"
[project]
entries = ["entries"]
assets = ["assets"]
store = ".store"
base-url = "https://example.net"
id-prefix = "sss"
default-visibility = "private"
bibliography = ["refs/references.bib"]
citation-style = "ieee"

[profiles.public]
visibilities = ["public"]
output = "output/public"
allow-html = false

[profiles.private]
visibilities = ["public", "draft", "private"]
output = "output/private"
allow-html = true

[build]
pretty-urls = false

[pdf]
preamble = "pdf-preamble"

[theme]
css = ["theme/overrides.css"]

[externs]
allow-network = false
concurrency = 4

[captures]
forge-url = { "~/my-agda-project" = "https://github.com/user/repo/blob/{commit}/{path}#L{start}-L{end}" }

[highlight]
tree-sitter = ["agda"]

[serve]
port = 1313
edit-command = "emacsclient -n +{line} {path}"
"#;
        let c = Config::parse(text, Utf8Path::new("/f")).unwrap();
        assert_eq!(c.project.id_prefix, "sss");
        assert!(!c.profiles["public"].allow_html);
        assert_eq!(c.profile(None).0, "private");
        assert_eq!(c.captures.forge_url.len(), 1);
    }

    #[test]
    fn math_html_setting() {
        assert_eq!(Config::parse("", Utf8Path::new("/f")).unwrap().math.html, MathHtml::Mathml);
        let c = Config::parse("[math]\nhtml = \"svg\"\n", Utf8Path::new("/f")).unwrap();
        assert_eq!(c.math.html, MathHtml::Svg);
        let e = Config::parse("[math]\nhtml = \"png\"\n", Utf8Path::new("/f")).unwrap_err();
        assert_eq!(e.code, codes::E_CONFIG);
    }

    #[test]
    fn check_profile_rejects_unknown_names() {
        let c =
            Config::parse("[profiles.public]\nvisibilities = [\"public\"]\n[profiles.private]\n", Utf8Path::new("/f"))
                .unwrap();
        assert!(c.check_profile(Some("public")).is_ok());
        assert!(c.check_profile(None).is_ok());
        let e = c.check_profile(Some("pubic")).unwrap_err();
        assert_eq!(e.code, codes::E_CONFIG);
        assert!(e.message.contains("`private`, `public`"), "{}", e.message);
        // No profiles at all: only the built-in `default`.
        let d = Config::parse("", Utf8Path::new("/f")).unwrap();
        assert!(d.check_profile(None).is_ok() && d.check_profile(Some("default")).is_ok());
        assert!(d.check_profile(Some("public")).is_err());
        // A dangling default-profile is reported too.
        let b = Config::parse("[build]\ndefault-profile = \"nope\"\n", Utf8Path::new("/f")).unwrap();
        assert!(b.check_profile(None).is_err());
    }

    #[test]
    fn visibility_levels_order_and_profiles() {
        let c = Config::parse(
            "[visibilities.shared]\nabove = [\"public\"]\n[visibilities.collab]\nabove = [\"shared\"]\n\
             [visibilities.other]\nabove = [\"public\"]\n\
             [profiles.public]\nvisibilities = [\"public\"]\n[profiles.shared]\nvisibility = \"shared\"\n\
             [profiles.collab]\nvisibility = \"collab\"\n[profiles.mixed]\nvisibility = \"other\"\nvisibilities = [\"draft\"]\n\
             [profiles.all]\n[profiles.top]\nvisibility = \"private\"\n",
            Utf8Path::new("/f"),
        )
        .unwrap();
        let vis = |p: &str| c.profiles[p].visibilities.join(" ");
        assert_eq!(vis("public"), "public");
        assert_eq!(vis("shared"), "public shared");
        assert_eq!(vis("collab"), "public collab shared");
        assert_eq!(vis("mixed"), "public draft other");
        assert_eq!(vis("all"), "public draft collab other shared private");
        assert_eq!(vis("top"), vis("all"));
        // the built-in profile (no such section) writes the declared levels too
        assert_eq!(c.profile(Some("nope")).1.visibilities.join(" "), vis("all"));
        assert!(c.visibility_le("public", "collab") && c.visibility_le("shared", "collab"));
        assert!(c.visibility_le("collab", "private") && c.visibility_le("collab", "collab"));
        assert!(!c.visibility_le("collab", "shared") && !c.visibility_le("other", "collab"));
        assert!(!c.visibility_le("draft", "collab") && !c.visibility_le("collab", "draft"));
        // a written list stays exact: no level is added to it
        let c = Config::parse(
            "[visibilities.collab]\nabove = [\"public\"]\n[profiles.p]\nvisibilities = [\"public\", \"draft\", \"private\"]\n",
            Utf8Path::new("/f"),
        )
        .unwrap();
        assert_eq!(c.profiles["p"].visibilities.join(" "), "public draft private");
    }

    #[test]
    fn visibility_levels_are_checked() {
        let bad = |t: &str, want: &str| {
            let e = Config::parse(t, Utf8Path::new("/f")).unwrap_err();
            assert_eq!(e.code, codes::E_CONFIG);
            assert!(e.message.contains(want), "{}", e.message);
        };
        bad("[visibilities.a]\nabove = [\"b\"]\n", "unknown level `b`");
        bad("[visibilities.a]\nabove = [\"b\"]\n[visibilities.b]\nabove = [\"a\"]\n", "cycle");
        bad("[visibilities.a]\nabove = [\"a\"]\n", "cycle");
        bad("[visibilities.a]\nabove = [\"private\"]\n", "nothing is above `private`");
        bad("[visibilities.public]\nabove = [\"draft\"]\n", "built in");
        bad("[visibilities.Collab]\n", "lowercase");
        bad("[visibilities.a]\nbelow = [\"public\"]\n", "below");
        bad("[profiles.p]\nvisibility = \"collab\"\n", "unknown visibility `collab`");
        bad("[profiles.p]\nvisibilities = [\"public\", \"colab\"]\n", "unknown visibility `colab`");
        bad("[project]\ndefault-visibility = \"collab\"\n", "unknown level `collab`");
        // a built-in level may be declared (with nothing to say about it)
        assert!(Config::parse("[visibilities.public]\n", Utf8Path::new("/f")).is_ok());
    }

    #[test]
    fn public_profile_defaults_to_no_html() {
        let c = Config::parse(
            "[profiles.public]\nvisibilities = [\"public\"]\n[profiles.web]\n[profiles.p2]\nallow-html = false\n",
            Utf8Path::new("/f"),
        )
        .unwrap();
        assert!(!c.profiles["public"].allow_html);
        assert!(c.profiles["web"].allow_html);
        assert!(!c.profiles["p2"].allow_html);
        let c = Config::parse("[profiles.public]\nallow-html = true\n", Utf8Path::new("/f")).unwrap();
        assert!(c.profiles["public"].allow_html);
    }
}
