//! Tokenizer for the Datalog dialect.

use std::ops::Range;

use helia_core::{Date, DateTime, Diagnostic};

use crate::error::parse_error;

/// A token kind.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tok {
    /// `?Name` (without the `?`). `?_` is lexed as [`Tok::Wild`].
    Var(String),
    /// Relation names, keywords and function names (may contain `-`, `_`, `.`, `/`).
    Ident(String),
    Str(String),
    Int(i64),
    Float(f64),
    Date(Date),
    DateTime(DateTime),
    /// `_` or `?_`.
    Wild,
    Comma,
    Dot,
    LParen,
    RParen,
    /// `-:`
    QueryArrow,
    /// `<-`
    RuleArrow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Eof,
}

impl Tok {
    pub(crate) fn describe(&self) -> String {
        match self {
            Tok::Var(v) => format!("variable `?{v}`"),
            Tok::Ident(i) => format!("`{i}`"),
            Tok::Str(s) => format!("string {s:?}"),
            Tok::Int(i) => format!("number `{i}`"),
            Tok::Float(f) => format!("number `{f}`"),
            Tok::Date(d) => format!("date `{d}`"),
            Tok::DateTime(d) => format!("datetime `{d}`"),
            Tok::Wild => "`_`".into(),
            Tok::Comma => "`,`".into(),
            Tok::Dot => "`.`".into(),
            Tok::LParen => "`(`".into(),
            Tok::RParen => "`)`".into(),
            Tok::QueryArrow => "`-:`".into(),
            Tok::RuleArrow => "`<-`".into(),
            Tok::Eq => "`=`".into(),
            Tok::Ne => "`!=`".into(),
            Tok::Lt => "`<`".into(),
            Tok::Le => "`<=`".into(),
            Tok::Gt => "`>`".into(),
            Tok::Ge => "`>=`".into(),
            Tok::Plus => "`+`".into(),
            Tok::Minus => "`-`".into(),
            Tok::Star => "`*`".into(),
            Tok::Eof => "end of program".into(),
        }
    }
}

/// A token with its byte range in the program source.
#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub tok: Tok,
    pub range: Range<usize>,
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic()
}
fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
/// Joiners allowed inside identifiers when followed by an identifier char.
fn is_ident_joiner(c: u8) -> bool {
    matches!(c, b'-' | b'.' | b'/')
}

/// Tokenize `src`. Whitespace, `//` and `%` line comments are skipped.
pub(crate) fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'%' || (c == b'/' && b.get(i + 1) == Some(&b'/')) {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        let start = i;
        let tok = match c {
            b',' => {
                i += 1;
                Tok::Comma
            }
            b'.' => {
                i += 1;
                Tok::Dot
            }
            b'(' => {
                i += 1;
                Tok::LParen
            }
            b')' => {
                i += 1;
                Tok::RParen
            }
            b'+' => {
                i += 1;
                Tok::Plus
            }
            b'*' => {
                i += 1;
                Tok::Star
            }
            b'-' if b.get(i + 1) == Some(&b':') => {
                i += 2;
                Tok::QueryArrow
            }
            b'-' => {
                i += 1;
                Tok::Minus
            }
            b'<' if b.get(i + 1) == Some(&b'-') => {
                i += 2;
                Tok::RuleArrow
            }
            b'<' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Le
            }
            b'<' => {
                i += 1;
                Tok::Lt
            }
            b'>' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Ge
            }
            b'>' => {
                i += 1;
                Tok::Gt
            }
            b'=' => {
                i += 1;
                if b.get(i) == Some(&b'=') {
                    i += 1;
                }
                Tok::Eq
            }
            b'!' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Ne
            }
            b'?' => {
                i += 1;
                let s = i;
                while i < b.len()
                    && (is_ident_char(b[i])
                        || (b[i] == b'-' && b.get(i + 1).is_some_and(|&c| c.is_ascii_alphanumeric())))
                {
                    i += 1;
                }
                if s == i {
                    return Err(parse_error(start..i, "expected a variable name after `?`"));
                }
                let name = &src[s..i];
                if name == "_" { Tok::Wild } else { Tok::Var(name.to_string()) }
            }
            b'_' if !b.get(i + 1).is_some_and(|&c| is_ident_char(c)) => {
                i += 1;
                Tok::Wild
            }
            b'"' => {
                i += 1;
                let mut s = String::new();
                loop {
                    let Some(&c) = b.get(i) else {
                        return Err(parse_error(start..i, "unterminated string literal"));
                    };
                    match c {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' => {
                            let esc = b.get(i + 1).copied();
                            match esc {
                                Some(b'"') => s.push('"'),
                                Some(b'\\') => s.push('\\'),
                                Some(b'n') => s.push('\n'),
                                Some(b't') => s.push('\t'),
                                _ => return Err(parse_error(i..i + 2, "unknown escape in string literal")),
                            }
                            i += 2;
                        }
                        _ => {
                            // Copy one UTF-8 scalar.
                            let ch = src[i..].chars().next().expect("in bounds");
                            s.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                }
                Tok::Str(s)
            }
            // Forester quoting: '{text} (braces may nest).
            b'\'' if b.get(i + 1) == Some(&b'{') => {
                i += 2;
                let s = i;
                let mut depth = 1;
                while i < b.len() {
                    match b[i] {
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if i >= b.len() {
                    return Err(parse_error(start..i, "unterminated '{...} literal"));
                }
                let text = src[s..i].to_string();
                i += 1;
                Tok::Str(text)
            }
            c if c.is_ascii_digit() => lex_number(src, &mut i)?,
            c if is_ident_start(c) => {
                while i < b.len()
                    && (is_ident_char(b[i])
                        || (is_ident_joiner(b[i]) && b.get(i + 1).is_some_and(|&c| is_ident_char(c))))
                {
                    i += 1;
                }
                Tok::Ident(src[start..i].to_string())
            }
            _ => {
                let ch = src[i..].chars().next().expect("in bounds");
                return Err(parse_error(i..i + ch.len_utf8(), format!("unexpected character {ch:?}")));
            }
        };
        out.push(Token { tok, range: start..i });
    }
    out.push(Token { tok: Tok::Eof, range: b.len()..b.len() });
    Ok(out)
}

