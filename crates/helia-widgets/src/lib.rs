//! Widget bundling for helia.
//!
//! A widget is an entry whose metadata names a source asset (`.js`, `.jsx`,
//! `.ts`, `.tsx`) that default-exports `mount(element, props, slot)`. This
//! crate:
//!
//! - bundles each widget source into one minified browser ESM file with
//!   `esbuild`, run as an extern-style subprocess, cached in the store under
//!   namespace `"widget"` by source hash ([`WidgetBundler::bundle`]);
//! - produces the script tags a page needs from its `uses-widget` facts
//!   ([`page_scripts`]);
//! - ships the mount runtime ([`RUNTIME_JS`], written by helia-build to
//!   [`RUNTIME_FILE`]).
//!
//! The page contract (mount element attributes, manifest format, script tags)
//! is documented in the crate README.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

mod builtin;
pub use builtin::{
    BUILTIN_WIDGETS, CITE_FORMATS_JS, HELIA_RUNNER_JS, HELIA_RUNNER_WORKER_JS, builtin_bundle, builtin_source,
};

use camino::Utf8PathBuf;
use helia_core::{Diagnostic, Hash, Symbol, codes};
use helia_store::Store;

/// The widget mount runtime (an ES module). helia-build writes it to
/// [`RUNTIME_FILE`] in the output directory of any build that has widgets.
pub const RUNTIME_JS: &str = include_str!("../../../base/widgets/runtime.js");

/// Output path of the runtime, relative to the output root.
pub const RUNTIME_FILE: &str = "widgets/runtime.js";

/// `id` of the JSON manifest `<script>` element the runtime reads.
pub const MANIFEST_ID: &str = "helia-widgets";

/// Store namespace for bundle cache entries.
pub const STORE_NS: &str = "widget";

/// Environment variable naming the esbuild binary.
pub const ESBUILD_ENV: &str = "HELIA_ESBUILD";

/// Last-resort esbuild location known to exist on the development machine.
const KNOWN_ESBUILD: &str = "/nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild";

/// Bumped whenever the esbuild flags change (part of the cache key).
// v2: esbuild target es2020 + safari15 (was es2020 only).
const BUNDLE_FORMAT: &str = "fx-widget-bundle-v2";

/// Default time limit for one esbuild run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// A bundled widget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetBundle {
    /// Widget name (the `helia.widget` name).
    pub name: Symbol,
    /// Store hash of the bundle bytes.
    pub hash: Hash,
    /// Cache key: hash of the source bytes and loader.
    pub source_key: Hash,
    /// Output file, relative to the output root: `widgets/<name>-<hash8>.js`.
    pub file: String,
}

/// Bundles widget sources with esbuild, caching results in the store.
#[derive(Clone, Debug)]
pub struct WidgetBundler {
    store: Store,
    esbuild: Option<Utf8PathBuf>,
    timeout: Duration,
    runs: Arc<AtomicUsize>,
}

impl WidgetBundler {
    /// A bundler over `store`. `esbuild` overrides the binary; otherwise it
    /// is resolved (at bundle time) from `$HELIA_ESBUILD`, then `PATH`.
    pub fn new(store: Store, esbuild: Option<Utf8PathBuf>) -> Self {
        WidgetBundler { store, esbuild, timeout: DEFAULT_TIMEOUT, runs: Arc::new(AtomicUsize::new(0)) }
    }

    /// Set the per-run time limit (default [`DEFAULT_TIMEOUT`]).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Number of times esbuild has been started by this bundler (and its
    /// clones); cache hits do not count.
    pub fn esbuild_runs(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }

