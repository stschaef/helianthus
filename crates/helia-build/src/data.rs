//! Widget data without a server, build side (docs/manual/widgets.md,
//! "Persistent data"):
//!
//! - configuration read from `helia.toml` sections that helia-core's `Config`
//!   does not know (unknown sections are ignored there): `[widgets]`
//!   (`inline-props-limit`) and `[calendar]` (`enabled`, `query`,
//!   `include-done`, `name`);
//! - large widget props moved out of the page into sidecar files
//!   `widgets/data/<hash>.json`, referenced by `data-props-src`.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use camino::Utf8PathBuf;
use helia_core::Hash;
use parking_lot::Mutex;

use crate::project::Project;

/// Props whose JSON is longer than this many bytes go to a sidecar file
/// (default of `[widgets] inline-props-limit`).
pub const DEFAULT_INLINE_PROPS_LIMIT: usize = 8 * 1024;

/// Directory of props sidecars, relative to the output root.
pub const DATA_DIR: &str = "widgets/data";

/// `[calendar]` in `helia.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarConfig {
    /// Write `calendar.ics` on every build (default `false`).
    pub enabled: bool,
    /// Extra Datalog program whose first column selects entries with a
    /// `date`, exported as all-day events (e.g. `?X -: kind ?X "daily"`).
    pub query: Option<String>,
    /// Also export done and cancelled todos (default `false`).
    pub include_done: bool,
    /// Calendar name (`X-WR-CALNAME`); default: the base URL, else "helia".
    pub name: Option<String>,
}

/// The widget-data sections of `helia.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataConfig {
    pub inline_props_limit: usize,
    pub calendar: CalendarConfig,
}

impl Default for DataConfig {
    fn default() -> Self {
        DataConfig { inline_props_limit: DEFAULT_INLINE_PROPS_LIMIT, calendar: CalendarConfig::default() }
    }
}

impl DataConfig {
    /// Parse the `[widgets]` and `[calendar]` tables of `helia.toml` text.
    /// Malformed values fall back to the defaults (helia-core reports syntax
    /// errors of the file itself).
    pub fn parse(text: &str) -> DataConfig {
        let mut c = DataConfig::default();
        let Ok(v) = text.parse::<toml::Table>() else { return c };
        if let Some(w) = v.get("widgets").and_then(|w| w.as_table())
            && let Some(n) = w.get("inline-props-limit").and_then(|n| n.as_integer())
            && n >= 0
        {
            c.inline_props_limit = n as usize;
        }
        if let Some(cal) = v.get("calendar").and_then(|w| w.as_table()) {
            // A `[calendar]` table turns the feed on unless it says otherwise.
            c.calendar.enabled = cal.get("enabled").and_then(|b| b.as_bool()).unwrap_or(true);
            c.calendar.query =
                cal.get("query").and_then(|q| q.as_str()).map(str::to_string).filter(|q| !q.trim().is_empty());
            c.calendar.include_done = cal.get("include-done").and_then(|b| b.as_bool()).unwrap_or(false);
            c.calendar.name = cal.get("name").and_then(|q| q.as_str()).map(str::to_string);
        }
        c
    }
}

/// Parsed data configuration per project root, keyed by the hash of
/// `helia.toml` (so a changed file is re-read).
type ConfigCache = Mutex<HashMap<Utf8PathBuf, (Hash, Arc<DataConfig>)>>;
static CACHE: LazyLock<ConfigCache> = LazyLock::new(Default::default);

impl Project {
    /// The `[widgets]` / `[calendar]` configuration of this project.
    pub fn data_config(&self) -> Arc<DataConfig> {
        let mut cache = CACHE.lock();
        if let Some((h, c)) = cache.get(&self.root)
            && *h == self.config_hash
        {
            return c.clone();
        }
        let text = std::fs::read_to_string(helia_core::naming::config_path(&self.root)).unwrap_or_default();
        let c = Arc::new(DataConfig::parse(&text));
        cache.insert(self.root.clone(), (self.config_hash, c.clone()));
        c
    }
}

