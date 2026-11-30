//! Evaluation of Forester syntax: macro expansion, scoping, dynamic
//! variables, frontmatter collection. A port of the relevant parts of
//! Forester's `Expand.ml` and `Eval.ml`.
//!
//! User macros (`\def`, `\let`) are expanded completely, as Forester does;
//! math is evaluated in TeX mode and serialized to a TeX string, so the
//! user's LaTeX macros are expanded before math translation.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ir::{C, Doc, DxArg, DxAtom, DxQuery, DxRule, Flags, Prim, plain_text};
use crate::syntax::{self, Delim, DxProp, DxSequent, DxTerm, Node, Path};

/// A binding in the lexical environment.
#[derive(Clone, Debug)]
pub enum Binding {
    Clo(Rc<Closure>),
    Content(Vec<C>),
    Sym(String),
}

/// A macro: parameters, body, and the environment it was defined in.
#[derive(Debug)]
pub struct Closure {
    pub params: Vec<String>,
    pub body: Vec<Node>,
    pub env: Env,
}

/// The lexical environment.
pub type Env = Rc<HashMap<Path, Binding>>;
type Dyn = Rc<HashMap<String, Vec<C>>>;

/// A macro defined at the top level of a tree, in definition order.
#[derive(Clone, Debug)]
pub struct ExportedDef {
    pub path: Path,
    pub closure: Rc<Closure>,
}

/// A warning produced while evaluating.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalWarning {
    pub tree: String,
    pub line: u32,
    pub message: String,
}

/// Source access for `\import`.
pub trait Loader {
    /// The source of the tree with this ID, if it exists.
    fn source(&self, id: &str) -> Option<String>;
}

impl Loader for HashMap<String, String> {
    fn source(&self, id: &str) -> Option<String> {
        self.get(id).cloned()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Tex,
}

/// Evaluator state shared across the trees of one conversion (the import
/// cache lives here).
pub struct Evaluator {
    loader: Rc<dyn Loader>,
    cache: HashMap<String, Rc<HashMap<Path, Binding>>>,
    loading: HashSet<String>,
    /// Warnings of the tree currently being evaluated.
    pub warnings: Vec<EvalWarning>,
    tree: String,
    mode: Mode,
    docs: Vec<Doc>,
    line: u32,
}

/// The result of evaluating one tree.
pub struct Evaluated {
    pub doc: Doc,
    /// Top-level `\def`s, for macro trees.
    pub defs: Vec<ExportedDef>,
    pub warnings: Vec<EvalWarning>,
}

const BUILTIN_REL: &[(&str, &str)] = &[
    ("has-tag", "has-tag"),
    ("has-taxon", "has-taxon"),
    ("has-author", "authored-by"),
    ("has-direct-contributor", "has-direct-contributor"),
    ("transcludes", "transcludes"),
    ("links-to", "links-to"),
    ("is-reference", "is-reference"),
    ("is-person", "is-person"),
    ("is-node", "is-node"),
    ("is-article", "is-article"),
    ("is-asset", "is-asset"),
    ("in-host", "in-host"),
];

impl Evaluator {
    pub fn new(loader: Rc<dyn Loader>) -> Self {
        Evaluator {
            loader,
            cache: HashMap::new(),
            loading: HashSet::new(),
            warnings: Vec::new(),
            tree: String::new(),
            mode: Mode::Text,
            docs: Vec::new(),
            line: 1,
        }
    }

