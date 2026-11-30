//! The extern runner: cache lookup, concurrency limit, subprocess execution
//! in a scratch directory, output typing, and in-process externs.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{
    AssetRecord, Diagnostic, EntryId, ExternRequest, ExternResult, ExternSpec, Hash, RunSpec, Symbol, Value, codes,
};
use helia_store::Store;

use crate::bib::Bibliography;
use crate::sandbox::{self, SandboxMode};
use crate::world::{TypstOpts, TypstWorld};

/// Store namespace of extern results.
pub const STORE_NS: &str = "extern";

/// Configuration of an [`ExternRunner`].
#[derive(Clone, Debug)]
pub struct RunnerConfig {
    /// The project root; `<root>/bin` is searched for commands first and
    /// relative command paths resolve against it.
    pub project_root: Option<Utf8PathBuf>,
    /// Extra command directories searched after `<root>/bin` and before
    /// `PATH` (e.g. the base library's `bin/`).
    pub bin_dirs: Vec<Utf8PathBuf>,
    /// `[externs] allow-network`: externs declaring `network: true` get
    /// network access (bubblewrap only; path discipline cannot block it).
    pub allow_network: bool,
    /// Also allow network under the `public` profile.
    pub allow_network_public: bool,
    /// Building under the `public` profile.
    pub profile_public: bool,
    /// Global maximum of concurrently running externs.
    pub concurrency: usize,
    pub sandbox: SandboxMode,
    /// Environment variables passed through besides `PATH`, `HOME`, `LANG`.
    pub pass_env: Vec<String>,
    /// Environment variables set explicitly for every command extern.
    pub env: Vec<(String, String)>,
    /// Options for the typst world, created lazily on the first in-process
    /// typst extern unless one is supplied with [`ExternRunner::with_typst`].
    pub typst: TypstOpts,
    /// Default CSL style for the in-process `hayagriva` extern.
    pub citation_style: String,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        RunnerConfig {
            project_root: None,
            bin_dirs: vec![],
            allow_network: false,
            allow_network_public: false,
            profile_public: false,
            concurrency: 4,
            sandbox: SandboxMode::from_env(SandboxMode::PathDiscipline),
            pass_env: vec![],
            env: vec![],
            typst: TypstOpts::default(),
            citation_style: "ieee".into(),
        }
    }
}

impl RunnerConfig {
    /// Build from a project configuration.
    pub fn from_config(cfg: &helia_core::Config, profile_public: bool) -> Self {
        RunnerConfig {
            project_root: Some(cfg.root.clone()),
            allow_network: cfg.externs.allow_network,
            profile_public,
            concurrency: cfg.externs.concurrency.max(1),
            typst: TypstOpts {
                package_cache: Some(cfg.store_dir().join("typst-packages")),
                allow_network: cfg.externs.allow_network && !profile_public,
                ..TypstOpts::default()
            },
            citation_style: cfg.project.citation_style.clone(),
            ..Default::default()
        }
    }
}

/// A counting semaphore.
struct Semaphore {
    permits: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    fn new(n: usize) -> Self {
        Semaphore { permits: Mutex::new(n.max(1)), cv: Condvar::new() }
    }
    fn acquire(&self) -> Permit<'_> {
        let mut p = self.permits.lock().unwrap();
        while *p == 0 {
            p = self.cv.wait(p).unwrap();
        }
        *p -= 1;
        Permit(self)
    }
}

struct Permit<'a>(&'a Semaphore);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.permits.lock().unwrap() += 1;
        self.0.cv.notify_one();
    }
}

/// Counters for observability and tests.
#[derive(Debug, Default)]
pub struct RunnerStats {
    /// Results served from the store.
    pub hits: AtomicUsize,
    /// Subprocesses spawned.
    pub spawns: AtomicUsize,
    /// In-process renders performed.
    pub in_process: AtomicUsize,
    /// Failed runs.
    pub failures: AtomicUsize,
}

