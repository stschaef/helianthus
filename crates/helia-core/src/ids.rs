//! Identifiers and source spans.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

macro_rules! interned {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Arc<str>);

        impl $name {
            pub fn new(s: impl AsRef<str>) -> Self {
                Self(Arc::from(s.as_ref()))
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:?})", stringify!($name), &*self.0)
            }
        }
        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self::new(s)
            }
        }
        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self(Arc::from(s))
            }
        }
        impl std::borrow::Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }
    };
}

interned!(
    /// An entry ID: the file stem of an `.hel` file, e.g. `sss-00DM`, or a
    /// base-library name such as `@base/todo`, or a bibliography key.
    EntryId
);
interned!(
    /// A typst label `<name>` on a block, without the angle brackets.
    Label
);
interned!(
    /// An interned name: relation names, field names, variable names, kinds.
    Symbol
);

impl EntryId {
    /// True for IDs under the reserved `@base/` prefix.
    pub fn is_base(&self) -> bool {
        self.0.starts_with("@base/")
    }
}

/// A byte range in the source of one entry.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub entry: EntryId,
    pub range: Range<usize>,
}

impl PartialOrd for Span {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Span {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.entry, self.range.start, self.range.end).cmp(&(&other.entry, other.range.start, other.range.end))
    }
}

impl Span {
    pub fn new(entry: EntryId, range: Range<usize>) -> Self {
        Self { entry, range }
    }

    /// Compute 0-based (line, column) of the span start in `src`.
    /// Columns count UTF-8 bytes.
    pub fn line_col(&self, src: &str) -> (usize, usize) {
        let upto = &src[..self.range.start.min(src.len())];
        let line = upto.matches('\n').count();
        let col = upto.rfind('\n').map(|i| upto.len() - i - 1).unwrap_or(upto.len());
        (line, col)
    }
}

impl fmt::Debug for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}..{}", self.entry, self.range.start, self.range.end)
    }
}
