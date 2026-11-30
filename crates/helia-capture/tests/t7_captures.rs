//! T7: captures from plain paths, git, jujutsu and remote repositories.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_capture::{Capturer, SourceKind, detect};
use helia_core::config::CapturesSection;
use helia_core::{CaptureRecord, CaptureRequest, CaptureSource, Diagnostic, Hash, Selector, codes};
use helia_store::Store;
use helia_testing::run_script;

struct Env {
    _tmp: tempfile::TempDir,
    base: Utf8PathBuf,
    project: Utf8PathBuf,
    cap: Capturer,
}

fn env_with(cfg: CapturesSection) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let base = Utf8PathBuf::from_path_buf(tmp.path().canonicalize().unwrap()).unwrap();
    let project = base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let store = Store::open(project.join(".store")).unwrap();
    let cap = Capturer::new(store, project.clone(), cfg);
    Env { _tmp: tmp, base, project, cap }
}

fn env() -> Env {
    env_with(CapturesSection::default())
}

fn req(source: &str, path: &str, rev: Option<&str>) -> CaptureRequest {
    CaptureRequest {
        source: CaptureSource(source.into()),
        path: path.into(),
        rev: rev.map(Into::into),
        selector: Selector::default(),
        lang: None,
    }
}

fn with_sel(mut r: CaptureRequest, sel: Selector) -> CaptureRequest {
    r.selector = sel;
    r
}

fn git_repo(dir: &Utf8Path) -> (String, String) {
    let out = run_script("make-git-repo.sh", &[dir.as_str()]);
    let (a, b) = out.split_once(' ').unwrap();
    (a.to_string(), b.to_string())
}

fn jj_repo(dir: &Utf8Path) -> (String, String) {
    let out = run_script("make-jj-repo.sh", &[dir.as_str()]);
    let last = out.lines().last().unwrap();
    let (a, b) = last.split_once(' ').unwrap();
    (a.to_string(), b.to_string())
}

fn sh(prog: &str, dir: &Utf8Path, args: &[&str]) -> String {
    let out = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "helia")
        .env("GIT_AUTHOR_EMAIL", "helia@example.net")
        .env("GIT_COMMITTER_NAME", "helia")
        .env("GIT_COMMITTER_EMAIL", "helia@example.net")
        .env("JJ_CONFIG", "/dev/null")
        .env("JJ_USER", "helia")
        .env("JJ_EMAIL", "helia@example.net")
        .output()
        .unwrap();
    assert!(out.status.success(), "{prog} {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn assert_capture_err(r: Result<CaptureRecord, Diagnostic>, needle: &str) -> Diagnostic {
    let e = r.expect_err("expected E-CAPTURE");
    assert_eq!(e.code, codes::E_CAPTURE, "{e}");
    assert!(e.span.is_none(), "helia-capture diagnostics carry no span");
    assert!(e.message.contains(needle), "message {:?} should contain {needle:?}", e.message);
    e
}

const SIX: &str = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\n";
const FIVE: &str = "line 1\nline 2\nline 3\nline 4\nline 5\n";

// ------------------------------------------------------------------ path

#[test]
fn plain_path_relative_to_project_root() {
    let e = env();
    let dir = e.project.join("code");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.py"), "print(1)\nprint(2)\n").unwrap();
    assert_eq!(detect(&CaptureSource("code".into()), &e.project), SourceKind::Path);

    let r = e.cap.resolve(&req("code", "a.py", None)).unwrap();
    assert_eq!(&*r.text, "print(1)\nprint(2)\n");
    assert_eq!(r.hash, Hash::of(b"print(1)\nprint(2)\n"));
    assert_eq!(r.commit, None);
    assert_eq!(r.stale, Some(false));
    assert_eq!(r.lang.as_deref(), Some("python"));
    assert_eq!(r.start_line, 1);
    assert_eq!(r.url.as_deref(), Some(format!("file://{}", dir.join("a.py")).as_str()));
    assert_eq!(e.cap.store().get_string(&r.hash).as_deref(), Some("print(1)\nprint(2)\n"), "snapshotted");

    // Explicit lang wins; content edits show up.
    std::fs::write(dir.join("a.py"), "print(3)\n").unwrap();
    let mut q = req("code", "a.py", None);
    q.lang = Some("text".into());
    let r2 = e.cap.resolve(&q).unwrap();
    assert_eq!(&*r2.text, "print(3)\n");
    assert_eq!(r2.lang.as_deref(), Some("text"));
}

