//! typst math to TeX (the inverse direction of `helia_texmath::math`).
//!
//! The input is typst math source as stored in `Inline::Math` /
//! `Block::Math` (without `$`). It is parsed with `typst-syntax`, and the
//! syntax tree is printed as TeX that KaTeX, MathJax, pandoc and `pdflatex`
//! (with `amsmath`, `amssymb`, `mathtools`, `stmaryrd`; see
//! [`LATEX_PACKAGES`]) all accept:
//!
//! - symbols by name (`alpha`, `arrow.r.long`, `lt.eq`, `NN`) are resolved
//!   through `codex` (typst's own symbol table) to a Unicode character,
//!   which is mapped to a TeX command ([`char_tex`]); Unicode characters
//!   written directly (as `helia-texmath` emits them) go through the same table;
//! - fractions (`a/b`, `frac`), `binom`, attachments (`x_1^2`, primes,
//!   `attach(..)`), `limits`/`scripts`, roots, `lr`/`abs`/`norm`/`floor`/
//!   `ceil`, `vec`, `mat`, `cases`, accents, font functions (`bb`, `cal`,
//!   `frak`, `sans`, `mono`, `bold`, ...), `op(..)`, `class(..)`, math
//!   styles (`display`, `inline`, ...), `cancel`, braces, text in quotes;
//! - typst's automatic parenthesis removal (`(a+b)/2`, `x_(i=1)`) is
//!   applied.
//!
//! Anything else (code expressions, unknown identifiers, which in typst can
//! only be user definitions) is [`Untranslatable`]; callers keep the typst
//! source (a code span or `\texttt`) and warn.

use std::fmt;

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{SyntaxKind, SyntaxNode};

/// Packages the TeX output may need under LaTeX.
pub const LATEX_PACKAGES: &[&str] = &["amsmath", "amssymb", "mathtools", "stmaryrd"];

/// Packages needed only when the output uses one of their commands.
pub const LATEX_OPTIONAL_PACKAGES: &[(&str, &[&str])] =
    &[("cancel", &["\\cancel", "\\bcancel", "\\xcancel"]), ("mathrsfs", &["\\mathscr"])];

/// Definitions for commands the output may use that no package in
/// [`LATEX_PACKAGES`] defines (`\providecommand`, so a user preamble wins).
pub const LATEX_PROVIDES: &str = "\\providecommand{\\parr}{\\mathbin{\\rotatebox[origin=c]{180}{$\\&$}}}\n\
\\providecommand{\\lightning}{\\mathrel{\\rightsquigarrow}}\n";

/// Why a formula could not be translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Untranslatable {
    pub reason: String,
}

impl fmt::Display for Untranslatable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Untranslatable {}

fn fail<T>(reason: impl Into<String>) -> Result<T, Untranslatable> {
    Err(Untranslatable { reason: reason.into() })
}

/// A successful translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    pub tex: String,
    /// Characters without a TeX equivalent, kept raw (fine for KaTeX and
    /// lualatex; `pdflatex` may reject them).
    pub raw_chars: Vec<char>,
    /// The formula has top-level alignment points or line breaks.
    pub multiline: bool,
}

/// Translate typst math (inline) to TeX.
pub fn typst_to_tex(src: &str) -> Result<Translation, Untranslatable> {
    let root = typst_syntax::parse_math(src.trim());
    if let Some(e) = first_error(&root) {
        return fail(format!("typst syntax error: {e}"));
    }
    let mut t = Tr { raw: vec![], depth: 0 };
    let tex = t.seq(root.children())?;
    let multiline = root.children().any(|c| matches!(c.kind(), SyntaxKind::Linebreak | SyntaxKind::MathAlignPoint));
    let mut raw = t.raw;
    raw.dedup();
    Ok(Translation { tex: tidy(&tex), raw_chars: raw, multiline })
}

/// Translate display math: like [`typst_to_tex`], wrapping multi-line
/// formulas in `aligned` (valid inside `\[..\]`, `$$..$$` and `equation`).
pub fn typst_to_tex_display(src: &str) -> Result<Translation, Untranslatable> {
    let mut t = typst_to_tex(src)?;
    if t.multiline {
        let has_align = t.tex.contains('&');
        let env = if has_align { "aligned" } else { "gathered" };
        t.tex = format!("\\begin{{{env}}}\n{}\n\\end{{{env}}}", t.tex.replace(" \\\\ ", " \\\\\n"));
    }
    Ok(t)
}

fn first_error(n: &SyntaxNode) -> Option<String> {
    if !n.diagnosis().errors {
        return None;
    }
    let (errs, _) = n.errors_and_warnings();
    Some(errs.first().map(|e| e.message.to_string()).unwrap_or_else(|| "error".into()))
}

/// Collapse runs of spaces and trim.
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut sp = false;
    for c in s.trim().chars() {
        if c == ' ' {
            if !sp {
                out.push(' ');
            }
            sp = true;
        } else {
            sp = false;
            out.push(c);
        }
    }
    out
}

/// Append `piece` to `out`, inserting a space when `out` ends in a control
/// word and `piece` starts with a letter (`\alpha x`, not `\alphax`).
fn push(out: &mut String, piece: &str) {
    if piece.is_empty() {
        return;
    }
    if piece.starts_with(|c: char| c.is_ascii_alphabetic()) && ends_with_control_word(out) {
        out.push(' ');
    }
    out.push_str(piece);
}

fn ends_with_control_word(s: &str) -> bool {
    let t = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    t.len() < s.len() && t.ends_with('\\') && !t.ends_with("\\\\")
}

/// Braces around a script or argument unless it is a single character or
/// a single control word.
fn group(s: &str) -> String {
    let s = s.trim();
    let single = s.chars().count() == 1 && s.chars().all(|c| c.is_ascii_alphanumeric())
        || (s.starts_with('\\') && s.len() > 1 && s[1..].chars().all(|c| c.is_ascii_alphabetic()));
    if single { s.to_string() } else { format!("{{{s}}}") }
}

