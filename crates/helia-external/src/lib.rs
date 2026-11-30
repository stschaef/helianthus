//! External sources and reference import for the Helianthus compiler.
//!
//! - **External sources** (`@base/external`): pages of external websites
//!   (nLab, Wikipedia, ...) and of other published projects (Forester XML,
//!   helia content JSON), linked, wrapped and transcluded as themed snapshots.
//!   Builds never use the network: [`Resolver`] (the in-process `external`
//!   extern) serves snapshots from the store; [`refresh()`] fetches them.
//! - **Reference import** ([`refs`]): `helia ref add <arXiv|DOI|URL>` and
//!   `helia ref import FILE.bib` write `reference` entries, fetching open PDFs.
//!
//! See `crates/helia-external/README.md` and `docs/manual/external-sources.md`.

pub mod css;
pub mod dom;
pub mod extract;
pub mod forester;
pub mod http;
#[doc(hidden)]
pub mod mock;
pub mod publish;
pub mod refresh;
pub mod refs;
pub mod request;
pub mod resolve;
pub mod search;
pub mod snapshot;
pub mod wrap;

pub use http::{HttpClient, HttpOpts};
pub use refresh::{RefreshItem, RefreshOpts, StatusItem, refresh, refresh_with, status};
pub use request::{Op, Request, SourceConfig};
pub use resolve::{Resolver, is_external};
pub use snapshot::gc_roots;

/// Name of the in-process extern (`helia.extern(.., run: "external")`).
pub const EXTERN_NAME: &str = "external";

/// Diagnostic codes of this crate.
pub mod codes {
    /// A referenced external page has no snapshot: run `helia external refresh`.
    pub const E_EXTERNAL_MISSING: &str = "E-EXTERNAL-MISSING";
    /// Malformed source declaration, or a snapshot that cannot be extracted.
    pub const E_EXTERNAL: &str = "E-EXTERNAL";
    /// A reference could not be resolved or written.
    pub const E_REF: &str = "E-REF";
}

pub(crate) mod sanitize {
    /// The external-content sanitizer (helia-render's HTML allowlist plus
    /// MathML).
    pub fn sanitize_ext(html: &str) -> String {
        helia_render::sanitize_html_ext(html)
    }
}
