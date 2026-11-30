//! Parsed sources and span mapping.
//!
//! Each entry is parsed once with a numbered [`typst_syntax::Source`] so that
//! every syntax node has a unique span. Spans are converted to byte ranges
//! ([`helia_core::Span`]) only when a diagnostic is produced.

use std::sync::Arc;

use helia_core::{EntryId, Hash, Span};
use typst_syntax::{FileId, RootedPath, Source, SpanKind, VirtualPath, VirtualRoot};

/// A parsed entry source.
#[derive(Clone)]
pub struct Parsed {
    pub id: EntryId,
    pub source: Source,
    pub file: FileId,
    pub hash: Hash,
}

impl Parsed {
    /// Parse `src` as the source of entry `id`.
    pub fn new(id: &EntryId, src: &str) -> Arc<Parsed> {
        let file = file_id_for(id);
        let source = Source::new(file, src.to_string());
        Arc::new(Parsed { id: id.clone(), source, file, hash: Hash::of(src.as_bytes()) })
    }

    /// Byte range of a typst span, if it belongs to this source.
    pub fn range(&self, span: typst_syntax::Span) -> Option<std::ops::Range<usize>> {
        match span.get() {
            SpanKind::Number { id, num } if id == self.file => self.source.range(num, None),
            SpanKind::Range { id, range } if id == self.file => Some(range),
            _ => None,
        }
    }

    /// Convert to a helia span; falls back to `fallback` for foreign/detached
    /// spans.
    pub fn span(&self, span: typst_syntax::Span, fallback: &Option<Span>) -> Span {
        match self.range(span) {
            Some(r) => Span::new(self.id.clone(), r),
            None => fallback.clone().unwrap_or_else(|| Span::new(self.id.clone(), 0..0)),
        }
    }
}

/// A stable file id for an entry. Entry IDs are not always valid virtual
/// paths, so unusual characters are replaced.
pub fn file_id_for(id: &EntryId) -> FileId {
    let clean: String = id
        .as_str()
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@') { c } else { '_' })
        .collect();
    let name = format!("/helia/{}/{}.hel", Hash::of(id.as_str().as_bytes()).to_hex().get(..8).unwrap_or("0"), clean);
    let vpath = VirtualPath::new(&name).unwrap_or_else(|_| VirtualPath::new("/helia/entry.hel").expect("valid path"));
    RootedPath::new(VirtualRoot::Project, vpath).intern()
}

impl Parsed {
    /// Byte range of a syntax diagnostic span.
    pub fn diag_span(&self, d: typst_syntax::DiagSpan) -> Span {
        let range = match d.get() {
            typst_syntax::DiagSpanKind::Number { id, num, .. } if id == self.file => self.source.range(num, None),
            typst_syntax::DiagSpanKind::Range { id, range } if id == self.file => Some(range),
            _ => None,
        };
        Span::new(self.id.clone(), range.unwrap_or(0..0))
    }
}