#[test]
fn plain_path_rejects_rev() {
    let e = env();
    std::fs::create_dir_all(e.base.join("p")).unwrap();
    std::fs::write(e.base.join("p/x.rs"), "fn main() {}\n").unwrap();
    assert_capture_err(e.cap.resolve(&req(e.base.join("p").as_str(), "x.rs", Some("abc1234"))), "not a git or jujutsu");
}

#[test]
fn tilde_is_expanded() {
    // `~` alone resolves to $HOME, which must exist; the capture of a
    // missing file under it fails with a path mentioning HOME.
    let e = env();
    let home = std::env::var("HOME").unwrap();
    let err = e.cap.resolve(&req("~", "definitely-not-here-helia-capture.txt", None)).unwrap_err();
    assert!(err.message.contains(&home), "{}", err.message);
}

// ------------------------------------------------------------------ git

#[test]
fn git_working_tree() {
    let e = env();
    let repo = e.base.join("g");
    git_repo(&repo);
    assert_eq!(detect(&CaptureSource(repo.to_string()), &e.project), SourceKind::Git);
    let q = req(repo.as_str(), "src/Main.agda", None);
    let r = e.cap.resolve(&q).unwrap();
    assert_eq!(&*r.text, SIX);
    assert_eq!(r.commit, None);
    assert_eq!(r.stale, Some(false));
    assert_eq!(r.lang.as_deref(), Some("agda"));
    // Uncommitted edits are captured.
    std::fs::write(repo.join("src/Main.agda"), "edited\n").unwrap();
    assert_eq!(&*e.cap.resolve(&q).unwrap().text, "edited\n");
    // A subdirectory of the repo is detected as git too.
    assert_eq!(detect(&CaptureSource(repo.join("src").to_string()), &e.project), SourceKind::Git);
}

#[test]
fn git_pinned_commit_and_tag() {
    let e = env();
    let repo = e.base.join("g");
    let (c1, c2) = git_repo(&repo);
    let r1 = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", Some(&c1))).unwrap();
    assert_eq!(&*r1.text, FIVE);
    assert_eq!(r1.commit.as_deref(), Some(c1.as_str()));
    assert_eq!(r1.rev.as_deref(), Some(c1.as_str()));
    assert_eq!(r1.stale, Some(true), "working copy has a sixth line");
    assert_eq!(r1.hash, Hash::of(FIVE.as_bytes()));

    let tag = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", Some("v1"))).unwrap();
    assert_eq!(tag.commit.as_deref(), Some(c1.as_str()), "rev resolves to a full sha");
    let short = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", Some(&c1[..8]))).unwrap();
    assert_eq!(short.commit.as_deref(), Some(c1.as_str()));

    let q2 = req(repo.as_str(), "src/Main.agda", Some(&c2));
    let r2 = e.cap.resolve(&q2).unwrap();
    assert_eq!(&*r2.text, SIX);
    assert_eq!(r2.stale, Some(false));
    std::fs::write(repo.join("src/Main.agda"), "changed\n").unwrap();
    let r2b = e.cap.resolve(&q2).unwrap();
    assert_eq!(r2b.stale, Some(true), "stale after modifying the working copy");
    assert_eq!(&*r2b.text, SIX, "pinned text unaffected");

    // Subdirectory source: the path is relative to it, the commit path to the root.
    let sub = e.cap.resolve(&req(repo.join("src").as_str(), "Main.agda", Some(&c1))).unwrap();
    assert_eq!(&*sub.text, FIVE);
}

#[test]
fn git_pinned_resolution_is_cached_forever() {
    let e = env();
    let repo = e.base.join("g");
    let (c1, _) = git_repo(&repo);
    let q = req(repo.as_str(), "src/Main.agda", Some("v1"));
    let r = e.cap.resolve(&q).unwrap();
    // Break git (the repo directory stays): the cached resolution never runs git again.
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let again = e.cap.resolve(&q).unwrap();
    assert_eq!(again.commit.as_deref(), Some(c1.as_str()));
    assert_eq!(again.text, r.text);
    assert_eq!(again.hash, r.hash);
}

