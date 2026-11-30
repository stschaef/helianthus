//! Message framing on the Unix socket.
//!
//! Two framings are accepted on every connection, detected per message:
//!
//! - **newline** (the default, what the Emacs client uses): one compact JSON
//!   document per line;
//! - **Content-Length** (as LSP): `Content-Length: N\r\n\r\n` followed by N
//!   bytes of JSON.
//!
//! A message starting with `{` or `[` is newline-framed; anything else is
//! read as headers. Responses and notifications use the framing of the last
//! request received on the connection (newline before any request).

use std::io::{self, BufRead, Write};

/// Wire framing of a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    /// One JSON document per line.
    #[default]
    Newline,
    /// `Content-Length` header, blank line, body.
    ContentLength,
}

/// Largest accepted message (64 MiB).
pub const MAX_MESSAGE: usize = 64 << 20;

/// Read one message. `Ok(None)` at end of stream.
pub fn read_message<R: BufRead>(r: &mut R) -> io::Result<Option<(Framing, Vec<u8>)>> {
    // Skip whitespace between messages.
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok(None);
        }
        let n = buf.iter().take_while(|b| b.is_ascii_whitespace()).count();
        if n == 0 {
            break;
        }
        r.consume(n);
    }
    let first = r.fill_buf()?[0];
    if first == b'{' || first == b'[' {
        let mut line = Vec::new();
        <&mut R as io::Read>::take(&mut *r, MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut line)?;
        if line.len() > MAX_MESSAGE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
        }
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        return Ok(Some((Framing::Newline, line)));
    }
    let mut len: Option<usize> = None;
    loop {
        let mut h = String::new();
        if <&mut R as io::Read>::take(&mut *r, 8192).read_line(&mut h)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of stream in headers"));
        }
        let h = h.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        let Some((k, v)) = h.split_once(':') else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad header line {h:?}")));
        };
        if k.trim().eq_ignore_ascii_case("content-length") {
            len = Some(v.trim().parse().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length"))?);
        }
    }
    let len = len.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok(Some((Framing::ContentLength, body)))
}

/// Write one message (`body` must be compact JSON without raw newlines for
/// the newline framing; `serde_json::to_vec` output qualifies).
pub fn write_message<W: Write>(w: &mut W, framing: Framing, body: &[u8]) -> io::Result<()> {
    match framing {
        Framing::Newline => {
            let mut buf = Vec::with_capacity(body.len() + 1);
            buf.extend_from_slice(body);
            buf.push(b'\n');
            w.write_all(&buf)?;
        }
        Framing::ContentLength => {
            let mut buf = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
            buf.extend_from_slice(body);
            w.write_all(&buf)?;
        }
    }
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_framings_on_one_stream() {
        let input = b"{\"a\":1}\n  Content-Length: 7\r\n\r\n{\"b\":2}\n[1,2]";
        let mut r = io::BufReader::new(&input[..]);
        assert_eq!(read_message(&mut r).unwrap(), Some((Framing::Newline, b"{\"a\":1}".to_vec())));
        assert_eq!(read_message(&mut r).unwrap(), Some((Framing::ContentLength, b"{\"b\":2}".to_vec())));
        assert_eq!(read_message(&mut r).unwrap(), Some((Framing::Newline, b"[1,2]".to_vec())));
        assert_eq!(read_message(&mut r).unwrap(), None);
    }

    #[test]
    fn writes_round_trip() {
        let mut out = Vec::new();
        write_message(&mut out, Framing::ContentLength, b"{}").unwrap();
        write_message(&mut out, Framing::Newline, b"[]").unwrap();
        assert_eq!(out, b"Content-Length: 2\r\n\r\n{}[]\n");
        let mut r = io::BufReader::new(&out[..]);
        assert_eq!(read_message(&mut r).unwrap().unwrap().1, b"{}");
        assert_eq!(read_message(&mut r).unwrap().unwrap().1, b"[]");
    }

    #[test]
    fn bad_headers_are_errors() {
        let mut r = io::BufReader::new(&b"Hello\r\n\r\n"[..]);
        assert!(read_message(&mut r).is_err());
        let mut r = io::BufReader::new(&b"X-Other: 1\r\n\r\n"[..]);
        assert!(read_message(&mut r).is_err());
    }
}

/// Escape every non-ASCII character of serialized JSON as `\uXXXX`
/// (surrogate pairs above the BMP). Valid because non-ASCII characters
/// only occur inside JSON strings.
pub fn ascii_json(body: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(body);
    let mut out = String::with_capacity(body.len() + 16);
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out.into_bytes()
}

#[cfg(test)]
mod ascii_tests {
    #[test]
    fn escapes_non_ascii_losslessly() {
        let v = serde_json::json!({ "t": "é — 𝔽", "k": "plain" });
        let bytes = serde_json::to_vec(&v).unwrap();
        let esc = super::ascii_json(&bytes);
        assert!(esc.is_ascii());
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&esc).unwrap(), v);
    }
}