/// Runs externs with caching. `Send + Sync`; share it through an `Arc` (or
/// clone it: clones share state).
#[derive(Clone)]
pub struct ExternRunner {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    cfg: RunnerConfig,
    global: Semaphore,
    per_spec: Mutex<HashMap<Symbol, Arc<Semaphore>>>,
    in_flight: Mutex<HashMap<Hash, Arc<Mutex<()>>>>,
    typst: OnceLock<TypstWorld>,
    bib: OnceLock<Arc<Bibliography>>,
    stats: RunnerStats,
    counter: AtomicU64,
    /// Content hashes of project-/base-local command files, by path, with
    /// the (mtime, length) they were computed for.
    script_hashes: Mutex<HashMap<PathBuf, ScriptStamp>>,
}

/// (mtime, length, content hash) of a command file.
type ScriptStamp = (Option<std::time::SystemTime>, u64, Hash);

impl std::fmt::Debug for ExternRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternRunner").field("cfg", &self.inner.cfg).finish()
    }
}

/// How a command resolved.
#[derive(Clone, Debug)]
enum Resolved {
    Command(PathBuf),
    Missing(String),
    InProcess,
}

impl ExternRunner {
    pub fn new(store: Store, cfg: RunnerConfig) -> Self {
        ExternRunner {
            inner: Arc::new(Inner {
                store,
                global: Semaphore::new(cfg.concurrency),
                cfg,
                per_spec: Mutex::new(HashMap::new()),
                in_flight: Mutex::new(HashMap::new()),
                typst: OnceLock::new(),
                bib: OnceLock::new(),
                stats: RunnerStats::default(),
                counter: AtomicU64::new(0),
                script_hashes: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Use an existing typst world for in-process externs (must be called
    /// before the first typst extern runs; later calls are ignored).
    pub fn with_typst(self, world: TypstWorld) -> Self {
        let _ = self.inner.typst.set(world);
        self
    }

    /// Provide the bibliography for the in-process `hayagriva` extern.
    pub fn with_bibliography(self, bib: Arc<Bibliography>) -> Self {
        let _ = self.inner.bib.set(bib);
        self
    }

    /// The typst world (created on first use).
    pub fn typst(&self) -> &TypstWorld {
        self.inner.typst.get_or_init(|| TypstWorld::new(self.inner.cfg.typst.clone()))
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn config(&self) -> &RunnerConfig {
        &self.inner.cfg
    }

    pub fn stats(&self) -> &RunnerStats {
        &self.inner.stats
    }

    /// Store key: `req.key` for in-process externs. For commands,
    /// `blake3(req.key ‖ command)`, where `command` is, for a file under the
    /// project root or in one of the extra bin dirs (the base library's
    /// `bin/`), its location relative to that directory plus the hash of its
    /// bytes, so a copied or moved project (or a relocated base library) hits
    /// the cache and an edited script reruns; otherwise (`PATH`, absolute
    /// paths elsewhere) the resolved absolute path.
    pub fn store_key(&self, req: &ExternRequest) -> Hash {
        match self.resolve(&req.spec) {
            Resolved::InProcess => req.key,
            Resolved::Command(p) => match self.local_command_id(&p) {
                Some(id) => Hash::of_parts([req.key.as_bytes().as_slice(), b"local:", id.as_bytes()]),
                None => Hash::of_parts([req.key.as_bytes().as_slice(), p.as_os_str().as_encoded_bytes()]),
            },
            Resolved::Missing(name) => Hash::of_parts([req.key.as_bytes().as_slice(), b"missing:", name.as_bytes()]),
        }
    }

    /// Location-independent identity of a command file under the project
    /// root or an extra bin dir: `forest:<rel>#<hash>` / `bin:<rel>#<hash>`.
    fn local_command_id(&self, p: &std::path::Path) -> Option<String> {
        let cfg = &self.inner.cfg;
        let (tag, rel) = cfg
            .project_root
            .iter()
            .map(|r| ("forest", r))
            .chain(cfg.bin_dirs.iter().map(|d| ("bin", d)))
            .find_map(|(tag, d)| Some((tag, p.strip_prefix(d.as_std_path()).ok()?)))?;
        let meta = std::fs::metadata(p).ok()?;
        let stamp = (meta.modified().ok(), meta.len());
        let mut memo = self.inner.script_hashes.lock().unwrap();
        let h = match memo.get(p) {
            Some((m, l, h)) if (*m, *l) == stamp => *h,
            _ => {
                let h = Hash::of(&std::fs::read(p).ok()?);
                memo.insert(p.to_owned(), (stamp.0, stamp.1, h));
                h
            }
        };
        Some(format!("{tag}:{}#{h}", rel.to_string_lossy()))
    }

    /// Cached result, if any. Never spawns.
    pub fn cached(&self, req: &ExternRequest) -> Option<ExternResult> {
        let bytes = self.inner.store.get_keyed(STORE_NS, &self.store_key(req))?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Return the cached result or run the extern (respecting the global and
    /// per-extern concurrency limits) and cache a successful result.
    /// Failures are not cached.
    pub fn run(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        let key = self.store_key(req);
        if let Some(r) = self.lookup(&key) {
            self.inner.stats.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(r);
        }
        // One run per key at a time; later callers see the cached result.
        let slot = self.inner.in_flight.lock().unwrap().entry(key).or_default().clone();
        let _guard = slot.lock().unwrap();
        if let Some(r) = self.lookup(&key) {
            self.inner.stats.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(r);
        }
        let result = {
            let spec_sem = {
                let limit = req.spec.concurrency.unwrap_or(self.inner.cfg.concurrency);
                self.inner
                    .per_spec
                    .lock()
                    .unwrap()
                    .entry(req.spec.name.clone())
                    .or_insert_with(|| Arc::new(Semaphore::new(limit)))
                    .clone()
            };
            let _p1 = spec_sem.acquire();
            let _p2 = self.inner.global.acquire();
            self.execute(req)
        };
        self.inner.in_flight.lock().unwrap().remove(&key);
        match result {
            Ok(r) => {
                let bytes = serde_json::to_vec(&r).expect("extern results serialize");
                self.inner
                    .store
                    .put_keyed(STORE_NS, &key, &bytes)
                    .map_err(|e| Diagnostic::error(codes::E_IO, format!("writing extern result to the store: {e}")))?;
                Ok(r)
            }
            Err(d) => {
                self.inner.stats.failures.fetch_add(1, Ordering::Relaxed);
                Err(d)
            }
        }
    }

    fn lookup(&self, key: &Hash) -> Option<ExternResult> {
        let bytes = self.inner.store.get_keyed(STORE_NS, key)?;
        serde_json::from_slice(&bytes).ok()
    }

    fn search_dirs(&self) -> Vec<Utf8PathBuf> {
        let mut v = Vec::new();
        if let Some(r) = &self.inner.cfg.project_root {
            v.push(r.join("bin"));
        }
        v.extend(self.inner.cfg.bin_dirs.iter().cloned());
        v
    }

    fn resolve(&self, spec: &ExternSpec) -> Resolved {
        let RunSpec::Command { command, .. } = &spec.run else { return Resolved::InProcess };
        let Some(name) = command.first() else { return Resolved::Missing(String::new()) };
        if name.contains('/') {
            let p = Utf8Path::new(name);
            let p = match (&self.inner.cfg.project_root, p.is_relative()) {
                (Some(root), true) => root.join(p),
                _ => p.to_owned(),
            };
            return if sandbox::is_executable(p.as_std_path()) {
                Resolved::Command(p.into_std_path_buf())
            } else {
                Resolved::Missing(name.clone())
            };
        }
        for d in self.search_dirs() {
            let p = d.join(name);
            if sandbox::is_executable(p.as_std_path()) {
                return Resolved::Command(p.into_std_path_buf());
            }
        }
        match sandbox::which(name, std::env::var_os("PATH").as_deref()) {
            Some(p) => Resolved::Command(p),
            None => Resolved::Missing(name.clone()),
        }
    }

    fn execute(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        match &req.spec.run {
            RunSpec::InProcess(name) => {
                self.inner.stats.in_process.fetch_add(1, Ordering::Relaxed);
                self.in_process(name.as_str(), req)
            }
            RunSpec::Command { .. } => self.run_command(req),
        }
    }

    fn in_process(&self, name: &str, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        let name_s = &req.spec.name;
        let str_arg = |k: &str| -> Result<String, Diagnostic> {
            match req.arg(k) {
                Some(Value::Str(s)) => Ok(s.to_string()),
                Some(Value::Content(c)) => Ok(c.plain_text()),
                Some(other) => Err(Diagnostic::error(
                    codes::E_EXTERN_ARGS,
                    format!("extern {name_s}: argument `{k}` must be a string, got {}", other.type_tag().name()),
                )),
                None => {
                    Err(Diagnostic::error(codes::E_EXTERN_ARGS, format!("extern {name_s}: missing argument `{k}`")))
                }
            }
        };
        match name {
            "typst-math" => {
                let block = req.arg("block").is_some_and(|v| v.is_true());
                if req.arg("mathml").is_some_and(|v| v.is_true()) {
                    return self.typst().render_math_html(&str_arg("src")?, block, true).map(|m| match m {
                        crate::MathMarkup::MathMl(s) => ExternResult::Html(s.into()),
                        crate::MathMarkup::Svg(s) => ExternResult::Svg(s.into()),
                    });
                }
                self.typst().render_math(&str_arg("src")?, block).map(|s| ExternResult::Svg(s.into()))
            }
            "typst" => self.typst().render_fragment(&str_arg("src")?).map(|s| ExternResult::Svg(s.into())),
            // Programmatic animation scenes (`@base/scene`): compile the scene
            // value and render one frame (plus the client JSON for HTML).
            "helia-scene" => {
                let spec = req.arg("spec").ok_or_else(|| {
                    Diagnostic::error(codes::E_EXTERN_ARGS, format!("extern {name_s}: missing argument `spec`"))
                })?;
                let data = req.arg("data").is_some_and(|v| v.is_true());
                helia_scene::render_request(spec, req.arg("frame"), req.arg("target"), data, &SceneHost(self.typst()))
                    .map(|s| ExternResult::Svg(s.into()))
                    .map_err(|e| Diagnostic::error(codes::E_EXTERN, format!("scene: {e}")))
            }
            "hayagriva" => {
                let bib = self.inner.bib.get().ok_or_else(|| {
                    Diagnostic::error(codes::E_CITE, "no bibliography configured for the hayagriva extern")
                })?;
                let keys: Vec<EntryId> = match req.arg("keys") {
                    Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(EntryId::new)).collect(),
                    Some(Value::Str(s)) => vec![EntryId::new(&**s)],
                    _ => bib.keys(),
                };
                let style = match req.arg("style") {
                    Some(Value::Str(s)) => s.to_string(),
                    _ => self.inner.cfg.citation_style.clone(),
                };
                let f = bib.format(&keys, &style)?;
                let json = serde_json::json!({
                    "labels": f.labels.iter().map(|(k, v)| (k.to_string(), serde_json::Value::from(v.clone()))).collect::<serde_json::Map<_, _>>(),
                    "references": f.references.iter().map(|(k, c)| serde_json::json!({"key": k.as_str(), "text": c.plain_text()})).collect::<Vec<_>>(),
                });
                Ok(ExternResult::Json(Value::from_json(&json)))
            }
            other => Err(Diagnostic::error(codes::E_EXTERN, format!("unknown in-process extern {other:?}"))),
        }
    }

    fn network_allowed(&self, requested: bool) -> bool {
        let c = &self.inner.cfg;
        requested && c.allow_network && (!c.profile_public || c.allow_network_public)
    }

    fn run_command(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        let RunSpec::Command { command, stdout, timeout_secs, network, read_paths, files } = &req.spec.run else {
            unreachable!()
        };
        let name = &req.spec.name;
        let exe = match self.resolve(&req.spec) {
            Resolved::Command(p) => p,
            Resolved::Missing(n) => {
                return Err(Diagnostic::error(
                    codes::E_EXTERN,
                    format!("extern {name}: command {n:?} not found in the project's bin/ or on PATH"),
                ));
            }
            Resolved::InProcess => unreachable!(),
        };
        let mode = self.sandbox_mode();
        let bwrap = match mode {
            SandboxMode::PathDiscipline => None,
            SandboxMode::Auto => sandbox::bwrap_path(),
            SandboxMode::Strict => Some(sandbox::bwrap_path().ok_or_else(|| {
                Diagnostic::error(
                    codes::E_SANDBOX,
                    format!("extern {name}: strict sandbox requested but bwrap is unavailable"),
                )
            })?),
        };

        // Scratch directory with only the declared inputs.
        let tmp =
            self.inner.store.tmp_dir().map_err(|e| Diagnostic::error(codes::E_IO, format!("store tmp dir: {e}")))?;
        let n = self.inner.counter.fetch_add(1, Ordering::Relaxed);
        let scratch = tmp.join(format!("extern-{}-{}-{n}", &req.key.to_hex()[..12], std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).map_err(|e| Diagnostic::error(codes::E_IO, format!("{scratch}: {e}")))?;
        let scratch = Utf8PathBuf::from_path_buf(
            std::fs::canonicalize(&scratch).map_err(|e| Diagnostic::error(codes::E_IO, format!("{scratch}: {e}")))?,
        )
        .map_err(|_| Diagnostic::error(codes::E_IO, "non-UTF-8 scratch path"))?;
        let _cleanup = RemoveOnDrop(scratch.clone());
        for (fname, arg) in files {
            let rel = Utf8Path::new(fname);
            if rel.is_absolute() || rel.components().any(|c| matches!(c, camino::Utf8Component::ParentDir)) {
                return Err(Diagnostic::error(
                    codes::E_SANDBOX,
                    format!("extern {name}: input file name {fname:?} escapes the scratch directory"),
                ));
            }
            let bytes = self.file_bytes(name, arg, req)?;
            let dst = scratch.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| Diagnostic::error(codes::E_IO, format!("{parent}: {e}")))?;
            }
            std::fs::write(&dst, bytes).map_err(|e| Diagnostic::error(codes::E_IO, format!("{dst}: {e}")))?;
        }

        let args: Vec<String> = command[1..].to_vec();
        sandbox::check_args(&args, &scratch, read_paths)
            .map_err(|d| Diagnostic { message: format!("extern {name}: {}", d.message), ..d })?;

        let net = self.network_allowed(*network);
        let mut cmd = match bwrap {
            Some(bw) => {
                let exe_dir = exe.parent().map(|p| p.to_path_buf()).into_iter();
                let canon = std::fs::canonicalize(&exe).ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
                let mut extra: Vec<PathBuf> = exe_dir.chain(canon).collect();
                extra.extend(self.search_dirs().into_iter().map(|d| d.into_std_path_buf()));
                let argv = sandbox::bwrap_args(bw, &scratch, read_paths, &extra, net);
                let mut c = Command::new(&argv[0]);
                c.args(&argv[1..]).arg("--").arg(&exe).args(&args);
                c
            }
            None => {
                let mut c = Command::new(&exe);
                c.args(&args);
                c
            }
        };
        cmd.current_dir(&scratch).env_clear();
        let mut path_var: Vec<PathBuf> = self.search_dirs().into_iter().map(|d| d.into_std_path_buf()).collect();
        if let Some(p) = std::env::var_os("PATH") {
            path_var.extend(std::env::split_paths(&p));
        }
        if let Ok(p) = std::env::join_paths(path_var) {
            cmd.env("PATH", p);
        }
        for k in ["HOME", "LANG"].iter().map(|s| s.to_string()).chain(self.inner.cfg.pass_env.iter().cloned()) {
            if let Some(bare) = k.strip_prefix(helia_core::naming::ENV_PREFIX) {
                // `HELIA_X` (else the pre-rename `FX_X`) reaches the extern under
                // both names, so scripts written for either keep working.
                if let Some(v) = helia_core::naming::env_var_os(&k) {
                    cmd.env(format!("{}{bare}", helia_core::naming::LEGACY_ENV_PREFIX), &v);
                    cmd.env(k, v);
                }
            } else if let Some(v) = std::env::var_os(&k) {
                cmd.env(k, v);
            }
        }
        for (k, v) in &self.inner.cfg.env {
            cmd.env(k, v);
        }
        cmd.env("HELIA_SCRATCH", scratch.as_str());
        cmd.env("FX_SCRATCH", scratch.as_str()); // pre-rename name, for older scripts
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        self.inner.stats.spawns.fetch_add(1, Ordering::Relaxed);
        let mut child = cmd.spawn().map_err(|e| {
            Diagnostic::error(codes::E_EXTERN, format!("extern {name}: cannot spawn {}: {e}", exe.display()))
        })?;
        let stdin_data = req.stdin.as_deref().unwrap_or("").as_bytes().to_vec();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&stdin_data);
        });
        let mut out_pipe = child.stdout.take().unwrap();
        let mut err_pipe = child.stderr.take().unwrap();
        let (out_tx, out_rx) = std::sync::mpsc::channel();
        let (err_tx, err_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out_pipe.read_to_end(&mut b);
            let _ = out_tx.send(b);
        });
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = err_pipe.read_to_end(&mut b);
            let _ = err_tx.send(b);
        });
        let timeout = Duration::from_secs((*timeout_secs).max(1));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() >= timeout => {
                    kill_group(&mut child);
                    let _ = child.wait();
                    return Err(Diagnostic::error(
                        codes::E_EXTERN_TIMEOUT,
                        format!("extern {name} timed out after {:.1}s", timeout.as_secs_f64()),
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => return Err(Diagnostic::error(codes::E_EXTERN, format!("extern {name}: {e}"))),
            }
        };
        let _ = writer.join();
        // Grandchildren could keep the pipes open; do not wait forever.
        let grace = Duration::from_secs(5);
        let out = out_rx.recv_timeout(grace).unwrap_or_default();
        let err = err_rx.recv_timeout(grace).unwrap_or_default();
        if !status.success() {
            let tail = stderr_tail(&err);
            let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "a signal".into());
            let mut d = Diagnostic::error(codes::E_EXTERN, format!("extern {name} exited with {code}"));
            if !tail.is_empty() {
                d = d.with_note(format!("stderr:\n{tail}"));
            }
            return Err(d);
        }
        let mode = if stdout.is_empty() { default_stdout(&req.spec) } else { stdout.clone() };
        self.type_output(name, &mode, out)
    }