#[test]
fn git_errors() {
    let e = env();
    let repo = e.base.join("g");
    git_repo(&repo);
    let s = repo.as_str();
    assert_capture_err(e.cap.resolve(&req(s, "src/Main.agda", Some("nope"))), "cannot resolve revision `nope`");
    assert_capture_err(e.cap.resolve(&req(s, "missing.txt", Some("v1"))), "cannot read `missing.txt`");
    assert_capture_err(e.cap.resolve(&req(s, "../outside", Some("v1"))), "escapes the repository");
    assert_capture_err(e.cap.resolve(&req(s, "src/Main.agda", Some("-x"))), "invalid capture revision");
    assert_capture_err(e.cap.resolve(&req(s, "/etc/passwd", None)), "must be relative");
    assert_capture_err(e.cap.resolve(&req(s, "missing.txt", None)), "not found");
    std::fs::write(repo.join("bin.dat"), [0xff, 0xfe, 0x00]).unwrap();
    assert_capture_err(e.cap.resolve(&req(s, "bin.dat", None)), "not UTF-8");
}

// ------------------------------------------------------------------ jj

#[test]
fn jj_change_id_follows_rewrites() {
    let e = env();
    let repo = e.base.join("j");
    let (change, commit) = jj_repo(&repo);
    assert_eq!(detect(&CaptureSource(repo.to_string()), &e.project), SourceKind::Jj);
    let q = req(repo.as_str(), "src/Main.agda", Some(&change));
    let r1 = e.cap.resolve(&q).unwrap();
    assert_eq!(r1.commit.as_deref(), Some(commit.as_str()));
    assert_eq!(&*r1.text, "line 1\nline 2\nline 3\n");
    assert_eq!(r1.stale, Some(false), "working copy equals the change");
    let fp1 = e.cap.fingerprint(&q).unwrap();

    // Rewrite the change: same change ID, new commit.
    sh("jj", &repo, &["describe", "-r", &change, "-m", "one, reworded"]);
    let r2 = e.cap.resolve(&q).unwrap();
    assert_eq!(r2.rev, r1.rev, "rev does not change");
    assert_ne!(r2.commit, r1.commit, "commit changes after the rewrite");
    assert_eq!(r2.hash, r1.hash, "content unchanged");
    assert_ne!(e.cap.fingerprint(&q).unwrap(), fp1, "dependency is the commit");

    // Rebase onto a new parent that adds another file: the commit moves again.
    sh("jj", &repo, &["new", "root()", "-m", "base"]);
    std::fs::write(repo.join("other.txt"), "x\n").unwrap();
    sh("jj", &repo, &["status"]); // snapshot
    sh("jj", &repo, &["rebase", "-r", &change, "-d", "@"]);
    let r3 = e.cap.resolve(&q).unwrap();
    assert_ne!(r3.commit, r2.commit);
    assert_eq!(r3.rev, r1.rev);
    assert_eq!(&*r3.text, "line 1\nline 2\nline 3\n");
}

#[test]
fn jj_working_copy_and_stale() {
    let e = env();
    let repo = e.base.join("j");
    let (change, _) = jj_repo(&repo);
    let unpinned = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", None)).unwrap();
    assert_eq!(unpinned.commit, None);
    assert_eq!(&*unpinned.text, "line 1\nline 2\nline 3\n");

    std::fs::write(repo.join("src/Main.agda"), "line 1\nCHANGED\n").unwrap();
    let pinned = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", Some(&change))).unwrap();
    assert_eq!(pinned.stale, Some(true));
    assert_eq!(&*pinned.text, "line 1\nline 2\nline 3\n");
    let unpinned = e.cap.resolve(&req(repo.as_str(), "src/Main.agda", None)).unwrap();
    assert_eq!(&*unpinned.text, "line 1\nCHANGED\n");
    assert_eq!(unpinned.stale, Some(false));

    assert_capture_err(e.cap.resolve(&req(repo.as_str(), "src/Main.agda", Some("zzzznotachange"))), "cannot resolve");
}

// ------------------------------------------------------------------ hermeticity

