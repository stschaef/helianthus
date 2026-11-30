//! Backend-independent page processing shared by `helia-render` and `helia-pdf`:
//! transclusion expansion with heading shift, and footnote collection.

use std::collections::BTreeSet;

use crate::content::{Block, Content, Inline, TitleOpt, Walk, block_children};
use crate::diag::{Diagnostic, codes};
use crate::ids::EntryId;
use crate::render_ctx::RenderCtx;

/// Options for [`expand`].
#[derive(Clone, Debug, Default)]
pub struct ExpandOpts {
    /// Maximum transclusion depth (`Some(1)`: children but no grandchildren).
    pub max_depth: Option<u32>,
}

/// Replace every [`Block::Transclude`] in `page` with a
/// [`Block::Transcluded`] holding the child's content, recursively.
///
/// Heading levels: the root entry's own headings are unchanged. A child
/// transcluded from an entry whose title level is `b` (0 for the root) gets
/// title level `L = opts.level.unwrap_or(b + 1)` and its headings are shifted
/// by `L`. Children the context does not provide (missing, or not visible
/// under the profile) are omitted. Cycles produce an error block and an
/// `E-TRANSCLUDE-CYCLE` diagnostic.
pub fn expand(page: &Content, root: &EntryId, ctx: &dyn RenderCtx, opts: &ExpandOpts) -> (Content, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let mut stack = vec![root.clone()];
    let mut out = page.clone();
    expand_in(&mut out, 0, 0, &mut stack, ctx, opts, &mut diags);
    (out, diags)
}

fn expand_in(
    c: &mut Content,
    base: u8,
    depth: u32,
    stack: &mut Vec<EntryId>,
    ctx: &dyn RenderCtx,
    opts: &ExpandOpts,
    diags: &mut Vec<Diagnostic>,
) {
    let Content::Block(blocks) = c else { return };
    let mut i = 0;
    while i < blocks.len() {
        if let Block::Transclude { id, opts: t } = &blocks[i] {
            let id = id.clone();
            let t = t.clone();
            if stack.contains(&id) {
                let chain: Vec<_> = stack.iter().map(|e| e.to_string()).chain([id.to_string()]).collect();
                let msg = format!("transclusion cycle: {}", chain.join(" -> "));
                diags.push(Diagnostic::error(codes::E_TRANSCLUDE_CYCLE, msg.clone()));
                blocks[i] = Block::Error { code: codes::E_TRANSCLUDE_CYCLE.into(), message: msg };
                i += 1;
                continue;
            }
            if opts.max_depth.is_some_and(|m| depth >= m) {
                blocks.remove(i);
                continue;
            }
            let Some(child) = ctx.child(&id) else {
                blocks.remove(i);
                continue;
            };
            let level = t.level.unwrap_or(base.saturating_add(1)).max(1);
            let mut body = (*child).clone();
            shift_headings(&mut body, level);
            stack.push(id.clone());
            expand_in(&mut body, level, depth + 1, stack, ctx, opts, diags);
            stack.pop();
            let title = match t.title {
                // A section's heading is the title alone; a nested entry's
                // header carries its byline too.
                TitleOpt::Auto if t.section => ctx.entry_title(&id),
                TitleOpt::Auto => ctx.entry_title(&id).map(|mut title| {
                    if let Some(b) = ctx.entry_byline(&id) {
                        title.push(Inline::Span {
                            role: crate::Symbol::new("byline"),
                            attrs: Default::default(),
                            body: b,
                        });
                    }
                    title
                }),
                TitleOpt::None => None,
                TitleOpt::Custom(v) => Some(v),
            };
            if t.section
                && let Some(title) = title
            {
                // The title as this page's own heading; the renderer makes the
                // heading and the body after it one section.
                let heading = Block::Heading { level, body: title, numbering: None, outlined: true };
                let body = Block::Transcluded { id, title: None, expanded: true, numbered: false, depth: level, body };
                blocks.splice(i..=i, [heading, body]);
                i += 2;
                continue;
            }
            blocks[i] =
                Block::Transcluded { id, title, expanded: t.expanded, numbered: t.numbered, depth: level, body };
            i += 1;
            continue;
        }
        if let Block::Group { role, attrs, body } = &blocks[i]
            && role.as_str() == EXT_TRANSCLUSION
        {
            blocks[i] = ext_transclusion(attrs, body, base, depth, stack, ctx, opts, diags);
            i += 1;
            continue;
        }
        match &mut blocks[i] {
            Block::Labelled { body, .. } => {
                let mut tmp = Content::Block(vec![std::mem::replace(&mut **body, Block::Rule)]);
                expand_in(&mut tmp, base, depth, stack, ctx, opts, diags);
                if let Content::Block(mut v) = tmp
                    && v.len() == 1
                {
                    **body = v.pop().unwrap();
                }
            }
            b => {
                for child in block_children(b) {
                    expand_in(child, base, depth, stack, ctx, opts, diags);
                }
            }
        }
        i += 1;
    }
}

