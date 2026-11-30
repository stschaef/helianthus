//! The helia front end for the browser: `helia-elab` + `helia-datalog` + `helia-render`
//! over an in-memory mini project, behind a JSON-in/JSON-out C ABI (no
//! wasm-bindgen). See `README.md` for the protocol and the build.
//!
//! The same functions are callable natively ([`compile`], [`compile_json`],
//! [`highlight_entry`]), which is how the parity test compares the wasm
//! module with the native pipeline.

mod hl;
mod project;

pub(crate) use hl::{escape_into, scope_classes};

pub use project::{Config, DiagOut, FactOut, Input, Output, compile, fact_out};

/// The base library, embedded at build time.
pub mod base {
    include!(concat!(env!("OUT_DIR"), "/base.rs"));
}

/// Compile from JSON ([`Input`]) to JSON ([`Output`]). Malformed input gives
/// `{"error": "..."}`.
pub fn compile_json(input: &str) -> String {
    match serde_json::from_str::<Input>(input) {
        Ok(i) => serde_json::to_string(&compile(&i)).unwrap_or_else(|e| error_json(&e.to_string())),
        Err(e) => error_json(&format!("bad input: {e}")),
    }
}

fn error_json(msg: &str) -> String {
    serde_json::json!({ "error": msg }).to_string()
}

/// Class-based (`hl-`) HTML of a helia entry, for editor highlighting. Its text
/// content is exactly `src`.
pub fn highlight_entry(src: &str) -> String {
    hl::highlight_entry(src)
}

/// Code-block highlighting as `helia build` does it for `lang` (typst only).
pub fn highlight(lang: &str, text: &str) -> String {
    hl::highlight(lang, text)
}

/// Version string of the module.
pub const VERSION: &str = concat!("helia-wasm ", env!("CARGO_PKG_VERSION"));

// -------------------------------------------------------------------- ABI
//
// Strings cross the boundary as UTF-8 in linear memory. The caller
// allocates an input buffer with `helia_alloc`, writes the bytes, and calls a
// function with (ptr, len); the function frees the input, and returns a
// pointer to the result, whose length `helia_result_len` gives. The result
// stays valid until the next call.

mod abi {
    use std::cell::RefCell;

    thread_local! {
        static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Last panic message, in a fixed buffer so that it can be read after the
    /// trap that follows a panic (`panic = "abort"` on wasm).
    static mut PANIC_BUF: [u8; 2048] = [0; 2048];
    static mut PANIC_LEN: usize = 0;

    fn set_result(s: String) -> *const u8 {
        RESULT.with(|r| {
            let mut r = r.borrow_mut();
            *r = s.into_bytes();
            r.as_ptr()
        })
    }

    unsafe fn take_input(ptr: *mut u8, len: usize) -> String {
        // SAFETY: `ptr` came from `helia_alloc(len)` and holds `len` bytes.
        let v = unsafe { Vec::from_raw_parts(ptr, len, len) };
        String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    fn install_hook() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            std::panic::set_hook(Box::new(|info| {
                let msg = info.to_string();
                let b = msg.as_bytes();
                // SAFETY: single-threaded (wasm32-unknown-unknown); the buffer
                // is only written here and read by `helia_panic_ptr`.
                unsafe {
                    let n = b.len().min(2048);
                    let buf = &raw mut PANIC_BUF;
                    std::ptr::copy_nonoverlapping(b.as_ptr(), buf as *mut u8, n);
                    PANIC_LEN = n;
                }
            }));
        });
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn helia_alloc(len: usize) -> *mut u8 {
        let mut v = Vec::<u8>::with_capacity(len.max(1));
        let p = v.as_mut_ptr();
        std::mem::forget(v);
        p
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn helia_result_len() -> usize {
        RESULT.with(|r| r.borrow().len())
    }

    /// Compile a mini project: input and output are JSON (see `Input`/`Output`).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn helia_compile(ptr: *mut u8, len: usize) -> *const u8 {
        install_hook();
        let input = unsafe { take_input(ptr, len) };
        set_result(super::compile_json(&input))
    }

    /// Highlight a helia entry for the editor overlay (HTML with `hl-` classes).
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn helia_highlight(ptr: *mut u8, len: usize) -> *const u8 {
        install_hook();
        let input = unsafe { take_input(ptr, len) };
        set_result(super::highlight_entry(&input))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn helia_version() -> *const u8 {
        set_result(super::VERSION.to_string())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn helia_panic_ptr() -> *const u8 {
        &raw const PANIC_BUF as *const u8
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn helia_panic_len() -> usize {
        // SAFETY: see `install_hook`.
        unsafe { PANIC_LEN }
    }
}