struct Tr {
    raw: Vec<char>,
    depth: usize,
}

impl Tr {
    fn seq<'a>(&mut self, nodes: impl Iterator<Item = &'a SyntaxNode>) -> Result<String, Untranslatable> {
        let mut out = String::new();
        for n in nodes {
            let piece = self.node(n)?;
            push(&mut out, &piece);
        }
        Ok(out)
    }

    /// A node that may be a parenthesized group typst strips (fraction
    /// operands, scripts, function-less arguments).
    fn deparen(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        if n.kind() == SyntaxKind::Math
            && let Some(m) = n.cast::<ast::Math>()
            && m.was_deparenthesized()
        {
            let kids: Vec<&SyntaxNode> = n.children().collect();
            return self.seq(kids[1..kids.len() - 1].iter().copied());
        }
        self.node(n)
    }

    fn node(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        self.depth += 1;
        if self.depth > 200 {
            return fail("formula nested too deeply");
        }
        let r = self.node_inner(n);
        self.depth -= 1;
        r
    }

    fn node_inner(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        use SyntaxKind as K;
        Ok(match n.kind() {
            K::Math => self.seq(n.children())?,
            K::Space => " ".into(),
            K::Linebreak => " \\\\ ".into(),
            K::MathAlignPoint => " & ".into(),
            K::MathText => self.text(n.leaf_text())?,
            K::Text => self.text(n.leaf_text())?,
            K::MathShorthand => {
                let c = n.cast::<ast::MathShorthand>().map(|s| s.get()).unwrap_or_default();
                self.chr(c)
            }
            K::Escape => {
                let c = n.cast::<ast::Escape>().map(|e| e.get()).unwrap_or_default();
                self.escaped(c)
            }
            K::Str => {
                let s = n.cast::<ast::Str>().map(|s| s.get().to_string()).unwrap_or_default();
                text_cmd("\\text", &s)
            }
            K::MathIdent => self.ident(n.leaf_text())?,
            K::MathFieldAccess => {
                let path = access_path(n);
                self.symbol_path(&path)?
            }
            K::MathPrimes => "'".repeat(n.leaf_text().len()),
            K::MathDelimited => {
                let kids: Vec<&SyntaxNode> = n.children().collect();
                let mut out = String::new();
                for (i, k) in kids.iter().enumerate() {
                    let edge = i == 0 || i == kids.len() - 1;
                    let piece = if edge { self.delim(k)? } else { self.node(k)? };
                    push(&mut out, &piece);
                }
                out
            }
            K::MathAttach => self.attach(n)?,
            K::MathFrac => {
                let kids: Vec<&SyntaxNode> = n.children().filter(|c| c.kind() != K::Space).collect();
                let num = kids.first().map(|k| self.deparen(k)).transpose()?.unwrap_or_default();
                let den = kids.last().map(|k| self.deparen(k)).transpose()?.unwrap_or_default();
                format!("\\frac{{{}}}{{{}}}", num.trim(), den.trim())
            }
            K::MathRoot => {
                let r = n.cast::<ast::MathRoot>().expect("root");
                let body = self.deparen(r.radicand().to_untyped())?;
                match r.index() {
                    Some(i) => format!("\\sqrt[{i}]{{{}}}", body.trim()),
                    None => format!("\\sqrt{{{}}}", body.trim()),
                }
            }
            K::MathCall => self.call(n)?,
            K::Hash => String::new(),
            K::FuncCall | K::Ident | K::FieldAccess | K::CodeBlock | K::ContentBlock | K::Parenthesized => {
                self.code(n)?
            }
            K::None => String::new(),
            K::LeftParen => "(".into(),
            K::RightParen => ")".into(),
            K::Comma => ",".into(),
            K::Semicolon => ";".into(),
            K::Colon => ":".into(),
            K::Error => return fail("typst syntax error"),
            other => return fail(format!("unsupported typst math element: {}", other.name())),
        })
    }

    fn text(&mut self, s: &str) -> Result<String, Untranslatable> {
        let mut out = String::new();
        for c in s.chars() {
            let p = self.chr(c);
            push(&mut out, &p);
        }
        Ok(out)
    }

    fn chr(&mut self, c: char) -> String {
        match char_tex(c) {
            Some(t) => t.to_string(),
            None if c.is_ascii() => c.to_string(),
            None if c.is_alphabetic() => format!("\\text{{{c}}}"),
            None => {
                self.raw.push(c);
                c.to_string()
            }
        }
    }

    fn escaped(&mut self, c: char) -> String {
        match c {
            '#' | '$' | '%' | '&' | '_' => format!("\\{c}"),
            '{' => "\\{".into(),
            '}' => "\\}".into(),
            '\\' => "\\backslash".into(),
            '^' => "\\hat{}".into(),
            '~' => "\\sim".into(),
            ' ' => "\\ ".into(),
            c => self.chr(c),
        }
    }

    /// A delimiter of a `MathDelimited` or `lr`: plain characters, with the
    /// braces and angle brackets TeX spells as commands.
    fn delim(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        let t = self.node(n)?;
        Ok(match t.as_str() {
            "{" => "\\{".into(),
            "}" => "\\}".into(),
            _ => t,
        })
    }

    fn attach(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        let a = n.cast::<ast::MathAttach>().expect("attach");
        let base_node = a.base().to_untyped();
        let base = self.node(base_node)?;
        let mut out = base;
        if let Some(p) = a.primes() {
            out.push_str(&"'".repeat(p.count()));
        }
        if let Some(b) = a.bottom() {
            let s = self.deparen(b.to_untyped())?;
            out.push('_');
            out.push_str(&group(&s));
        }
        if let Some(t) = a.top() {
            let s = self.deparen(t.to_untyped())?;
            out.push('^');
            out.push_str(&group(&s));
        }
        Ok(out)
    }

    fn ident(&mut self, name: &str) -> Result<String, Untranslatable> {
        if let Some(op) = operator(name) {
            return Ok(op);
        }
        Ok(match name {
            "dif" => "\\mathrm{d}".into(),
            "Dif" => "\\mathrm{D}".into(),
            "thin" => "\\,".into(),
            "med" => "\\:".into(),
            "thick" => "\\;".into(),
            "quad" => "\\quad".into(),
            "wide" => "\\qquad".into(),
            _ => self.symbol_path(name)?,
        })
    }

    fn symbol_path(&mut self, path: &str) -> Result<String, Untranslatable> {
        match symbol(path) {
            Some(s) => {
                if let Some(t) = symbol_tex(path) {
                    return Ok(t.to_string());
                }
                let mut out = String::new();
                for c in s.chars() {
                    let p = self.chr(c);
                    push(&mut out, &p);
                }
                Ok(out)
            }
            None => fail(format!("unknown typst math name `{path}`")),
        }
    }

    /// Embedded code (`#h(1em)`, `#none`); anything else is untranslatable.
    fn code(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        let text = n.full_text();
        let t = text.trim();
        if let Some(arg) = t.strip_prefix("h(").and_then(|r| r.strip_suffix(')')) {
            return Ok(format!("\\hspace{{{}}}", arg.trim()));
        }
        if let Some(name) = t.strip_prefix("sym.")
            && let Some(s) = symbol(name)
        {
            let mut out = String::new();
            for c in s.chars() {
                let p = self.chr(c);
                push(&mut out, &p);
            }
            return Ok(out);
        }
        match t {
            "none" => Ok(String::new()),
            _ => fail(format!("code expression `#{t}` in math")),
        }
    }

    // ------------------------------------------------------------ calls

    fn call(&mut self, n: &SyntaxNode) -> Result<String, Untranslatable> {
        let c = n.cast::<ast::MathCall>().expect("call");
        let callee = access_path(c.callee().to_untyped());
        let args = c.args();
        let mut pos: Vec<&SyntaxNode> = Vec::new();
        let mut named: Vec<(String, &SyntaxNode)> = Vec::new();
        let mut rows: Vec<Vec<&SyntaxNode>> = vec![vec![]];
        for a in args.arg_items() {
            match a.arg {
                ast::Arg::Pos(e) => {
                    pos.push(e.to_untyped());
                    rows.last_mut().unwrap().push(e.to_untyped());
                }
                ast::Arg::Named(nm) => named.push((nm.name().as_str().to_string(), nm.expr().to_untyped())),
                ast::Arg::Spread(_) => return fail("spread argument in math"),
            }
            if a.ends_in_semicolon {
                rows.push(vec![]);
            }
        }
        if rows.last().is_some_and(Vec::is_empty) && rows.len() > 1 {
            rows.pop();
        }
        let named_str = |k: &str| -> Option<String> {
            named.iter().find(|(n, _)| n == k).map(|(_, v)| {
                let t = v.full_text().to_string();
                t.trim().trim_start_matches('#').trim_matches('"').to_string()
            })
        };
        let arg1 = |t: &mut Tr, i: usize| -> Result<String, Untranslatable> {
            match pos.get(i) {
                Some(p) => Ok(t.node(p)?.trim().to_string()),
                None => fail(format!("`{callee}` needs {} argument(s)", i + 1)),
            }
        };
        let one = |t: &mut Tr, cmd: &str| -> Result<String, Untranslatable> {
            let a = arg1(t, 0)?;
            Ok(format!("{cmd}{{{a}}}"))
        };
        // Font functions: a string argument keeps its spaces through a text
        // command; math content through the math font command.
        let font = |t: &mut Tr, math: &str, text: &str| -> Result<String, Untranslatable> {
            if let Some(p) = pos.first()
                && let Some(s) = sole_string(p)
            {
                if s.chars().all(|c| c.is_ascii_alphanumeric()) {
                    return Ok(format!("{math}{{{s}}}"));
                }
                return Ok(text_cmd(text, &s));
            }
            let a = arg1(t, 0)?;
            if math == "\\mathbf" && a.starts_with('\\') && !a.starts_with("\\mathbb") {
                return Ok(format!("\\boldsymbol{{{a}}}"));
            }
            Ok(format!("{math}{{{a}}}"))
        };
        let lr = |t: &mut Tr, open: &str, close: &str| -> Result<String, Untranslatable> {
            let a = arg1(t, 0)?;
            Ok(format!("\\left{open} {a} \\right{close}"))
        };
        let accent = |t: &mut Tr, narrow: &str, wide: &str| -> Result<String, Untranslatable> {
            let a = arg1(t, 0)?;
            let simple = a.chars().count() == 1 || (a.starts_with('\\') && a[1..].chars().all(|c| c.is_alphabetic()));
            Ok(format!("{}{{{a}}}", if simple { narrow } else { wide }))
        };
        Ok(match callee.as_str() {
            "frac" => format!("\\frac{{{}}}{{{}}}", arg1(self, 0)?, arg1(self, 1)?),
            "binom" => {
                let top = arg1(self, 0)?;
                let rest: Result<Vec<String>, _> = (1..pos.len()).map(|i| arg1(self, i)).collect();
                format!("\\binom{{{top}}}{{{}}}", rest?.join(", "))
            }
            "sqrt" => one(self, "\\sqrt")?,
            "root" => format!("\\sqrt[{}]{{{}}}", arg1(self, 0)?, arg1(self, 1)?),
            "lr" => self.lr_call(pos.first().copied())?,
            "mid" => {
                let d = arg1(self, 0)?;
                format!("\\middle{}", self.delim_str(&d))
            }
            "abs" => lr(self, "|", "|")?,
            "norm" => lr(self, "\\|", "\\|")?,
            "floor" => lr(self, "\\lfloor", "\\rfloor")?,
            "ceil" => lr(self, "\\lceil", "\\rceil")?,
            "round" => lr(self, "\\lfloor", "\\rceil")?,
            "op" => {
                let limits = named_str("limits").is_some_and(|v| v == "true");
                match pos.first().and_then(|p| sole_string(p)) {
                    Some(s) => {
                        let name = escape_text(&s);
                        if limits { format!("\\operatorname*{{{name}}}") } else { format!("\\operatorname{{{name}}}") }
                    }
                    // `op` of math content: an operator atom.
                    None => {
                        let a = arg1(self, 0)?;
                        if limits { format!("\\mathop{{{a}}}\\limits") } else { format!("\\mathop{{{a}}}") }
                    }
                }
            }
            "upright" => font(self, "\\mathrm", "\\textrm")?,
            "serif" => font(self, "\\mathrm", "\\textrm")?,
            "italic" => font(self, "\\mathit", "\\textit")?,
            "bold" => font(self, "\\mathbf", "\\textbf")?,
            "sans" => font(self, "\\mathsf", "\\textsf")?,
            "mono" => font(self, "\\mathtt", "\\texttt")?,
            "bb" => one(self, "\\mathbb")?,
            "cal" => one(self, "\\mathcal")?,
            "scr" => one(self, "\\mathscr")?,
            "frak" => one(self, "\\mathfrak")?,
            "hat" => accent(self, "\\hat", "\\widehat")?,
            "tilde" => accent(self, "\\tilde", "\\widetilde")?,
            "macron" => one(self, "\\bar")?,
            "breve" => one(self, "\\breve")?,
            "acute" => one(self, "\\acute")?,
            "grave" => one(self, "\\grave")?,
            "caron" => one(self, "\\check")?,
            "dot" => one(self, "\\dot")?,
            "dot.double" | "diaer" => one(self, "\\ddot")?,
            "dot.triple" => one(self, "\\dddot")?,
            "circle" => one(self, "\\mathring")?,
            "arrow" | "arrow.r" => accent(self, "\\vec", "\\overrightarrow")?,
            "arrow.l" => one(self, "\\overleftarrow")?,
            "arrow.l.r" => one(self, "\\overleftrightarrow")?,
            "harpoon" | "harpoon.rt" => one(self, "\\overrightharpoon")?,
            "overline" => one(self, "\\overline")?,
            "underline" => one(self, "\\underline")?,
            "cancel" => {
                if named_str("cross").is_some_and(|v| v == "true") {
                    one(self, "\\xcancel")?
                } else if named_str("inverted").is_some_and(|v| v == "true") {
                    one(self, "\\bcancel")?
                } else {
                    one(self, "\\cancel")?
                }
            }
            "overbrace" | "underbrace" | "overbracket" | "underbracket" | "overparen" | "underparen" => {
                let body = arg1(self, 0)?;
                let (cmd, sc) = match callee.as_str() {
                    "overbrace" => ("\\overbrace", '^'),
                    "underbrace" => ("\\underbrace", '_'),
                    "overbracket" => ("\\overbracket", '^'),
                    "underbracket" => ("\\underbracket", '_'),
                    "overparen" => ("\\overparen", '^'),
                    _ => ("\\underparen", '_'),
                };
                match pos.get(1) {
                    Some(_) => format!("{cmd}{{{body}}}{sc}{{{}}}", arg1(self, 1)?),
                    None => format!("{cmd}{{{body}}}"),
                }
            }
            "display" => format!("{{\\displaystyle {}}}", arg1(self, 0)?),
            "inline" => format!("{{\\textstyle {}}}", arg1(self, 0)?),
            "script" => format!("{{\\scriptstyle {}}}", arg1(self, 0)?),
            "sscript" => format!("{{\\scriptscriptstyle {}}}", arg1(self, 0)?),
            "limits" => {
                let a = arg1(self, 0)?;
                if let Some(rest) = a.strip_prefix("\\operatorname{") {
                    return Ok(format!("\\operatorname*{{{rest}"));
                }
                let a = strip_limits(a);
                if is_big_operator(&a) || is_op_atom(&a) {
                    format!("{a}\\limits")
                } else {
                    format!("\\mathop{{{a}}}\\limits")
                }
            }
            "scripts" => {
                let a = strip_limits(arg1(self, 0)?);
                if is_big_operator(&a) || is_op_atom(&a) {
                    format!("{a}\\nolimits")
                } else {
                    format!("\\mathop{{{a}}}\\nolimits")
                }
            }
            "class" => {
                let class = pos.first().and_then(|p| sole_string(p)).unwrap_or_default();
                let body = arg1(self, 1)?;
                let cmd = match class.as_str() {
                    "normal" => "\\mathord",
                    "punctuation" => "\\mathpunct",
                    "opening" => "\\mathopen",
                    "closing" => "\\mathclose",
                    "fence" => "\\mathord",
                    "large" => "\\mathop",
                    "relation" => "\\mathrel",
                    "unary" | "binary" => "\\mathbin",
                    "vary" => "\\mathbin",
                    other => return fail(format!("unknown math class {other:?}")),
                };
                format!("{cmd}{{{body}}}")
            }
            "attach" => {
                let base = arg1(self, 0)?;
                let mut get = |k: &str| -> Result<Option<String>, Untranslatable> {
                    match named.iter().find(|(n, _)| n == k) {
                        Some((_, v)) => Ok(Some(self.deparen(v)?.trim().to_string())),
                        None => Ok(None),
                    }
                };
                let (t, b, tl, bl, tr, br) = (get("t")?, get("b")?, get("tl")?, get("bl")?, get("tr")?, get("br")?);
                let mut out = String::new();
                if tl.is_some() || bl.is_some() {
                    out.push_str("{}");
                    if let Some(x) = bl {
                        out.push_str(&format!("_{}", group(&x)));
                    }
                    if let Some(x) = tl {
                        out.push_str(&format!("^{}", group(&x)));
                    }
                }
                let limits = t.is_some() || b.is_some();
                if limits && !is_big_operator(&base) {
                    // Above/below: a limits-style operator.
                    out.push_str(&format!("\\mathop{{{base}}}\\limits"));
                } else {
                    out.push_str(&group(&base));
                }
                if let Some(x) = b.or(br) {
                    out.push_str(&format!("_{}", group(&x)));
                }
                if let Some(x) = t.or(tr) {
                    out.push_str(&format!("^{}", group(&x)));
                }
                out
            }
            "vec" => {
                let items: Result<Vec<String>, _> = (0..pos.len()).map(|i| arg1(self, i)).collect();
                let env = matrix_env(named_str("delim").as_deref().unwrap_or("("))?;
                format!("\\begin{{{env}}} {} \\end{{{env}}}", items?.join(" \\\\ "))
            }
            "mat" => {
                let env = matrix_env(named_str("delim").as_deref().unwrap_or("("))?;
                let mut lines = Vec::new();
                for row in &rows {
                    let cells: Result<Vec<String>, _> =
                        row.iter().map(|c| Ok(self.node(c)?.trim().to_string())).collect();
                    lines.push(cells?.join(" & "));
                }
                format!("\\begin{{{env}}} {} \\end{{{env}}}", lines.join(" \\\\ "))
            }
            "cases" => {
                let items: Result<Vec<String>, _> = (0..pos.len()).map(|i| arg1(self, i)).collect();
                let reverse = named_str("reverse").is_some_and(|v| v == "true");
                let env = if reverse { "rcases" } else { "cases" };
                format!("\\begin{{{env}}} {} \\end{{{env}}}", items?.join(" \\\\ "))
            }
            "accent" => {
                let body = arg1(self, 0)?;
                let acc = pos.get(1).map(|p| p.full_text().to_string()).unwrap_or_default();
                let cmd = match acc.trim() {
                    "hat" | "^" | "\u{302}" => "\\hat",
                    "tilde" | "~" | "\u{303}" => "\\tilde",
                    "macron" | "\u{304}" => "\\bar",
                    "dot" | "\u{307}" => "\\dot",
                    "arrow" | "->" | "→" | "\u{20d7}" => "\\vec",
                    "breve" => "\\breve",
                    "acute" => "\\acute",
                    "grave" => "\\grave",
                    "caron" => "\\check",
                    other => return fail(format!("unsupported accent `{other}`")),
                };
                format!("{cmd}{{{body}}}")
            }
            "stretch" => arg1(self, 0)?,
            "text" | "upright.text" => font(self, "\\mathrm", "\\text")?,
            _ => {
                // Not a function: typst renders the callee next to its
                // parenthesized arguments (`sin(x)`, `arrow.r(x)`).
                let head = self.ident(&callee).or_else(|_| self.symbol_path(&callee))?;
                let mut out = head;
                for item in args.content_items() {
                    let piece = match item {
                        ast::MathArgItem::Arg(ast::Arg::Pos(e)) => self.node(e.to_untyped())?,
                        ast::MathArgItem::Arg(_) => return fail(format!("unknown function `{callee}`")),
                        ast::MathArgItem::Space(_) => " ".into(),
                        ast::MathArgItem::Comma(..) => ",".into(),
                        ast::MathArgItem::Semicolon(..) => ";".into(),
                        ast::MathArgItem::LeftParen(..) => "(".into(),
                        ast::MathArgItem::RightParen(..) => ")".into(),
                    };
                    push(&mut out, &piece);
                }
                out
            }
        })
    }

    fn delim_str(&self, d: &str) -> String {
        match d.trim() {
            "{" => "\\{".into(),
            "}" => "\\}".into(),
            "" => ".".into(),
            other => other.to_string(),
        }
    }

    /// `lr(( .. ))`: the first and last elements of the body are the
    /// delimiters.
    fn lr_call(&mut self, body: Option<&SyntaxNode>) -> Result<String, Untranslatable> {
        let Some(body) = body else { return fail("`lr` needs an argument") };
        let mut kids: Vec<&SyntaxNode> = if body.kind() == SyntaxKind::Math {
            body.children().filter(|c| c.kind() != SyntaxKind::Space).collect()
        } else {
            vec![body]
        };
        // A single delimited group: `lr((x))` parses as one MathDelimited.
        if kids.len() == 1 && kids[0].kind() == SyntaxKind::MathDelimited {
            let inner: Vec<&SyntaxNode> = kids[0].children().collect();
            kids = inner;
        }
        if kids.len() < 2 {
            let b = self.node(body)?;
            return Ok(format!("\\left. {b} \\right."));
        }
        let open = self.delim(kids[0])?;
        let close = self.delim(kids[kids.len() - 1])?;
        let mut mid = String::new();
        let inner = &kids[1..kids.len() - 1];
        // Re-insert spaces between inner elements (they were filtered).
        for (i, k) in inner.iter().enumerate() {
            if i > 0 {
                mid.push(' ');
            }
            let p = self.node(k)?;
            push(&mut mid, &p);
        }
        Ok(format!("\\left{} {} \\right{}", tex_delim(&open), tidy(&mid), tex_delim(&close)))
    }
}