    fn warn(&mut self, msg: impl Into<String>) {
        let w = EvalWarning { tree: self.tree.clone(), line: self.line, message: msg.into() };
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// Evaluate a parsed tree.
    pub fn eval_tree(&mut self, id: &str, nodes: &[Node]) -> Evaluated {
        let saved = (std::mem::take(&mut self.tree), std::mem::take(&mut self.docs), self.mode, self.line);
        let saved_warnings = std::mem::take(&mut self.warnings);
        self.tree = id.to_string();
        self.mode = Mode::Text;
        self.docs = vec![Doc { id: Some(id.to_string()), ..Doc::default() }];
        let mut exports = HashMap::new();
        let mut defs = Vec::new();
        let body = self.seq(nodes, Rc::new(HashMap::new()), Rc::new(HashMap::new()), Some((&mut exports, &mut defs)));
        let mut doc = self.docs.pop().unwrap_or_default();
        doc.body = body;
        self.cache.insert(id.to_string(), Rc::new(exports));
        let warnings = std::mem::replace(&mut self.warnings, saved_warnings);
        (self.tree, self.docs, self.mode, self.line) = saved;
        Evaluated { doc, defs, warnings }
    }

    /// The exports of a tree (its top-level `\def`s and `\export`s).
    fn exports_of(&mut self, id: &str) -> Option<Rc<HashMap<Path, Binding>>> {
        if let Some(e) = self.cache.get(id) {
            return Some(e.clone());
        }
        if self.loading.contains(id) {
            self.warn(format!("import cycle through `{id}`"));
            return None;
        }
        let src = self.loader.source(id)?;
        let nodes = match syntax::parse(&src) {
            Ok(n) => n,
            Err(e) => {
                self.warn(format!("cannot parse imported tree `{id}`: {e}"));
                return None;
            }
        };
        self.loading.insert(id.to_string());
        let _ = self.eval_tree(id, &nodes);
        self.loading.remove(id);
        self.cache.get(id).cloned()
    }

    /// Evaluate a macro body with its parameters bound to [`C::Param`], for
    /// converting a macro definition into a typst function.
    /// With `tex`, the body is evaluated in TeX (math) mode.
    pub fn eval_symbolic(&mut self, tree: &str, clo: &Closure, tex: bool) -> (Vec<C>, Vec<EvalWarning>) {
        let saved = (std::mem::take(&mut self.tree), std::mem::take(&mut self.docs), self.mode);
        let saved_warnings = std::mem::take(&mut self.warnings);
        self.tree = tree.to_string();
        self.mode = if tex { Mode::Tex } else { Mode::Text };
        self.docs = vec![Doc::default()];
        let mut env = clo.env.clone();
        for p in &clo.params {
            Rc::make_mut(&mut env).insert(vec![p.clone()], Binding::Content(vec![C::Param(p.clone())]));
        }
        let out = self.seq(&clo.body, env, Rc::new(HashMap::new()), None);
        let w = std::mem::replace(&mut self.warnings, saved_warnings);
        (self.tree, self.docs, self.mode) = saved;
        (out, w)
    }

    fn doc(&mut self) -> &mut Doc {
        if self.docs.is_empty() {
            self.docs.push(Doc::default());
        }
        self.docs.last_mut().expect("doc stack")
    }

    fn seq(
        &mut self,
        nodes: &[Node],
        mut env: Env,
        mut dy: Dyn,
        mut top: Option<(&mut HashMap<Path, Binding>, &mut Vec<ExportedDef>)>,
    ) -> Vec<C> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < nodes.len() {
            let node = &nodes[i];
            i += 1;
            match node {
                Node::Text(s) => push_text(&mut out, s),
                Node::HashIdent(s) => push_text(&mut out, &format!("#{s}")),
                Node::Verbatim(v) => out.push(C::Verbatim(v.clone())),
                Node::Math { display, body, line } => {
                    self.line = *line;
                    let saved = self.mode;
                    self.mode = Mode::Tex;
                    let b = self.seq(body, env.clone(), dy.clone(), None);
                    self.mode = saved;
                    out.push(C::Math { display: *display, body: b, line: *line });
                }
                Node::Group(Delim::Squares, x) => {
                    if let [Node::Group(Delim::Squares, y)] = x.as_slice() {
                        let dest = plain_text(&self.seq(y, env.clone(), dy.clone(), None)).trim().to_string();
                        out.push(C::Link { dest, title: None });
                    } else if let Some(Node::Group(Delim::Parens, y)) = nodes.get(i) {
                        i += 1;
                        let dest = plain_text(&self.seq(y, env.clone(), dy.clone(), None)).trim().to_string();
                        let title = self.seq(x, env.clone(), dy.clone(), None);
                        out.push(C::Link { dest, title: Some(title) });
                    } else {
                        push_text(&mut out, "[");
                        let b = self.seq(x, env.clone(), dy.clone(), None);
                        extend(&mut out, b);
                        push_text(&mut out, "]");
                    }
                }
                Node::Group(d, x) => {
                    push_text(&mut out, d.open());
                    let b = self.seq(x, env.clone(), dy.clone(), None);
                    extend(&mut out, b);
                    push_text(&mut out, d.close());
                }
                Node::Subtree(addr, body) => {
                    let parent = self.docs.last().and_then(|d| d.id.clone());
                    self.docs.push(Doc { id: addr.clone(), parent, ..Doc::default() });
                    let b = self.seq(body, env.clone(), dy.clone(), None);
                    let mut doc = self.docs.pop().unwrap_or_default();
                    doc.body = b;
                    out.push(C::Subtree { doc: Box::new(doc), flags: flags_of(&dy) });
                }
                Node::Def { exported, path, params, body } => {
                    let clo = Rc::new(Closure { params: params.clone(), body: body.clone(), env: env.clone() });
                    let b = Binding::Clo(clo.clone());
                    Rc::make_mut(&mut env).insert(path.clone(), b.clone());
                    if *exported && let Some((ex, defs)) = top.as_mut() {
                        ex.insert(path.clone(), b);
                        defs.push(ExportedDef { path: path.clone(), closure: clo });
                    }
                }
                Node::Fun(..) => self.warn("`\\fun` is not supported by the converter; dropped"),
                Node::Scope(body) => {
                    let b = self.seq(body, env.clone(), dy.clone(), None);
                    extend(&mut out, b);
                }
                Node::Put(k, v) => {
                    let key = self.dyn_key(&env, k);
                    let val = self.seq(v, env.clone(), dy.clone(), None);
                    Rc::make_mut(&mut dy).insert(key, val);
                }
                Node::Default(k, v) => {
                    let key = self.dyn_key(&env, k);
                    if !dy.contains_key(&key) {
                        let val = self.seq(v, env.clone(), dy.clone(), None);
                        Rc::make_mut(&mut dy).insert(key, val);
                    }
                }
                Node::Get(k) => {
                    let key = self.dyn_key(&env, k);
                    match dy.get(&key) {
                        Some(v) => extend(&mut out, v.clone()),
                        None => self.warn(format!("`\\get` of unset dynamic variable `{key}`")),
                    }
                }
                Node::Alloc(p) => {
                    Rc::make_mut(&mut env).insert(p.clone(), Binding::Sym(p.join("/")));
                }
                Node::Import { target, public } => {
                    self.doc().imports.push((target.clone(), *public));
                    match self.exports_of(target) {
                        Some(ex) => {
                            let m = Rc::make_mut(&mut env);
                            for (k, v) in ex.iter() {
                                m.insert(k.clone(), v.clone());
                            }
                            if *public && let Some((top_ex, _)) = top.as_mut() {
                                for (k, v) in ex.iter() {
                                    top_ex.insert(k.clone(), v.clone());
                                }
                            }
                        }
                        None => self.warn(format!("imported tree `{target}` not found")),
                    }
                }
                Node::Namespace(p, body) => {
                    self.warn(format!("`\\namespace {}` is treated as a plain scope", p.join("/")));
                    let b = self.seq(body, env.clone(), dy.clone(), None);
                    extend(&mut out, b);
                }
                Node::Open(_) | Node::Xmlns(..) => {}
                Node::Xml(prefix, name) => {
                    let mut attrs = Vec::new();
                    while let (Some(Node::Group(Delim::Squares, k)), Some(Node::Group(Delim::Braces, v))) =
                        (nodes.get(i), nodes.get(i + 1))
                    {
                        let mut key = String::new();
                        syntax::flatten_text(k, &mut key);
                        let val = self.seq(v, env.clone(), dy.clone(), None);
                        attrs.push((key.trim().to_string(), val));
                        i += 2;
                    }
                    let body = if let Some(Node::Group(Delim::Braces, b)) = nodes.get(i) {
                        i += 1;
                        self.seq(b, env.clone(), dy.clone(), None)
                    } else {
                        vec![]
                    };
                    out.push(C::Xml { prefix: prefix.clone(), name: name.clone(), attrs, body });
                }
                Node::Each(var, items, body) => {
                    for item in items {
                        if let Node::Group(Delim::Braces, content) = item {
                            let v = self.seq(content, env.clone(), dy.clone(), None);
                            let mut e = env.clone();
                            Rc::make_mut(&mut e).insert(vec![var.clone()], Binding::Content(v));
                            let b = self.seq(body, e, dy.clone(), None);
                            extend(&mut out, b);
                        }
                    }
                }
                Node::Datalog(_) => self.warn("a `\\datalog` block outside `\\query`/`\\execute` was dropped"),
                Node::Unsupported(what, line) => {
                    self.line = *line;
                    self.warn(format!("`\\{what}` is not supported by the converter; dropped"));
                }
                Node::Ident(path, line) => {
                    self.line = *line;
                    self.ident(path, nodes, &mut i, &env, &dy, &mut out);
                }
            }
        }
        out
    }