    fn sandbox_mode(&self) -> SandboxMode {
        self.inner.cfg.sandbox
    }

    fn file_bytes(&self, name: &Symbol, arg: &Symbol, req: &ExternRequest) -> Result<Vec<u8>, Diagnostic> {
        let bad = |m: String| Diagnostic::error(codes::E_EXTERN_ARGS, format!("extern {name}: {m}"));
        let v = req.arg(arg.as_str()).ok_or_else(|| bad(format!("input file refers to missing argument `{arg}`")))?;
        match v {
            Value::Str(s) => Ok(s.as_bytes().to_vec()),
            Value::Content(c) => Ok(c.plain_text().into_bytes()),
            Value::Record(_) | Value::Dict(_) => {
                if let Some(Value::Str(h)) = v.field("hash")
                    && let Some(hash) = Hash::from_hex(&h)
                    && let Some(b) = self.inner.store.get(&hash)
                {
                    return Ok(b);
                }
                if let Some(Value::Str(t)) = v.field("text") {
                    return Ok(t.as_bytes().to_vec());
                }
                Err(bad(format!("argument `{arg}` has no `text` field and no stored `hash`")))
            }
            other => Err(bad(format!(
                "argument `{arg}` must be a string to be written as a file, got {}",
                other.type_tag().name()
            ))),
        }
    }

