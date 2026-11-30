//! The backend context used by `helia-render` and `helia-pdf`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::content::{Content, Inline};
use crate::hash::Hash;
use crate::ids::EntryId;
use crate::spec::{ExternRequest, ExternResult};

/// Which backend a layout renders for (`helia.target`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Html,
    Pdf,
}

impl Target {
    pub fn as_str(self) -> &'static str {
        match self {
            Target::Html => "html",
            Target::Pdf => "pdf",
        }
    }
}

/// Services a backend needs while printing a page. Implemented by
/// `helia-build`, stubbed by `helia-testing::StubRenderCtx`.
pub trait RenderCtx {
    /// A child's content for transclusion: its `transcluded` layout applied,
    /// its own transclusions still unexpanded. `None` if missing or not
    /// visible under the current profile.
    fn child(&self, id: &EntryId) -> Option<Arc<Content>>;

    /// Title of an entry, for entry links without a body and transclusion
    /// headers.
    fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>>;

    /// A link to this site itself (under `[project] base-url`, ignoring `www.`
    /// and a trailing slash), as a link within the site: the home page for the
    /// root, else the path. `None` for any other URL.
    fn site_url(&self, _url: &str) -> Option<String> {
        None
    }

    /// An entry's byline (its kind's `byline`), shown after its title in
    /// transclusion headers.
    fn entry_byline(&self, _id: &EntryId) -> Option<Vec<Inline>> {
        None
    }

    /// Class-based highlighted HTML for a code block (inner HTML of `<code>`).
    fn highlight(&self, lang: &str, text: &str) -> Arc<str>;

    fn asset_url(&self, hash: &Hash) -> String;

    /// Result of an extern call; `None` while pending (render placeholder).
    /// `Some(Err)` when it failed (render an error placeholder).
    fn extern_result(&self, req: &ExternRequest) -> Option<Result<ExternResult, String>>;

    /// URL of an entry's page; `None` if the entry is not written under this
    /// profile (links render as plain text).
    fn entry_url(&self, id: &EntryId) -> Option<String>;

    fn target(&self) -> Target;

    /// Whether `helia.html` elements pass through (profile `allow-html`).
    fn allow_html(&self) -> bool {
        true
    }

    /// Whether `$..$` math is requested as MathML (`[math] html`, HTML
    /// pages only; see [`crate::ExternRequest::typst_math_mathml`]).
    fn math_mathml(&self) -> bool {
        false
    }
}