#[test]
fn snapshots_survive_repository_deletion() {
    let e = env();
    let g = e.base.join("g");
    let j = e.base.join("j");
    let (c1, _) = git_repo(&g);
    let (change, commit) = jj_repo(&j);
    let reqs = [
        req(g.as_str(), "src/Main.agda", Some(&c1)),
        req(g.as_str(), "src/Main.agda", None),
        req(j.as_str(), "src/Main.agda", Some(&change)),
        with_sel(req(j.as_str(), "src/Main.agda", None), Selector { lines: Some((2, 3)), ..Default::default() }),
    ];
    let before: Vec<_> = reqs.iter().map(|q| e.cap.resolve(q).unwrap()).collect();
    std::fs::remove_dir_all(&g).unwrap();
    std::fs::remove_dir_all(&j).unwrap();
    for (q, b) in reqs.iter().zip(&before) {
        let a = e.cap.resolve(q).unwrap();
        assert_eq!(a.text, b.text);
        assert_eq!(a.hash, b.hash);
        assert_eq!(a.commit, b.commit);
        assert_eq!(a.start_line, b.start_line);
        assert_eq!(a.stale, None, "repository absent");
        e.cap.fingerprint(q).unwrap();
    }
    assert_eq!(before[2].commit.as_deref(), Some(commit.as_str()));
    assert_capture_err(e.cap.resolve(&req(g.as_str(), "src/Main.agda", Some("v2"))), "no snapshot");
}

#[test]
fn deleted_unpinned_file_is_stale_snapshot() {
    let e = env();
    let dir = e.base.join("p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.hs"), "main = pure ()\n").unwrap();
    let q = req(dir.as_str(), "f.hs", None);
    e.cap.resolve(&q).unwrap();
    std::fs::remove_file(dir.join("f.hs")).unwrap();
    let r = e.cap.resolve(&q).unwrap();
    assert_eq!(&*r.text, "main = pure ()\n");
    assert_eq!(r.stale, Some(true));
}

// ------------------------------------------------------------------ remote

struct Remote {
    work: Utf8PathBuf,
    url: String,
    c1: String,
    c2: String,
}

fn remote(e: &Env) -> Remote {
    let work = e.base.join("work");
    let (c1, c2) = git_repo(&work);
    let url = run_script("make-bare-remote.sh", &[work.as_str(), e.base.join("bare.git").as_str()]);
    assert!(url.starts_with("file://"));
    Remote { work, url, c1, c2 }
}

#[test]
fn remote_requires_refresh_then_resolves_from_mirror() {
    let e = env();
    let rm = remote(&e);
    let url = rm.url.as_str();
    assert_eq!(detect(&CaptureSource(url.into()), &e.project), SourceKind::Remote);

    assert_capture_err(e.cap.resolve(&req(url, "src/Main.agda", None)), "must name a branch or commit");
    assert_capture_err(e.cap.resolve(&req(url, "src/Main.agda", Some("main"))), "helia capture refresh");
    assert_capture_err(e.cap.resolve(&req(url, "src/Main.agda", Some(&rm.c1))), "helia capture refresh");
    assert!(!e.cap.mirror_path(url).exists(), "resolve never clones");
    assert!(e.cap.mirror_path(url).starts_with(e.cap.store().mirrors_dir()));

    // A bare refresh knows the remote because resolve registered it.
    assert_eq!(e.cap.known_remotes(), vec![rm.url.clone()]);
    let changes = e.cap.refresh(None).unwrap();
    let names: Vec<_> = changes.iter().map(|c| c.branch.as_str()).collect();
    assert_eq!(names, vec!["main", "v1", "v2"]);
    assert!(changes.iter().all(|c| c.old.is_none()));
    assert!(e.cap.mirror_path(url).is_dir());

    let main = e.cap.resolve(&req(url, "src/Main.agda", Some("main"))).unwrap();
    assert_eq!(main.commit.as_deref(), Some(rm.c2.as_str()));
    assert_eq!(&*main.text, SIX);
    assert_eq!(main.stale, None);
    assert_eq!(main.url, None, "no forge for file:// remotes");

    let pinned = e.cap.resolve(&req(url, "src/Main.agda", Some(&rm.c1))).unwrap();
    assert_eq!(&*pinned.text, FIVE);
    let short = e.cap.resolve(&req(url, "src/Main.agda", Some(&rm.c1[..10]))).unwrap();
    assert_eq!(short.commit.as_deref(), Some(rm.c1.as_str()));

    // Refreshing again with nothing new changes nothing.
    assert!(e.cap.refresh(None).unwrap().is_empty());
    assert_capture_err(e.cap.resolve(&req(url, "src/Main.agda", Some("nobranch"))), "has not been resolved");
}