    fn type_output(&self, name: &Symbol, mode: &str, out: Vec<u8>) -> Result<ExternResult, Diagnostic> {
        let bad = |m: &str| Diagnostic::error(codes::E_EXTERN_OUTPUT, format!("extern {name}: {m}"));
        let text = |out: Vec<u8>| String::from_utf8(out).map_err(|_| bad("output is not valid UTF-8"));
        match mode {
            "svg" => {
                let s = text(out)?;
                if !s.contains("<svg") {
                    return Err(bad("output is not an SVG document (no `<svg` element)"));
                }
                Ok(ExternResult::Svg(s.into()))
            }
            "html" => Ok(ExternResult::Html(text(out)?.into())),
            "text" => Ok(ExternResult::Text(text(out)?.into())),
            "json" => {
                let s = text(out)?;
                let j: serde_json::Value =
                    serde_json::from_str(&s).map_err(|e| bad(&format!("invalid JSON output: {e}")))?;
                Ok(ExternResult::Json(Value::from_json(&j)))
            }
            "png" => {
                if !out.starts_with(b"\x89PNG\r\n\x1a\n") {
                    return Err(bad("output is not a PNG image"));
                }
                Ok(ExternResult::Png(out.into()))
            }
            m if m.starts_with("asset") => {
                let ext = m.strip_prefix("asset:").filter(|e| !e.is_empty()).unwrap_or("bin");
                let hash =
                    self.inner.store.put(&out).map_err(|e| Diagnostic::error(codes::E_IO, format!("store: {e}")))?;
                Ok(ExternResult::Asset(AssetRecord {
                    name: format!("{}.{ext}", hash.to_hex()),
                    hash,
                    mime: mime_for(ext).into(),
                    size: out.len() as u64,
                    url: format!("/assets/{}.{ext}", hash.to_hex()),
                }))
            }
            other => Err(bad(&format!("unknown stdout type {other:?}"))),
        }
    }
}

