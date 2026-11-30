//! PDF export for helia entries.
//!
//! [`print_typst`] turns an entry's second-pass content into typst source:
//! transclusions are expanded (to [`PdfOpts::max_depth`]), footnotes
//! collected, and every element printed with a stable layout so the source
//! is snapshot-testable. [`export_pdf`] compiles that source with the
//! persistent [`TypstWorld`] and caches the PDF in the store (namespace
//! `"pdf"`, key `blake3(source ‖ preamble)`).

pub mod escape;
pub mod preamble;
pub mod printer;

use camino::Utf8PathBuf;
use helia_core::{Content, DateTime, Diagnostic, EntryId, Hash, RenderCtx, codes};
use helia_extern::TypstWorld;
use helia_store::Store;

pub use printer::{ASSET_DIR, entry_label, pdftoppm_request, scoped_label};

/// Store namespace of PDF exports.
pub const STORE_NS: &str = "pdf";

/// Options for printing and export.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfOpts {
    /// Transclusion depth (`Some(1)`: children, no grandchildren).
    pub max_depth: Option<u32>,
    /// Project-level preamble (config `[pdf] preamble` entry's source).
    pub preamble: Option<String>,
    /// The kind's `pdf.preamble`, applied after the project preamble.
    pub kind_preamble: Option<String>,
    /// Public base URL (`[project] base-url`) for links to entries that are
    /// not part of the document. Without it such links print as text.
    pub base_url: Option<String>,
}

impl PdfOpts {
    /// Concatenated preambles (part of the cache key).
    pub fn preamble_text(&self) -> String {
        format!("{}\u{0}{}", self.preamble.as_deref().unwrap_or(""), self.kind_preamble.as_deref().unwrap_or(""))
    }
}

/// A finished export.
#[derive(Clone, Debug)]
pub struct PdfOutput {
    pub bytes: Vec<u8>,
    /// Hash of the PDF object in the store.
    pub store_hash: Hash,
    /// Served from the store without compiling.
    pub cached: bool,
    /// Printer fallbacks (`W-PDF-FALLBACK`), expansion diagnostics and
    /// typst warnings.
    pub diagnostics: Vec<Diagnostic>,
    /// The printed typst source.
    pub source: String,
}

/// Print an entry's page to typst source. Assets are referenced as
/// `helia-assets/<hash>.<ext>` and assumed available (see [`export_pdf`]).
pub fn print_typst(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &PdfOpts) -> (String, Vec<Diagnostic>) {
    let p = printer::Printer::new(ctx, opts, None).print_document(page, id);
    (p.source, p.diagnostics)
}

/// Like [`print_typst`], also returning the virtual files (extern outputs)
/// and store assets the source references.
pub fn print_document(
    page: &Content,
    id: &EntryId,
    ctx: &dyn RenderCtx,
    opts: &PdfOpts,
    store: Option<&Store>,
) -> printer::Printed {
    printer::Printer::new(ctx, opts, store).print_document(page, id)
}

/// The store key of a printed document.
pub fn cache_key(source: &str, opts: &PdfOpts) -> Hash {
    Hash::of_parts([source.as_bytes(), opts.preamble_text().as_bytes()])
}

/// Print, compile and cache a PDF. The creation date is `DateTime::now()`
/// (pinned by `HELIA_NOW`). Errors are the typst diagnostics (`E-TYPST`,
/// `E-PACKAGE`) plus any printer diagnostics.
pub fn export_pdf(
    world: &TypstWorld,
    store: &Store,
    page: &Content,
    id: &EntryId,
    ctx: &dyn RenderCtx,
    opts: &PdfOpts,
) -> Result<PdfOutput, Vec<Diagnostic>> {
    let printed = print_document(page, id, ctx, opts, Some(store));
    let key = cache_key(&printed.source, opts);
    if let Some(h) = store.lookup_keyed(STORE_NS, &key)
        && let Some(bytes) = store.get(&h)
    {
        return Ok(PdfOutput {
            bytes,
            store_hash: h,
            cached: true,
            diagnostics: printed.diagnostics,
            source: printed.source,
        });
    }
    for (path, bytes) in &printed.files {
        if !world.has_file(path) {
            world.add_file(path, bytes.clone());
        }
    }
    let mut diagnostics = printed.diagnostics;
    match world.compile_pdf_with_warnings(&printed.source, DateTime::now()) {
        Ok((bytes, warnings)) => {
            diagnostics.extend(warnings);
            let h = store
                .put_keyed(STORE_NS, &key, &bytes)
                .map_err(|e| vec![Diagnostic::error(codes::E_IO, format!("writing PDF to the store: {e}"))])?;
            Ok(PdfOutput { bytes, store_hash: h, cached: false, diagnostics, source: printed.source })
        }
        Err(mut errs) => {
            errs.extend(diagnostics);
            Err(errs)
        }
    }
}

/// Write an export next to `dir` as `<id>.pdf` (helper for `helia build --pdf`).
pub fn output_path(dir: &Utf8PathBuf, id: &EntryId) -> Utf8PathBuf {
    dir.join(format!("{}.pdf", id.as_str().replace('/', "_")))
}
