//! T6: the command runner (cache, tassert_eq!(ifaces, vec!["lo"]);meout, exit codes, output typing,
//! sandbox) and in-process externs through the runner.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{ArgType, ExternRequest, ExternResult, ExternSpec, ReturnType, RunSpec, Symbol, Value, codes};
use helia_extern::{ExternRunner, RunnerConfig, SandboxMode};
use helia_store::Store;

struct Env {
    _tmp: tempfile::TempDir,
    root: Utf8PathBuf,
    store: Store,
    log: Utf8PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(tmp.path().canonicalize().unwrap()).unwrap();
    std::fs::create_dir_all(root.join("project/bin")).unwrap();
    let store = Store::open(root.join("store")).unwrap();
    let log = root.join("spawns.log");
    Env { _tmp: tmp, root, store, log }
}

impl Env {
    fn cfg(&self) -> RunnerConfig {
        RunnerConfig {
            project_root: Some(self.root.join("project")),
            env: vec![("FAKE_EXTERN_LOG".into(), self.log.to_string())],
            sandbox: SandboxMode::PathDiscipline,
            ..Default::default()
        }
    }
    fn runner(&self) -> ExternRunner {
        ExternRunner::new(self.store.clone(), self.cfg())
    }
    fn spawns(&self) -> usize {
        std::fs::read_to_string(&self.log).map(|s| s.lines().count()).unwrap_or(0)
    }
    fn script(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let p = self.root.join("project/bin").join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn spec(name: &str, command: Vec<String>, stdout: &str, returns: ReturnType) -> ExternSpec {
    ExternSpec {
        name: name.into(),
        args: vec![("src".into(), ArgType::String)],
        returns,
        run: RunSpec::Command {
            command,
            stdout: stdout.into(),
            timeout_secs: 10,
            network: false,
            read_paths: vec![],
            files: BTreeMap::new(),
        },
        version: "1".into(),
        trusted: false,
        concurrency: None,
    }
}

fn fake(mode: &str) -> Vec<String> {
    vec![helia_testing::fake_extern_path().to_string(), mode.to_string()]
}

fn req(spec: ExternSpec, src: &str) -> ExternRequest {
    ExternRequest::new(Arc::new(spec), vec![("src".into(), Value::str(src))], Some(src.into()))
}

#[test]
fn cache_hit_does_not_spawn() {
    let e = env();
    let r = e.runner();
    let a = req(spec("fake", fake("svg"), "svg", ReturnType::Svg), "hello");
    assert!(r.cached(&a).is_none());
    let first = r.run(&a).unwrap();
    assert!(
        matches!(&first, ExternResult::Svg(s) if s.contains("<svg") && s.contains(&blake3::hash(b"hello").to_hex().to_string()))
    );
    assert_eq!(e.spawns(), 1);
    // Equal arguments: served from the store, no process.
    assert_eq!(r.run(&a).unwrap(), first);
    assert_eq!(e.spawns(), 1);
    assert_eq!(r.cached(&a), Some(first.clone()));
    // A fresh runner on the same store also hits (results persist).
    let r2 = e.runner();
    assert_eq!(r2.run(&a).unwrap(), first);
    assert_eq!(e.spawns(), 1);
    assert_eq!(r2.stats().hits.load(std::sync::atomic::Ordering::Relaxed), 1);
    // Different arguments: a miss.
    let b = req(spec("fake", fake("svg"), "svg", ReturnType::Svg), "world");
    r.run(&b).unwrap();
    assert_eq!(e.spawns(), 2);
    // The version string is part of the key.
    let mut s2 = spec("fake", fake("svg"), "svg", ReturnType::Svg);
    s2.version = "2".into();
    r.run(&req(s2, "hello")).unwrap();
    assert_eq!(e.spawns(), 3);
}

#[test]
fn store_key_mixes_in_command_path() {
    let e = env();
    let r = e.runner();
    let a = req(spec("fake", fake("svg"), "svg", ReturnType::Svg), "x");
    assert_ne!(r.store_key(&a), a.key);
    let m = ExternRequest::typst_math("x", false);
    assert_eq!(r.store_key(&m), m.key);
    // The same command name resolving to a different path changes the key.
    e.script("tool", "cat");
    let t = req(spec("tool", vec!["tool".into()], "text", ReturnType::Text), "x");
    let k1 = r.store_key(&t);
    let other = e.root.join("other-bin");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::copy(e.root.join("project/bin/tool"), other.join("tool")).unwrap();
    let r2 = ExternRunner::new(e.store.clone(), RunnerConfig { project_root: None, bin_dirs: vec![other], ..e.cfg() });
    assert_ne!(r2.store_key(&t), k1);
}

/// B-11: a project-local command is keyed by its path relative to the project
/// root and its bytes, so a copied project hits the cache and an edited script
/// misses.
#[test]
fn store_key_of_project_bin_command_is_location_independent() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    e.script("tool", "cat");
    let t = req(spec("tool", vec!["tool".into()], "text", ReturnType::Text), "x");
    let k1 = e.runner().store_key(&t);
    let copy = e.root.join("copy");
    std::fs::create_dir_all(copy.join("bin")).unwrap();
    std::fs::copy(e.root.join("project/bin/tool"), copy.join("bin/tool")).unwrap();
    std::fs::set_permissions(copy.join("bin/tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let rc = ExternRunner::new(e.store.clone(), RunnerConfig { project_root: Some(copy.clone()), ..e.cfg() });
    assert_eq!(rc.store_key(&t), k1, "a copied project must hit the cache");
    std::fs::write(copy.join("bin/tool"), "#!/bin/sh\ncat -u\n").unwrap();
    let rc = ExternRunner::new(e.store.clone(), RunnerConfig { project_root: Some(copy), ..e.cfg() });
    assert_ne!(rc.store_key(&t), k1, "an edited script must rerun");
}

#[test]
fn timeout_is_a_diagnostic() {
    let e = env();
    let r = e.runner();
    let mut s = spec("slow", fake("sleep:20000"), "svg", ReturnType::Svg);
    if let RunSpec::Command { timeout_secs, .. } = &mut s.run {
        *timeout_secs = 1;
    }
    let t = Instant::now();
    let d = r.run(&req(s, "x")).unwrap_err();
    assert_eq!(d.code, codes::E_EXTERN_TIMEOUT);
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    assert!(d.message.contains("timed out"));
}

#[test]
fn nonzero_exit_reports_stderr_and_is_not_cached() {
    let e = env();
    let r = e.runner();
    let a = req(spec("failing", fake("fail"), "svg", ReturnType::Svg), "x");
    let d = r.run(&a).unwrap_err();
    assert_eq!(d.code, codes::E_EXTERN);
    assert!(d.message.contains("exited with 3"), "{d}");
    assert!(d.notes.iter().any(|n| n.contains("boom")), "{d:?}");
    assert!(r.run(&a).is_err());
    assert_eq!(e.spawns(), 2, "failures are not cached");
    assert!(r.cached(&a).is_none());
}

#[test]
fn malformed_output_is_a_diagnostic() {
    let e = env();
    let r = e.runner();
    for (mode, stdout, ret) in [
        ("garbage", "svg", ReturnType::Svg),
        ("garbage", "text", ReturnType::Text),
        ("garbage", "html", ReturnType::Html),
        ("text", "svg", ReturnType::Svg),
        ("text", "json", ReturnType::Json),
        ("svg", "png", ReturnType::Png),
    ] {
        let d = r.run(&req(spec("bad", fake(mode), stdout, ret), mode)).unwrap_err();
        assert_eq!(d.code, codes::E_EXTERN_OUTPUT, "{mode} as {stdout}: {d}");
    }
    let d = r.run(&req(spec("bad", fake("svg"), "yaml", ReturnType::Text), "x")).unwrap_err();
    assert_eq!(d.code, codes::E_EXTERN_OUTPUT);
}

#[test]
fn output_types() {
    let e = env();
    let r = e.runner();
    let ExternResult::Text(t) = r.run(&req(spec("t", fake("text"), "text", ReturnType::Text), "abc")).unwrap() else {
        panic!()
    };
    assert_eq!(&*t, blake3::hash(b"abc").to_hex().as_str());
    let ExternResult::Json(j) = r.run(&req(spec("j", fake("json"), "json", ReturnType::Json), "abc")).unwrap() else {
        panic!()
    };
    assert_eq!(j.field("len"), Some(Value::Int(3)));
    assert_eq!(j.field("stdin"), Some(Value::str("abc")));
    let ExternResult::Html(h) = r.run(&req(spec("h", fake("html"), "html", ReturnType::Html), "<b>")).unwrap() else {
        panic!()
    };
    assert!(h.starts_with("<div"));
    let ExternResult::Png(p) = r.run(&req(spec("p", fake("png"), "png", ReturnType::Png), "x")).unwrap() else {
        panic!()
    };
    assert!(p.starts_with(b"\x89PNG"));
    let ExternResult::Asset(a) = r.run(&req(spec("a", fake("png"), "asset:png", ReturnType::Asset), "x")).unwrap()
    else {
        panic!()
    };
    assert_eq!(a.mime, "image/png");
    assert_eq!(e.store.get(&a.hash).unwrap(), &*p);
    assert!(a.url.ends_with(".png"));
    // Empty `stdout` falls back to the declared return type.
    let ExternResult::Text(_) = r.run(&req(spec("d", fake("text"), "", ReturnType::Text), "q")).unwrap() else {
        panic!()
    };
}

#[test]
fn missing_command() {
    let e = env();
    let d = e
        .runner()
        .run(&req(spec("nope", vec!["helia-no-such-tool-xyz".into()], "text", ReturnType::Text), "x"))
        .unwrap_err();
    assert_eq!(d.code, codes::E_EXTERN);
    assert!(d.message.contains("not found"));
}

#[test]
fn scratch_dir_inputs_env_and_cwd() {
    let e = env();
    e.script("probe", "echo \"cwd=$(pwd)\"; echo \"scratch=$HELIA_SCRATCH\"; ls; cat input.txt; echo; env | sort");
    let mut s = spec("probe", vec!["probe".into()], "text", ReturnType::Text);
    if let RunSpec::Command { files, .. } = &mut s.run {
        files.insert("input.txt".into(), Symbol::new("src"));
    }
    let ExternResult::Text(out) = e.runner().run(&req(s, "the declared input")).unwrap() else { panic!() };
    let cwd = out.lines().find_map(|l| l.strip_prefix("cwd=")).unwrap();
    let scratch = out.lines().find_map(|l| l.strip_prefix("scratch=")).unwrap();
    assert_eq!(cwd, scratch);
    assert!(scratch.starts_with(e.store.root().as_str()), "scratch under the store tmp dir: {scratch}");
    assert!(out.contains("\ninput.txt\n"), "only declared inputs: {out}");
    assert!(out.contains("the declared input"));
    assert!(!out.contains("CARGO"), "environment is cleared: {out}");
    assert!(out.contains("FAKE_EXTERN_LOG="), "explicit env passes");
    // The scratch dir is removed afterwards.
    assert!(!Utf8Path::new(scratch).exists());
}

#[test]
fn bad_input_file_args() {
    let e = env();
    let mut s = spec("x", fake("svg"), "svg", ReturnType::Svg);
    if let RunSpec::Command { files, .. } = &mut s.run {
        files.insert("in.txt".into(), Symbol::new("missing"));
    }
    assert_eq!(e.runner().run(&req(s, "x")).unwrap_err().code, codes::E_EXTERN_ARGS);
    let mut s = spec("x", fake("svg"), "svg", ReturnType::Svg);
    if let RunSpec::Command { files, .. } = &mut s.run {
        files.insert("../escape.txt".into(), Symbol::new("src"));
    }
    assert_eq!(e.runner().run(&req(s, "x")).unwrap_err().code, codes::E_SANDBOX);
}

#[test]
fn path_discipline_blocks_reads_outside_inputs() {
    let e = env();
    let secret_dir = e.root.join("secret");
    std::fs::create_dir_all(&secret_dir).unwrap();
    std::fs::write(secret_dir.join("s.txt"), "top secret").unwrap();
    let path = secret_dir.join("s.txt");
    let s = spec("reader", fake(&format!("read:{path}")), "text", ReturnType::Text);
    let d = e.runner().run(&req(s.clone(), "x")).unwrap_err();
    assert_eq!(d.code, codes::E_SANDBOX);
    assert_eq!(e.spawns(), 0, "rejected before spawning");
    // Declaring the directory as a read path allows it.
    let mut ok = s;
    if let RunSpec::Command { read_paths, .. } = &mut ok.run {
        read_paths.push(secret_dir.clone());
    }
    let ExternResult::Text(t) = e.runner().run(&req(ok, "x")).unwrap() else { panic!() };
    assert_eq!(&*t, "top secret");
}

fn bwrap_available() -> bool {
    helia_extern::sandbox::bwrap_path().is_some()
}

#[test]
fn bwrap_blocks_reads_path_discipline_cannot_see() {
    if !bwrap_available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let e = env();
    let secret = e.root.join("secret.txt");
    std::fs::write(&secret, "top secret").unwrap();
    // The path is hidden inside the script, so argv checks cannot catch it.
    e.script("leak", &format!("cat {secret}"));
    let s = spec("leak", vec!["leak".into()], "text", ReturnType::Text);
    // Path discipline alone lets it through (documented limitation) ...
    let ExternResult::Text(t) = e.runner().run(&req(s.clone(), "a")).unwrap() else { panic!() };
    assert_eq!(&*t, "top secret");
    // ... bubblewrap does not.
    let strict = ExternRunner::new(e.store.clone(), RunnerConfig { sandbox: SandboxMode::Strict, ..e.cfg() });
    let d = strict.run(&req(s, "b")).unwrap_err();
    assert_eq!(d.code, codes::E_EXTERN, "{d:?}");
    assert!(d.notes.iter().any(|n| n.contains("No such file")), "{d:?}");
}

#[test]
fn bwrap_runs_ordinary_externs() {
    if !bwrap_available() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let e = env();
    let cfg = RunnerConfig { sandbox: SandboxMode::Strict, env: vec![], ..e.cfg() };
    let r = ExternRunner::new(e.store.clone(), cfg);
    let out = r.run(&req(spec("fake", fake("svg"), "svg", ReturnType::Svg), "hi")).unwrap();
    assert!(matches!(out, ExternResult::Svg(_)));
    // Declared inputs are visible, the network is not.
    e.script("probe", "cat input.txt; tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' ' | tr '\\n' ' '");
    let mut s = spec("probe", vec!["probe".into()], "text", ReturnType::Text);
    if let RunSpec::Command { files, .. } = &mut s.run {
        files.insert("input.txt".into(), Symbol::new("src"));
    }
    let ExternResult::Text(t) = r.run(&req(s, "input!")).unwrap() else { panic!() };
    assert!(t.starts_with("input!"), "{t}");
    // Only loopback in a fresh network namespace.
    let ifaces: Vec<&str> = t["input!".len()..].split_whitespace().collect();
    assert!(ifaces.iter().all(|i| *i == "lo"), "{ifaces:?}");
    // Reading an undeclared host path fails under bwrap as well.
    let s = spec("reader", fake(&format!("read:{}", e.root.join("spawns.log"))), "text", ReturnType::Text);
    assert_eq!(r.run(&req(s, "x")).unwrap_err().code, codes::E_SANDBOX);
}

#[test]
fn per_extern_concurrency_limit() {
    let e = env();
    let mut s = spec("serial", fake("sleep:300"), "svg", ReturnType::Svg);
    s.concurrency = Some(1);
    let r = e.runner();
    let t = Instant::now();
    std::thread::scope(|sc| {
        for i in 0..3 {
            let r = r.clone();
            let s = s.clone();
            sc.spawn(move || r.run(&req(s, &format!("in{i}"))).unwrap());
        }
    });
    assert!(t.elapsed() >= Duration::from_millis(850), "ran concurrently: {:?}", t.elapsed());
    assert_eq!(e.spawns(), 3);
}

#[test]
fn concurrent_identical_requests_spawn_once() {
    let e = env();
    let s = spec("same", fake("sleep:200"), "svg", ReturnType::Svg);
    let r = e.runner();
    std::thread::scope(|sc| {
        for _ in 0..4 {
            let r = r.clone();
            let s = s.clone();
            sc.spawn(move || r.run(&req(s, "same input")).unwrap());
        }
    });
    assert_eq!(e.spawns(), 1);
}

#[test]
fn in_process_typst_math_is_cached() {
    let e = env();
    let r = e.runner();
    let m = ExternRequest::typst_math("a^2 + b^2 = c^2", false);
    let first = r.run(&m).unwrap();
    let ExternResult::Svg(svg) = &first else { panic!() };
    assert!(svg.contains("helia-math-svg"));
    assert_eq!(r.run(&m).unwrap(), first);
    assert_eq!(r.stats().in_process.load(std::sync::atomic::Ordering::Relaxed), 1);
    // Typst errors are diagnostics.
    let bad = ExternRequest::typst_math("#nonexistent-fn()", false);
    assert_eq!(r.run(&bad).unwrap_err().code, codes::E_TYPST);
    // Fragments.
    let frag = ExternRequest::new(ExternSpec::typst_fragment(), vec![("src".into(), Value::str("*bold* text"))], None);
    let ExternResult::Svg(f) = r.run(&frag).unwrap() else { panic!() };
    assert!(f.contains("helia-typst-svg"));
}

#[test]
fn in_process_hayagriva() {
    let e = env();
    let bib = helia_extern::Bibliography::from_bibtex(
        "@book{knuth, author={Knuth, Donald}, title={The Art of Computer Programming}, year={1968}, publisher={Addison-Wesley}}",
    )
    .unwrap();
    let r = e.runner().with_bibliography(Arc::new(bib));
    let spec = Arc::new(ExternSpec {
        name: "hayagriva".into(),
        args: vec![("keys".into(), ArgType::Json)],
        returns: ReturnType::Json,
        run: RunSpec::InProcess("hayagriva".into()),
        version: "1".into(),
        trusted: true,
        concurrency: None,
    });
    let q = ExternRequest::new(spec.clone(), vec![("keys".into(), Value::array([Value::str("knuth")]))], None);
    let ExternResult::Json(j) = r.run(&q).unwrap() else { panic!() };
    assert_eq!(j.field("labels").and_then(|l| l.field("knuth")), Some(Value::str("[1]")));
    let q = ExternRequest::new(spec, vec![("keys".into(), Value::array([Value::str("nobody")]))], None);
    assert_eq!(r.run(&q).unwrap_err().code, codes::E_CITE);
}