    fn dyn_key(&self, env: &Env, k: &Path) -> String {
        match env.get(k) {
            Some(Binding::Sym(s)) => s.clone(),
            _ => k.join("/"),
        }
    }

    /// Pop the next argument (a braces group or a verbatim) off the tape.
    fn pop_arg<'n>(&mut self, nodes: &'n [Node], i: &mut usize, what: &str) -> Option<&'n [Node]> {
        match nodes.get(*i) {
            Some(Node::Group(Delim::Braces, b)) => {
                *i += 1;
                Some(b.as_slice())
            }
            Some(n @ (Node::Verbatim(_) | Node::Datalog(_))) => {
                *i += 1;
                Some(std::slice::from_ref(n))
            }
            _ => {
                self.warn(format!("`\\{what}` expects an argument"));
                None
            }
        }
    }

    fn pop_eval(&mut self, nodes: &[Node], i: &mut usize, env: &Env, dy: &Dyn, what: &str) -> Vec<C> {
        match self.pop_arg(nodes, i, what) {
            Some(a) => self.seq(a, env.clone(), dy.clone(), None),
            None => vec![],
        }
    }

    fn pop_text(&mut self, nodes: &[Node], i: &mut usize, env: &Env, dy: &Dyn, what: &str) -> String {
        let c = self.pop_eval(nodes, i, env, dy, what);
        normalize_ws(&plain_text(&c))
    }

    fn ident(&mut self, path: &Path, nodes: &[Node], i: &mut usize, env: &Env, dy: &Dyn, out: &mut Vec<C>) {
        if let Some(b) = env.get(path).cloned() {
            match b {
                Binding::Content(c) => extend(out, c),
                Binding::Sym(s) => push_text(out, &s),
                Binding::Clo(clo) => {
                    let mut cenv = clo.env.clone();
                    for p in &clo.params {
                        let v = self.pop_eval(nodes, i, env, dy, &path.join("/"));
                        Rc::make_mut(&mut cenv).insert(vec![p.clone()], Binding::Content(v));
                    }
                    let b = self.seq(&clo.body, cenv, dy.clone(), None);
                    extend(out, b);
                }
            }
            return;
        }
        let name = path.join("/");
        if path.len() == 1
            && let Some(p) = Prim::from_name(&name)
        {
            let c = self.pop_eval(nodes, i, env, dy, &name);
            out.push(C::Prim(p, trim_ws(c)));
            return;
        }
        match name.as_str() {
            "transclude" => {
                let id = self.pop_text(nodes, i, env, dy, "transclude");
                out.push(C::Transclude { id, flags: flags_of(dy) });
            }
            "ref" => {
                let id = self.pop_text(nodes, i, env, dy, "ref");
                out.push(C::Ref(id));
            }
            "cite" => {
                let key = self.pop_text(nodes, i, env, dy, "cite");
                out.push(C::Cite(key));
            }
            "title" => {
                let t = self.pop_eval(nodes, i, env, dy, "title");
                self.doc().title = Some(trim_ws(t));
            }
            "taxon" => {
                let t = self.pop_text(nodes, i, env, dy, "taxon");
                self.doc().taxon = Some(t);
            }
            "date" => {
                let t = self.pop_text(nodes, i, env, dy, "date");
                self.doc().date = Some(t);
            }
            "meta" => {
                let k = self.pop_text(nodes, i, env, dy, "meta");
                let v = self.pop_eval(nodes, i, env, dy, "meta");
                self.doc().metas.push((k, trim_ws(v)));
            }
            "author" | "author/literal" => {
                let a = self.pop_text(nodes, i, env, dy, "author");
                self.doc().authors.push(a);
            }
            "contributor" | "contributor/literal" => {
                let a = self.pop_text(nodes, i, env, dy, "contributor");
                self.doc().contributors.push(a);
            }
            "tag" => {
                let t = self.pop_text(nodes, i, env, dy, "tag");
                self.doc().tags.push(t);
            }
            "parent" => {
                let p = self.pop_text(nodes, i, env, dy, "parent");
                self.doc().parent = Some(p);
            }
            "number" => {
                let _ = self.pop_text(nodes, i, env, dy, "number");
            }
            "route-asset" => {
                let p = self.pop_text(nodes, i, env, dy, "route-asset");
                out.push(C::RouteAsset(p));
            }
            "current-tree" => {
                let id = self.docs.first().and_then(|d| d.id.clone()).unwrap_or_default();
                push_text(out, &id);
            }
            "tex" => {
                let saved = self.mode;
                self.mode = Mode::Tex;
                let pre = self.pop_eval(nodes, i, env, dy, "tex");
                let body = self.pop_eval(nodes, i, env, dy, "tex");
                self.mode = saved;
                out.push(C::Tex { preamble: crate::ir::tex_string(&pre), body: crate::ir::tex_string(&body) });
            }
            "query" => match self.pop_arg(nodes, i, "query") {
                Some([Node::Datalog(DxSequent::Query { var, pos, neg })]) => {
                    let q = DxQuery {
                        var: var.clone(),
                        pos: pos.iter().map(|p| self.dx_atom(p, env, dy)).collect(),
                        neg: neg.iter().map(|p| self.dx_atom(p, env, dy)).collect(),
                    };
                    let limit = dy.get("query/limit").map(|v| plain_text(v).trim().to_string());
                    out.push(C::Query { query: q, flags: flags_of(dy), limit });
                }
                _ => self.warn("`\\query` expects a `\\datalog{?X -: ...}` query"),
            },
            "execute" => match self.pop_arg(nodes, i, "execute") {
                Some([Node::Datalog(DxSequent::Rule { concl, prems })]) => {
                    let r = DxRule {
                        head: self.dx_atom(concl, env, dy),
                        body: prems.iter().map(|p| self.dx_atom(p, env, dy)).collect(),
                    };
                    self.doc().rules.push(r);
                }
                _ => self.warn("`\\execute` expects a `\\datalog{rel ?X -: ...}` rule"),
            },
            "_" | "," | ";" => {
                out.push(C::TexCs(format!("\\{name}")));
            }
            _ => {
                if path.len() == 2
                    && path[0] == "rel"
                    && let Some((_, r)) = BUILTIN_REL.iter().find(|(k, _)| *k == path[1])
                {
                    push_text(out, &format!("org.forester.rel.{r}"));
                    return;
                }
                if self.mode == Mode::Tex && path.len() == 1 {
                    out.push(C::TexCs(tex_cs(&name)));
                } else {
                    if self.mode == Mode::Text {
                        self.warn(format!("unresolved identifier `\\{name}` (kept as text)"));
                    }
                    out.push(C::Unresolved(name));
                }
            }
        }
    }

    fn dx_atom(&mut self, p: &DxProp, env: &Env, dy: &Dyn) -> DxAtom {
        let rel = normalize_ws(&plain_text(&self.seq(&p.rel, env.clone(), dy.clone(), None)));
        let args = p
            .args
            .iter()
            .map(|a| match a {
                DxTerm::Var(v) => DxArg::Var(v.clone()),
                DxTerm::Content(c) | DxTerm::Uri(c) => {
                    DxArg::Const(normalize_ws(&plain_text(&self.seq(c, env.clone(), dy.clone(), None))))
                }
            })
            .collect();
        DxAtom { rel, args }
    }
}

