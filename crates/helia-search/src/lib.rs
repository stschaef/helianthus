//! `helia-search`: site search for the Helianthus compiler.
//!
//! - [`text`]: folding, tokenization, stemming (mirrored by
//!   `base/theme/search.js`);
//! - [`extract`]: the searchable text of an entry body (headings split out
//!   with their anchors);
//! - [`Index`]: the resident inverted index with incremental updates and
//!   its serialization into the static files under `search/` (manifest,
//!   term shards, document bundles; deterministic bytes);
//! - [`query`]: query parsing, ranking and snippets, shared by `helia search`,
//!   the daemon's `search.run` and (as a spec) the browser palette.
//!
//! The format and the ranking are specified in `README.md`.

pub mod extract;
mod index;
pub mod query;
pub mod text;

use serde::Serialize;

pub use index::{
    BUCKETS, FORMAT_VERSION, Index, IndexOptions, MAX_BODY_CHARS, UpdateLog, bucket, doc_terms, shard_key,
};
pub use query::{Hit, HitHeading, Query, parse_query};

/// The browser palette (`helia/search.js`).
pub const SEARCH_JS: &str = include_str!("../../../base/theme/search.js");
/// fzf's matcher for the palette (`helia/fzf.js`, loaded when the palette
/// opens): the fzf-for-js port, v0.5.2, BSD-3-Clause (header kept).
pub const FZF_JS: &str = include_str!("../../../base/theme/fzf.js");
/// The palette's stylesheet (`helia/search.css`).
pub const SEARCH_CSS: &str = include_str!("../../../base/theme/search.css");

/// One searchable document (a page the profile publishes).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Doc {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub tags: Vec<String>,
    /// Author names (a person entry's title, else the author id).
    pub authors: Vec<String>,
    /// The venue's names (its title, then its long `name`), when it has one.
    pub venue: Vec<String>,
    /// `YYYY-MM-DD` (or a datetime); used for the recency tiebreak.
    pub date: Option<String>,
    /// Page URL as the site links it (`<id>.html` or `/<id>/`).
    pub url: String,
    pub headings: Vec<Heading>,
    /// Plain body text, whitespace collapsed; each formula is one
    /// [`MATH_PLACEHOLDER`], and `math` holds them in order.
    pub body: String,
    pub math: Vec<Formula>,
}

/// Stands for one formula in [`Doc::body`] (U+FFFC OBJECT REPLACEMENT
/// CHARACTER: not a word character, so formulas are not indexed).
pub const MATH_PLACEHOLDER: char = '\u{FFFC}';

/// A formula of a document body: its typst source, whether it is display
/// math, and its rendering (the page's MathML) when the build has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Formula {
    pub src: String,
    pub block: bool,
    pub html: Option<String>,
}

/// A heading of a document body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Heading {
    pub text: String,
    /// HTML id on the page (labelled headings only).
    pub anchor: Option<String>,
    /// Level relative to the entry (1-based).
    pub level: u8,
}

/// `YYYYMMDD` of a date string (`0` when absent or unparsable).
pub fn date_key(date: Option<&str>) -> u32 {
    let Some(d) = date else { return 0 };
    let b = d.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return 0;
    }
    let digits = |r: std::ops::Range<usize>| d.get(r).and_then(|s| s.parse::<u32>().ok());
    match (digits(0..4), digits(5..7), digits(8..10)) {
        (Some(y), Some(m), Some(dd)) => y * 10000 + m * 100 + dd,
        _ => 0,
    }
}