/// Group role of a transcluded external page (`@base/external`
/// `transclude`): expanded like a transclusion of the entry named by its
/// `entry` attribute (the page's virtual entry ID, which need not exist).
/// Attributes `expanded`, `numbered` (`"false"` turns them off) and `level`
/// (explicit title level); a first `ext-title` group in the body is the
/// title (none: no title, no collapsible header).
pub const EXT_TRANSCLUSION: &str = "ext-transclusion";

#[allow(clippy::too_many_arguments)]
fn ext_transclusion(
    attrs: &crate::content::Attrs,
    body: &Content,
    base: u8,
    depth: u32,
    stack: &mut Vec<EntryId>,
    ctx: &dyn RenderCtx,
    opts: &ExpandOpts,
    diags: &mut Vec<Diagnostic>,
) -> Block {
    let get = |k: &str| attrs.iter().find(|(n, _)| n.as_str() == k).map(|(_, v)| v.as_str());
    let id = EntryId::new(get("entry").unwrap_or("external"));
    let level = get("level").and_then(|l| l.parse::<u8>().ok()).unwrap_or(base.saturating_add(1)).max(1);
    let mut blocks = match body {
        Content::Block(b) => b.clone(),
        Content::Inline(v) => vec![Block::Paragraph(v.clone())],
    };
    let title = match blocks.first() {
        Some(Block::Group { role, body: t, .. }) if role.as_str() == "ext-title" => {
            let t = match t {
                Content::Inline(v) => v.clone(),
                other => vec![Inline::text(other.plain_text().trim())],
            };
            blocks.remove(0);
            Some(t)
        }
        _ => None,
    };
    let mut body = Content::Block(blocks);
    shift_headings(&mut body, level);
    expand_in(&mut body, level, depth + 1, stack, ctx, opts, diags);
    Block::Transcluded {
        id,
        title,
        expanded: get("expanded") != Some("false"),
        numbered: get("numbered") != Some("false"),
        depth: level,
        body,
    }
}

/// Add `by` to every heading level in `c` (not descending into nested
/// `Transcluded` bodies, which carry their own shift).
pub fn shift_headings(c: &mut Content, by: u8) {
    if by == 0 {
        return;
    }
    let Content::Block(blocks) = c else { return };
    for b in blocks {
        shift_block(b, by);
    }
}

fn shift_block(b: &mut Block, by: u8) {
    match b {
        Block::Heading { level, .. } => *level = level.saturating_add(by),
        Block::Transcluded { .. } => {}
        Block::Labelled { body, .. } => shift_block(body, by),
        other => {
            for c in block_children(other) {
                shift_headings(c, by);
            }
        }
    }
}

/// Replace every [`Inline::Footnote`] with a numbered [`Inline::FootnoteRef`]
/// in document order and return the matching [`Block::FootnoteDef`]s.
pub fn collect_footnotes(c: &mut Content) -> Vec<Block> {
    let mut defs = Vec::new();
    let mut n = 0u32;
    // Footnote bodies may themselves contain footnotes; iterate to a fixpoint.
    let mut pending: Vec<(u32, Content)> = Vec::new();
    c.walk_inlines(&mut |i| {
        if let Inline::Footnote(body) = i {
            n += 1;
            pending.push((n, std::mem::take(body)));
            *i = Inline::FootnoteRef(n);
        }
    });
    while let Some((num, mut body)) = (!pending.is_empty()).then(|| pending.remove(0)) {
        let mut inner = Vec::new();
        body.walk_inlines(&mut |i| {
            if let Inline::Footnote(b) = i {
                n += 1;
                inner.push((n, std::mem::take(b)));
                *i = Inline::FootnoteRef(n);
            }
        });
        pending.extend(inner);
        defs.push(Block::FootnoteDef { number: num, body });
    }
    defs.sort_by_key(|b| if let Block::FootnoteDef { number, .. } = b { *number } else { 0 });
    defs
}

