//! The evaluated form of a tree: Forester's macros expanded, frontmatter
//! collected, subtrees nested. The emitter prints this as typst.

/// Primitive formatting commands of Forester (`\p`, `\em`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prim {
    P,
    Em,
    Strong,
    Li,
    Ol,
    Ul,
    Code,
    Blockquote,
    Pre,
    Figure,
    Figcaption,
}

impl Prim {
    pub fn from_name(s: &str) -> Option<Prim> {
        Some(match s {
            "p" => Prim::P,
            "em" => Prim::Em,
            "strong" => Prim::Strong,
            "li" => Prim::Li,
            "ol" => Prim::Ol,
            "ul" => Prim::Ul,
            "code" => Prim::Code,
            "blockquote" => Prim::Blockquote,
            "pre" => Prim::Pre,
            "figure" => Prim::Figure,
            "figcaption" => Prim::Figcaption,
            _ => return None,
        })
    }
}

/// Transclusion flags set with `\put\transclude/...`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub expanded: Option<bool>,
    pub numbered: Option<bool>,
    pub toc: Option<bool>,
    pub heading: Option<bool>,
    pub metadata: Option<bool>,
}

/// A Datalog term after evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DxArg {
    Var(String),
    Const(String),
}

/// A Datalog proposition after evaluation: the relation name is resolved
/// (e.g. `org.forester.rel.has-tag`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DxAtom {
    pub rel: String,
    pub args: Vec<DxArg>,
}

/// An evaluated Datalog query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DxQuery {
    pub var: String,
    pub pos: Vec<DxAtom>,
    pub neg: Vec<DxAtom>,
}

/// An evaluated Datalog rule (`\execute\datalog{...}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DxRule {
    pub head: DxAtom,
    pub body: Vec<DxAtom>,
}

/// Evaluated content.
#[derive(Clone, Debug, PartialEq)]
pub enum C {
    Text(String),
    /// A TeX control sequence emitted in math mode (`\alpha `).
    TexCs(String),
    /// An unresolved identifier in text mode (Forester reports an error and
    /// prints it verbatim).
    Unresolved(String),
    Prim(Prim, Vec<C>),
    Math {
        display: bool,
        body: Vec<C>,
        line: u32,
    },
    Verbatim(String),
    Link {
        dest: String,
        title: Option<Vec<C>>,
    },
    Ref(String),
    Cite(String),
    Transclude {
        id: String,
        flags: Flags,
    },
    Subtree {
        doc: Box<Doc>,
        flags: Flags,
    },
    Xml {
        prefix: Option<String>,
        name: String,
        attrs: Vec<(String, Vec<C>)>,
        body: Vec<C>,
    },
    /// `\tex{preamble}{body}`: a LaTeX figure.
    Tex {
        preamble: String,
        body: String,
    },
    Query {
        query: DxQuery,
        flags: Flags,
        limit: Option<String>,
    },
    RouteAsset(String),
    /// A macro parameter while converting a macro definition to a typst
    /// function.
    Param(String),
}

/// One evaluated tree (or subtree).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    /// The address (`\subtree[addr]`), or the file stem for root trees.
    pub id: Option<String>,
    pub title: Option<Vec<C>>,
    pub taxon: Option<String>,
    pub authors: Vec<String>,
    pub contributors: Vec<String>,
    pub date: Option<String>,
    pub tags: Vec<String>,
    pub metas: Vec<(String, Vec<C>)>,
    pub body: Vec<C>,
    /// `(target, public)` for `\import` / `\export`.
    pub imports: Vec<(String, bool)>,
    pub rules: Vec<DxRule>,
    /// Line of the first flagged construct, for reporting.
    pub parent: Option<String>,
}

/// Marks a macro parameter in [`plain_text`] output (link destinations of
/// macro bodies).
pub const PARAM_MARK: char = '\u{1}';
/// Marks a `\route-asset` in [`plain_text`] output (link destinations).
pub const ASSET_MARK: char = '\u{2}';

/// Concatenate the plain text of content (links by title, math by source).
pub fn plain_text(cs: &[C]) -> String {
    let mut s = String::new();
    for c in cs {
        push_plain(c, &mut s);
    }
    s
}

fn push_plain(c: &C, s: &mut String) {
    match c {
        C::Text(t) | C::Verbatim(t) | C::TexCs(t) => s.push_str(t),
        C::Unresolved(n) => {
            s.push('\\');
            s.push_str(n);
        }
        C::Prim(_, b) | C::Xml { body: b, .. } | C::Math { body: b, .. } => {
            for x in b {
                push_plain(x, s)
            }
        }
        C::Link { title: Some(t), .. } => {
            for x in t {
                push_plain(x, s)
            }
        }
        C::Link { dest, title: None } => s.push_str(dest),
        C::Ref(r) | C::Cite(r) => s.push_str(r),
        C::RouteAsset(p) => {
            s.push(ASSET_MARK);
            s.push_str(p);
        }
        C::Param(p) => {
            s.push(PARAM_MARK);
            s.push_str(p);
        }
        _ => {}
    }
}

/// Serialize content evaluated in TeX mode to a TeX string (Forester's
/// `TeX_like.string_of_content`).
pub fn tex_string(cs: &[C]) -> String {
    let mut s = String::new();
    for c in cs {
        push_tex(c, &mut s);
    }
    s
}

fn push_tex(c: &C, s: &mut String) {
    match c {
        C::Text(t) | C::Verbatim(t) | C::TexCs(t) => s.push_str(t),
        C::Unresolved(n) => {
            s.push('\\');
            s.push_str(n);
            s.push(' ');
        }
        C::Math { body, .. } | C::Prim(_, body) | C::Xml { body, .. } => {
            for x in body {
                push_tex(x, s)
            }
        }
        C::Link { title: Some(t), .. } => {
            for x in t {
                push_tex(x, s)
            }
        }
        C::Link { dest, title: None } => s.push_str(dest),
        C::Ref(r) | C::Cite(r) => s.push_str(r),
        C::RouteAsset(p) => s.push_str(p),
        C::Param(p) => {
            s.push_str("\\fxparam{");
            s.push_str(&crate::emit::typst_ident(p));
            s.push('}');
        }
        _ => {}
    }
}