/// `\left` / `\right` need a delimiter; "." stands for none.
fn tex_delim(d: &str) -> String {
    match d.trim() {
        "" => ".".into(),
        d if d.starts_with('\\') && d[1..].starts_with(|c: char| c.is_ascii_alphabetic()) => {
            format!(" {d}").trim().to_string()
        }
        d => d.to_string(),
    }
}

fn matrix_env(delim: &str) -> Result<&'static str, Untranslatable> {
    Ok(match delim {
        "(" | ")" => "pmatrix",
        "[" | "]" => "bmatrix",
        "{" | "}" => "Bmatrix",
        "|" => "vmatrix",
        "||" | "‖" => "Vmatrix",
        "none" | "" => "matrix",
        other => return fail(format!("unsupported matrix delimiter {other:?}")),
    })
}

/// The dotted path of a `MathIdent` / `MathFieldAccess`.
fn access_path(n: &SyntaxNode) -> String {
    n.full_text().chars().filter(|c| !c.is_whitespace()).collect()
}

/// If `n` is a `Math` node holding only a string literal (`"Set"`), the
/// string.
fn sole_string(n: &SyntaxNode) -> Option<String> {
    let mut it = n.children().filter(|c| c.kind() != SyntaxKind::Space);
    let (first, rest) = if n.kind() == SyntaxKind::Str { (Some(n), None) } else { (it.next(), it.next()) };
    if rest.is_some() {
        return None;
    }
    let f = first?;
    if f.kind() == SyntaxKind::Str { f.cast::<ast::Str>().map(|s| s.get().to_string()) } else { None }
}