/// IDs of every entry transcluded (directly or not) in an expanded tree.
pub fn transcluded_ids(c: &Content) -> BTreeSet<EntryId> {
    let mut out = BTreeSet::new();
    let mut c = c.clone();
    c.walk_blocks(&mut |b| {
        if let Block::Transcluded { id, .. } = b {
            out.insert(id.clone());
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;
    use crate::content::TranscludeOpts;
    use crate::hash::Hash;
    use crate::render_ctx::Target;
    use crate::spec::{ExternRequest, ExternResult};

    struct Ctx(BTreeMap<EntryId, Arc<Content>>);
    impl RenderCtx for Ctx {
        fn child(&self, id: &EntryId) -> Option<Arc<Content>> {
            self.0.get(id).cloned()
        }
        fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>> {
            Some(vec![Inline::text(id.as_str())])
        }
        fn highlight(&self, _: &str, t: &str) -> Arc<str> {
            t.into()
        }
        fn asset_url(&self, h: &Hash) -> String {
            h.to_hex()
        }
        fn extern_result(&self, _: &ExternRequest) -> Option<Result<ExternResult, String>> {
            None
        }
        fn entry_url(&self, id: &EntryId) -> Option<String> {
            Some(format!("/{id}.html"))
        }
        fn target(&self) -> Target {
            Target::Html
        }
    }

    fn tr(id: &str) -> Block {
        Block::Transclude { id: id.into(), opts: TranscludeOpts::default() }
    }
    fn h(level: u8) -> Block {
        Block::Heading { level, body: vec![Inline::text("h")], numbering: None, outlined: true }
    }

    #[test]
    fn shift_and_depth() {
        let ctx = Ctx(BTreeMap::from([
            ("a".into(), Arc::new(Content::Block(vec![h(1), tr("b")]))),
            ("b".into(), Arc::new(Content::Block(vec![h(1)]))),
        ]));
        let page = Content::Block(vec![h(1), tr("a")]);
        let (out, d) = expand(&page, &"root".into(), &ctx, &ExpandOpts::default());
        assert!(d.is_empty());
        let Content::Block(v) = &out else { panic!() };
        let Block::Transcluded { depth: 1, body: Content::Block(a), .. } = &v[1] else { panic!("{v:?}") };
        assert!(matches!(a[0], Block::Heading { level: 2, .. }));
        let Block::Transcluded { depth: 2, body: Content::Block(b), .. } = &a[1] else { panic!() };
        assert!(matches!(b[0], Block::Heading { level: 3, .. }));

        let (out, _) = expand(&page, &"root".into(), &ctx, &ExpandOpts { max_depth: Some(1) });
        assert_eq!(transcluded_ids(&out), BTreeSet::from(["a".into()]));
    }

    #[test]
    fn section_title_is_a_heading_of_the_page() {
        let ctx = Ctx(BTreeMap::from([("a".into(), Arc::new(Content::Block(vec![h(1)])))]));
        let opts = TranscludeOpts { section: true, ..Default::default() };
        let page = Content::Block(vec![Block::Transclude { id: "a".into(), opts }]);
        let (out, d) = expand(&page, &"root".into(), &ctx, &ExpandOpts::default());
        assert!(d.is_empty());
        let Content::Block(v) = &out else { panic!() };
        let Block::Heading { level: 1, body, .. } = &v[0] else { panic!("{v:?}") };
        assert_eq!(body, &vec![Inline::text("a")]);
        let Block::Transcluded { title: None, depth: 1, body: Content::Block(a), .. } = &v[1] else { panic!("{v:?}") };
        assert!(matches!(a[0], Block::Heading { level: 2, .. }));
    }

    #[test]
    fn cycle() {
        let ctx = Ctx(BTreeMap::from([("a".into(), Arc::new(Content::Block(vec![tr("root")])))]));
        let (_, d) = expand(&Content::Block(vec![tr("a")]), &"root".into(), &ctx, &ExpandOpts::default());
        assert_eq!(d[0].code, codes::E_TRANSCLUDE_CYCLE);
    }

    #[test]
    fn footnotes() {
        let mut c = Content::Block(vec![Block::Paragraph(vec![
            Inline::text("a"),
            Inline::Footnote(Content::Inline(vec![Inline::text("x"), Inline::Footnote(Content::text("y"))])),
            Inline::Footnote(Content::text("z")),
        ])]);
        let defs = collect_footnotes(&mut c);
        assert_eq!(defs.len(), 3);
        let Content::Block(v) = &c else { panic!() };
        let Block::Paragraph(p) = &v[0] else { panic!() };
        assert_eq!(p[1], Inline::FootnoteRef(1));
        assert_eq!(p[2], Inline::FootnoteRef(2));
    }
}