#[test]
fn remote_branch_moves_only_after_refresh() {
    let e = env();
    let rm = remote(&e);
    let url = rm.url.as_str();
    let src = CaptureSource(rm.url.clone());
    e.cap.refresh(Some(&src)).unwrap();
    let q = req(url, "src/Main.agda", Some("main"));
    assert_eq!(e.cap.resolve(&q).unwrap().commit.as_deref(), Some(rm.c2.as_str()));
    let fp_old = e.cap.fingerprint(&q).unwrap();

    // Push a new commit to the bare remote.
    std::fs::write(rm.work.join("src/Main.agda"), format!("{SIX}line 7\n")).unwrap();
    sh("git", &rm.work, &["commit", "-qam", "three"]);
    let c3 = sh("git", &rm.work, &["rev-parse", "HEAD"]);
    sh("git", &rm.work, &["push", "-q", e.base.join("bare.git").as_str(), "main"]);

    let old = e.cap.resolve(&q).unwrap();
    assert_eq!(old.commit.as_deref(), Some(rm.c2.as_str()), "no fetch during resolve");
    assert_eq!(e.cap.fingerprint(&q).unwrap(), fp_old);

    let changes = e.cap.refresh(Some(&src)).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].branch, "main");
    assert_eq!(changes[0].old.as_deref(), Some(rm.c2.as_str()));
    assert_eq!(changes[0].new, c3);

    let new = e.cap.resolve(&q).unwrap();
    assert_eq!(new.commit.as_deref(), Some(c3.as_str()));
    assert!(new.text.ends_with("line 7\n"));
    assert_eq!(new.rev.as_deref(), Some("main"));
    assert_ne!(e.cap.fingerprint(&q).unwrap(), fp_old);
}

#[test]
fn remote_is_hermetic_without_mirror() {
    let e = env();
    let rm = remote(&e);
    let url = rm.url.as_str();
    e.cap.refresh(Some(&CaptureSource(rm.url.clone()))).unwrap();
    let qs = [req(url, "src/Main.agda", Some("main")), req(url, "src/Main.agda", Some(&rm.c1[..8]))];
    let before: Vec<_> = qs.iter().map(|q| e.cap.resolve(q).unwrap()).collect();
    std::fs::remove_dir_all(e.cap.store().mirrors_dir()).unwrap();
    for (q, b) in qs.iter().zip(before) {
        let a = e.cap.resolve(q).unwrap();
        assert_eq!((a.commit, a.hash, a.text), (b.commit, b.hash, b.text));
    }
    // A commit never snapshotted cannot be resolved without the mirror.
    assert_capture_err(e.cap.resolve(&req(url, "README", Some(&rm.c2))), "helia capture refresh");
}

#[test]
fn refresh_of_local_source_is_a_no_op() {
    let e = env();
    let repo = e.base.join("g");
    git_repo(&repo);
    assert!(e.cap.refresh(Some(&CaptureSource(repo.to_string()))).unwrap().is_empty());
    assert!(e.cap.refresh(None).unwrap().is_empty());
}

// ------------------------------------------------------------------ selectors & urls

#[test]
fn selectors_through_resolve() {
    let e = env();
    let dir = e.base.join("p");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("m.rs"), "use x;\n// BEGIN\nfn a() {}\nfn b() {}\n// END\nfn c() {}\n").unwrap();
    let base = req(dir.as_str(), "m.rs", None);
    let r = e.cap.resolve(&with_sel(base.clone(), Selector { lines: Some((3, 4)), ..Default::default() })).unwrap();
    assert_eq!((&*r.text, r.start_line), ("fn a() {}\nfn b() {}", 3));
    let full = e.cap.resolve(&base).unwrap();
    assert_eq!(r.hash, full.hash, "hash is of the full file");
    let b = e
        .cap
        .resolve(&with_sel(
            base.clone(),
            Selector { between: Some(("BEGIN".into(), "END".into())), ..Default::default() },
        ))
        .unwrap();
    assert_eq!((&*b.text, b.start_line), ("fn a() {}\nfn b() {}", 3));
    assert_capture_err(
        e.cap.resolve(&with_sel(base.clone(), Selector { symbol: Some("a".into()), ..Default::default() })),
        "v2",
    );
    assert_capture_err(
        e.cap.resolve(&with_sel(base, Selector { lines: Some((5, 9)), ..Default::default() })),
        "out of bounds",
    );
}

