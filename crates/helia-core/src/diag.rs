//! Diagnostics with stable codes.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::Span;

/// Severity of a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// A diagnostic. `code` is one of [`codes`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: Cow<'static, str>,
    pub severity: Severity,
    pub span: Option<Span>,
    pub message: String,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: Cow::Borrowed(code),
            severity: Severity::Error,
            span: None,
            message: message.into(),
            notes: vec![],
        }
    }
    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self { severity: Severity::Warning, ..Self::error(code, message) }
    }
    pub fn info(code: &'static str, message: impl Into<String>) -> Self {
        Self { severity: Severity::Info, ..Self::error(code, message) }
    }
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// Human rendering: `error[E-CODE]: message\n  --> id:line:col`.
    /// `src` (the entry's source) enables line/column output.
    pub fn render_human(&self, src: Option<&str>) -> String {
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        };
        let mut s = format!("{sev}[{}]: {}", self.code, self.message);
        if let Some(span) = &self.span {
            match src {
                Some(src) => {
                    let (l, c) = span.line_col(src);
                    s.push_str(&format!("\n  --> {}:{}:{}", span.entry, l + 1, c + 1));
                }
                None => s.push_str(&format!("\n  --> {}@{}", span.entry, span.range.start)),
            }
        }
        for n in &self.notes {
            s.push_str(&format!("\n  = note: {n}"));
        }
        s
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render_human(None))
    }
}

/// Stable diagnostic codes. Every code has at least one test that triggers it.
pub mod codes {
    // syntax & language
    pub const E_SYNTAX: &str = "E-SYNTAX";
    pub const E_UNSUPPORTED: &str = "E-UNSUPPORTED";
    pub const E_TYPE: &str = "E-TYPE";
    pub const E_ARITY: &str = "E-ARITY";
    pub const E_UNKNOWN_NAME: &str = "E-UNKNOWN-NAME";
    pub const E_RUNTIME: &str = "E-RUNTIME";
    pub const E_CATEGORY: &str = "E-CATEGORY";
    pub const E_STEP_LIMIT: &str = "E-STEP-LIMIT";
    // modules
    pub const E_IMPORT: &str = "E-IMPORT";
    pub const E_IMPORT_CYCLE: &str = "E-IMPORT-CYCLE";
    // project semantics
    pub const E_DANGLING_LINK: &str = "E-DANGLING-LINK";
    pub const E_VISIBILITY: &str = "E-VISIBILITY";
    pub const E_UNRESOLVED_LABEL: &str = "E-UNRESOLVED-LABEL";
    pub const E_UNKNOWN_KIND: &str = "E-UNKNOWN-KIND";
    pub const E_SCHEMA: &str = "E-SCHEMA";
    pub const E_TRANSCLUDE_CYCLE: &str = "E-TRANSCLUDE-CYCLE";
    pub const E_STRATIFY: &str = "E-STRATIFY";
    pub const E_DUPLICATE_ID: &str = "E-DUPLICATE-ID";
    pub const E_ID_COLLISION: &str = "E-ID-COLLISION";
    pub const E_CITE: &str = "E-CITE";
    pub const E_HTML_DISALLOWED: &str = "E-HTML-DISALLOWED";
    pub const E_QUERY_SHAPE: &str = "E-QUERY-SHAPE";
    // datalog
    pub const E_DATALOG_PARSE: &str = "E-DATALOG-PARSE";
    pub const E_DATALOG_UNSTRATIFIABLE: &str = "E-DATALOG-UNSTRATIFIABLE";
    pub const E_DATALOG_UNSAFE: &str = "E-DATALOG-UNSAFE";
    // effects
    pub const E_EXTERN: &str = "E-EXTERN";
    pub const E_EXTERN_TIMEOUT: &str = "E-EXTERN-TIMEOUT";
    pub const E_EXTERN_OUTPUT: &str = "E-EXTERN-OUTPUT";
    pub const E_EXTERN_ARGS: &str = "E-EXTERN-ARGS";
    pub const E_SANDBOX: &str = "E-SANDBOX";
    pub const E_TYPST: &str = "E-TYPST";
    pub const E_PACKAGE: &str = "E-PACKAGE";
    pub const E_CAPTURE: &str = "E-CAPTURE";
    pub const E_ASSET: &str = "E-ASSET";
    pub const E_WIDGET: &str = "E-WIDGET";
    pub const E_CONFIG: &str = "E-CONFIG";
    pub const E_IO: &str = "E-IO";
    // warnings
    pub const W_UNKNOWN_FIELD: &str = "W-UNKNOWN-FIELD";
    pub const W_UNUSED_IMPORT: &str = "W-UNUSED-IMPORT";
    /// `[build] feed-digest`: public notes wait for a weekly reflection.
    pub const W_FEED_REFLECTION: &str = "W-FEED-REFLECTION";
    pub const W_BIBLIOGRAPHY: &str = "W-BIBLIOGRAPHY";
    pub const W_EMPTY_QUERY: &str = "W-EMPTY-QUERY";
    pub const W_STALE_CAPTURE: &str = "W-STALE-CAPTURE";
    pub const W_PDF_FALLBACK: &str = "W-PDF-FALLBACK";
    /// A `[profiles.NAME] publish-assets` glob that names no asset (a typo,
    /// or a renamed file that is now withheld).
    pub const W_PUBLISH_ASSET: &str = "W-PUBLISH-ASSET";
    /// `forest.*`, the deprecated name of the `helia.*` namespace (reported
    /// only under `helia check --strict`).
    pub const W_DEPRECATED_FOREST: &str = "W-DEPRECATED-FOREST";
    // infos
    /// A project configured by the pre-rename `forest.toml` (rename it to
    /// `helia.toml`; `helia migrate-ext` does).
    pub const I_LEGACY_CONFIG: &str = "I-LEGACY-CONFIG";
    // literate programming (helia-literate, `helia.chunk`, `helia tangle`)
    pub const E_CHUNK: &str = "E-CHUNK";
    pub const E_TANGLE_UNDEFINED: &str = "E-TANGLE-UNDEFINED";
    pub const E_TANGLE_CYCLE: &str = "E-TANGLE-CYCLE";
    pub const E_TANGLE_LANG: &str = "E-TANGLE-LANG";
    pub const E_TANGLE_FILE: &str = "E-TANGLE-FILE";
    pub const E_TANGLE_PATH: &str = "E-TANGLE-PATH";
    pub const E_CHUNK_CHECK: &str = "E-CHUNK-CHECK";
    pub const E_DETANGLE: &str = "E-DETANGLE";
    pub const W_TANGLE_AFTER: &str = "W-TANGLE-AFTER";
}
