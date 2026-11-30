//! Diagnostic constructors.
//!
//! Spans produced by this crate carry an empty [`EntryId`]: the byte range is
//! relative to the program string handed to the parser. Callers that know
//! which entry (and at which offset) the program came from should rewrite
//! `span.entry` and shift `span.range`.

use std::ops::Range;

use helia_core::{Diagnostic, EntryId, Span, codes};

fn span(range: Range<usize>) -> Span {
    Span::new(EntryId::default(), range)
}

pub(crate) fn parse_error(range: Range<usize>, msg: impl Into<String>) -> Diagnostic {
    let msg = msg.into();
    Diagnostic::error(codes::E_DATALOG_PARSE, format!("{msg} (at bytes {}..{})", range.start, range.end))
        .with_span(span(range.clone()))
        .with_note(format!("byte range {}..{} of the Datalog program", range.start, range.end))
}

pub(crate) fn unsafe_error(range: Range<usize>, msg: impl Into<String>) -> Diagnostic {
    let msg = msg.into();
    Diagnostic::error(codes::E_DATALOG_UNSAFE, format!("{msg} (at bytes {}..{})", range.start, range.end))
        .with_span(span(range))
        .with_note("every variable in a rule head, a negation, a comparison or a string predicate must be bound by a positive atom or by `?V = expr`")
}

pub(crate) fn unstratifiable_error(range: Range<usize>, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(codes::E_DATALOG_UNSTRATIFIABLE, msg.into())
        .with_span(span(range))
        .with_note("a relation may not depend on itself through `not` or an aggregate")
}

pub(crate) fn shape_error(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(codes::E_QUERY_SHAPE, msg.into())
}
