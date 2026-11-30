//! A plain-text fact format (for fixtures, tests and `helia query` debugging)
//! and a stable textual rendering of result rows.
//!
//! One fact per line: `relation arg arg ...`, optionally ending in `.`.
//! Arguments:
//!
//! | Syntax | Term |
//! |---|---|
//! | `@sss-0001` | `Term::Entry` |
//! | `"text"` | `Term::Str` (escapes `\"`, `\\`, `\n`, `\t`) |
//! | `<label>` | `Term::Label` |
//! | `[plain text]` | `Term::Content` (inline text) |
//! | `42`, `-3`, `2.5` | `Term::Int`, `Term::Float` |
//! | `2026-09-24`, `2026-09-24T10:00:00` | `Term::Date`, `Term::DateTime` |
//! | `true`, `false` | `Term::Bool` |
//!
//! Blank lines and lines starting with `%` or `//` are ignored.

use std::sync::Arc;

use helia_core::{Content, Date, DateTime, Diagnostic, EntryId, Fact, Label, Rows, Term};
use ordered_float::OrderedFloat;

use crate::error::parse_error;

/// Parse the fact format described in the module docs.
pub fn parse_facts(src: &str) -> Result<Vec<Fact>, Diagnostic> {
    let mut out = Vec::new();
    let mut offset = 0;
    for line in src.split_inclusive('\n') {
        let base = offset;
        offset += line.len();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('%') || trimmed.starts_with("//") {
            continue;
        }
        let lead = line.len() - line.trim_start().len();
        out.push(parse_fact_line(trimmed.trim_end_matches('.'), base + lead)?);
    }
    Ok(out)
}

fn parse_fact_line(s: &str, base: usize) -> Result<Fact, Diagnostic> {
    let b = s.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    while i < b.len() && !b[i].is_ascii_whitespace() {
        i += 1;
    }
    let rel = &s[..i];
    if rel.is_empty() {
        return Err(parse_error(base..base + 1, "expected a relation name"));
    }
    let mut args = Vec::new();
    loop {
        skip_ws(&mut i);
        if i >= b.len() {
            break;
        }
        let start = i;
        let err = |msg: &str, end: usize| parse_error(base + start..base + end, msg.to_string());
        let term = match b[i] {
            b'"' => {
                i += 1;
                let mut t = String::new();
                loop {
                    let Some(c) = s[i..].chars().next() else { return Err(err("unterminated string", i)) };
                    i += c.len_utf8();
                    match c {
                        '"' => break,
                        '\\' => {
                            let e = s[i..].chars().next().ok_or_else(|| err("bad escape", i))?;
                            i += e.len_utf8();
                            t.push(match e {
                                'n' => '\n',
                                't' => '\t',
                                other => other,
                            });
                        }
                        c => t.push(c),
                    }
                }
                Term::Str(Arc::from(t))
            }
            b'@' => {
                i += 1;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                Term::Entry(EntryId::new(&s[start + 1..i]))
            }
            b'<' => {
                let end = s[i..].find('>').ok_or_else(|| err("unterminated label", b.len()))? + i;
                i = end + 1;
                Term::Label(Label::new(&s[start + 1..end]))
            }
            b'[' => {
                let end = s[i..].find(']').ok_or_else(|| err("unterminated content", b.len()))? + i;
                i = end + 1;
                Term::Content(Arc::new(Content::text(&s[start + 1..end])))
            }
            _ => {
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                let w = &s[start..i];
                if w == "true" || w == "false" {
                    Term::Bool(w == "true")
                } else if let Ok(n) = w.parse::<i64>() {
                    Term::Int(n)
                } else if w.len() == 10
                    && let Ok(d) = w.parse::<Date>()
                {
                    Term::Date(d)
                } else if w.contains('T')
                    && let Ok(d) = w.parse::<DateTime>()
                {
                    Term::DateTime(d)
                } else if let Ok(f) = w.parse::<f64>() {
                    Term::Float(OrderedFloat(f))
                } else {
                    return Err(err(&format!("cannot parse fact argument `{w}`"), i));
                }
            }
        };
        args.push(term);
    }
    Ok(Fact::new(rel, args))
}

/// Render one term in the fact format.
pub fn format_term(t: &Term) -> String {
    match t {
        Term::Entry(e) => format!("@{e}"),
        Term::Str(s) => format!("{s:?}"),
        Term::Label(l) => format!("<{l}>"),
        Term::Content(c) => format!("[{}]", c.plain_text()),
        Term::Int(i) => i.to_string(),
        Term::Float(f) => format!("{:?}", f.0),
        Term::Bool(b) => b.to_string(),
        Term::Date(d) => d.to_string(),
        Term::DateTime(d) => d.to_string(),
    }
}

/// Render a fact in the fact format.
pub fn format_fact(f: &Fact) -> String {
    let mut s = f.relation.to_string();
    for a in &f.args {
        s.push(' ');
        s.push_str(&format_term(a));
    }
    s
}

/// Render rows as a stable plain-text table (used for snapshots and the CLI).
pub fn format_rows(rows: &Rows) -> String {
    let header: Vec<String> = rows.columns.iter().map(|c| format!("?{c}")).collect();
    let body: Vec<Vec<String>> = rows.rows.iter().map(|r| r.iter().map(format_term).collect()).collect();
    let mut widths: Vec<usize> = header.iter().map(String::len).collect();
    for r in &body {
        for (w, c) in widths.iter_mut().zip(r) {
            *w = (*w).max(c.chars().count());
        }
    }
    let line = |cells: &[String]| {
        let parts: Vec<String> =
            cells.iter().zip(&widths).map(|(c, w)| format!("{c}{}", " ".repeat(w - c.chars().count()))).collect();
        parts.join(" | ").trim_end().to_string()
    };
    let mut out = String::new();
    out.push_str(&line(&header));
    out.push('\n');
    out.push_str(&widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("-+-"));
    out.push('\n');
    for r in &body {
        out.push_str(&line(r));
        out.push('\n');
    }
    out.push_str(&format!("({} row{})\n", rows.rows.len(), if rows.rows.len() == 1 { "" } else { "s" }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let src = "% comment\ntag @a \"x y\" <l> [Title] 3 -2 2.5 2026-09-24 2026-09-24T01:02:03 true.\n\n";
        let facts = parse_facts(src).unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(format_fact(&facts[0]), "tag @a \"x y\" <l> [Title] 3 -2 2.5 2026-09-24 2026-09-24T01:02:03 true");
        let again = parse_facts(&format_fact(&facts[0])).unwrap();
        assert_eq!(again, facts);
        assert!(parse_facts("tag @a \"x").is_err());
        assert!(parse_facts("tag ?x").is_err());
    }
}
