//! LaTeX math to typst math: a mechanical translation of the `tex2typst`
//! subset.
//!
//! The input is TeX after any document-level macro expansion. Anything
//! outside the subset (unknown control sequences, unsupported environments such as
//! `tikzcd`, colors, HTML extensions) is reported as [`Unsupported`], and the
//! caller falls back to the `katex` extern.
//!
//! Output conventions:
//! - atoms are separated by spaces, so `ab` becomes `a b` (typst would read
//!   `ab` as one identifier);
//! - symbols are emitted as typst names for letters (`alpha`) and as Unicode
//!   characters for operators and relations (`⊗`, `→` as `->`), which is
//!   stable across typst versions;
//! - inside function arguments (`frac(..)`, `bb(..)`, `lr(..)`), commas,
//!   semicolons and colons coming from the TeX source are escaped.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

/// LaTeX-level macros (`\newcommand`-style) expanded before translation.
/// This table is for plain TeX macros, e.g. from a KaTeX macro list.
#[derive(Clone, Debug, Default)]
pub struct MacroTable {
    defs: HashMap<String, (usize, String)>,
    vars: Rc<HashSet<String>>,
}

impl MacroTable {
    pub fn new() -> Self {
        Self::default()
    }
    /// Define `\name` with `nargs` arguments; `body` refers to them as `#1`..`#9`.
    pub fn define(&mut self, name: &str, nargs: usize, body: &str) {
        self.defs.insert(name.trim_start_matches('\\').to_string(), (nargs, body.to_string()));
    }
    /// Make `\name{ident}` translate to the typst code expression `#ident`
    /// (a variable reference inside math), e.g. for the parameters of a TeX
    /// macro whose body is translated into a typst function. The argument
    /// must be a typst identifier; anything else is [`Unsupported`].
    pub fn define_variable_command(&mut self, name: &str) {
        Rc::make_mut(&mut self.vars).insert(name.trim_start_matches('\\').to_string());
    }
    /// The number of macros defined with [`MacroTable::define`].
    pub fn len(&self) -> usize {
        self.defs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }
}

/// Why a formula could not be translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub reason: String,
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Unsupported {}

fn unsupported<T>(reason: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported { reason: reason.into() })
}

/// Translate inline TeX math to typst math (without the `$` delimiters).
pub fn tex_to_typst(tex: &str, macros: &MacroTable) -> Result<String, Unsupported> {
    tex_to_typst_mode(tex, macros, false)
}

/// Translate TeX math; `display` selects the display branch of `\mathchoice`.
pub fn tex_to_typst_mode(tex: &str, macros: &MacroTable, display: bool) -> Result<String, Unsupported> {
    let toks = tokenize(tex)?;
    let toks = expand_macros(toks, macros, 0)?;
    let mut p = P { toks, pos: 0, arg_depth: 0, display, quote: false, vars: macros.vars.clone() };
    let items = p.seq(Stop::End)?;
    if p.pos < p.toks.len() {
        return unsupported(format!("unbalanced `{}`", p.toks[p.pos]));
    }
    Ok(render(&items))
}

/// Names the translator emits as typst identifiers; exported user macros
/// with these names are renamed so a glob import cannot shadow them.
pub const EMITTED_NAMES: &[&str] = &[
    "frac",
    "binom",
    "sqrt",
    "root",
    "lr",
    "mid",
    "attach",
    "limits",
    "scripts",
    "op",
    "class",
    "upright",
    "bold",
    "italic",
    "sans",
    "mono",
    "bb",
    "cal",
    "frak",
    "display",
    "inline",
    "script",
    "sscript",
    "hat",
    "macron",
    "overline",
    "underline",
    "tilde",
    "arrow",
    "dot",
    "caron",
    "breve",
    "acute",
    "grave",
    "cancel",
    "overbrace",
    "underbrace",
    "mat",
    "cases",
    "thin",
    "med",
    "thick",
    "quad",
    "wide",
    "space",
    "lim",
    "limsup",
    "liminf",
    "sup",
    "inf",
    "max",
    "min",
    "log",
    "ln",
    "exp",
    "sin",
    "cos",
    "tan",
    "det",
    "dim",
    "ker",
    "deg",
    "gcd",
    "hom",
    "arg",
    "alpha",
    "beta",
    "gamma",
    "delta",
    "epsilon",
    "zeta",
    "eta",
    "theta",
    "iota",
    "kappa",
    "lambda",
    "mu",
    "nu",
    "xi",
    "omicron",
    "pi",
    "rho",
    "sigma",
    "tau",
    "upsilon",
    "phi",
    "chi",
    "psi",
    "omega",
    "Gamma",
    "Delta",
    "Theta",
    "Lambda",
    "Xi",
    "Pi",
    "Sigma",
    "Upsilon",
    "Phi",
    "Psi",
    "Omega",
    "link",
    "quote",
    "figure",
    "katex",
    "latex",
    "helia",
    "emph",
    "strong",
    "raw",
    "list",
    "enum",
];

// ------------------------------------------------------------------ tokens

#[derive(Clone, Debug, PartialEq, Eq)]
enum T {
    /// `\word` or `\c`.
    Cs(String),
    Char(char),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Tilde,
    Prime,
    /// `#1`..`#9` in macro bodies.
    Arg(usize),
    Ws,
}

impl fmt::Display for T {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            T::Cs(s) => write!(f, "\\{s}"),
            T::Char(c) => write!(f, "{c}"),
            T::Open => f.write_str("{"),
            T::Close => f.write_str("}"),
            T::Sup => f.write_str("^"),
            T::Sub => f.write_str("_"),
            T::Amp => f.write_str("&"),
            T::Tilde => f.write_str("~"),
            T::Prime => f.write_str("'"),
            T::Arg(n) => write!(f, "#{n}"),
            T::Ws => f.write_str(" "),
        }
    }
}

fn tokenize(s: &str) -> Result<Vec<T>, Unsupported> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        i += 1;
        match c {
            '\\' => {
                if i >= cs.len() {
                    return unsupported("trailing backslash");
                }
                if cs[i].is_ascii_alphabetic() {
                    let start = i;
                    while i < cs.len() && cs[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let mut name: String = cs[start..i].iter().collect();
                    // `\operatorname*`
                    if name == "operatorname" && i < cs.len() && cs[i] == '*' {
                        i += 1;
                        name.push('*');
                    }
                    out.push(T::Cs(name));
                    // Skip spaces after a control word.
                    while i < cs.len() && matches!(cs[i], ' ' | '\t' | '\n' | '\r') {
                        i += 1;
                    }
                } else {
                    out.push(T::Cs(cs[i].to_string()));
                    i += 1;
                }
            }
            '{' => out.push(T::Open),
            '}' => out.push(T::Close),
            '^' => out.push(T::Sup),
            '_' => out.push(T::Sub),
            '&' => out.push(T::Amp),
            '~' => out.push(T::Tilde),
            '\'' => out.push(T::Prime),
            '%' => {
                while i < cs.len() && cs[i] != '\n' {
                    i += 1;
                }
            }
            '#' if i < cs.len() && cs[i].is_ascii_digit() => {
                out.push(T::Arg((cs[i] as u8 - b'0') as usize));
                i += 1;
            }
            c if c.is_whitespace() => {
                if !matches!(out.last(), Some(T::Ws)) {
                    out.push(T::Ws);
                }
            }
            c => out.push(T::Char(c)),
        }
    }
    Ok(out)
}