#[test]
fn forge_url_template() {
    let mut cfg = CapturesSection::default();
    let e0 = env();
    let repo = e0.base.join("g");
    let (c1, _) = git_repo(&repo);
    cfg.forge_url.insert(repo.to_string(), "https://forge.example/r/blob/{commit}/{path}#L{start}-L{end}".into());
    let e = Capturer::new(Store::open(e0.base.join("store2")).unwrap(), e0.project.clone(), cfg);
    let q = with_sel(req(repo.join("src").as_str(), "Main.agda", Some(&c1)), Selector::default());
    // Template is keyed by the source as written: the `src` subdir has none.
    assert!(e.resolve(&q).unwrap().url.unwrap().starts_with("file://"));
    let q = with_sel(
        req(repo.as_str(), "src/Main.agda", Some(&c1)),
        Selector { lines: Some((2, 4)), ..Default::default() },
    );
    assert_eq!(e.resolve(&q).unwrap().url.unwrap(), format!("https://forge.example/r/blob/{c1}/src/Main.agda#L2-L4"));
}

// ------------------------------------------------------------------ fingerprints & watching

#[test]
fn fingerprints() {
    let e = env();
    let repo = e.base.join("g");
    let (c1, _) = git_repo(&repo);
    let un = req(repo.as_str(), "src/Main.agda", None);
    let pin = req(repo.as_str(), "src/Main.agda", Some(&c1));
    let (f_un, f_pin) = (e.cap.fingerprint(&un).unwrap(), e.cap.fingerprint(&pin).unwrap());
    assert_eq!(e.cap.fingerprint(&un).unwrap(), f_un, "stable");
    assert_eq!(e.cap.fingerprint(&pin).unwrap(), f_pin, "stable");
    e.cap.resolve(&un).unwrap();
    assert_eq!(e.cap.fingerprint(&un).unwrap(), f_un, "resolve does not change it");
    assert_ne!(f_un, f_pin);
    let sel = with_sel(un.clone(), Selector { lines: Some((1, 2)), ..Default::default() });
    assert_ne!(e.cap.fingerprint(&sel).unwrap(), f_un, "request is part of the fingerprint");

    // Editing the working copy changes the unpinned fingerprint; the pinned
    // one only changes if its staleness flips (it was already stale here).
    std::fs::write(repo.join("src/Main.agda"), "different\n").unwrap();
    assert_ne!(e.cap.fingerprint(&un).unwrap(), f_un);
    assert_eq!(e.cap.fingerprint(&pin).unwrap(), f_pin);
    // Fingerprinting an unpinned source writes nothing to the store.
    let before = e.cap.store().objects().unwrap().len();
    e.cap.fingerprint(&un).unwrap();
    assert_eq!(e.cap.store().objects().unwrap().len(), before);
}

#[test]
fn watch_paths_cover_local_files() {
    let e = env();
    let repo = e.base.join("j");
    let (change, _) = jj_repo(&repo);
    assert_eq!(e.cap.watch_paths(&req(repo.as_str(), "src/Main.agda", None)), vec![repo.join("src/Main.agda")]);
    let w = e.cap.watch_paths(&req(repo.as_str(), "src/Main.agda", Some(&change)));
    assert_eq!(w, vec![repo.join("src/Main.agda"), repo.join(".jj/repo/op_heads")]);
    assert!(e.cap.watch_paths(&req("https://github.com/u/r", "x", Some("main"))).is_empty());
    let rel = e.cap.watch_paths(&req("code", "a.py", None));
    assert_eq!(rel, vec![e.project.join("code/a.py")]);
}

#[test]
fn missing_source_without_snapshot() {
    let e = env();
    assert_capture_err(e.cap.resolve(&req(e.base.join("gone").as_str(), "x.agda", None)), "not found");
    assert!(e.cap.fingerprint(&req(e.base.join("gone").as_str(), "x.agda", None)).is_err());
}

#[test]
fn concurrent_resolution() {
    let e = env();
    let repo = e.base.join("g");
    let (c1, _) = git_repo(&repo);
    let q = req(repo.as_str(), "src/Main.agda", Some(&c1));
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..8).map(|_| s.spawn(|| e.cap.resolve(&q).unwrap())).collect();
        let rs: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(rs.windows(2).all(|w| w[0] == w[1]));
    });
}
