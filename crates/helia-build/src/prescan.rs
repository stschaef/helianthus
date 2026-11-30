//! A cheap syntactic scan of an entry, done whenever its source changes.
//!
//! The scan finds the edges the scheduler and the cycle check need before
//! any elaboration: literal `#import "id"` targets, kinds declared with a
//! literal `helia.kind(name: "..")` (and their literal `extends:`), and
//! whether the entry applies the `reference` kind with a literal
//! `#show: reference` (first-pass `entry_info` answers from this, so that
//! `@key` classification never creates a dependency cycle between entries).

use std::collections::BTreeSet;

use helia_core::{EntryId, Symbol};
use typst_syntax::ast;
use typst_syntax::{SyntaxKind, SyntaxNode};

/// Result of [`prescan`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prescan {
    /// Literal import targets.
    pub imports: BTreeSet<EntryId>,
    /// Literal include targets (`#include "id"`).
    pub includes: BTreeSet<EntryId>,
    /// Kinds declared with a literal name, with their literal parent.
    pub kinds: Vec<(Symbol, Option<Symbol>)>,
    /// `#show: reference` appears.
    pub shows_reference: bool,
    /// Literal identifier fields of `helia.meta` (`doi`, `eprint`, `isbn`),
    /// for typed links (`link("doi:..")`) resolving to this entry.
    pub idents: Vec<(String, String)>,
}

impl Prescan {
    /// Kind names this entry may look up through `Host::kind`: the parents
    /// of the kinds it declares, plus the default `note`.
    pub fn kind_refs(&self) -> BTreeSet<Symbol> {
        let mut s: BTreeSet<Symbol> = self.kinds.iter().filter_map(|(_, p)| p.clone()).collect();
        let declares_note = self.kinds.iter().any(|(k, _)| k.as_str() == "note");
        // `extends` defaults to `note` and entries without a kind get `note`.
        if !declares_note {
            s.insert(Symbol::new("note"));
        }
        s
    }
}

/// Scan an entry's source.
pub fn prescan(src: &str) -> Prescan {
    let root = typst_syntax::parse(src);
    let mut p = Prescan::default();
    walk(&root, &mut p);
    p
}

fn lit_str(e: ast::Expr) -> Option<String> {
    match e {
        ast::Expr::Str(s) => Some(s.get().to_string()),
        _ => None,
    }
}

fn walk(node: &SyntaxNode, p: &mut Prescan) {
    match node.kind() {
        SyntaxKind::ModuleImport => {
            if let Some(i) = node.cast::<ast::ModuleImport>()
                && let Some(s) = lit_str(i.source())
            {
                p.imports.insert(EntryId::new(s));
            }
        }
        SyntaxKind::ModuleInclude => {
            if let Some(i) = node.cast::<ast::ModuleInclude>()
                && let Some(s) = lit_str(i.source())
            {
                p.includes.insert(EntryId::new(s));
            }
        }
        SyntaxKind::FuncCall => {
            if let Some(call) = node.cast::<ast::FuncCall>() {
                if let Some((src, _)) = helia_elab::export_call(call) {
                    p.imports.insert(EntryId::new(src));
                }
                scan_call(call, p);
            }
        }
        SyntaxKind::ShowRule => {
            if let Some(rule) = node.cast::<ast::ShowRule>()
                && rule.selector().is_none()
                && let ast::Expr::Ident(id) = rule.transform()
                && id.get() == "reference"
            {
                p.shows_reference = true;
            }
        }
        _ => {}
    }
    for c in node.children() {
        walk(c, p);
    }
}

fn scan_call(call: ast::FuncCall, p: &mut Prescan) {
    let ast::Expr::FieldAccess(fa) = call.callee() else { return };
    let ast::Expr::Ident(t) = fa.target() else { return };
    if helia_core::naming::is_namespace(t.get()) && fa.field().get() == "meta" {
        for arg in call.args().items() {
            if let ast::Arg::Named(n) = arg
                && crate::links::IDENT_FIELDS.contains(&n.name().get().as_str())
                && let Some(v) = lit_str(n.expr())
            {
                p.idents.push((n.name().get().to_string(), v));
            }
        }
        return;
    }
    if !helia_core::naming::is_namespace(t.get()) || fa.field().get() != "kind" {
        return;
    }
    let mut name = None;
    let mut extends = None;
    let mut first_pos = None;
    for arg in call.args().items() {
        match arg {
            ast::Arg::Named(n) => match n.name().get().as_str() {
                "name" => name = lit_str(n.expr()),
                "extends" => extends = lit_str(n.expr()),
                _ => {}
            },
            ast::Arg::Pos(e) if first_pos.is_none() => first_pos = lit_str(e),
            _ => {}
        }
    }
    if let Some(n) = name.or(first_pos) {
        p.kinds.push((Symbol::new(&n), extends.map(Symbol::new)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_edges() {
        let p = prescan(
            "#import \"min-0003\": recipe\n#import \"@base/todo\": *\n#include \"x\"\n#show: reference\n\
             #let k = helia.kind(name: \"paper\", extends: \"note\", fields: (:))\n",
        );
        assert_eq!(p.imports.len(), 2);
        assert!(p.imports.contains("min-0003"));
        assert!(p.includes.contains("x"));
        assert!(p.shows_reference);
        assert_eq!(p.kinds, vec![(Symbol::new("paper"), Some(Symbol::new("note")))]);
        assert!(p.kind_refs().contains("note"));
    }
}
