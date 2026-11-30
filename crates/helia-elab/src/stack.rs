//! Stack safety for the recursive walkers (evaluator, type checker,
//! stratification check).
//!
//! With the default `stacker` feature, deep recursion grows the stack on
//! demand (native builds). Without it (`wasm32-unknown-unknown`, where
//! `stacker` cannot find the stack limit and would allocate a fresh stack on
//! every call) the nesting depth is counted instead, and past
//! [`MAX_DEPTH`] the walker is told to give up (`deep == true`): the
//! evaluator raises `E-STEP-LIMIT`, the checker falls back to `dynamic`.

/// Nesting limit when the stack cannot grow. In a browser the binding
/// constraint is the engine's native stack (wasm frames live there too; V8
/// overflows at roughly 3000-4000 nested evaluations), not the 8 MiB shadow
/// stack `helia-wasm` links with. 1500 still allows 200 nested calls.
#[cfg(not(feature = "stacker"))]
pub(crate) const MAX_DEPTH: u32 = 1500;

/// Run `f` with enough stack. `f` receives `true` when the nesting limit is
/// exceeded (never with the `stacker` feature).
#[cfg(feature = "stacker")]
#[inline(always)]
pub(crate) fn guarded<R>(red_zone: usize, stack_size: usize, f: impl FnOnce(bool) -> R) -> R {
    stacker::maybe_grow(red_zone, stack_size, || f(false))
}

#[cfg(not(feature = "stacker"))]
thread_local! {
    static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(not(feature = "stacker"))]
#[inline(always)]
pub(crate) fn guarded<R>(_red_zone: usize, _stack_size: usize, f: impl FnOnce(bool) -> R) -> R {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    let depth = DEPTH.with(|d| {
        let n = d.get() + 1;
        d.set(n);
        n
    });
    let _pop = Pop;
    f(depth > MAX_DEPTH)
}