    /// Bundle a widget source into an ESM bundle.
    ///
    /// `source_name` selects the loader by extension (`.js`, `.mjs`, `.jsx`,
    /// `.ts`, `.mts`, `.tsx`) and names the source in esbuild's messages.
    /// Results are cached in the store (namespace `"widget"`) by the hash of
    /// the loader and source bytes; a cache hit does not run esbuild.
    pub fn bundle(&self, name: &str, source_name: &str, source: &[u8]) -> Result<WidgetBundle, Diagnostic> {
        let loader = loader_for(source_name).ok_or_else(|| {
            Diagnostic::error(
                codes::E_WIDGET,
                format!("widget `{name}`: unsupported source `{source_name}` (expected .js, .jsx, .ts or .tsx)"),
            )
        })?;
        let source_key = Hash::of_parts([BUNDLE_FORMAT.as_bytes(), loader.as_bytes(), source]);
        let hash = match self.store.lookup_keyed(STORE_NS, &source_key) {
            Some(h) => h,
            None => {
                let out = self.run_esbuild(name, source_name, loader, source)?;
                self.store.put_keyed(STORE_NS, &source_key, &out).map_err(|e| {
                    Diagnostic::error(codes::E_WIDGET, format!("widget `{name}`: cannot store bundle: {e}"))
                })?
            }
        };
        Ok(WidgetBundle { name: Symbol::new(name), hash, source_key, file: bundle_file(name, &hash) })
    }

    /// Bundle bytes for a bundle produced by [`bundle`](Self::bundle).
    pub fn bundle_bytes(&self, bundle: &WidgetBundle) -> Option<Vec<u8>> {
        self.store.get(&bundle.hash)
    }

    fn resolve_esbuild(&self) -> Result<Utf8PathBuf, Diagnostic> {
        if let Some(p) = &self.esbuild {
            return Ok(p.clone());
        }
        if let Some(p) = helia_core::naming::env_var(ESBUILD_ENV)
            && !p.is_empty()
        {
            return Ok(Utf8PathBuf::from(p));
        }
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let cand = dir.join("esbuild");
                if cand.is_file()
                    && let Ok(p) = Utf8PathBuf::from_path_buf(cand)
                {
                    return Ok(p);
                }
            }
        }
        let known = Utf8PathBuf::from(KNOWN_ESBUILD);
        if known.is_file() {
            return Ok(known);
        }
        Err(Diagnostic::error(codes::E_WIDGET, "esbuild not found")
            .with_note(format!("set {ESBUILD_ENV} or put `esbuild` on PATH")))
    }

    fn run_esbuild(&self, name: &str, source_name: &str, loader: &str, source: &[u8]) -> Result<Vec<u8>, Diagnostic> {
        let exe = self.resolve_esbuild()?;
        let err = |msg: String| Diagnostic::error(codes::E_WIDGET, format!("widget `{name}`: {msg}"));
        let cwd = self.store.tmp_dir().map_err(|e| err(format!("cannot create scratch directory: {e}")))?;
        self.runs.fetch_add(1, Ordering::SeqCst);
        let mut child = Command::new(exe.as_std_path())
            .args([
                "--bundle",
                "--format=esm",
                "--minify",
                "--platform=browser",
                "--target=es2020,safari15",
                "--charset=utf8",
                "--legal-comments=none",
                "--log-level=error",
                "--color=false",
                "--external:https://*",
                "--external:http://*",
            ])
            .arg(format!("--loader={loader}"))
            .arg(format!("--sourcefile={source_name}"))
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| err(format!("cannot run esbuild `{exe}`: {e}")))?;

        let mut stdin = child.stdin.take().expect("piped");
        let input = source.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        let out_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
            buf
        });

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(err(format!("esbuild timed out after {:?}", self.timeout)));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => return Err(err(format!("waiting for esbuild: {e}"))),
            }
        };
        let _ = writer.join();
        let out = out_reader.join().unwrap_or_default();
        let stderr = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).trim().to_string();
        if !status.success() {
            let mut d = err(format!("esbuild failed ({status})"));
            if !stderr.is_empty() {
                d.message.push_str(":\n");
                d.message.push_str(&stderr);
            }
            return Err(d);
        }
        Ok(out)
    }
}