/// `\text{..}`-style command with the argument escaped for text mode.
fn text_cmd(cmd: &str, s: &str) -> String {
    format!("{cmd}{{{}}}", escape_text(s))
}

/// Escape for TeX text mode (inside `\text{..}`).
pub fn escape_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '$' | '&' | '#' | '_' | '%' => {
                out.push('\\');
                out.push(c);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),

            c => out.push(c),
        }
    }
    out
}

fn is_big_operator(s: &str) -> bool {
    matches!(
        s,
        "\\sum"
            | "\\prod"
            | "\\coprod"
            | "\\int"
            | "\\iint"
            | "\\iiint"
            | "\\oint"
            | "\\bigcup"
            | "\\bigcap"
            | "\\bigsqcup"
            | "\\bigvee"
            | "\\bigwedge"
            | "\\bigoplus"
            | "\\bigotimes"
            | "\\bigodot"
            | "\\biguplus"
            | "\\lim"
            | "\\limsup"
            | "\\liminf"
            | "\\sup"
            | "\\inf"
            | "\\max"
            | "\\min"
            | "\\det"
            | "\\gcd"
            | "\\Pr"
    ) || s.starts_with("\\operatorname")
}

/// typst's math operators (`sin`, `lim`, ...): TeX's built-in ones, the
/// rest through `\operatorname`.
fn operator(name: &str) -> Option<String> {
    const TEX: &[&str] = &[
        "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "deg", "det", "dim", "exp", "gcd",
        "hom", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min", "Pr", "sec", "sin", "sinh",
        "sup", "tan", "tanh",
    ];
    const OTHER: &[&str] = &[
        "csch", "ctg", "id", "im", "lcm", "mod", "sech", "sinc", "tg", "tr", "arccot", "arcsec", "arccsc", "arcsinh",
        "arccosh", "arctanh", "exp",
    ];
    if TEX.contains(&name) {
        return Some(format!("\\{name}"));
    }
    if OTHER.contains(&name) {
        return Some(match name {
            "mod" => "\\bmod".into(),
            _ => format!("\\operatorname{{{name}}}"),
        });
    }
    None
}