fn default_stdout(spec: &ExternSpec) -> String {
    match spec.returns {
        helia_core::ReturnType::Svg => "svg",
        helia_core::ReturnType::Html => "html",
        helia_core::ReturnType::Text => "text",
        helia_core::ReturnType::Json => "json",
        helia_core::ReturnType::Png => "png",
        helia_core::ReturnType::Asset => "asset",
    }
    .into()
}

/// MIME type for a file extension (the common ones externs produce).
pub fn mime_for(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "html" | "htm" => "text/html",
        "txt" => "text/plain",
        "json" => "application/json",
        "js" => "text/javascript",
        "css" => "text/css",
        _ => "application/octet-stream",
    }
}

fn stderr_tail(err: &[u8]) -> String {
    let s = String::from_utf8_lossy(err);
    let lines: Vec<&str> = s.trim_end().lines().collect();
    let start = lines.len().saturating_sub(20);
    let mut t = lines[start..].join("\n");
    if t.len() > 4000 {
        t = t[t.len() - 4000..].to_string();
    }
    t
}

fn kill_group(child: &mut std::process::Child) {
    // The child leads its own process group; kill the whole group so
    // grandchildren (shell pipelines, bwrap) die too.
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
}

struct RemoveOnDrop(Utf8PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Typst rendering for `helia-scene` (math, text and code in scenes).
struct SceneHost<'a>(&'a TypstWorld);

impl helia_scene::Host for SceneHost<'_> {
    fn math(&self, src: &str, block: bool) -> Result<String, String> {
        self.0.render_math(src, block).map_err(|d| d.message.to_string())
    }
    fn fragment(&self, src: &str) -> Result<String, String> {
        self.0.render_fragment(src).map_err(|d| d.message.to_string())
    }
}