/// esbuild loader for a source file name.
fn loader_for(source_name: &str) -> Option<&'static str> {
    let ext = source_name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "ts" | "mts" | "cts" => "ts",
        "tsx" => "tsx",
        _ => return None,
    })
}

/// `widgets/<name>-<hash8>.js`, with the name reduced to `[A-Za-z0-9_-]`.
pub fn bundle_file(name: &str, hash: &Hash) -> String {
    let safe: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let safe = if safe.is_empty() { "widget".to_string() } else { safe };
    format!("widgets/{safe}-{}.js", &hash.to_hex()[..8])
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// The widget manifest JSON (`{"name": "url", ...}`, sorted by name), safe to
/// embed in a `<script>` element.
pub fn manifest_json(used: &BTreeSet<Symbol>, bundles: &BTreeMap<Symbol, WidgetBundle>, url_prefix: &str) -> String {
    let mut map = serde_json::Map::new();
    for name in used {
        if let Some(b) = bundles.get(name) {
            map.insert(name.to_string(), serde_json::Value::String(format!("{url_prefix}{}", b.file)));
        }
    }
    serde_json::Value::Object(map).to_string().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026")
}

/// Script tags for a page, given the widgets it uses (from `uses-widget`
/// facts) and the bundles. Empty when the page uses none.
///
/// In order: the JSON manifest (`<script type="application/json"
/// id="helia-widgets">`), one `<link rel="modulepreload">` per bundled widget
/// the page uses, and the runtime module script. `url_prefix` is prepended
/// to output-relative paths (`""`, `"../"`, `"/"`, or an absolute base URL
/// ending in `/`). Used widgets without a bundle are left out of the
/// manifest; the runtime then shows an inline error in their mount elements.
pub fn page_scripts(
    used: &BTreeSet<Symbol>,
    bundles: &BTreeMap<Symbol, WidgetBundle>,
    url_prefix: &str,
) -> Vec<String> {
    if used.is_empty() {
        return Vec::new();
    }
    let mut tags = vec![format!(
        "<script type=\"application/json\" id=\"{MANIFEST_ID}\">{}</script>",
        manifest_json(used, bundles, url_prefix)
    )];
    for name in used {
        if let Some(b) = bundles.get(name) {
            tags.push(format!(
                "<link rel=\"modulepreload\" href=\"{}\">",
                escape_attr(&format!("{url_prefix}{}", b.file))
            ));
        }
    }
    tags.push(format!(
        "<script type=\"module\" src=\"{}\"></script>",
        escape_attr(&format!("{url_prefix}{RUNTIME_FILE}"))
    ));
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaders() {
        assert_eq!(loader_for("a.tsx"), Some("tsx"));
        assert_eq!(loader_for("dir/a.TS"), Some("ts"));
        assert_eq!(loader_for("a.mjs"), Some("js"));
        assert_eq!(loader_for("a.css"), None);
        assert_eq!(loader_for("noext"), None);
    }

    #[test]
    fn bundle_file_names() {
        let h = Hash::of(b"x");
        let f = bundle_file("my widget/../x", &h);
        assert!(f.starts_with("widgets/my-widget----x-"), "{f}");
        assert!(f.ends_with(".js"));
        assert_eq!(f.len(), "widgets/my-widget----x-".len() + 8 + 3);
    }

    #[test]
    fn manifest_is_script_safe() {
        let used: BTreeSet<Symbol> = ["a</script>".into()].into();
        let b = WidgetBundle {
            name: "a</script>".into(),
            hash: Hash::of(b"1"),
            source_key: Hash::of(b"2"),
            file: "widgets/a-12345678.js".into(),
        };
        let bundles = BTreeMap::from([(b.name.clone(), b)]);
        let json = manifest_json(&used, &bundles, "");
        assert!(!json.contains('<'));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["a</script>"], "widgets/a-12345678.js");
    }

    #[test]
    fn runtime_is_embedded() {
        assert!(RUNTIME_JS.contains("export async function mountAll"));
        assert!(RUNTIME_JS.contains(MANIFEST_ID));
    }
}