/// Forester's `TeX_cs.parse` + `pp_tex_cs`: `\word ` or `\c` followed by the
/// rest of the identifier.
fn tex_cs(name: &str) -> String {
    let alpha: String = name.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if alpha.is_empty() {
        let mut cs = name.chars();
        let c = cs.next().unwrap_or(' ');
        format!("\\{c}{}", cs.as_str())
    } else {
        format!("\\{alpha} {}", &name[alpha.len()..])
    }
}

fn flags_of(dy: &Dyn) -> Flags {
    let b = |k: &str| -> Option<bool> {
        dy.get(k).and_then(|v| match plain_text(v).trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        })
    };
    Flags {
        expanded: b("transclude/expanded"),
        numbered: b("transclude/numbered"),
        toc: b("transclude/toc"),
        heading: b("transclude/heading"),
        metadata: b("transclude/metadata"),
    }
}

fn push_text(out: &mut Vec<C>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(C::Text(t)) = out.last_mut() {
        t.push_str(s);
    } else {
        out.push(C::Text(s.to_string()));
    }
}

fn extend(out: &mut Vec<C>, cs: Vec<C>) {
    for c in cs {
        match c {
            C::Text(t) => push_text(out, &t),
            c => out.push(c),
        }
    }
}

/// Trim leading and trailing whitespace text (Forester's `trim_whitespace`).
pub fn trim_ws(mut c: Vec<C>) -> Vec<C> {
    while let Some(C::Text(t)) = c.first_mut() {
        let s = t.trim_start().to_string();
        if s.is_empty() {
            c.remove(0);
        } else {
            *t = s;
            break;
        }
    }
    while let Some(C::Text(t)) = c.last_mut() {
        let s = t.trim_end().to_string();
        if s.is_empty() {
            c.pop();
        } else {
            *t = s;
            break;
        }
    }
    c
}

