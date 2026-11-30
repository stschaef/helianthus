//! `chunk.eval` (daemon) / `Project::chunk_eval`: the result of one
//! evaluated chunk (`chunk(eval: true)`, helia-elab `babel.rs`), for editors
//! that show results inline (clients/emacs/helia-babel.el). Evaluation happens
//! in the entry's normal passes, so results are cached by program like in a
//! build; this looks the chunk up (by anchor or by a line of the entry
//! source) and returns its rendered result as text.

use helia_core::{Block, Content, EntryId, Inline, Term};
use serde::Serialize;

use crate::project::Project;

/// Result of [`Project::chunk_eval`].
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ChunkEval {
    pub id: String,
    /// Anchor of the chunk (`""` when none was found).
    pub anchor: String,
    pub name: String,
    pub found: bool,
    /// Whether the chunk is evaluated (`eval: true`).
    pub evaluated: bool,
    /// `ok`, `error`, `pending`, or `""` (not evaluated).
    pub status: String,
    /// `output`, `value`, `table`, `image`, `none`.
    pub results: String,
    /// The result as plain text (tables as tab-separated lines).
    pub text: String,
    /// Last line (1-based) of the chunk's code in the entry source, where an
    /// editor puts the result.
    pub end_line: u32,
}

fn inl_text(is: &[Inline], out: &mut String) {
    for i in is {
        match i {
            Inline::Text(t) => out.push_str(t),
            Inline::RawSpan { text, .. } => out.push_str(text),
            Inline::Emph(b) | Inline::Strong(b) => inl_text(b, out),
            Inline::Link { body, .. } => inl_text(body, out),
            Inline::Span { body, .. } => inl_text(body, out),
            Inline::Break => out.push('\n'),
            _ => {}
        }
    }
}

fn content_text(c: &Content, out: &mut String) {
    match c {
        Content::Inline(is) => inl_text(is, out),
        Content::Block(bs) => blocks_text(bs, out),
    }
}

fn blocks_text(bs: &[Block], out: &mut String) {
    for b in bs {
        match b {
            Block::Paragraph(is) => {
                inl_text(is, out);
                out.push('\n');
            }
            Block::Raw { text, .. } => {
                out.push_str(text);
                out.push('\n');
            }
            Block::Table { header, rows, .. } => {
                for r in header.iter().chain(rows.iter()) {
                    let cells: Vec<String> = r
                        .iter()
                        .map(|c| {
                            let mut s = String::new();
                            content_text(c, &mut s);
                            s.trim().to_string()
                        })
                        .collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
            }
            Block::Group { body, .. } | Block::Figure { body, .. } => content_text(body, out),
            Block::Island(_) => out.push_str("[image]\n"),
            _ => {}
        }
    }
}

/// Find the `chunk-results` group of chunk `anchor` in a page.
fn find_results(bs: &[Block], anchor: &str) -> Option<(String, String, String)> {
    for b in bs {
        if let Block::Group { role, attrs, body } = b {
            let attr = |k: &str| attrs.iter().find(|(n, _)| n.as_str() == k).map(|(_, v)| v.clone());
            if role.as_str() == "chunk-results" && attr("chunk").as_deref() == Some(anchor) {
                let mut text = String::new();
                content_text(body, &mut text);
                return Some((attr("status").unwrap_or_default(), attr("results").unwrap_or_default(), text));
            }
            if let Content::Block(inner) = body
                && let Some(r) = find_results(inner, anchor)
            {
                return Some(r);
            }
        } else if let Block::Labelled { body, .. } = b
            && let Some(r) = find_results(std::slice::from_ref(&**body), anchor)
        {
            return Some(r);
        }
    }
    None
}

impl Project {
    /// The result of the evaluated chunk with `anchor`, or of the chunk
    /// whose source (header or code) contains 1-based `line`.
    pub fn chunk_eval(
        &mut self,
        id: &EntryId,
        anchor: Option<&str>,
        line: Option<u32>,
        profile: Option<&str>,
    ) -> ChunkEval {
        let mut out = ChunkEval { id: id.to_string(), ..Default::default() };
        let Some(facts) = self.entry_facts(id) else { return out };
        // chunk-body(entry, hash, anchor, line, after, text); chunk(entry, name, lang, file, order, hash).
        let mut pieces: Vec<(String, u32, u32, String)> = Vec::new();
        for f in facts.iter().filter(|f| f.relation.as_str() == "chunk-body") {
            let a = f.args.get(2).and_then(Term::as_text).unwrap_or("").to_string();
            let start = match f.args.get(3) {
                Some(Term::Int(i)) => *i as u32,
                _ => 0,
            };
            let text = f.args.get(5).and_then(Term::as_text).unwrap_or("");
            let hash = f.args.get(1).and_then(Term::as_text).unwrap_or("").to_string();
            let n = text.lines().count().max(1) as u32;
            pieces.push((a, start, start + n - 1, hash));
        }
        let hit = match (anchor, line) {
            (Some(a), _) => pieces.iter().find(|p| p.0 == a),
            (None, Some(l)) => {
                pieces.iter().filter(|p| p.1 > 0 && p.1.saturating_sub(2) <= l && l <= p.2 + 1).max_by_key(|p| p.1)
            }
            (None, None) => None,
        };
        let Some((a, _, end, hash)) = hit.cloned() else { return out };
        out.anchor = a.clone();
        out.found = true;
        out.end_line = end + 1;
        out.name = facts
            .iter()
            .find(|f| f.relation.as_str() == "chunk" && f.args.get(5).and_then(Term::as_text) == Some(hash.as_str()))
            .and_then(|f| f.args.get(1).and_then(Term::as_text))
            .unwrap_or("")
            .to_string();
        let prof = self.profile_ctx(profile);
        self.run_pass2(std::slice::from_ref(id), &prof);
        let page = self.slots.get(id).and_then(|s| s.p2()).map(|p| p.page.clone());
        if let Some(page) = page
            && let Content::Block(bs) = &*page
            && let Some((status, results, text)) = find_results(bs, &a)
        {
            out.evaluated = true;
            out.status = status;
            out.results = results;
            out.text = text.trim_end().to_string();
        }
        out
    }
}
