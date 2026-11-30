//! `helia-elab`: the evaluator and type checker of the Helianthus compiler.
//!
//! Entries are parsed with `typst-syntax` and evaluated by our own
//! tree-walking evaluator into an HTML-oriented [`Content`] tree, facts,
//! exports and dependency edges ([`Module`]). See `README.md` for the
//! supported subset of typst and the deliberate differences.
//!
//! The public API:
//!
//! - [`elaborate`] / [`elaborate_with`]: one entry, one pass.
//! - [`infer`]: inferred types of top-level bindings (golden tests, hover).
//! - [`eval_repr`]: evaluate pure code and return typst's `repr` (T2).
//! - [`call_func`]: call a function value outside an entry (layouts).

pub mod actions;
mod babel;
mod builtins;
mod content;
mod data;
mod datetime;
mod elab;
mod eval;
mod infer;
mod kind;
mod links;
mod literate;
mod markup;
mod mathexpand;
mod methods;
mod namespace;
pub use namespace::export_call;
mod ops;
mod rules;
mod source;
mod stack;
mod state;
mod stratify;
mod value;

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_core::{
    Args, AssetRecord, CaptureRecord, CaptureRequest, Date, Diagnostic, EntryId, EntryInfo, ExternRequest,
    ExternResult, Host, KindSpec, Module, Pass, Rows, Shape, Symbol, TocItem, Type, Value, codes,
};

pub use elab::ElabOptions;

/// Elaborate one entry in one pass.
///
/// `Pass::Facts` stubs queries (empty results) and does not validate links;
/// `Pass::Render { target }` runs queries through the host, validates links,
/// labels and citations, renders citation labels, and applies the kind's
/// layout (filling `Module.page` and `Module.transcluded`).
///
/// Never panics; every problem is a diagnostic in `Module.diagnostics`.
pub fn elaborate(host: &dyn Host, id: &EntryId, src: &str, pass: Pass) -> Module {
    elaborate_with(host, id, src, pass, &ElabOptions::default())
}

/// [`elaborate`] with options (strict metadata checking, step budget).
pub fn elaborate_with(host: &dyn Host, id: &EntryId, src: &str, pass: Pass, opts: &ElabOptions) -> Module {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| elab::run(host, id, src, pass, opts)));
    match r {
        Ok(m) => m,
        Err(_) => Module {
            id: id.clone(),
            diagnostics: vec![
                Diagnostic::error(codes::E_RUNTIME, "internal error in the elaborator (this is a bug)")
                    .with_span(helia_core::Span::new(id.clone(), 0..0)),
            ],
            ..Default::default()
        },
    }
}

/// Infer the types of the top-level bindings of an entry.
///
/// Returns the generalized type of every top-level `let` (including
/// `_`-prefixed ones) and the type diagnostics (`E-TYPE`, `E-ARITY`,
/// `E-CATEGORY`).
pub fn infer(host: &dyn Host, id: &EntryId, src: &str) -> (BTreeMap<Symbol, Type>, Vec<Diagnostic>) {
    let parsed = source::Parsed::new(id, src);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| infer::check_parsed(host, &parsed)));
    r.unwrap_or_default()
}

/// Evaluate a pure code-mode program (no host, no `helia` namespace) and
/// return the typst `repr` of its value. Used for differential testing.
pub fn eval_repr(src: &str) -> Result<String, Diagnostic> {
    let r = std::panic::catch_unwind(|| eval_repr_inner(src));
    r.unwrap_or_else(|_| Err(Diagnostic::error(codes::E_RUNTIME, "internal error in the evaluator")))
}

fn eval_repr_inner(src: &str) -> Result<String, Diagnostic> {
    let v = eval_value(src)?;
    Ok(ops::repr(&v))
}

/// Evaluate a pure code-mode program to a value.
pub fn eval_value(src: &str) -> Result<Value, Diagnostic> {
    let host = NullHost;
    let id = EntryId::new("<eval>");
    let wrapped = format!("#{{\n{src}\n}}");
    let parsed = source::Parsed::new(&id, &wrapped);
    if let Some(e) = parsed.source.root().errors_and_warnings().0.into_iter().next() {
        return Err(Diagnostic::error(codes::E_SYNTAX, e.message.to_string()));
    }
    let mut vm = eval::Vm::new(&host, Pass::Facts, parsed.clone());
    vm.pure = true;
    let root = parsed.source.root();
    let block = root.children().find_map(|n| n.cast::<typst_syntax::ast::CodeBlock>());
    let Some(block) = block else { return Err(Diagnostic::error(codes::E_SYNTAX, "expected code")) };
    let r = vm.eval(typst_syntax::ast::Expr::CodeBlock(block));
    match r {
        Ok(v) => {
            if let Some(d) = vm.diags.into_iter().find(|d| d.is_error()) {
                return Err(d);
            }
            if vm.flow.is_some() {
                return Err(Diagnostic::error(codes::E_RUNTIME, "control flow outside of loop or function"));
            }
            Ok(v)
        }
        Err(eval::Ctrl::Error(d)) => Err(*d),
        Err(eval::Ctrl::Silent) => {
            Err(vm.diags.into_iter().next().unwrap_or_else(|| Diagnostic::error(codes::E_RUNTIME, "evaluation failed")))
        }
    }
}

/// Call a function value (a layout, a kind's apply function, a closure from
/// an entry's exports) with the given arguments.
pub fn call_func(host: &dyn Host, f: &Value, args: Args, pass: Pass) -> Result<Value, Diagnostic> {
    let id = EntryId::new("<call>");
    let parsed = source::Parsed::new(&id, "");
    let mut vm = eval::Vm::new(host, pass, parsed.clone());
    let span = parsed.source.root().span();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vm.call_value(f.clone(), args, span)));
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(eval::Ctrl::Error(d))) => Err(*d),
        Ok(Err(eval::Ctrl::Silent)) => Err(Diagnostic::error(codes::E_RUNTIME, "call failed")),
        Err(_) => Err(Diagnostic::error(codes::E_RUNTIME, "internal error in the evaluator")),
    }
}

/// A host that knows nothing (pure evaluation).
struct NullHost;

impl Host for NullHost {
    fn read_entry(&self, _: &EntryId) -> Option<Arc<str>> {
        None
    }
    fn resolve_import(&self, id: &EntryId, _: &Symbol) -> Result<Value, Diagnostic> {
        Err(Diagnostic::error(codes::E_IMPORT, format!("no entry {id}")))
    }
    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic> {
        Err(Diagnostic::error(codes::E_IMPORT, format!("no entry {id}")))
    }
    fn query(&self, _: &str, _: Option<&Shape>) -> Result<Rows, Diagnostic> {
        Ok(Rows::default())
    }
    fn call_extern(&self, _: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        Err(Diagnostic::error(codes::E_EXTERN, "externs are unavailable here"))
    }
    fn capture(&self, _: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        Err(Diagnostic::error(codes::E_CAPTURE, "captures are unavailable here"))
    }
    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        Err(Diagnostic::error(codes::E_ASSET, format!("no asset {name:?}")))
    }
    fn kind(&self, _: &Symbol) -> Option<Arc<KindSpec>> {
        None
    }
    fn entry_info(&self, _: &EntryId) -> Option<EntryInfo> {
        None
    }
    fn toc(&self, _: &EntryId) -> Vec<TocItem> {
        vec![]
    }
    fn today(&self) -> Date {
        Date::today()
    }
}
