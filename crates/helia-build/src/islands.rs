//! Extern calls ("islands") of one entry, for editor previews
//! (`render.fragments` in helia-daemon, `helia render-fragments`).
//!
//! The content tree carries no source spans, so this returns the requests
//! in document order; callers locate the call expressions in the source
//! themselves (by argument text).

use helia_core::content::{Block, Content, Inline};
use helia_core::{Diagnostic, EntryId, ExternRequest, codes};

use crate::Project;
use crate::ctx::ProfileCtx;

impl Project {
    /// Every extern request (island) of `id`'s own page content (second
    /// pass, memoized like any build), in document order. Transcluded
    /// children are not expanded, so their islands are not included.
    pub fn entry_islands(&mut self, id: &EntryId) -> Result<Vec<ExternRequest>, Diagnostic> {
        self.analyze();
        if !self.slots.contains_key(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`")));
        }
        let base = self.profile_ctx(None);
        let mut visible = base.visible.clone();
        let name = format!("{}\u{0}preview", base.name);
        let view_key = if visible.insert(id.clone()) { name.clone() } else { base.name.clone() };
        let prof = ProfileCtx { name, view_key, profile: base.profile, visible };
        self.run_pass2(std::slice::from_ref(id), &prof);
        let slot = self.slots.get(id).expect("checked");
        let Some(p2) = slot.p2() else { return Ok(vec![]) };
        let mut out = Vec::new();
        content_islands(&p2.page, &mut out);
        Ok(out)
    }
}

pub(crate) fn content_islands(c: &Content, out: &mut Vec<ExternRequest>) {
    match c {
        Content::Block(bs) => bs.iter().for_each(|b| block_islands(b, out)),
        Content::Inline(is) => inlines(is, out),
    }
}

fn inlines(is: &[Inline], out: &mut Vec<ExternRequest>) {
    is.iter().for_each(|i| inline_islands(i, out));
}

fn block_islands(b: &Block, out: &mut Vec<ExternRequest>) {
    match b {
        Block::Paragraph(is) => inlines(is, out),
        Block::Heading { body, .. } => inlines(body, out),
        Block::List { items, .. } => items.iter().for_each(|c| content_islands(c, out)),
        Block::Enum { items, .. } => items.iter().for_each(|i| content_islands(&i.body, out)),
        Block::Terms { items, .. } => items.iter().for_each(|i| {
            inlines(&i.term, out);
            content_islands(&i.description, out);
        }),
        Block::Quote { attribution, body } => {
            if let Some(a) = attribution {
                inlines(a, out);
            }
            content_islands(body, out);
        }
        Block::Figure { body, caption, .. } => {
            content_islands(body, out);
            if let Some(c) = caption {
                inlines(c, out);
            }
        }
        Block::Table { header, rows, .. } => {
            header.iter().flatten().for_each(|c| content_islands(c, out));
            rows.iter().flatten().for_each(|c| content_islands(c, out));
        }
        Block::Island(r) => out.push(r.clone()),
        Block::Widget { slot: Some(c), .. } => content_islands(c, out),
        Block::Html { body, .. } | Block::FootnoteDef { body, .. } | Block::Group { body, .. } => {
            content_islands(body, out)
        }
        Block::Labelled { body, .. } => block_islands(body, out),
        _ => {}
    }
}

fn inline_islands(i: &Inline, out: &mut Vec<ExternRequest>) {
    match i {
        Inline::Emph(b) | Inline::Strong(b) => inlines(b, out),
        Inline::Link { body, .. } | Inline::Html { body, .. } | Inline::Span { body, .. } => inlines(body, out),
        Inline::EntryLink { body: Some(b), .. } => inlines(b, out),
        Inline::LabelRef { supplement: Some(b), .. } | Inline::Cite { supplement: Some(b), .. } => inlines(b, out),
        Inline::Island(r) => out.push(r.clone()),
        Inline::Widget { slot: Some(b), .. } => inlines(b, out),
        Inline::Footnote(c) => content_islands(c, out),
        _ => {}
    }
}
