//! Dependency keys recorded by memoized computations, and stable hashing
//! helpers.
//!
//! Every derived computation (first pass, second pass, page rendering)
//! records the inputs it observed as `(key, hash)` pairs. A memo is reused
//! when every recorded key still has the recorded hash (salsa-style
//! verification with early cutoff: a dependency that recomputed to an equal
//! value does not invalidate its readers).

use std::collections::HashSet;
use std::sync::Arc;

use helia_core::{CaptureRequest, EntryId, ExternRequest, Hash, Shape, StableHash, Symbol};
use parking_lot::Mutex;
use serde::Serialize;

/// An input of an elaboration (either pass).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Dep {
    /// One exported definition of another entry (definition-granular).
    Export(EntryId, Symbol),
    /// The list of names another entry exports (`import *`).
    Exports(EntryId),
    /// A kind resolved by name.
    Kind(Symbol),
    /// First-pass view of another entry (exists, is a reference).
    Info1(EntryId),
    /// Second-pass view of another entry (title, kind, labels, visibility).
    Info(EntryId),
    /// Table of contents of an entry.
    Toc(EntryId),
    /// A query's rows.
    Query(Arc<str>, Option<Shape>),
    /// A data extern's result (by request key).
    DataExtern(ReqKey),
    /// A capture's fingerprint.
    Capture(CaptureRequest),
    /// An asset record.
    Asset(Arc<str>),
    /// A project setting (`Host::setting`).
    Setting(Arc<str>),
    /// The relative source path of an entry.
    EntryPath(EntryId),
    /// The build date.
    Today,
    /// Formatted citations for a key list and style.
    Citations(Vec<EntryId>, Option<String>),
    /// Another entry's source text.
    ReadEntry(EntryId),
}

/// An extern request compared by its key.
#[derive(Clone, Debug)]
pub(crate) struct ReqKey(pub Arc<ExternRequest>);

impl PartialEq for ReqKey {
    fn eq(&self, o: &Self) -> bool {
        self.0.key == o.0.key
    }
}
impl Eq for ReqKey {}
impl std::hash::Hash for ReqKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.0.key.hash(h)
    }
}

/// An input of page rendering.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RDep {
    /// A transcluded child's content.
    Child(EntryId),
    /// An entry's title.
    Title(EntryId),
    /// An entry's URL under the profile (`None` when not written).
    Url(EntryId),
    /// An extern result (or its absence).
    Extern(ReqKey),
    /// The profile's `allow-html`.
    AllowHtml,
    /// `[math] html` (MathML or SVG math).
    MathHtml,
    /// Whether `[highlight] tree-sitter` covers a code language (B-20).
    Highlight(std::sync::Arc<str>),
}

/// Collects `(key, hash)` pairs, first observation wins.
type Recorded<K> = (Vec<(K, Hash)>, HashSet<K>);

#[derive(Default)]
pub(crate) struct Recorder<K: std::hash::Hash + Eq + Clone> {
    inner: Mutex<Recorded<K>>,
}

impl<K: std::hash::Hash + Eq + Clone> Recorder<K> {
    pub fn new() -> Self {
        Recorder { inner: Mutex::new((Vec::new(), HashSet::new())) }
    }
    pub fn record(&self, k: K, h: Hash) {
        let mut g = self.inner.lock();
        if g.1.insert(k.clone()) {
            g.0.push((k, h));
        }
    }
    pub fn take(&self) -> Vec<(K, Hash)> {
        std::mem::take(&mut self.inner.lock().0)
    }
}

/// Stable hash of any serializable value.
pub(crate) fn h<T: Serialize + ?Sized>(t: &T) -> Hash {
    t.stable_hash()
}

/// Hash of a value with function definition spans removed, so that editing
/// text *before* a definition (which shifts its span) does not change the
/// hash of the definition. Used for exports and kind specs.
pub(crate) fn value_hash<T: Serialize + ?Sized>(t: &T) -> Hash {
    match serde_json::to_value(t) {
        Ok(mut v) => {
            strip_spans(&mut v);
            Hash::of(&serde_json::to_vec(&v).unwrap_or_default())
        }
        Err(_) => Hash::of(b"unserializable"),
    }
}

fn strip_spans(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            if m.contains_key("repr") {
                m.remove("span");
            }
            for (_, x) in m.iter_mut() {
                strip_spans(x);
            }
        }
        serde_json::Value::Array(a) => {
            for x in a {
                strip_spans(x);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helia_core::{Func, Span, Value};

    #[test]
    fn spans_do_not_matter() {
        let mut a = Func::builtin("x");
        a.span = Some(Span::new("e".into(), 0..3));
        let mut b = Func::builtin("x");
        b.span = Some(Span::new("e".into(), 10..13));
        assert_eq!(value_hash(&Value::func(a.clone())), value_hash(&Value::func(b)));
        assert_ne!(value_hash(&Value::func(a)), value_hash(&Value::func(Func::builtin("y"))));
    }
}