/// Resolve a typst symbol path (`arrow.r.long`) through codex.
pub fn symbol(path: &str) -> Option<&'static str> {
    let (head, mods) = match path.split_once('.') {
        Some((h, m)) => (h, m),
        None => (path, ""),
    };
    let binding = codex::SYM.get(head)?;
    match binding.def {
        codex::Def::Symbol(s) => s.get(codex::ModifierSet::from_raw_dotted(mods)).map(|(c, _)| c),
        codex::Def::Module(_) => None,
    }
}

/// Symbol names whose TeX spelling is not the one their character maps to.
fn symbol_tex(path: &str) -> Option<&'static str> {
    Some(match path {
        "dots" | "dots.h" => "\\ldots",
        "dots.c" | "dots.h.c" => "\\cdots",
        "dots.v" => "\\vdots",
        "dots.down" => "\\ddots",
        "space" => "\\ ",
        "space.nobreak" => "~",
        "space.thin" => "\\,",
        "space.med" => "\\:",
        "space.quad" => "\\quad",
        "emptyset" => "\\emptyset",
        "nothing" => "\\varnothing",
        _ => return None,
    })
}

/// TeX for one Unicode character (the inverse of `helia-texmath`'s table,
/// extended with typst's defaults).
pub fn char_tex(c: char) -> Option<&'static str> {
    Some(match c {
        // characters special to TeX
        '{' => "\\{",
        '}' => "\\}",
        '#' => "\\#",
        '%' => "\\%",
        '$' => "\\$",
        '&' => "\\&",
        '_' => "\\_",
        '\\' => "\\backslash",
        '~' => "\\sim",
        '^' => "\\hat{}",
        '\u{a0}' => "~",
        // Greek
        'α' => "\\alpha",
        'β' => "\\beta",
        'γ' => "\\gamma",
        'δ' => "\\delta",
        'ε' => "\\varepsilon",
        'ϵ' => "\\epsilon",
        'ζ' => "\\zeta",
        'η' => "\\eta",
        'θ' => "\\theta",
        'ϑ' => "\\vartheta",
        'ι' => "\\iota",
        'κ' => "\\kappa",
        'ϰ' => "\\varkappa",
        'λ' => "\\lambda",
        'μ' => "\\mu",
        'ν' => "\\nu",
        'ξ' => "\\xi",
        'ο' => "o",
        'π' => "\\pi",
        'ϖ' => "\\varpi",
        'ρ' => "\\rho",
        'ϱ' => "\\varrho",
        'σ' => "\\sigma",
        'ς' => "\\varsigma",
        'τ' => "\\tau",
        'υ' => "\\upsilon",
        'φ' => "\\varphi",
        'ϕ' => "\\phi",
        'χ' => "\\chi",
        'ψ' => "\\psi",
        'ω' => "\\omega",
        'Γ' => "\\Gamma",
        'Δ' => "\\Delta",
        'Θ' => "\\Theta",
        'Λ' => "\\Lambda",
        'Ξ' => "\\Xi",
        'Π' => "\\Pi",
        'Σ' => "\\Sigma",
        'Υ' => "\\Upsilon",
        'Φ' => "\\Phi",
        'Ψ' => "\\Psi",
        'Ω' => "\\Omega",
        'Α' => "A",
        'Β' => "B",
        'Ε' => "E",
        'Ζ' => "Z",
        'Η' => "H",
        'Ι' => "I",
        'Κ' => "K",
        'Μ' => "M",
        'Ν' => "N",
        'Ο' => "O",
        'Ρ' => "P",
        'Τ' => "T",
        'Χ' => "X",
        'ϝ' => "\\digamma",
        // letter-like
        'ℕ' => "\\mathbb{N}",
        'ℤ' => "\\mathbb{Z}",
        'ℚ' => "\\mathbb{Q}",
        'ℝ' => "\\mathbb{R}",
        'ℂ' => "\\mathbb{C}",
        'ℙ' => "\\mathbb{P}",
        'ℍ' => "\\mathbb{H}",
        '𝔽' => "\\mathbb{F}",
        '𝟙' => "\\mathbb{1}",
        'ℓ' => "\\ell",
        'ℏ' => "\\hbar",
        '℘' => "\\wp",
        'ℜ' => "\\Re",
        'ℑ' => "\\Im",
        'ℵ' => "\\aleph",
        'ℶ' => "\\beth",
        'ı' => "\\imath",
        'ȷ' => "\\jmath",
        '∂' => "\\partial",
        '∇' => "\\nabla",
        '∞' => "\\infty",
        '∀' => "\\forall",
        '∃' => "\\exists",
        '∄' => "\\nexists",
        '¬' => "\\neg",
        '∅' => "\\emptyset",
        '⌀' => "\\varnothing",
        '⊤' => "\\top",
        '⊥' => "\\bot",
        '∠' => "\\angle",
        '′' => "'",
        '″' => "''",
        '‴' => "'''",
        '…' => "\\ldots",
        '⋯' => "\\cdots",
        '⋮' => "\\vdots",
        '⋱' => "\\ddots",
        '✓' => "\\checkmark",
        '□' => "\\square",
        '■' => "\\blacksquare",
        '◊' => "\\lozenge",
        '◇' => "\\Diamond",
        '△' => "\\triangle",
        '♣' => "\\clubsuit",
        '♠' => "\\spadesuit",
        '♡' => "\\heartsuit",
        '♢' => "\\diamondsuit",
        '♭' => "\\flat",
        '♯' => "\\sharp",
        '♮' => "\\natural",
        '§' => "\\S",
        '¶' => "\\P",
        '℧' => "\\mho",
        '√' => "\\surd",
        '↯' => "\\lightning",
        '°' => "^{\\circ}",
        '∁' => "\\complement",
        'Ⅎ' => "\\Finv",
        '⅁' => "\\Game",
        'ð' => "\\eth",
        '∴' => "\\therefore",
        '∵' => "\\because",
        '▶' => "\\blacktriangleright",
        '◀' => "\\blacktriangleleft",
        '∎' => "\\blacksquare",
        // arrows
        '→' => "\\to",
        '←' => "\\leftarrow",
        '⇒' => "\\Rightarrow",
        '⇐' => "\\Leftarrow",
        '↔' => "\\leftrightarrow",
        '⇔' => "\\Leftrightarrow",
        '⟺' => "\\iff",
        '⟹' => "\\implies",
        '⟸' => "\\impliedby",
        '↦' => "\\mapsto",
        '⟼' => "\\longmapsto",
        '⟶' => "\\longrightarrow",
        '⟵' => "\\longleftarrow",
        '⟷' => "\\longleftrightarrow",
        '↪' => "\\hookrightarrow",
        '↩' => "\\hookleftarrow",
        '↠' => "\\twoheadrightarrow",
        '↞' => "\\twoheadleftarrow",
        '↣' => "\\rightarrowtail",
        '↢' => "\\leftarrowtail",
        '⇀' => "\\rightharpoonup",
        '⇁' => "\\rightharpoondown",
        '↼' => "\\leftharpoonup",
        '↽' => "\\leftharpoondown",
        '⇌' => "\\rightleftharpoons",
        '⇋' => "\\leftrightharpoons",
        '⇝' => "\\rightsquigarrow",
        '↑' => "\\uparrow",
        '↓' => "\\downarrow",
        '↕' => "\\updownarrow",
        '⇑' => "\\Uparrow",
        '⇓' => "\\Downarrow",
        '⇕' => "\\Updownarrow",
        '↗' => "\\nearrow",
        '↘' => "\\searrow",
        '↖' => "\\nwarrow",
        '↙' => "\\swarrow",
        '⇉' => "\\rightrightarrows",
        '⇇' => "\\leftleftarrows",
        '⇄' => "\\rightleftarrows",
        '⇆' => "\\leftrightarrows",
        '⊸' => "\\multimap",
        '↺' => "\\circlearrowleft",
        '↻' => "\\circlearrowright",
        '↷' => "\\curvearrowright",
        '↶' => "\\curvearrowleft",
        '⇛' => "\\Rrightarrow",
        '⇚' => "\\Lleftarrow",
        // binary operators
        '×' => "\\times",
        '÷' => "\\div",
        '⋅' => "\\cdot",
        '·' => "\\cdot",
        '∘' => "\\circ",
        '∙' => "\\bullet",
        '•' => "\\bullet",
        '⋆' => "\\star",
        '∗' => "\\ast",
        '⊗' => "\\otimes",
        '⊕' => "\\oplus",
        '⊖' => "\\ominus",
        '⊙' => "\\odot",
        '⊘' => "\\oslash",
        '⊛' => "\\circledast",
        '±' => "\\pm",
        '∓' => "\\mp",
        '∩' => "\\cap",
        '∪' => "\\cup",
        '⊓' => "\\sqcap",
        '⊔' => "\\sqcup",
        '∧' => "\\wedge",
        '∨' => "\\vee",
        '∖' => "\\setminus",
        '⧵' => "\\backslash",
        '≀' => "\\wr",
        '⨿' => "\\amalg",
        '◁' => "\\triangleleft",
        '▷' => "\\triangleright",
        '⊲' => "\\lhd",
        '⊳' => "\\rhd",
        '⊴' => "\\trianglelefteq",
        '⊵' => "\\trianglerighteq",
        '⊎' => "\\uplus",
        '†' => "\\dagger",
        '‡' => "\\ddagger",
        '◯' => "\\bigcirc",
        '⋄' => "\\diamond",
        '⋉' => "\\ltimes",
        '⋊' => "\\rtimes",
        '⋈' => "\\bowtie",
        '⊠' => "\\boxtimes",
        '⊞' => "\\boxplus",
        '⊟' => "\\boxminus",
        '⅋' => "\\parr",
        '−' => "-",
        // relations
        '≤' => "\\leq",
        '≥' => "\\geq",
        '⩽' => "\\leqslant",
        '⩾' => "\\geqslant",
        '≠' => "\\neq",
        '≡' => "\\equiv",
        '≢' => "\\not\\equiv",
        '≅' => "\\cong",
        '≇' => "\\ncong",
        '≃' => "\\simeq",
        '≄' => "\\not\\simeq",
        '∼' => "\\sim",
        '≁' => "\\nsim",
        '≈' => "\\approx",
        '≉' => "\\not\\approx",
        '∝' => "\\propto",
        '⊂' => "\\subset",
        '⊃' => "\\supset",
        '⊆' => "\\subseteq",
        '⊇' => "\\supseteq",
        '⊊' => "\\subsetneq",
        '⊋' => "\\supsetneq",
        '⊄' => "\\not\\subset",
        '⊅' => "\\not\\supset",
        '⊈' => "\\nsubseteq",
        '⊉' => "\\nsupseteq",
        '⊑' => "\\sqsubseteq",
        '⊒' => "\\sqsupseteq",
        '⊏' => "\\sqsubset",
        '⊐' => "\\sqsupset",
        '∈' => "\\in",
        '∋' => "\\ni",
        '∉' => "\\notin",
        '∌' => "\\not\\ni",
        '⊢' => "\\vdash",
        '⊣' => "\\dashv",
        '⊨' => "\\models",
        '⊩' => "\\Vdash",
        '⊬' => "\\nvdash",
        '⊭' => "\\nvDash",
        '∣' => "\\mid",
        '∤' => "\\nmid",
        '∥' => "\\parallel",
        '∦' => "\\nparallel",
        '≪' => "\\ll",
        '≫' => "\\gg",
        '⋘' => "\\lll",
        '⋙' => "\\ggg",
        '≺' => "\\prec",
        '≻' => "\\succ",
        '⪯' => "\\preceq",
        '⪰' => "\\succeq",
        '≐' => "\\doteq",
        '≔' => "\\coloneqq",
        '≕' => "\\eqqcolon",
        '⩴' => "\\Coloneqq",
        '≜' => "\\triangleq",
        '≲' => "\\lesssim",
        '≳' => "\\gtrsim",
        '≍' => "\\asymp",
        '⌣' => "\\smile",
        '⌢' => "\\frown",
        '⋐' => "\\Subset",
        '⋑' => "\\Supset",
        '≰' => "\\nleq",
        '≱' => "\\ngeq",
        '≮' => "\\nless",
        '≯' => "\\ngtr",
        // delimiters
        '⟨' => "\\langle",
        '⟩' => "\\rangle",
        '⌊' => "\\lfloor",
        '⌋' => "\\rfloor",
        '⌈' => "\\lceil",
        '⌉' => "\\rceil",
        '⟦' => "\\llbracket",
        '⟧' => "\\rrbracket",
        '‖' => "\\|",
        '⦇' => "\\llparenthesis",
        '⦈' => "\\rrparenthesis",
        '⌜' => "\\ulcorner",
        '⌝' => "\\urcorner",
        '⌞' => "\\llcorner",
        '⌟' => "\\lrcorner",
        '⟮' => "\\lgroup",
        '⟯' => "\\rgroup",
        // big operators
        '∑' => "\\sum",
        '∏' => "\\prod",
        '∐' => "\\coprod",
        '∫' => "\\int",
        '∬' => "\\iint",
        '∭' => "\\iiint",
        '∮' => "\\oint",
        '⋃' => "\\bigcup",
        '⋂' => "\\bigcap",
        '⨆' => "\\bigsqcup",
        '⋁' => "\\bigvee",
        '⋀' => "\\bigwedge",
        '⨁' => "\\bigoplus",
        '⨂' => "\\bigotimes",
        '⨀' => "\\bigodot",
        '⨄' => "\\biguplus",
        // spaces
        '\u{2009}' => "\\,",
        '\u{205f}' => "\\:",
        '\u{2004}' => "\\;",
        '\u{2003}' => "\\quad",
        '\u{2002}' => "\\enspace",
        '\u{200b}' | '\u{fe0e}' | '\u{fe0f}' => "",
        '⊧' => "\\models",
        _ => return None,
    })
}

/// `\mathop{..}` spanning the whole string.
fn is_op_atom(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("\\mathop{") else { return false };
    let mut depth = 1;
    for (i, c) in rest.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return i == rest.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

fn strip_limits(a: String) -> String {
    a.strip_suffix("\\nolimits").or_else(|| a.strip_suffix("\\limits")).map(str::to_string).unwrap_or(a)
}