/// Read one macro argument (a group or a single token) starting at `i`.
fn read_arg(toks: &[T], mut i: usize) -> Option<(Vec<T>, usize)> {
    while i < toks.len() && toks[i] == T::Ws {
        i += 1;
    }
    match toks.get(i)? {
        T::Open => {
            let mut depth = 0;
            let start = i + 1;
            while i < toks.len() {
                match toks[i] {
                    T::Open => depth += 1,
                    T::Close => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((toks[start..i].to_vec(), i + 1));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        T::Close => None,
        t => Some((vec![t.clone()], i + 1)),
    }
}

fn expand_macros(toks: Vec<T>, m: &MacroTable, depth: usize) -> Result<Vec<T>, Unsupported> {
    if m.is_empty() {
        return Ok(toks);
    }
    if depth > 32 {
        return unsupported("macro expansion too deep");
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut changed = false;
    while i < toks.len() {
        if let T::Cs(name) = &toks[i]
            && let Some((n, body)) = m.defs.get(name)
        {
            changed = true;
            let mut args = Vec::new();
            let mut j = i + 1;
            for _ in 0..*n {
                let Some((a, k)) = read_arg(&toks, j) else {
                    return unsupported(format!("missing argument for \\{name}"));
                };
                args.push(a);
                j = k;
            }
            for t in tokenize(body)? {
                match t {
                    T::Arg(k) if k >= 1 && k <= args.len() => {
                        out.push(T::Open);
                        out.extend(args[k - 1].iter().cloned());
                        out.push(T::Close);
                    }
                    t => out.push(t),
                }
            }
            i = j;
            continue;
        }
        out.push(toks[i].clone());
        i += 1;
    }
    if changed { expand_macros(out, m, depth + 1) } else { Ok(out) }
}

// ------------------------------------------------------------------ items

#[derive(Clone, Debug, Default)]
struct Item {
    base: String,
    /// The base is several atoms (a TeX group); scripts use `attach`.
    multi: bool,
    /// The base may be followed directly by `(` without becoming a call.
    sub: Option<String>,
    sup: Option<String>,
    primes: usize,
    limits: Option<bool>,
}

impl Item {
    fn atom(s: impl Into<String>) -> Item {
        Item { base: s.into(), ..Item::default() }
    }
    fn has_scripts(&self) -> bool {
        self.sub.is_some() || self.sup.is_some() || self.primes > 0
    }
    fn render(&self) -> String {
        let mut base = self.base.clone();
        if base.is_empty() && (self.has_scripts() || self.limits.is_some()) {
            base = "\"\"".into();
        }
        if let Some(l) = self.limits {
            base = format!("{}({})", if l { "limits" } else { "scripts" }, base);
        } else if self.has_scripts() && !self.multi && is_relation_like(&base) {
            // typst sets scripts of relations (arrows, ⊸, =) as limits;
            // TeX sets them as scripts.
            base = format!("scripts({base})");
        }
        if !self.has_scripts() {
            return base;
        }
        if self.multi {
            let mut s = format!("attach({base}");
            if let Some(b) = &self.sub {
                s.push_str(&format!(", b: {b}"));
            }
            if let Some(t) = &self.sup {
                let primes = "'".repeat(self.primes);
                s.push_str(&format!(", t: {primes}{t}"));
            } else if self.primes > 0 {
                s.push_str(&format!(", t: {}", "'".repeat(self.primes)));
            }
            s.push(')');
            return s;
        }
        if base.starts_with('#') && !base.starts_with("#(") {
            base = format!("#({})", &base[1..]);
        }
        let mut s = base;
        s.push_str(&"'".repeat(self.primes));
        if let Some(b) = &self.sub {
            s.push('_');
            s.push_str(&script(b));
        }
        if let Some(t) = &self.sup {
            s.push('^');
            s.push_str(&script(t));
        }
        s
    }
}

/// A symbol (not a letter, number, name or large operator) that typst would
/// give limits.
fn is_relation_like(base: &str) -> bool {
    const LARGE: &str = "∑∏∐∫∬∭∮⋃⋂⨆⋁⋀⨁⨂⨀⨄";
    !base.is_empty()
        && base.chars().count() <= 3
        && base.chars().all(|c| !c.is_alphanumeric() && !"\"#()[]{}\\'.,;:|*".contains(c) && !LARGE.contains(c))
}

/// Wrap a script in parentheses unless it is one simple token.
fn script(s: &str) -> String {
    if is_simple(s) { s.to_string() } else { format!("({s})") }
}

fn is_simple(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let mut chars = s.chars();
    let first = chars.next().unwrap_or(' ');
    if s.chars().count() == 1 {
        return !matches!(
            first,
            '(' | ')' | '[' | ']' | '{' | '}' | '|' | '/' | ',' | ';' | '&' | '"' | '\\' | '$' | '#'
        );
    }
    // A number.
    if s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // A symbol name like `alpha` or `epsilon.alt`.
    s.chars().all(|c| c.is_ascii_alphabetic() || c == '.') && first.is_ascii_alphabetic()
}

fn render(items: &[Item]) -> String {
    let parts: Vec<String> = items.iter().map(Item::render).filter(|s| !s.is_empty()).collect();
    parts.join(" ")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    End,
    Close,
    Right,
    /// Inside an environment: stop at `&`, `\\` and `\end`.
    Cell,
}

struct P {
    toks: Vec<T>,
    pos: usize,
    arg_depth: usize,
    /// Inside `\mathsf`-like commands: runs of letters become quoted text,
    /// which typst sets upright (as LaTeX does).
    quote: bool,
    display: bool,
    /// Commands registered with [`MacroTable::define_variable_command`].
    vars: Rc<HashSet<String>>,
}

fn sym(name: &str) -> Option<&'static str> {
    Some(match name {
        // Greek
        "alpha" => "alpha",
        "beta" => "beta",
        "gamma" => "gamma",
        "delta" => "delta",
        "epsilon" => "ϵ",
        "varepsilon" => "epsilon",
        "zeta" => "zeta",
        "eta" => "eta",
        "theta" => "theta",
        "vartheta" => "ϑ",
        "iota" => "iota",
        "kappa" => "kappa",
        "varkappa" => "ϰ",
        "lambda" => "lambda",
        "mu" => "mu",
        "nu" => "nu",
        "xi" => "xi",
        "omicron" => "omicron",
        "pi" => "pi",
        "varpi" => "ϖ",
        "rho" => "rho",
        "varrho" => "ϱ",
        "sigma" => "sigma",
        "varsigma" => "ς",
        "tau" => "tau",
        "upsilon" => "upsilon",
        "phi" => "ϕ",
        "varphi" => "phi",
        "chi" => "chi",
        "psi" => "psi",
        "omega" => "omega",
        "Gamma" => "Gamma",
        "Delta" => "Delta",
        "Theta" => "Theta",
        "Lambda" => "Lambda",
        "Xi" => "Xi",
        "Pi" => "Pi",
        "Sigma" => "Sigma",
        "Upsilon" => "Upsilon",
        "Phi" => "Phi",
        "Psi" => "Psi",
        "Omega" => "Omega",
        "digamma" => "ϝ",
        // arrows
        "to" | "rightarrow" => "->",
        "gets" | "leftarrow" => "<-",
        "Rightarrow" => "=>",
        "Leftarrow" => "⇐",
        "leftrightarrow" => "<->",
        "Leftrightarrow" => "<=>",
        "iff" | "Longleftrightarrow" => "⟺",
        "implies" | "Longrightarrow" => "⟹",
        "impliedby" | "Longleftarrow" => "⟸",
        "mapsto" => "|->",
        "longmapsto" => "⟼",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "longleftrightarrow" => "⟷",
        "hookrightarrow" => "↪",
        "hookleftarrow" => "↩",
        "twoheadrightarrow" => "↠",
        "twoheadleftarrow" => "↞",
        "rightarrowtail" => "↣",
        "leftarrowtail" => "↢",
        "rightharpoonup" => "⇀",
        "rightharpoondown" => "⇁",
        "leftharpoonup" => "↼",
        "rightleftharpoons" => "⇌",
        "rightsquigarrow" | "leadsto" => "⇝",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "updownarrow" => "↕",
        "Uparrow" => "⇑",
        "Downarrow" => "⇓",
        "nearrow" => "↗",
        "searrow" => "↘",
        "nwarrow" => "↖",
        "swarrow" => "↙",
        "rightrightarrows" => "⇉",
        "leftleftarrows" => "⇇",
        "rightleftarrows" => "⇄",
        "leftrightarrows" => "⇆",
        "multimap" => "⊸",
        "multimapinv" => "⟜",
        "circlearrowleft" => "↺",
        "circlearrowright" => "↻",
        "curvearrowright" => "↷",
        "Rrightarrow" => "⇛",
        // binary operators
        "times" => "×",
        "div" => "÷",
        "cdot" => "⋅",
        "circ" => "∘",
        "bullet" => "∙",
        "star" => "⋆",
        "ast" => "∗",
        "otimes" => "⊗",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "odot" => "⊙",
        "oslash" => "⊘",
        "pm" => "±",
        "mp" => "∓",
        "cap" => "∩",
        "cup" => "∪",
        "sqcap" => "⊓",
        "sqcup" => "⊔",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "setminus" | "smallsetminus" => "∖",
        "backslash" => "⧵",
        "wr" => "≀",
        "amalg" => "⨿",
        "triangleleft" => "◁",
        "triangleright" => "▷",
        "lhd" => "⊲",
        "rhd" => "⊳",
        "unlhd" | "trianglelefteq" => "⊴",
        "unrhd" | "trianglerighteq" => "⊵",
        "uplus" => "⊎",
        "dagger" | "dag" => "†",
        "ddagger" | "ddag" => "‡",
        "bigcirc" => "◯",
        "diamond" => "⋄",
        "And" => "\\&",
        "ltimes" => "⋉",
        "rtimes" => "⋊",
        "bowtie" | "Join" => "⋈",
        "boxtimes" => "⊠",
        "boxplus" => "⊞",
        "parr" => "⅋",
        // relations
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "leqslant" => "⩽",
        "geqslant" => "⩾",
        "neq" | "ne" => "≠",
        "equiv" => "≡",
        "cong" => "≅",
        "simeq" => "≃",
        "sim" => "∼",
        "approx" => "≈",
        "propto" => "∝",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "subsetneq" => "⊊",
        "supsetneq" => "⊋",
        "sqsubseteq" => "⊑",
        "sqsupseteq" => "⊒",
        "sqsubset" => "⊏",
        "sqsupset" => "⊐",
        "in" => "∈",
        "ni" | "owns" => "∋",
        "notin" => "∉",
        "vdash" => "⊢",
        "dashv" => "⊣",
        "models" | "vDash" => "⊨",
        "Vdash" => "⊩",
        "nvdash" => "⊬",
        "perp" => "⊥",
        "mid" => "∣",
        "nmid" => "∤",
        "parallel" => "∥",
        "ll" => "≪",
        "gg" => "≫",
        "prec" => "≺",
        "succ" => "≻",
        "preceq" => "⪯",
        "succeq" => "⪰",
        "precsim" => "≾",
        "succsim" => "≿",
        "doteq" => "≐",
        "coloneqq" | "colonequals" | "coloneq" => "≔",
        "eqqcolon" | "equalscolon" => "≕",
        "triangleq" | "defeq" => "≜",
        "lesssim" => "≲",
        "gtrsim" => "≳",
        "asymp" => "≍",
        "smile" => "⌣",
        "frown" => "⌢",
        "cong_" => "≅",
        "rightleftharpoon" => "⇌",
        "Subset" => "⋐",
        "Supset" => "⋑",
        // misc symbols
        "infty" => "∞",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "emptyset" => "∅",
        "varnothing" => "⌀",
        "nabla" => "∇",
        "partial" => "∂",
        "top" => "⊤",
        "bot" => "⊥",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "wp" => "℘",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "beth" => "ℶ",
        "angle" => "∠",
        "prime" => "′",
        "dots" | "ldots" | "dotsc" | "dotso" => "…",
        "cdots" | "dotsb" | "dotsm" | "dotsi" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "checkmark" => "✓",
        "square" | "Box" => "□",
        "blacksquare" => "■",
        "lozenge" => "◊",
        "Diamond" => "◇",
        "triangle" => "△",
        "clubsuit" => "♣",
        "spadesuit" => "♠",
        "heartsuit" => "♡",
        "diamondsuit" => "♢",
        "flat" => "♭",
        "sharp" => "♯",
        "natural" => "♮",
        "S" => "§",
        "P" => "¶",
        "mho" => "℧",
        "imath" => "ı",
        "jmath" => "ȷ",
        "surd" => "√",
        "lightning" => "↯",
        "colon" => ":",
        "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" | "|" => "‖",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "llbracket" => "⟦",
        "rrbracket" => "⟧",
        "lbrack" => "[",
        "rbrack" => "]",
        "lbrace" | "{" => "{",
        "rbrace" | "}" => "}",
        "lparen" => "(",
        "rparen" => ")",
        "llparenthesis" => "⦇",
        "rrparenthesis" => "⦈",
        "ulcorner" => "⌜",
        "urcorner" => "⌝",
        "llcorner" => "⌞",
        "lrcorner" => "⌟",
        "lgroup" => "⟮",
        "rgroup" => "⟯",
        "circledast" => "⊛",
        "flat_" => "♭",
        "degree" => "°",
        "complement" => "∁",
        "Finv" => "Ⅎ",
        "Game" => "⅁",
        "eth" => "ð",
        "yen" => "¥",
        "pounds" => "£",
        "euro" => "€",
        "maltese" => "✠",
        "sphericalangle" => "∢",
        "measuredangle" => "∡",
        "therefore" => "∴",
        "because" => "∵",
        "blacktriangleright" => "▶",
        "blacktriangleleft" => "◀",
        // big operators
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "bigcup" => "⋃",
        "bigcap" => "⋂",
        "bigsqcup" => "⨆",
        "bigvee" => "⋁",
        "bigwedge" => "⋀",
        "bigoplus" => "⨁",
        "bigotimes" => "⨂",
        "bigodot" => "⨀",
        "biguplus" => "⨄",
        // escaped characters
        "#" => "\\#",
        "$" => "\\$",
        "%" => "%",
        "&" => "\\&",
        "_" => "\\_",
        _ => return None,
    })
}

fn negated(name: &str) -> Option<&'static str> {
    Some(match name {
        "in" => "∉",
        "=" => "≠",
        "subset" => "⊄",
        "supset" => "⊅",
        "subseteq" => "⊈",
        "supseteq" => "⊉",
        "equiv" => "≢",
        "cong" => "≇",
        "vdash" => "⊬",
        "models" | "vDash" => "⊭",
        "ni" => "∌",
        "sim" => "≁",
        "simeq" => "≄",
        "approx" => "≉",
        "leq" | "le" => "≰",
        "geq" | "ge" => "≱",
        "<" => "≮",
        ">" => "≯",
        "mid" => "∤",
        "parallel" => "∦",
        "exists" => "∄",
        _ => return None,
    })
}

const OPERATORS: &[&str] = &[
    "lim", "limsup", "liminf", "sup", "inf", "max", "min", "log", "ln", "exp", "sin", "cos", "tan", "cot", "sec",
    "csc", "sinh", "cosh", "tanh", "arcsin", "arccos", "arctan", "det", "dim", "ker", "deg", "gcd", "hom", "arg", "Pr",
    "lg",
];

fn delim(t: &T) -> Option<&'static str> {
    Some(match t {
        T::Char('(') => "(",
        T::Char(')') => ")",
        T::Char('[') => "[",
        T::Char(']') => "]",
        T::Char('|') => "|",
        T::Char('.') => "",
        T::Char('/') => "\\/",
        T::Char('<') => "⟨",
        T::Char('>') => "⟩",
        T::Cs(n) => match n.as_str() {
            "{" | "lbrace" => "{",
            "}" | "rbrace" => "}",
            "|" | "Vert" | "lVert" | "rVert" => "‖",
            "vert" | "lvert" | "rvert" => "|",
            "langle" => "⟨",
            "rangle" => "⟩",
            "lfloor" => "⌊",
            "rfloor" => "⌋",
            "lceil" => "⌈",
            "rceil" => "⌉",
            "llbracket" => "⟦",
            "rrbracket" => "⟧",
            "lbrack" => "[",
            "rbrack" => "]",
            "lgroup" => "⟮",
            "rgroup" => "⟯",
            "uparrow" => "↑",
            "downarrow" => "↓",
            "backslash" => "⧵",
            _ => return None,
        },
        _ => return None,
    })
}

fn quote_text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl P {
    fn peek(&self) -> Option<&T> {
        self.toks.get(self.pos)
    }
    fn skip_ws(&mut self) {
        while self.peek() == Some(&T::Ws) {
            self.pos += 1;
        }
    }

    fn at_stop(&self, stop: Stop) -> bool {
        match (self.peek(), stop) {
            (None, _) => true,
            (Some(T::Close), Stop::Close | Stop::Right | Stop::Cell) => true,
            (Some(T::Cs(n)), Stop::Right) if n == "right" => true,
            (Some(T::Amp), Stop::Cell) => true,
            (Some(T::Cs(n)), Stop::Cell) if n == "\\" || n == "end" || n == "cr" => true,
            _ => false,
        }
    }

    fn seq(&mut self, stop: Stop) -> Result<Vec<Item>, Unsupported> {
        let mut items: Vec<Item> = Vec::new();
        loop {
            if self.at_stop(stop) {
                if stop == Stop::End && self.peek() == Some(&T::Close) {
                    return unsupported("unbalanced `}`");
                }
                break;
            }
            let t = self.toks[self.pos].clone();
            match t {
                T::Ws => {
                    self.pos += 1;
                }
                T::Sup | T::Sub => {
                    self.pos += 1;
                    let s = self.script_arg()?;
                    if items.is_empty() {
                        items.push(Item::default());
                    }
                    let last = items.last_mut().expect("nonempty");
                    let slot = if t == T::Sup { &mut last.sup } else { &mut last.sub };
                    if slot.is_some() {
                        // Double script: start a new empty base.
                        let mut it = Item::default();
                        if t == T::Sup {
                            it.sup = Some(s);
                        } else {
                            it.sub = Some(s);
                        }
                        items.push(it);
                    } else {
                        *slot = Some(s);
                    }
                }
                T::Prime => {
                    self.pos += 1;
                    if items.is_empty() {
                        items.push(Item::default());
                    }
                    let last = items.last_mut().expect("nonempty");
                    if last.sup.is_some() || last.sub.is_some() {
                        items.push(Item::atom("'"));
                    } else {
                        last.primes += 1;
                    }
                }
                T::Cs(ref n) if n == "limits" || n == "nolimits" => {
                    self.pos += 1;
                    if let Some(last) = items.last_mut() {
                        last.limits = Some(n == "limits");
                    }
                }
                T::Cs(ref n)
                    if matches!(n.as_str(), "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle") =>
                {
                    self.pos += 1;
                    let f = match n.as_str() {
                        "displaystyle" => "display",
                        "textstyle" => "inline",
                        "scriptstyle" => "script",
                        _ => "sscript",
                    };
                    self.arg_depth += 1;
                    let rest = self.seq(stop)?;
                    self.arg_depth -= 1;
                    let inner = render(&rest);
                    if !inner.is_empty() {
                        items.push(Item::atom(format!("{f}({inner})")));
                    }
                    break;
                }
                _ => {
                    if let Some(it) = self.atom()? {
                        items.push(it);
                    }
                }
            }
        }
        Ok(items)
    }

    /// The argument of `^`/`_`: a group or a single atom.
    fn script_arg(&mut self) -> Result<String, Unsupported> {
        self.skip_ws();
        match self.peek() {
            None => unsupported("missing script"),
            Some(T::Open) => {
                self.pos += 1;
                let items = self.seq(Stop::Close)?;
                self.expect_close()?;
                Ok(render(&items))
            }
            Some(T::Cs(n)) if n == "prime" => {
                self.pos += 1;
                Ok("′".into())
            }
            Some(_) => match self.atom_single()? {
                Some(it) => Ok(it.render()),
                None => unsupported("bad script"),
            },
        }
    }

    fn expect_close(&mut self) -> Result<(), Unsupported> {
        if self.peek() == Some(&T::Close) {
            self.pos += 1;
            Ok(())
        } else {
            unsupported("missing `}`")
        }
    }

    /// An argument whose letters must stay math letters (`\mathbb{..}`).
    fn plain_arg(&mut self) -> Result<String, Unsupported> {
        let saved = std::mem::replace(&mut self.quote, false);
        let r = self.arg();
        self.quote = saved;
        r
    }

    /// The argument of a font command (`\mathsf{..}`): letters quoted.
    fn font_arg(&mut self) -> Result<String, Unsupported> {
        let saved = std::mem::replace(&mut self.quote, true);
        let r = self.arg();
        self.quote = saved;
        r
    }

    /// One argument of a command, translated (a group or a single token).
    fn arg(&mut self) -> Result<String, Unsupported> {
        self.arg_depth += 1;
        let r = self.arg_inner();
        self.arg_depth -= 1;
        r
    }

    fn arg_items(&mut self) -> Result<Vec<Item>, Unsupported> {
        self.skip_ws();
        match self.peek() {
            None => unsupported("missing argument"),
            Some(T::Open) => {
                self.pos += 1;
                let items = self.seq(Stop::Close)?;
                self.expect_close()?;
                Ok(items)
            }
            Some(_) => Ok(self.atom_single()?.into_iter().collect()),
        }
    }

    fn arg_inner(&mut self) -> Result<String, Unsupported> {
        let items = self.arg_items()?;
        Ok(render(&items))
    }

    /// The raw tokens of a group argument, for text commands.
    fn raw_arg(&mut self) -> Result<Vec<T>, Unsupported> {
        self.skip_ws();
        match self.peek() {
            Some(T::Open) => {
                let mut depth = 0;
                let start = self.pos + 1;
                while let Some(t) = self.peek() {
                    match t {
                        T::Open => depth += 1,
                        T::Close => {
                            depth -= 1;
                            if depth == 0 {
                                let v = self.toks[start..self.pos].to_vec();
                                self.pos += 1;
                                return Ok(v);
                            }
                        }
                        _ => {}
                    }
                    self.pos += 1;
                }
                unsupported("unterminated group")
            }
            Some(t) => {
                let t = t.clone();
                self.pos += 1;
                Ok(vec![t])
            }
            None => unsupported("missing argument"),
        }
    }

    /// An optional `[...]` argument, as raw tokens.
    fn opt_arg(&mut self) -> Option<Vec<T>> {
        let save = self.pos;
        self.skip_ws();
        if self.peek() != Some(&T::Char('[')) {
            self.pos = save;
            return None;
        }
        self.pos += 1;
        let start = self.pos;
        let mut depth = 0;
        while let Some(t) = self.peek() {
            match t {
                T::Open => depth += 1,
                T::Close => depth -= 1,
                T::Char(']') if depth == 0 => {
                    let v = self.toks[start..self.pos].to_vec();
                    self.pos += 1;
                    return Some(v);
                }
                _ => {}
            }
            self.pos += 1;
        }
        self.pos = save;
        None
    }

    fn sub_translate(&mut self, toks: Vec<T>) -> Result<String, Unsupported> {
        let mut p = P {
            toks,
            pos: 0,
            arg_depth: self.arg_depth + 1,
            display: self.display,
            quote: self.quote,
            vars: self.vars.clone(),
        };
        let items = p.seq(Stop::End)?;
        Ok(render(&items))
    }

    /// Text of a `\text{...}`-like argument.
    fn text_of(toks: &[T]) -> Result<String, Unsupported> {
        let mut s = String::new();
        for t in toks {
            match t {
                T::Char('$') => return unsupported("math inside \\text"),
                T::Char(c) => s.push(*c),
                T::Ws | T::Tilde => s.push(' '),
                T::Prime => s.push('\''),
                T::Sup => s.push('^'),
                T::Sub => return unsupported("`_` inside \\text"),
                T::Amp => return unsupported("`&` inside \\text"),
                T::Open | T::Close => {}
                T::Cs(n) => match n.as_str() {
                    "{" | "}" | "_" | "&" | "%" | "#" | "$" => s.push_str(n),
                    " " | "," | ";" | ":" | "quad" | "qquad" => s.push(' '),
                    "textbackslash" => s.push('\\'),
                    "ldots" | "dots" => s.push('…'),
                    other => return unsupported(format!("\\{other} inside \\text")),
                },
                T::Arg(_) => return unsupported("macro parameter inside \\text"),
            }
        }
        Ok(s)
    }

    /// A single atom (for script arguments and one-token command arguments).
    fn atom_single(&mut self) -> Result<Option<Item>, Unsupported> {
        self.skip_ws();
        match self.peek() {
            Some(T::Char(c)) if c.is_ascii_digit() => {
                let c = *c;
                self.pos += 1;
                Ok(Some(Item::atom(c.to_string())))
            }
            _ => self.atom(),
        }
    }

    fn atom(&mut self) -> Result<Option<Item>, Unsupported> {
        let Some(t) = self.peek().cloned() else { return Ok(None) };
        self.pos += 1;
        Ok(Some(match t {
            T::Ws => return Ok(None),
            T::Open => {
                // A group followed by a script renders with `attach(..)`, so
                // its content sits in a function argument.
                let scripted = self.group_is_scripted();
                if scripted {
                    self.arg_depth += 1;
                }
                let items = self.seq(Stop::Close);
                if scripted {
                    self.arg_depth -= 1;
                }
                let items = items?;
                self.expect_close()?;
                match items.len() {
                    0 => Item::default(),
                    1 => items.into_iter().next().expect("one"),
                    _ => Item { base: render(&items), multi: true, ..Item::default() },
                }
            }
            T::Close => return unsupported("unbalanced `}`"),
            T::Tilde => Item::atom("space"),
            T::Amp => return unsupported("alignment `&` outside an environment"),
            T::Arg(_) => return unsupported("stray macro parameter"),
            T::Sup | T::Sub | T::Prime => return unsupported("misplaced script"),
            T::Char(c) => self.char_atom(c),
            T::Cs(name) => return self.command(&name),
        }))
    }

    /// At the start of a group's content: is the group followed by a script?
    fn group_is_scripted(&self) -> bool {
        let mut depth = 1;
        let mut i = self.pos;
        while i < self.toks.len() {
            match self.toks[i] {
                T::Open => depth += 1,
                T::Close => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        i += 1;
        while self.toks.get(i) == Some(&T::Ws) {
            i += 1;
        }
        matches!(self.toks.get(i), Some(T::Sup | T::Sub | T::Prime))
    }

    fn char_atom(&mut self, c: char) -> Item {
        match c {
            c if self.quote && c.is_ascii_alphabetic() => {
                let mut run = c.to_string();
                while let Some(T::Char(d)) = self.peek() {
                    if !d.is_ascii_alphabetic() {
                        break;
                    }
                    run.push(*d);
                    self.pos += 1;
                }
                Item::atom(quote_text(&run))
            }
            '0'..='9' => {
                let mut s = c.to_string();
                while let Some(T::Char(d)) = self.peek() {
                    let d = *d;
                    if d.is_ascii_digit() {
                        s.push(d);
                        self.pos += 1;
                    } else if d == '.' && matches!(self.toks.get(self.pos + 1), Some(T::Char(e)) if e.is_ascii_digit())
                    {
                        s.push('.');
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Item::atom(s)
            }
            '/' => Item::atom("\\/"),
            '"' => Item::atom("\\\""),
            '#' => Item::atom("\\#"),
            '$' => Item::atom("\\$"),
            '@' => Item::atom("\\@"),
            '`' => Item::atom("\\`"),
            '\\' => Item::atom("\\\\"),
            ':' if self.peek() == Some(&T::Char('=')) => {
                self.pos += 1;
                Item::atom("≔")
            }
            ',' | ';' | ':' if self.arg_depth > 0 => Item::atom(format!("\\{c}")),
            c => Item::atom(c.to_string()),
        }
    }

    fn command(&mut self, name: &str) -> Result<Option<Item>, Unsupported> {
        if let Some(s) = sym(name) {
            return Ok(Some(Item::atom(s)));
        }
        if OPERATORS.contains(&name) {
            return Ok(Some(Item::atom(name)));
        }
        let it = match name {
            "," | "thinspace" => Item::atom("thin"),
            ":" | ">" | "medspace" => Item::atom("med"),
            ";" | "thickspace" => Item::atom("thick"),
            "!" | "negthinspace" | "negmedspace" | "negthickspace" | "/" => return Ok(None),
            " " | "space" => Item::atom("space"),
            "enspace" => Item::atom("space.en"),
            "quad" => Item::atom("quad"),
            "qquad" => Item::atom("wide"),
            "\\" | "cr" | "newline" => Item::atom("\\"),
            "nonumber" | "notag" | "relax" | "nolimits_" | "strut" | "allowbreak" => return Ok(None),
            "label" | "tag" => {
                self.raw_arg()?;
                return Ok(None);
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let a = self.arg()?;
                let b = self.arg()?;
                let f = format!("frac({a}, {b})");
                Item::atom(match name {
                    "dfrac" => format!("display({f})"),
                    "tfrac" => format!("inline({f})"),
                    _ => f,
                })
            }
            "binom" | "dbinom" | "tbinom" => {
                let a = self.arg()?;
                let b = self.arg()?;
                Item::atom(format!("binom({a}, {b})"))
            }
            "sqrt" => match self.opt_arg() {
                Some(n) => {
                    let n = self.sub_translate(n)?;
                    let x = self.arg()?;
                    Item::atom(format!("root({n}, {x})"))
                }
                None => Item::atom(format!("sqrt({})", self.arg()?)),
            },
            "hat" | "widehat" => Item::atom(format!("hat({})", self.arg()?)),
            "bar" => Item::atom(format!("macron({})", self.arg()?)),
            "overline" => Item::atom(format!("overline({})", self.arg()?)),
            "underline" => Item::atom(format!("underline({})", self.arg()?)),
            "tilde" | "widetilde" => Item::atom(format!("tilde({})", self.arg()?)),
            "vec" | "overrightarrow" => Item::atom(format!("arrow({})", self.arg()?)),
            "dot" => Item::atom(format!("dot({})", self.arg()?)),
            "ddot" => Item::atom(format!("dot.double({})", self.arg()?)),
            "check" => Item::atom(format!("caron({})", self.arg()?)),
            "breve" => Item::atom(format!("breve({})", self.arg()?)),
            "acute" => Item::atom(format!("acute({})", self.arg()?)),
            "grave" => Item::atom(format!("grave({})", self.arg()?)),
            "cancel" => Item::atom(format!("cancel({})", self.arg()?)),
            "overbrace" | "underbrace" | "overbracket" | "underbracket" => {
                let body = self.arg()?;
                // The annotation is written as a script in TeX.
                let want = if name.starts_with("over") { T::Sup } else { T::Sub };
                let save = self.pos;
                self.skip_ws();
                let f = name;
                if self.peek() == Some(&want) {
                    self.pos += 1;
                    self.arg_depth += 1;
                    let ann = self.script_arg();
                    self.arg_depth -= 1;
                    Item::atom(format!("{f}({body}, {})", ann?))
                } else {
                    self.pos = save;
                    Item::atom(format!("{f}({body})"))
                }
            }
            "pmod" => Item::atom(format!("quad (\"mod\" thin {})", self.arg()?)),
            "bmod" | "mod" => Item::atom("\"mod\""),
            "mathbb" | "Bbb" => Item::atom(format!("bb({})", self.plain_arg()?)),
            "mathcal" | "cal" | "mathscr" => Item::atom(format!("cal({})", self.plain_arg()?)),
            "mathfrak" | "frak" => Item::atom(format!("frak({})", self.plain_arg()?)),
            "mathsf" | "sf" => Item::atom(format!("sans({})", self.font_arg()?)),
            "mathtt" | "tt" => Item::atom(format!("mono({})", self.font_arg()?)),
            "mathit" | "it" => Item::atom(format!("italic({})", self.font_arg()?)),
            "mathbf" | "bf" => Item::atom(format!("bold({})", self.font_arg()?)),
            "boldsymbol" | "bm" | "pmb" => Item::atom(format!("bold({})", self.arg()?)),
            "mathrm" | "rm" | "mathup" => {
                let toks = self.raw_arg()?;
                Item::atom(self.roman(toks)?)
            }
            "text" | "textrm" | "textnormal" | "textup" | "mbox" | "hbox" | "textmd" => {
                let t = Self::text_of(&self.raw_arg()?)?;
                Item::atom(quote_text(&t))
            }
            "textbf" => Item::atom(format!("bold({})", quote_text(&Self::text_of(&self.raw_arg()?)?))),
            "textit" | "emph" => Item::atom(format!("italic({})", quote_text(&Self::text_of(&self.raw_arg()?)?))),
            "texttt" => Item::atom(format!("mono({})", quote_text(&Self::text_of(&self.raw_arg()?)?))),
            "textsf" => Item::atom(format!("sans({})", quote_text(&Self::text_of(&self.raw_arg()?)?))),
            "operatorname" | "operatorname*" => {
                let t = Self::text_of(&self.raw_arg()?)?;
                let t = t.trim().to_string();
                if name.ends_with('*') {
                    Item::atom(format!("op({}, limits: #true)", quote_text(&t)))
                } else {
                    Item::atom(format!("op({})", quote_text(&t)))
                }
            }
            "mathop" => Item::atom(format!("op({})", self.arg()?)),
            "mathopen" | "mathclose" | "mathord" | "mathinner" => {
                let a = self.arg()?;
                if a.is_empty() {
                    return Ok(None);
                }
                Item::atom(a)
            }
            "mathbin" => Item::atom(format!("class(\"binary\", {})", self.arg()?)),
            "mathrel" => Item::atom(format!("class(\"relation\", {})", self.arg()?)),
            "mathpunct" => Item::atom(format!("class(\"punctuation\", {})", self.arg()?)),
            "mathchoice" => {
                let a = self.raw_arg()?;
                let b = self.raw_arg()?;
                let _ = self.raw_arg()?;
                let _ = self.raw_arg()?;
                let chosen = if self.display { a } else { b };
                let mut p = P {
                    toks: chosen,
                    pos: 0,
                    arg_depth: self.arg_depth + 1,
                    display: self.display,
                    quote: self.quote,
                    vars: self.vars.clone(),
                };
                let items = p.seq(Stop::End)?;
                match items.len() {
                    0 => return Ok(None),
                    1 => items.into_iter().next().expect("one"),
                    _ => Item { base: render(&items), multi: true, ..Item::default() },
                }
            }
            "xrightarrow" | "xleftarrow" | "xmapsto" | "xhookrightarrow" | "xtwoheadrightarrow" => {
                let below = match self.opt_arg() {
                    Some(t) => Some(self.sub_translate(t)?),
                    None => None,
                };
                let above = self.arg()?;
                let arrow = match name {
                    "xrightarrow" => "⟶",
                    "xleftarrow" => "⟵",
                    "xmapsto" => "⟼",
                    "xhookrightarrow" => "↪",
                    _ => "↠",
                };
                Item {
                    base: arrow.into(),
                    limits: Some(true),
                    sup: if above.is_empty() { None } else { Some(above) },
                    sub: below.filter(|b| !b.is_empty()),
                    ..Item::default()
                }
            }
            "overset" | "stackrel" => {
                let a = self.arg()?;
                let b = self.arg()?;
                Item { base: b, limits: Some(true), sup: Some(a), ..Item::default() }
            }
            "underset" => {
                let a = self.arg()?;
                let b = self.arg()?;
                Item { base: b, limits: Some(true), sub: Some(a), ..Item::default() }
            }
            "substack" => {
                let toks = self.raw_arg()?;
                let mut p = P {
                    toks,
                    pos: 0,
                    arg_depth: self.arg_depth,
                    display: self.display,
                    quote: self.quote,
                    vars: self.vars.clone(),
                };
                let mut rows = Vec::new();
                loop {
                    let items = p.seq(Stop::Cell)?;
                    rows.push(render(&items));
                    match p.peek() {
                        Some(T::Cs(n)) if n == "\\" => p.pos += 1,
                        None => break,
                        _ => return unsupported("unexpected token in \\substack"),
                    }
                }
                Item::atom(rows.join(" \\ "))
            }
            "not" => {
                self.skip_ws();
                let next = self.peek().cloned();
                let key = match &next {
                    Some(T::Cs(n)) => n.clone(),
                    Some(T::Char(c)) => c.to_string(),
                    _ => return unsupported("\\not without an operand"),
                };
                self.pos += 1;
                match negated(&key) {
                    Some(s) => Item::atom(s),
                    None => match next {
                        Some(T::Cs(n)) => match sym(&n) {
                            Some(s) if s.chars().count() == 1 => Item::atom(format!("{s}\u{338}")),
                            _ => return unsupported(format!("\\not\\{n}")),
                        },
                        _ => return unsupported(format!("\\not{key}")),
                    },
                }
            }
            "left" => {
                self.skip_ws();
                let Some(open) = self.peek().and_then(delim) else {
                    return unsupported("unsupported \\left delimiter");
                };
                self.pos += 1;
                self.arg_depth += 1;
                let inner = self.seq(Stop::Right)?;
                self.arg_depth -= 1;
                match self.peek() {
                    Some(T::Cs(n)) if n == "right" => self.pos += 1,
                    _ => return unsupported("\\left without \\right"),
                }
                self.skip_ws();
                let Some(close) = self.peek().and_then(delim) else {
                    return unsupported("unsupported \\right delimiter");
                };
                self.pos += 1;
                let inner = render(&inner);
                if open.is_empty() || close.is_empty() {
                    let parts: Vec<&str> =
                        [open, inner.as_str(), close].into_iter().filter(|s| !s.is_empty()).collect();
                    Item { base: parts.join(" "), multi: true, ..Item::default() }
                } else {
                    Item::atom(format!("lr({open} {inner} {close})"))
                }
            }
            "right" => return unsupported("\\right without \\left"),
            "middle" => {
                self.skip_ws();
                let Some(d) = self.peek().and_then(delim) else {
                    return unsupported("unsupported \\middle delimiter");
                };
                self.pos += 1;
                Item::atom(format!("mid({d})"))
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr"
            | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                self.skip_ws();
                let Some(d) = self.peek().and_then(delim) else {
                    return unsupported(format!("unsupported \\{name} delimiter"));
                };
                self.pos += 1;
                if d.is_empty() {
                    return Ok(None);
                }
                Item::atom(d)
            }
            "htmlStyle" => {
                // KaTeX's HTML extension. The one idiom we can translate is a
                // half-turn rotation, used to draw ⟜ and ⅋.
                let style = Self::text_of(&self.raw_arg()?)?;
                let body = self.arg()?;
                if style.replace(' ', "").contains("rotate(180deg)") {
                    match body.as_str() {
                        "⊸" => Item::atom("⟜"),
                        "\\&" => Item::atom("⅋"),
                        _ => return unsupported("\\htmlStyle"),
                    }
                } else {
                    return unsupported("\\htmlStyle");
                }
            }
            "begin" => return self.environment().map(Some),
            "end" => return unsupported("\\end without \\begin"),
            _ if self.vars.contains(name) => {
                let v = Self::text_of(&self.raw_arg()?)?;
                let ident = v.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                if !ident {
                    return unsupported(format!("\\{name}{{{v}}}: not a typst identifier"));
                }
                Item::atom(format!("#{v}"))
            }
            _ => return unsupported(format!("unknown command \\{name}")),
        };
        Ok(Some(it))
    }

    /// `\mathrm{...}`: runs of letters become quoted text.
    fn roman(&mut self, toks: Vec<T>) -> Result<String, Unsupported> {
        let plain = toks.iter().all(|t| matches!(t, T::Char(c) if c.is_alphanumeric()) || *t == T::Ws);
        if plain {
            let s: String = toks
                .iter()
                .map(|t| match t {
                    T::Char(c) => *c,
                    _ => ' ',
                })
                .collect();
            let s = s.trim().to_string();
            if s.chars().count() == 1 {
                return Ok(format!("upright({s})"));
            }
            return Ok(quote_text(&s));
        }
        let saved = std::mem::replace(&mut self.quote, true);
        let inner = self.sub_translate(toks);
        self.quote = saved;
        Ok(format!("upright({})", inner?))
    }

    fn environment(&mut self) -> Result<Item, Unsupported> {
        let name = Self::text_of(&self.raw_arg()?)?;
        let name = name.trim().to_string();
        let kind = match name.as_str() {
            "aligned" | "align" | "align*" | "alignat" | "alignat*" | "gathered" | "gather" | "gather*" | "split"
            | "equation" | "equation*" | "multline" | "multline*" | "eqnarray" | "eqnarray*" | "flalign"
            | "flalign*" => "align",
            "matrix" | "smallmatrix" => "mat-none",
            "pmatrix" => "mat",
            "bmatrix" => "mat-[",
            "Bmatrix" => "mat-{",
            "vmatrix" => "mat-|",
            "Vmatrix" => "mat-||",
            "array" => {
                // Column specification.
                self.raw_arg()?;
                "mat-none"
            }
            "cases" => "cases",
            other => return unsupported(format!("unsupported environment `{other}`")),
        };
        if name.starts_with("alignat") {
            self.raw_arg()?;
        }
        let in_call = kind != "align";
        if in_call {
            self.arg_depth += 1;
        }
        let mut rows: Vec<Vec<String>> = vec![vec![]];
        loop {
            let items = self.seq(Stop::Cell)?;
            rows.last_mut().expect("row").push(render(&items));
            match self.peek() {
                Some(T::Amp) => self.pos += 1,
                Some(T::Cs(n)) if n == "\\" || n == "cr" => {
                    self.pos += 1;
                    // `\\[2pt]`
                    let _ = self.opt_arg();
                    rows.push(vec![]);
                }
                Some(T::Cs(n)) if n == "end" => {
                    self.pos += 1;
                    let end = Self::text_of(&self.raw_arg()?)?;
                    if end.trim() != name {
                        return unsupported(format!("\\begin{{{name}}} closed by \\end{{{}}}", end.trim()));
                    }
                    break;
                }
                None => return unsupported(format!("unterminated environment `{name}`")),
                Some(t) => return unsupported(format!("unexpected `{t}` in environment")),
            }
        }
        if in_call {
            self.arg_depth -= 1;
        }
        // Drop a trailing empty row (`a \\ b \\`).
        if rows.len() > 1 && rows.last().is_some_and(|r| r.iter().all(|c| c.is_empty())) {
            rows.pop();
        }
        let cell = |c: &String| if c.is_empty() { "\"\"".to_string() } else { c.clone() };
        let s = match kind {
            "align" => rows.iter().map(|r| r.join(" & ")).collect::<Vec<_>>().join(" \\ "),
            "cases" => {
                let rs: Vec<String> = rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(" & ")).collect();
                format!("cases({})", rs.join(", "))
            }
            _ => {
                let delim = match kind {
                    "mat-none" => Some("delim: #none"),
                    "mat-[" => Some("delim: \"[\""),
                    "mat-{" => Some("delim: \"{\""),
                    "mat-|" => Some("delim: \"|\""),
                    "mat-||" => Some("delim: \"||\""),
                    _ => None,
                };
                let rs: Vec<String> = rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(", ")).collect();
                match delim {
                    Some(d) => format!("mat({d}, {})", rs.join("; ")),
                    None => format!("mat({})", rs.join("; ")),
                }
            }
        };
        Ok(Item { base: s, multi: kind == "align", ..Item::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> String {
        tex_to_typst(s, &MacroTable::new()).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn basics() {
        assert_eq!(t("ab"), "a b");
        assert_eq!(t("x^2"), "x^2");
        assert_eq!(t("x_{ij}^{n+1}"), "x_(i j)^(n + 1)");
        assert_eq!(t("\\frac{a}{b}"), "frac(a, b)");
        assert_eq!(t("\\alpha \\to \\beta"), "alpha -> beta");
        assert_eq!(t("\\mathbb{N}"), "bb(N)");
        assert_eq!(t("\\mathrm{hom}"), "\"hom\"");
        assert_eq!(t("\\left(x, y\\right)"), "lr(( x \\, y ))");
        assert_eq!(t("a/b"), "a \\/ b");
        assert_eq!(t("f'"), "f'");
    }

    #[test]
    fn variable_commands() {
        let mut m = MacroTable::new();
        m.define_variable_command("\\param");
        let t = |s: &str| tex_to_typst(s, &m).map_err(|e| e.reason);
        assert_eq!(t("\\param{x} + 1").as_deref(), Ok("#x + 1"));
        assert_eq!(t("a_{\\param{my-arg}}").as_deref(), Ok("a_(#my-arg)"));
        assert_eq!(t("\\param{x}^2").as_deref(), Ok("#(x)^2"));
        assert!(t("\\param{1x}").is_err());
        assert!(tex_to_typst("\\param{x}", &MacroTable::new()).is_err());
    }

    #[test]
    fn unsupported_cases() {
        assert!(tex_to_typst("\\begin{tikzcd} A \\end{tikzcd}", &MacroTable::new()).is_err());
        assert!(tex_to_typst("\\foo", &MacroTable::new()).is_err());
        assert!(tex_to_typst("\\htmlStyle{x}{y}", &MacroTable::new()).is_err());
    }

    #[test]
    fn macro_table() {
        let mut m = MacroTable::new();
        m.define("\\R", 0, "\\mathbb{R}");
        m.define("abs", 1, "\\left|#1\\right|");
        assert_eq!(tex_to_typst("\\R \\abs{x}", &m).unwrap(), "bb(R) lr(| x |)");
    }
}
