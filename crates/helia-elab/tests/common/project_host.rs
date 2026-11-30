//! A tiny in-memory "build" for tests: a Host that resolves imports, kinds
//! and entry infos by elaborating other entries (pass 1) on demand,
//! including the base library under `@base/`.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use helia_core::*;

pub struct ProjectHost {
    pub sources: BTreeMap<EntryId, String>,
    pub assets_dirs: Vec<camino::Utf8PathBuf>,
    modules: Mutex<HashMap<EntryId, Arc<Module>>>,
    in_progress: Mutex<Vec<EntryId>>,
    pub settings: BTreeMap<String, Value>,
}

impl ProjectHost {
    /// All entries of `fixtures/<name>` plus the base library.
    pub fn for_fixture(name: &str) -> Self {
        let mut sources = BTreeMap::new();
        for (id, _, src) in helia_testing::load_fixture(name) {
            sources.insert(id, src);
        }
        let base = helia_testing::base_dir().join("entries");
        if let Ok(rd) = base.read_dir_utf8() {
            for e in rd.flatten() {
                if e.path().extension() == Some("hel") {
                    let id = EntryId::new(format!("@base/{}", e.path().file_stem().unwrap_or("")));
                    sources.insert(id, std::fs::read_to_string(e.path()).unwrap_or_default());
                }
            }
        }
        let dir = helia_testing::fixture_dir(name);
        ProjectHost {
            sources,
            assets_dirs: vec![dir.join("assets")],
            modules: Mutex::new(HashMap::new()),
            in_progress: Mutex::new(Vec::new()),
            settings: BTreeMap::new(),
        }
    }

    /// Pass-1 module of an entry (cached).
    pub fn pass1(&self, id: &EntryId) -> Result<Arc<Module>, Diagnostic> {
        if let Some(m) = self.modules.lock().unwrap().get(id) {
            return Ok(m.clone());
        }
        let Some(src) = self.sources.get(id) else {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no entry {id}")));
        };
        {
            let mut ip = self.in_progress.lock().unwrap();
            if ip.contains(id) {
                return Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through {id}")));
            }
            ip.push(id.clone());
        }
        let m = Arc::new(helia_elab::elaborate(self, id, src, Pass::Facts));
        self.in_progress.lock().unwrap().retain(|x| x != id);
        self.modules.lock().unwrap().insert(id.clone(), m.clone());
        Ok(m)
    }

    pub fn ids(&self) -> Vec<EntryId> {
        self.sources.keys().cloned().collect()
    }
}

impl Host for ProjectHost {
    fn read_entry(&self, id: &EntryId) -> Option<Arc<str>> {
        self.sources.get(id).map(|s| Arc::from(s.as_str()))
    }

    fn resolve_import(&self, id: &EntryId, name: &Symbol) -> Result<Value, Diagnostic> {
        let m = self.pass1(id)?;
        m.exports
            .get(name)
            .cloned()
            .ok_or_else(|| Diagnostic::error(codes::E_IMPORT, format!("entry {id} does not export {name}")))
    }

    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic> {
        Ok(self.pass1(id)?.exports.keys().cloned().collect())
    }

    fn query(&self, _program: &str, _shape: Option<&Shape>) -> Result<Rows, Diagnostic> {
        Ok(Rows::default())
    }

    fn call_extern(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        Ok(match req.spec.returns {
            ReturnType::Json => ExternResult::Json(Value::None),
            ReturnType::Text => ExternResult::Text(req.stdin.clone().unwrap_or_else(|| Arc::from(""))),
            _ => ExternResult::Svg(Arc::from("<svg/>")),
        })
    }

    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        Ok(CaptureRecord {
            source: req.source.clone(),
            path: req.path.clone(),
            rev: req.rev.clone(),
            commit: None,
            text: Arc::from("line 1\nline 2\nline 3"),
            hash: Hash::of(b"capture"),
            stale: Some(false),
            url: None,
            lang: req.lang.clone(),
            start_line: 1,
        })
    }

    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        // `@base/NAME` is an asset shipped with the base library
        // (`base/assets/NAME`), as in helia-build's resolver.
        let candidates: Vec<camino::Utf8PathBuf> = match name.strip_prefix("@base/") {
            Some(rest) => vec![helia_testing::base_dir().join("assets").join(rest)],
            None => self.assets_dirs.iter().map(|d| d.join(name)).collect(),
        };
        for p in candidates {
            if let Ok(bytes) = std::fs::read(&p) {
                let hash = Hash::of(&bytes);
                let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("bin");
                return Ok(AssetRecord {
                    name: name.into(),
                    hash,
                    mime: "application/octet-stream".into(),
                    size: bytes.len() as u64,
                    url: format!("/assets/{}.{ext}", hash.to_hex()),
                });
            }
        }
        Err(Diagnostic::error(codes::E_ASSET, format!("no asset {name:?}")))
    }

    fn kind(&self, name: &Symbol) -> Option<Arc<KindSpec>> {
        let base = EntryId::new(format!("@base/{name}"));
        let find = |m: &Module| -> Option<Arc<KindSpec>> {
            m.exports.values().find_map(|v| match v {
                Value::Func(f) => match &f.repr {
                    FuncRepr::Kind(k) if k.name == *name => Some(k.clone()),
                    _ => None,
                },
                _ => None,
            })
        };
        if self.sources.contains_key(&base) {
            return self.pass1(&base).ok().and_then(|m| find(&m));
        }
        for id in self.ids() {
            if id.is_base() || self.in_progress.lock().unwrap().contains(&id) {
                continue;
            }
            let declares =
                self.sources.get(&id).is_some_and(|s| s.contains("helia.kind") && s.contains(&format!("\"{name}\"")));
            if !declares {
                continue;
            }
            if let Ok(m) = self.pass1(&id)
                && let Some(k) = find(&m)
            {
                return Some(k);
            }
        }
        None
    }

    fn entry_info(&self, id: &EntryId) -> Option<EntryInfo> {
        if !self.sources.contains_key(id) {
            return None;
        }
        // Avoid elaborating an entry that is currently being elaborated.
        if self.in_progress.lock().unwrap().contains(id) {
            return Some(EntryInfo { id: id.clone(), ..Default::default() });
        }
        let m = self.pass1(id).ok()?;
        let labels = m
            .facts
            .iter()
            .filter(|f| f.relation.as_str() == "label")
            .filter_map(|f| match f.args.get(1) {
                Some(Term::Label(l)) => Some(l.clone()),
                _ => None,
            })
            .collect();
        Some(EntryInfo {
            id: id.clone(),
            title: m.meta.get("title").and_then(|v| match v {
                Value::Content(c) => Some((**c).clone()),
                _ => None,
            }),
            kind: m.kind.clone(),
            labels,
            visibility: m.meta.get("visibility").and_then(|v| v.as_str().map(str::to_string)),
        })
    }

    fn toc(&self, _id: &EntryId) -> Vec<TocItem> {
        vec![]
    }

    fn today(&self) -> Date {
        helia_testing::test_today()
    }

    fn setting(&self, key: &str) -> Option<Value> {
        self.settings.get(key).cloned()
    }
}
