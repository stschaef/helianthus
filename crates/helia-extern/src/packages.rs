//! Typst package fetching (`helia typst fetch`).
//!
//! Packages live in the cache as `<cache>/<namespace>/<name>/<version>/`,
//! the same layout typst uses, so a typst data directory can be listed in
//! [`crate::TypstOpts::package_dirs`] directly. Downloads use `curl` (no TLS
//! stack is linked into helia) with a hard timeout, so a fetch never hangs.

use std::process::{Command, Stdio};
use std::str::FromStr;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, codes};
use typst::syntax::package::{PackageSpec, PackageVersion};

/// Base URL of the typst package registry.
pub const REGISTRY: &str = "https://packages.typst.org";

/// Download `spec` (`@preview/name:1.2.3`, or `@preview/name` for the
/// latest version) into `cache` unless already present. Returns the
/// package directory. Only the `preview` namespace is downloadable.
pub fn fetch_package(spec: &str, cache: &Utf8Path) -> Result<Utf8PathBuf, Diagnostic> {
    let err = |m: String| Diagnostic::error(codes::E_PACKAGE, m);
    let spec = if spec.contains(':') {
        PackageSpec::from_str(spec).map_err(|e| err(format!("invalid package spec {spec:?}: {e}")))?
    } else {
        let rest = spec.strip_prefix('@').ok_or_else(|| err(format!("invalid package spec {spec:?}")))?;
        let (ns, name) = rest.split_once('/').ok_or_else(|| err(format!("invalid package spec {spec:?}")))?;
        let version = latest_version(ns, name)?;
        PackageSpec { namespace: ns.into(), name: name.into(), version }
    };
    if spec.namespace != "preview" {
        return Err(err(format!("cannot download {spec}: only @preview packages are fetched from the registry")));
    }
    let mut seen = std::collections::BTreeSet::new();
    fetch_rec(&spec, cache, &mut seen)
}

/// Fetch one package (unless cached), then the `@preview` packages its
/// sources import (fletcher imports cetz, for example), so that a fetched
/// package renders offline. Dependencies are best-effort: a spec that only
/// appears in an example string and cannot be downloaded is skipped (a
/// render that really needs it reports `E-PACKAGE` with the fetch hint).
fn fetch_rec(
    spec: &PackageSpec,
    cache: &Utf8Path,
    seen: &mut std::collections::BTreeSet<String>,
) -> Result<Utf8PathBuf, Diagnostic> {
    let err = |m: String| Diagnostic::error(codes::E_PACKAGE, m);
    seen.insert(spec.to_string());
    let dir = crate::world::package_path(cache, spec);
    if !dir.is_dir() {
        let url = format!("{REGISTRY}/{}/{}-{}.tar.gz", spec.namespace, spec.name, spec.version);
        let bytes = curl(&url).map_err(|m| err(format!("downloading {spec}: {m}")))?;
        unpack(&bytes, &dir).map_err(|m| err(format!("unpacking {spec}: {m}")))?;
    }
    for dep in package_imports(&dir) {
        if dep.namespace == "preview" && !seen.contains(&dep.to_string()) {
            let _ = fetch_rec(&dep, cache, seen);
        }
    }
    Ok(dir)
}

/// The versioned package specs (`"@ns/name:1.2.3"`) mentioned in the `.typ`
/// files of an unpacked package.
pub fn package_imports(dir: &Utf8Path) -> Vec<PackageSpec> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(p) = Utf8PathBuf::from_path_buf(e.path()) else { continue };
            if p.is_dir() {
                stack.push(p);
            } else if p.extension() == Some("typ")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                out.extend(specs_in(&text));
            }
        }
    }
    out.sort_by_key(|s| s.to_string());
    out.dedup_by_key(|s| s.to_string());
    out
}

/// Versioned package specs in string literals of a typst source.
fn specs_in(text: &str) -> Vec<PackageSpec> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("\"@") {
        let tail = &rest[i + 1..];
        let end = tail.find(['"', '\n']).unwrap_or(tail.len());
        if let Ok(s) = PackageSpec::from_str(&tail[..end]) {
            out.push(s);
        }
        rest = &tail[end.min(tail.len())..];
    }
    out
}

/// Unpack a `.tar.gz` archive into `dir` atomically (temp dir + rename).
pub fn unpack(bytes: &[u8], dir: &Utf8Path) -> Result<(), String> {
    let parent = dir.parent().ok_or("package dir has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    // Unique per call: concurrent fetches of one package (threads of one
    // process, or several processes) must not share a temp dir.
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = parent.join(format!(".tmp-{}-{seq}-{}", std::process::id(), dir.file_name().unwrap_or("pkg")));
    let _ = std::fs::remove_dir_all(&tmp);
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut ar = tar::Archive::new(gz);
    ar.unpack(&tmp).map_err(|e| e.to_string())?;
    match std::fs::rename(&tmp, dir) {
        Ok(()) => Ok(()),
        Err(_) if dir.is_dir() => {
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn latest_version(ns: &str, name: &str) -> Result<PackageVersion, Diagnostic> {
    let err = |m: String| Diagnostic::error(codes::E_PACKAGE, m);
    let body = curl(&format!("{REGISTRY}/{ns}/index.json")).map_err(|m| err(format!("fetching index: {m}")))?;
    let index: serde_json::Value = serde_json::from_slice(&body).map_err(|e| err(format!("bad index: {e}")))?;
    index
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.get("name").and_then(|n| n.as_str()) == Some(name))
        .filter_map(|p| p.get("version").and_then(|v| v.as_str()).and_then(|v| PackageVersion::from_str(v).ok()))
        .max()
        .ok_or_else(|| err(format!("package @{ns}/{name} not found in the registry")))
}

fn curl(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["-sSfL", "--max-time", "120", "--connect-timeout", "15", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_dependency_specs() {
        let src = "#import \"@preview/cetz:0.4.2\": canvas, draw\n#import \"@preview/oxifmt:0.2.1\"\n\
                   #let x = \"@preview/bad\" // no version\n#import \"local.typ\"";
        let v: Vec<String> = specs_in(src).iter().map(|s| s.to_string()).collect();
        assert_eq!(v, ["@preview/cetz:0.4.2", "@preview/oxifmt:0.2.1"]);
        let t = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(t.path()).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/deps.typ"), src).unwrap();
        std::fs::write(root.join("README.md"), "\"@preview/ignored:1.0.0\"").unwrap();
        let v: Vec<String> = package_imports(root).iter().map(|s| s.to_string()).collect();
        assert_eq!(v, ["@preview/cetz:0.4.2", "@preview/oxifmt:0.2.1"]);
    }

    #[test]
    fn rejects_bad_specs() {
        let t = tempfile::tempdir().unwrap();
        let cache = Utf8Path::from_path(t.path()).unwrap();
        assert_eq!(fetch_package("nonsense", cache).unwrap_err().code, codes::E_PACKAGE);
        assert_eq!(fetch_package("@local/x:1.0.0", cache).unwrap_err().code, codes::E_PACKAGE);
    }

    #[test]
    fn unpack_roundtrip() {
        let t = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(t.path()).unwrap();
        let mut buf = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut buf, flate2::Compression::fast());
            let mut b = tar::Builder::new(gz);
            let data = b"#let hi = [hi]";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, "lib.typ", &data[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let dir = root.join("preview/x/1.0.0");
        unpack(&buf, &dir).unwrap();
        assert!(dir.join("lib.typ").is_file());
        // Already present: fetch is a no-op without network.
        assert_eq!(fetch_package("@preview/x:1.0.0", root).unwrap(), dir);
    }
}
