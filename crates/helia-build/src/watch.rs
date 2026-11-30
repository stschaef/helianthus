//! File watching with debouncing: rebuild on change and emit events.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::EntryId;
use notify::{RecursiveMode, Watcher as _};
use serde::Serialize;

use crate::project::Project;
use crate::types::{BuildReport, EntryDiagnostic};

/// An event of the watch stream (`watch.subscribe` in the daemon API).
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum WatchEvent {
    /// The initial build finished.
    Ready { report: BuildReport },
    /// A rebuild after changes finished; `ids` are the entries whose pages
    /// were rewritten.
    Rebuilt { ids: Vec<EntryId>, changed: Vec<Utf8PathBuf>, report: BuildReport },
    /// The current diagnostics (sent after every build).
    Diagnostics { diagnostics: Vec<EntryDiagnostic> },
    /// Watching failed.
    Error { message: String },
}

/// Options for [`watch`].
#[derive(Clone, Debug)]
pub struct WatchOptions {
    /// Quiet period after the last file event before rebuilding.
    pub debounce: Duration,
    /// Profile to build.
    pub profile: Option<String>,
    /// Build once at start (emitting `ready`).
    pub initial_build: bool,
}

impl Default for WatchOptions {
    fn default() -> Self {
        WatchOptions { debounce: Duration::from_millis(50), profile: None, initial_build: true }
    }
}

/// A running watcher; dropping it stops the thread.
pub struct Watcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Stop watching and wait for the thread.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Watch the project's files (entries, assets, configuration, bibliography,
/// base library, captured paths) and rebuild on change. Events arrive on the
/// returned channel.
/// The path to hand the OS watcher: macOS's FSEvents stops reporting
/// changes under a path through a symlink (`/var/..`, which is
/// `/private/var/..`), so watch the resolved path; events are mapped back to
/// the path as given (`run`).
fn resolved(r: &Utf8Path) -> Utf8PathBuf {
    r.canonicalize_utf8().unwrap_or_else(|_| r.to_owned())
}

pub fn watch(project: Arc<Mutex<Project>>, opts: WatchOptions) -> notify::Result<(Watcher, Receiver<WatchEvent>)> {
    let (tx, rx) = mpsc::channel();
    let (raw_tx, raw_rx) = mpsc::channel::<Utf8PathBuf>();
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            for p in ev.paths {
                if let Ok(p) = Utf8PathBuf::from_path_buf(p) {
                    let _ = raw_tx.send(p);
                }
            }
        }
    })?;
    let mut watched = BTreeSet::new();
    {
        let f = project.lock().expect("project lock");
        for r in f.watch_roots() {
            if w.watch(resolved(&r).as_std_path(), RecursiveMode::Recursive).is_ok() {
                watched.insert(r);
            }
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let thread = std::thread::spawn(move || run(project, opts, w, watched, raw_rx, tx, stop2));
    Ok((Watcher { stop, thread: Some(thread) }, rx))
}

/// Build, then run `before_send` (watching what the build newly captured)
/// and announce the build: watching restarts the OS event stream, so a
/// change made just after the announcement would otherwise be lost.
fn build_and_send(
    project: &Arc<Mutex<Project>>,
    opts: &WatchOptions,
    tx: &Sender<WatchEvent>,
    changed: Option<Vec<Utf8PathBuf>>,
    before_send: impl FnOnce(),
) {
    let report = {
        let mut f = project.lock().expect("project lock");
        if let Some(ch) = &changed
            && !f.apply_changes(ch)
        {
            return;
        }
        f.build(opts.profile.as_deref())
    };
    before_send();
    let diagnostics = report.diagnostics.clone();
    let ev = match changed {
        None => WatchEvent::Ready { report },
        Some(changed) => WatchEvent::Rebuilt { ids: report.rebuilt.clone(), changed, report },
    };
    let _ = tx.send(ev);
    let _ = tx.send(WatchEvent::Diagnostics { diagnostics });
}

fn run(
    project: Arc<Mutex<Project>>,
    opts: WatchOptions,
    mut w: notify::RecommendedWatcher,
    mut watched: BTreeSet<Utf8PathBuf>,
    raw: Receiver<Utf8PathBuf>,
    tx: Sender<WatchEvent>,
    stop: Arc<AtomicBool>,
) {
    // A build records the files its captures read, which may lie outside
    // every root watched so far.
    let watch_new_roots = |w: &mut notify::RecommendedWatcher, watched: &mut BTreeSet<Utf8PathBuf>| {
        let roots = project.lock().expect("project lock").watch_roots();
        for r in roots {
            if !watched.contains(&r) && w.watch(resolved(&r).as_std_path(), RecursiveMode::Recursive).is_ok() {
                watched.insert(r);
            }
        }
    };
    if opts.initial_build {
        build_and_send(&project, &opts, &tx, None, || watch_new_roots(&mut w, &mut watched));
    }
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let first = match raw.recv_timeout(Duration::from_millis(100)) {
            Ok(p) => p,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut paths = BTreeSet::from([first]);
        let mut last = Instant::now();
        while last.elapsed() < opts.debounce {
            match raw.recv_timeout(opts.debounce.saturating_sub(last.elapsed()).max(Duration::from_millis(1))) {
                Ok(p) => {
                    paths.insert(p);
                    last = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // The OS reports resolved paths (`/private/var/..` for macOS's
        // `/var/..`); the project knows its files under the roots as given.
        let aliases: Vec<(Utf8PathBuf, &Utf8PathBuf)> = watched
            .iter()
            .filter_map(|r| r.canonicalize_utf8().ok().filter(|real| real != r).map(|real| (real, r)))
            .collect();
        let as_given = |p: Utf8PathBuf| {
            for (real, r) in &aliases {
                if let Ok(rest) = p.strip_prefix(real) {
                    return r.join(rest);
                }
            }
            p
        };
        let relevant: Vec<Utf8PathBuf> = {
            let f = project.lock().expect("project lock");
            paths.into_iter().map(as_given).filter(|p| !f.is_ignored_path(p)).collect()
        };
        if relevant.is_empty() {
            continue;
        }
        build_and_send(&project, &opts, &tx, Some(relevant), || watch_new_roots(&mut w, &mut watched));
    }
}