/// HTML attribute escaping, as helia-render prints attribute values.
fn escape_attr(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

fn unescape_attr(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Move widget props longer than `limit` bytes out of `html` (as printed
/// by helia-render: `<div class="helia-widget" data-widget=".." data-props="..">`)
/// into sidecar files. Returns the new HTML and the sidecars as
/// `(output-relative path, JSON bytes)`; the mount element gets
/// `data-props-src="<prefix>widgets/data/<hash16>.json"` instead of
/// `data-props`. Sidecar names are content hashes, so identical props
/// share one file and output stays deterministic.
pub fn split_large_props(html: &str, prefix: &str, limit: usize) -> (String, Vec<(String, Vec<u8>)>) {
    const MARK: &str = "class=\"helia-widget\" data-widget=\"";
    const PROPS: &str = " data-props=\"";
    if !html.contains(MARK) {
        return (html.to_string(), vec![]);
    }
    let mut out = String::with_capacity(html.len());
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(MARK) {
        let after_name = i + MARK.len();
        let Some(name_len) = rest[after_name..].find('"') else { break };
        let props_at = after_name + name_len + 1;
        if !rest[props_at..].starts_with(PROPS) {
            out.push_str(&rest[..props_at]);
            rest = &rest[props_at..];
            continue;
        }
        let val_start = props_at + PROPS.len();
        let Some(val_len) = rest[val_start..].find('"') else { break };
        let escaped = &rest[val_start..val_start + val_len];
        let json = unescape_attr(escaped);
        if json.len() <= limit {
            out.push_str(&rest[..val_start + val_len + 1]);
        } else {
            let hash = Hash::of(json.as_bytes()).to_hex();
            let rel = format!("{DATA_DIR}/{}.json", &hash[..16]);
            out.push_str(&rest[..props_at]);
            out.push_str(" data-props-src=\"");
            escape_attr(&mut out, &format!("{prefix}{rel}"));
            out.push('"');
            if !files.iter().any(|(r, _)| *r == rel) {
                let mut bytes = json.into_bytes();
                bytes.push(b'\n');
                files.push((rel, bytes));
            }
        }
        rest = &rest[val_start + val_len + 1..];
    }
    out.push_str(rest);
    (out, files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections() {
        let c = DataConfig::parse("[project]\nid-prefix = \"x\"\n");
        assert_eq!(c, DataConfig::default());
        let c = DataConfig::parse(
            "[widgets]\ninline-props-limit = 10\n[calendar]\nquery = '?X -: kind ?X \"daily\"'\ninclude-done = true\n",
        );
        assert_eq!(c.inline_props_limit, 10);
        assert!(c.calendar.enabled);
        assert!(c.calendar.include_done);
        assert_eq!(c.calendar.query.as_deref(), Some("?X -: kind ?X \"daily\""));
        assert!(!DataConfig::parse("[calendar]\nenabled = false\n").calendar.enabled);
        assert_eq!(DataConfig::parse("not toml ["), DataConfig::default());
    }

    #[test]
    fn splits_only_large_props() {
        let small = "<div class=\"helia-widget\" data-widget=\"a\" data-props=\"{&quot;n&quot;:1}\">slot</div>";
        let (h, f) = split_large_props(small, "", 100);
        assert_eq!(h, small);
        assert!(f.is_empty());

        let big_json = format!("{{\"rows\":[{}]}}", vec!["\"x&y<z>'q'\""; 50].join(","));
        let mut esc = String::new();
        escape_attr(&mut esc, &big_json);
        let html = format!(
            "<p>a</p><div class=\"helia-widget\" data-widget=\"lib\" data-props=\"{esc}\" id=\"l\">s</div>\
             <span class=\"helia-widget\" data-widget=\"lib\" data-props=\"{esc}\"></span>{small}"
        );
        let (h, f) = split_large_props(&html, "/", 100);
        assert_eq!(f.len(), 1, "identical props share a sidecar");
        let (rel, bytes) = &f[0];
        assert!(rel.starts_with("widgets/data/") && rel.ends_with(".json") && rel.len() == 13 + 16 + 5, "{rel}");
        assert_eq!(std::str::from_utf8(bytes).unwrap().trim_end(), big_json);
        assert_eq!(h.matches(&format!("data-props-src=\"/{rel}\"")).count(), 2);
        assert!(h.contains("id=\"l\">s</div>"));
        assert!(h.ends_with(small), "small props stay inline");
        assert!(!h.contains("x&amp;y"));
    }
}
