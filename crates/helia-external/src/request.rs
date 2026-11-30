//! The request an `@base/external` function sends to the host, and the
//! source configuration it carries (the data half of `external-source(..)`;
//! the closures, `url` and `page-url`, are applied in the language).

use helia_core::{Diagnostic, ExternRequest, Hash, Value};
use serde::{Deserialize, Serialize};

use crate::codes;

/// What the language asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    /// Everything: title, content (or one section), excerpt. A missing
    /// snapshot is an error (`E-EXTERNAL-MISSING`).
    Page,
    /// Title and link data only; a missing snapshot is not an error (the
    /// link falls back to the page name).
    Link,
    /// `source.page(name)`: like `Link`, and asks the build to materialize
    /// the page as a virtual entry (see [`crate::wrap`]); a missing snapshot
    /// is an error (`E-EXTERNAL-MISSING`).
    Wrap,
    /// The virtual entry of a wrapped page: the whole page, headings
    /// labelled (anchors, table of contents), source links rewritten to
    /// other wrapped pages.
    Entry,
}

/// Theme of a source: an accent color, a badge, and CSS scoped under
/// `.helia-ext-<name>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Theme {
    pub accent: Option<String>,
    pub badge: Option<String>,
    pub css: Option<String>,
}

/// The data of `external-source(..)` / `external-site(..)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SourceConfig {
    pub name: String,
    /// `html`, `forester-xml`, `helia-json` or `json`.
    pub format: String,
    /// Content region (CSS selector subset); `None`: `<body>`.
    pub select: Option<String>,
    /// Regions removed before conversion.
    pub drop: Vec<String>,
    /// Title selector; `None`: `<title>` (html), frontmatter (projects).
    pub title: Option<String>,
    /// `mathml`, `tex` or `keep`.
    pub math: String,
    pub license: Option<String>,
    pub refresh_days: Option<u32>,
    /// `hotlink`, `link` or `drop`; `None`: from `[external]`.
    pub images: Option<String>,
    /// Level (relative to the entry) of the topmost heading of the content.
    pub heading_level: u8,
    /// Number of leading paragraphs in the excerpt (for `wrap`).
    pub excerpt: usize,
    /// URL prefix of the source's human-readable pages (`page-url("")`):
    /// links to it become source links.
    pub page_prefix: Option<String>,
    /// Remote projects: page URL template with `{id}` (links between remote
    /// trees resolve to it).
    pub tree_url: Option<String>,
    /// Check `robots.txt` before fetching (off for documented APIs).
    pub robots: bool,
    pub theme: Theme,
    /// Wrap every page of this source that is referenced and snapshotted
    /// (`external-source(.., wrap: true)`).
    pub wrap: bool,
    /// Visibility of the virtual entries of wrapped pages (default
    /// `public`).
    pub visibility: Option<String>,
}

impl Default for SourceConfig {
    fn default() -> Self {
        SourceConfig {
            name: String::new(),
            format: "html".into(),
            select: None,
            drop: Vec::new(),
            title: None,
            math: "mathml".into(),
            license: None,
            refresh_days: None,
            images: None,
            heading_level: 2,
            excerpt: 1,
            page_prefix: None,
            tree_url: None,
            robots: true,
            theme: Theme::default(),
            wrap: false,
            visibility: None,
        }
    }
}

impl SourceConfig {
    /// Hash of everything that affects extraction (not the theme or
    /// license, which only affect presentation).
    pub fn extraction_hash(&self) -> Hash {
        Hash::of_parts([
            b"fx-external-extract-v1".as_slice(),
            self.format.as_bytes(),
            serde_json::to_string(&(
                &self.select,
                &self.drop,
                &self.title,
                &self.math,
                &self.images,
                self.heading_level,
                self.excerpt,
                &self.page_prefix,
                &self.tree_url,
            ))
            .unwrap_or_default()
            .as_bytes(),
        ])
    }
}

/// One request from the language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Request {
    pub op: Op,
    pub source: SourceConfig,
    /// The page (or tree ID) as the author wrote it.
    pub page: String,
    /// URL fetched.
    pub url: String,
    /// URL of the human-readable page (links, attribution).
    #[serde(default)]
    pub page_url: Option<String>,
    /// One section (heading id or text) instead of the whole page.
    #[serde(default)]
    pub section: Option<String>,
    /// Several sections (heading ids or texts), in this order.
    #[serde(default)]
    pub sections: Option<Vec<String>>,
    /// Keep headings at most `depth` levels below the top of the content
    /// (1: the selected sections without their subsections).
    #[serde(default)]
    pub depth: Option<u8>,
}

impl Request {
    /// Decode the `request` argument of an `external` extern call.
    pub fn from_extern(req: &ExternRequest) -> Result<Request, Diagnostic> {
        let v = req
            .arg("request")
            .ok_or_else(|| Diagnostic::error(codes::E_EXTERNAL, "external: missing `request` argument"))?;
        Self::from_value(v)
    }

    pub fn from_value(v: &Value) -> Result<Request, Diagnostic> {
        let j = v.to_json();
        if j.get("url").is_some_and(|u| !u.is_string()) {
            let name = j.pointer("/source/name").and_then(|n| n.as_str()).unwrap_or("?");
            return Err(Diagnostic::error(
                codes::E_EXTERNAL,
                format!("external source `{name}` has no `url` (a function from page name to URL)"),
            ));
        }
        let r: Request = serde_json::from_value(j)
            .map_err(|e| Diagnostic::error(codes::E_EXTERNAL, format!("external: malformed request: {e}")))?;
        if r.source.name.trim().is_empty() {
            return Err(Diagnostic::error(codes::E_EXTERNAL, "external: the source has no `name`"));
        }
        if !matches!(r.source.format.as_str(), "html" | "forester-xml" | "helia-json" | "fx-json" | "json") {
            return Err(Diagnostic::error(
                codes::E_EXTERNAL,
                format!(
                    "external source `{}`: unknown format `{}` (html, forester-xml, helia-json, json)",
                    r.source.name, r.source.format
                ),
            ));
        }
        Ok(r)
    }

    pub fn page_url(&self) -> &str {
        self.page_url.as_deref().unwrap_or(&self.url)
    }

    /// Store key of the snapshot: source name + fetched URL.
    pub fn doc_key(&self) -> Hash {
        doc_key(&self.source.name, &self.url)
    }
}

/// Store key of a snapshot.
pub fn doc_key(source: &str, url: &str) -> Hash {
    Hash::of_parts([b"fx-external-doc-v1".as_slice(), source.as_bytes(), b"\0", url.as_bytes()])
}

#[cfg(test)]
mod url_tests {
    use super::*;

    /// A source declared without `url` is `E-EXTERNAL` (not a runtime error).
    #[test]
    fn request_without_url_is_e_external() {
        let j = serde_json::json!({"op": "page", "source": {"name": "s"}, "page": "p", "url": null});
        let e = Request::from_value(&Value::from_json(&j)).unwrap_err();
        assert_eq!(e.code, codes::E_EXTERNAL);
        assert!(e.message.contains("no `url`"), "{}", e.message);
    }
}
