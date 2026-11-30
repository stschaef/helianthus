//! A replica shared between threads: the file watcher, the network
//! sessions and the saver. `version` counts changes to the document, so a
//! session knows when it has something to send.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use notify::{RecursiveMode, Watcher};

use crate::replica::{Changes, Replica};

pub struct Hub {
    replica: Mutex<Replica>,
    version: AtomicU64,
    /// When the document last changed, and which devices changed it since
    /// the last history commit.
    activity: Mutex<(Instant, BTreeSet<String>)>,
    pub root: Utf8PathBuf,
}

pub fn log(msg: impl AsRef<str>) {
    eprintln!("helia sync: {}", msg.as_ref());
}

pub fn report(ch: &Changes) {
    for p in &ch.written {
        log(format!("wrote {p}"));
    }
    for p in &ch.removed {
        log(format!("removed {p} (kept in .helia/sync/trash)"));
    }
    for p in &ch.conflicts {
        log(format!("kept the local copy of {p} in .helia/sync/conflicts"));
    }
}

impl Hub {
    pub fn new(replica: Replica) -> Arc<Hub> {
        let root = replica.root.clone();
        Arc::new(Hub {
            replica: Mutex::new(replica),
            version: AtomicU64::new(1),
            activity: Mutex::new((Instant::now(), BTreeSet::new())),
            root,
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, Replica> {
        self.replica.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// Note a change to the document made by `device`.
    pub fn changed(&self, device: &str) {
        self.version.fetch_add(1, Ordering::SeqCst);
        let mut a = self.activity.lock().unwrap_or_else(|e| e.into_inner());
        a.0 = Instant::now();
        a.1.insert(device.to_string());
    }

    /// Time since the last change, and the devices that changed things
    /// since the last call to [`Hub::take_devices`].
    pub fn quiet_for(&self) -> Duration {
        self.activity.lock().unwrap_or_else(|e| e.into_inner()).0.elapsed()
    }

    pub fn take_devices(&self) -> BTreeSet<String> {
        std::mem::take(&mut self.activity.lock().unwrap_or_else(|e| e.into_inner()).1)
    }

    /// Run `f` on the replica and bump `version` when the document changed.
    pub fn with<T>(&self, device: &str, f: impl FnOnce(&mut Replica) -> T) -> T {
        let mut r = self.lock();
        let before = r.ws.doc.oplog_vv();
        let out = f(&mut r);
        r.ws.doc.commit();
        let after = r.ws.doc.oplog_vv();
        drop(r);
        if before != after {
            self.changed(device);
        }
        out
    }

    /// Watch the root and sync every change on disk. Blocks.
    pub fn watch(self: &Arc<Hub>, device: &str) -> notify::Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = notify::recommended_watcher(tx)?;
        w.watch(self.root.as_std_path(), RecursiveMode::Recursive)?;
        let canon = std::fs::canonicalize(&self.root).ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok());
        let rel = |p: &std::path::Path| -> Option<String> {
            let p = Utf8Path::from_path(p)?;
            p.strip_prefix(&self.root)
                .ok()
                .or_else(|| canon.as_ref().and_then(|c| p.strip_prefix(c).ok()))
                .map(|r| r.as_str().to_string())
        };
        loop {
            let Ok(first) = rx.recv() else { return Ok(()) };
            let mut paths = BTreeSet::new();
            let mut rescan = false;
            let mut take = |ev: notify::Result<notify::Event>| match ev {
                Ok(ev) => {
                    if ev.need_rescan() {
                        rescan = true;
                    }
                    for p in ev.paths {
                        if let Some(r) = rel(&p)
                            && !r.starts_with(".helia/")
                            && !r.starts_with(".git/")
                            && !r.ends_with(".helia-sync-tmp")
                        {
                            paths.insert(r);
                        }
                    }
                }
                Err(_) => rescan = true,
            };
            take(first);
            // Let a burst (a save, a checkout) settle.
            let until = Instant::now() + Duration::from_millis(200);
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(ev) => take(ev),
                    Err(_) => break,
                }
            }
            let res = self.with(device, |r| -> std::io::Result<Changes> {
                if rescan {
                    return r.scan();
                }
                let mut ch = Changes::default();
                for p in &paths {
                    r.sync_path(p, &mut ch)?;
                }
                Ok(ch)
            });
            match res {
                Ok(ch) => report(&ch),
                Err(e) => log(format!("watching: {e}")),
            }
        }
    }

    /// Save the replica every couple of seconds while it changes. Blocks.
    pub fn saver(self: &Arc<Hub>) {
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let mut r = self.lock();
            if r.is_dirty()
                && let Err(e) = r.save()
            {
                log(format!("saving state: {e}"));
            }
        }
    }
}
