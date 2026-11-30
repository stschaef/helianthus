//! All integration tests of this crate, compiled into one test binary
//! (`autotests = false` in Cargo.toml) to keep the build cache small.

/// `HELIA_FAKE_TOOLS=1` switches the base helper scripts to fake mode for the
/// whole process. Tests needing it hold [`tools::fake`] (exclusive; the variable
/// is removed again on drop); tests running the helpers for real hold
/// [`tools::real`].
mod tools {
    use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

    static MODE: RwLock<()> = RwLock::new(());

    /// Fake mode, until dropped.
    pub struct Fake {
        _lock: RwLockWriteGuard<'static, ()>,
    }

    pub fn fake() -> Fake {
        let g = MODE.write().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: tests that read the variable (by spawning helpers) are
        // excluded by the lock; a constant value, as in `helia_testing::pin_time`.
        unsafe { std::env::set_var("HELIA_FAKE_TOOLS", "1") };
        Fake { _lock: g }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            // SAFETY: as in `fake`; the lock is released after this runs.
            unsafe { std::env::remove_var("HELIA_FAKE_TOOLS") };
        }
    }

    /// Real helper scripts (no fake mode) until dropped.
    pub fn real() -> RwLockReadGuard<'static, ()> {
        MODE.read().unwrap_or_else(PoisonError::into_inner)
    }
}

mod actions;
mod babel;
mod bibliography;
mod cite;
mod determinism;
mod encryption;
mod extern_diags;
mod external_wrap;
mod fixtures;
mod graph_view;
mod home;
mod incremental;
mod links;
mod literate;
mod literate_fake;
mod math_html;
mod perf;
mod profiles;
mod query_video;
mod ref_enrich;
mod search;
mod static_files;
mod structure;
mod tag_pages;
mod tasks;
mod unlisted;
mod visibility_levels;
