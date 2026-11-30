//! Positions: byte offsets in UTF-8 text <-> LSP positions (line, UTF-16
//! code unit column), and incremental text edits.

use lsp_types::{Position, Range};

/// Line start offsets of a text, for position conversion.
#[derive(Clone, Debug)]
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        LineIndex { starts }
    }

    /// LSP position of a byte offset (clamped to the text, snapped back to a
    /// character boundary).
    pub fn position(&self, text: &str, offset: usize) -> Position {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = match self.starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l - 1,
        };
        let start = self.starts[line];
        let col: usize = text[start..offset].chars().map(char::len_utf16).sum();
        Position::new(line as u32, col as u32)
    }

    pub fn range(&self, text: &str, r: std::ops::Range<usize>) -> Range {
        Range::new(self.position(text, r.start), self.position(text, r.end))
    }

    /// Byte offset of an LSP position (clamped: past the end of a line is
    /// the end of that line, past the last line is the end of the text).
    pub fn offset(&self, text: &str, pos: Position) -> usize {
        let line = pos.line as usize;
        if line >= self.starts.len() {
            return text.len();
        }
        let start = self.starts[line];
        let end = self.starts.get(line + 1).map(|e| e - 1).unwrap_or(text.len());
        let mut units = 0usize;
        for (i, c) in text[start..end].char_indices() {
            if units >= pos.character as usize {
                return start + i;
            }
            units += c.len_utf16();
        }
        end
    }
}

/// Apply an LSP content change (a ranged edit, or a full replacement when
/// `range` is `None`).
pub fn apply_change(text: &mut String, range: Option<Range>, new: &str) {
    match range {
        None => *text = new.to_string(),
        Some(r) => {
            let idx = LineIndex::new(text);
            let a = idx.offset(text, r.start);
            let b = idx.offset(text, r.end).max(a);
            text.replace_range(a..b, new);
        }
    }
}

/// The text of the line containing `offset`, up to `offset`.
pub fn line_before(text: &str, offset: usize) -> &str {
    let start = text[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
    &text[start..offset]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_round_trip() {
        let t = "ab\nx😀y é\nlast";
        let idx = LineIndex::new(t);
        let off = t.find('y').unwrap();
        let p = idx.position(t, off);
        assert_eq!(p, Position::new(1, 3));
        assert_eq!(idx.offset(t, p), off);
        assert_eq!(idx.offset(t, Position::new(1, 99)), t.find("\nlast").unwrap());
        assert_eq!(idx.offset(t, Position::new(9, 0)), t.len());
        assert_eq!(idx.position(t, t.len()), Position::new(2, 4));
    }

    #[test]
    fn ranged_edits() {
        let mut t = String::from("hello\nworld");
        apply_change(&mut t, Some(Range::new(Position::new(1, 0), Position::new(1, 5))), "there");
        assert_eq!(t, "hello\nthere");
        apply_change(&mut t, Some(Range::new(Position::new(0, 5), Position::new(0, 5))), "!");
        assert_eq!(t, "hello!\nthere");
        apply_change(&mut t, None, "new");
        assert_eq!(t, "new");
    }
}