/// Collapse runs of whitespace to one space and trim.
pub fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(src: &str, lib: &[(&str, &str)]) -> Evaluated {
        let map: HashMap<String, String> = lib.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut ev = Evaluator::new(Rc::new(map));
        let nodes = syntax::parse(src).unwrap();
        ev.eval_tree("t", &nodes)
    }

    #[test]
    fn macros_expand_in_math() {
        let e = eval("\\import{m}\\p{#{\\prn{x}}}", &[("m", "\\def\\prn[x]{#{\\left(\\x\\right)}}")]);
        let C::Prim(Prim::P, b) = &e.doc.body[0] else { panic!("{:?}", e.doc.body) };
        let C::Math { body, .. } = &b[0] else { panic!() };
        assert_eq!(crate::ir::tex_string(body), "\\left (x\\right )");
    }

    #[test]
    fn frontmatter() {
        let e = eval("\\title{T}\\taxon{Definition}\\tag{a}\\meta{status}{done}\\author{me}\\date{2024-01-01}", &[]);
        assert_eq!(e.doc.taxon.as_deref(), Some("Definition"));
        assert_eq!(e.doc.tags, vec!["a"]);
        assert_eq!(e.doc.metas[0].0, "status");
        assert_eq!(e.doc.authors, vec!["me"]);
    }

    #[test]
    fn put_affects_transclude() {
        let e = eval("\\put\\transclude/expanded{false}\\transclude{x}", &[]);
        assert_eq!(
            e.doc.body,
            vec![C::Transclude { id: "x".into(), flags: Flags { expanded: Some(false), ..Flags::default() } }]
        );
    }

    #[test]
    fn links() {
        let e = eval("\\p{[a](b) [[c]]}", &[]);
        let C::Prim(_, b) = &e.doc.body[0] else { panic!() };
        assert!(matches!(&b[0], C::Link { dest, title: Some(_) } if dest == "b"));
        assert!(matches!(&b[2], C::Link { dest, title: None } if dest == "c"));
    }
}