fn digits(b: &[u8], i: usize, n: usize) -> bool {
    i + n <= b.len() && b[i..i + n].iter().all(u8::is_ascii_digit)
}

fn lex_number(src: &str, i: &mut usize) -> Result<Tok, Diagnostic> {
    let b = src.as_bytes();
    let start = *i;
    // Date: YYYY-MM-DD, optionally THH:MM[:SS].
    if digits(b, start, 4)
        && b.get(start + 4) == Some(&b'-')
        && digits(b, start + 5, 2)
        && b.get(start + 7) == Some(&b'-')
        && digits(b, start + 8, 2)
    {
        let mut end = start + 10;
        let date: Date = src[start..end]
            .parse()
            .map_err(|_| parse_error(start..end, format!("invalid date `{}`", &src[start..end])))?;
        if b.get(end) == Some(&b'T') && digits(b, end + 1, 2) && b.get(end + 3) == Some(&b':') && digits(b, end + 4, 2)
        {
            end += 6;
            if b.get(end) == Some(&b':') && digits(b, end + 1, 2) {
                end += 3;
            }
            let dt: DateTime = src[start..end]
                .parse()
                .map_err(|_| parse_error(start..end, format!("invalid datetime `{}`", &src[start..end])))?;
            *i = end;
            return Ok(Tok::DateTime(dt));
        }
        *i = end;
        return Ok(Tok::Date(date));
    }
    let mut end = start;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    if b.get(end) == Some(&b'.') && b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
        }
        let f: f64 = src[start..end].parse().map_err(|_| parse_error(start..end, "invalid number"))?;
        *i = end;
        return Ok(Tok::Float(f));
    }
    let n: i64 = src[start..end].parse().map_err(|_| parse_error(start..end, "integer literal out of range"))?;
    *i = end;
    Ok(Tok::Int(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<Tok> {
        lex(s).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn basics() {
        assert_eq!(
            toks("?X -: link-label ?X \"a\" _, ?D <= date-add today 7 % c\n// c2"),
            vec![
                Tok::Var("X".into()),
                Tok::QueryArrow,
                Tok::Ident("link-label".into()),
                Tok::Var("X".into()),
                Tok::Str("a".into()),
                Tok::Wild,
                Tok::Comma,
                Tok::Var("D".into()),
                Tok::Le,
                Tok::Ident("date-add".into()),
                Tok::Ident("today".into()),
                Tok::Int(7),
                Tok::Eof
            ]
        );
    }

    #[test]
    fn dates_and_numbers() {
        assert_eq!(
            toks("2026-09-24 2026-09-24T10:30 3.5 12 '{status-done}"),
            vec![
                Tok::Date(Date::new(2026, 9, 24).unwrap()),
                Tok::DateTime("2026-09-24T10:30:00".parse().unwrap()),
                Tok::Float(3.5),
                Tok::Int(12),
                Tok::Str("status-done".into()),
                Tok::Eof
            ]
        );
        assert_eq!(toks("foo 1."), vec![Tok::Ident("foo".into()), Tok::Int(1), Tok::Dot, Tok::Eof]);
        assert_eq!(
            toks("a.b ?A-b ?A - 1"),
            vec![
                Tok::Ident("a.b".into()),
                Tok::Var("A-b".into()),
                Tok::Var("A".into()),
                Tok::Minus,
                Tok::Int(1),
                Tok::Eof
            ]
        );
    }

    #[test]
    fn errors() {
        assert!(lex("\"abc").is_err());
        assert!(lex("2026-02-30").is_err());
        assert!(lex("#").is_err());
    }
}
