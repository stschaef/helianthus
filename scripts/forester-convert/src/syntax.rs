//! A parser for Forester's markup (`.tree` files).
//!
//! This is a port of the lexer and grammar of Forester 5 (`lib/parser` in
//! ocaml-forester) sufficient for every construct the converter handles. It
//! is lenient where Forester is strict: top-level text is accepted (Forester
//! rejects it), and constructs we do not support (`\object`, `\patch`,
//! `\call`) are parsed into [`Node::Unsupported`] instead of failing.

use std::fmt;

/// A path such as `\transclude/expanded` split at `/`.
pub type Path = Vec<String>;

/// Delimiters of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delim {
    Braces,
    Squares,
    Parens,
}

impl Delim {
    pub fn open(self) -> &'static str {
        match self {
            Delim::Braces => "{",
            Delim::Squares => "[",
            Delim::Parens => "(",
        }
    }
    pub fn close(self) -> &'static str {
        match self {
            Delim::Braces => "}",
            Delim::Squares => "]",
            Delim::Parens => ")",
        }
    }
}

/// A term of a Datalog proposition.
#[derive(Clone, Debug, PartialEq)]
pub enum DxTerm {
    Var(String),
    /// `'{...}`: a content constant.
    Content(Vec<Node>),
    /// `@{...}`: a URI constant.
    Uri(Vec<Node>),
}

/// A Datalog proposition `rel t1 t2 ...`.
#[derive(Clone, Debug, PartialEq)]
pub struct DxProp {
    /// The relation: an identifier (usually `\rel/...`) or a `'{...}` literal.
    pub rel: Vec<Node>,
    pub args: Vec<DxTerm>,
}

/// A Datalog sequent: a rule or a query.
#[derive(Clone, Debug, PartialEq)]
pub enum DxSequent {
    /// `?X -: {p} {q} # {n}`.
    Query { var: String, pos: Vec<DxProp>, neg: Vec<DxProp> },
    /// `concl -: {p} {q}`.
    Rule { concl: DxProp, prems: Vec<DxProp> },
}

/// A node of Forester's concrete syntax (Forester's `Code.node`).
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// Text, including whitespace.
    Text(String),
    /// `\foo/bar`.
    Ident(Path, u32),
    /// `#foo` (method-call syntax; rendered as text).
    HashIdent(String),
    Verbatim(String),
    Group(Delim, Vec<Node>),
    /// `#{...}` (inline) or `##{...}` (display). The `u32` is the 1-based line.
    Math {
        display: bool,
        body: Vec<Node>,
        line: u32,
    },
    Subtree(Option<String>, Vec<Node>),
    /// `\def` (exported) or `\let` (local).
    Def {
        exported: bool,
        path: Path,
        params: Vec<String>,
        body: Vec<Node>,
    },
    Fun(Vec<String>, Vec<Node>),
    Scope(Vec<Node>),
    Put(Path, Vec<Node>),
    Default(Path, Vec<Node>),
    Get(Path),
    Alloc(Path),
    Import {
        target: String,
        public: bool,
    },
    Namespace(Path, Vec<Node>),
    Open(Path),
    /// `\<prefix:name>`.
    Xml(Option<String>, String),
    /// `\xmlns:prefix{uri}`.
    Xmlns(String, String),
    Datalog(DxSequent),
    /// `\each[var]{{a}{b}}{body}` (Steven Schaefer's Forester fork).
    Each(String, Vec<Node>, Vec<Node>),
    /// A construct we parse but do not convert (`\object`, `\patch`, `\call`).
    Unsupported(String, u32),
}

/// A parse error with a 1-based line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: u32,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Text(String),
    Ws(String),
    Ident(Path),
    Kw(&'static str),
    Xml(Option<String>, String),
    Xmlns(String),
    Verbatim(String),
    HashIdent(String),
    Hash,
    HashLBrace,
    HashHashLBrace,
    LBrace,
    RBrace,
    LSquare,
    RSquare,
    LParen,
    RParen,
    Tick,
    At,
    Entailed,
    DxVar(String),
}

const KEYWORDS: &[&str] = &[
    "scope",
    "put",
    "get",
    "import",
    "export",
    "namespace",
    "open",
    "def",
    "alloc",
    "let",
    "fun",
    "subtree",
    "object",
    "patch",
    "call",
    "each",
    "datalog",
];

fn is_simple(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-'
}

fn is_text(c: char) -> bool {
    !matches!(c, ' ' | '%' | '#' | '\\' | '{' | '}' | '[' | ']' | '(' | ')' | '\r' | '\n')
}

fn is_xml_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn is_xml_cont(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

struct Lexer<'a> {
    src: &'a [char],
    pos: usize,
    line: u32,
    out: Vec<(Tok, u32)>,
}

/// Tokenize a whole source file.
fn lex(src: &str) -> Result<Vec<(Tok, u32)>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut lx = Lexer { src: &chars, pos: 0, line: 1, out: Vec::new() };
    lx.run()?;
    Ok(lx.out)
}

impl Lexer<'_> {
    fn peek(&self, k: usize) -> Option<char> {
        self.src.get(self.pos + k).copied()
    }
    fn starts_with(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(k, c)| self.src.get(self.pos + k) == Some(&c))
    }
    fn err(&self, msg: impl Into<String>) -> ParseError {
        ParseError { line: self.line, message: msg.into() }
    }
    fn push(&mut self, t: Tok) {
        self.out.push((t, self.line));
    }
    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let start = self.pos;
        while let Some(c) = self.peek(0) {
            if !f(c) {
                break;
            }
            self.pos += 1;
        }
        self.src[start..self.pos].iter().collect()
    }
    fn count_newlines(&mut self, s: &str) {
        self.line += s.matches('\n').count() as u32;
    }

    fn run(&mut self) -> Result<(), ParseError> {
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => {
                    self.pos += 1;
                    self.ident()?;
                }
                '%' => {
                    // Comment: up to and including a newline and following blanks.
                    while let Some(c) = self.peek(0) {
                        if c == '\n' || c == '\r' {
                            break;
                        }
                        self.pos += 1;
                    }
                    if self.peek(0).is_some() {
                        if self.starts_with("\r\n") {
                            self.pos += 2;
                        } else {
                            self.pos += 1;
                        }
                        self.line += 1;
                        self.take_while(|c| c == ' ' || c == '\t');
                    }
                }
                '#' => {
                    if self.starts_with("##{") {
                        self.pos += 3;
                        self.push(Tok::HashHashLBrace);
                    } else if self.starts_with("#{") {
                        self.pos += 2;
                        self.push(Tok::HashLBrace);
                    } else {
                        self.pos += 1;
                        let name = self.take_while(is_simple);
                        if name.is_empty() {
                            self.push(Tok::Hash);
                        } else {
                            self.push(Tok::HashIdent(name));
                        }
                    }
                }
                '{' => {
                    self.pos += 1;
                    self.push(Tok::LBrace)
                }
                '}' => {
                    self.pos += 1;
                    self.push(Tok::RBrace)
                }
                '[' => {
                    self.pos += 1;
                    self.push(Tok::LSquare)
                }
                ']' => {
                    self.pos += 1;
                    self.push(Tok::RSquare)
                }
                '(' => {
                    self.pos += 1;
                    self.push(Tok::LParen)
                }
                ')' => {
                    self.pos += 1;
                    self.push(Tok::RParen)
                }
                ' ' | '\t' => {
                    let s = self.take_while(|c| c == ' ' || c == '\t');
                    self.push(Tok::Ws(s));
                }
                '\r' | '\n' => {
                    let s = if self.starts_with("\r\n") {
                        self.pos += 2;
                        "\r\n".to_string()
                    } else {
                        self.pos += 1;
                        c.to_string()
                    };
                    self.push(Tok::Ws(s));
                    self.line += 1;
                }
                _ => {
                    // Longest match between the text rule and the special
                    // one-token rules; ties go to the special rules.
                    let mut n = 0;
                    while self.peek(n).is_some_and(is_text) {
                        n += 1;
                    }
                    let special: Option<(usize, Tok)> = match c {
                        '\'' => Some((1, Tok::Tick)),
                        '@' => Some((1, Tok::At)),
                        '-' if self.peek(1) == Some(':') => Some((2, Tok::Entailed)),
                        '?' => {
                            let mut k = 1;
                            while self.peek(k).is_some_and(is_simple) {
                                k += 1;
                            }
                            let name: String = self.src[self.pos + 1..self.pos + k].iter().collect();
                            Some((k, Tok::DxVar(name)))
                        }
                        _ => None,
                    };
                    match special {
                        Some((k, tok)) if k >= n => {
                            self.pos += k;
                            self.push(tok);
                        }
                        _ => {
                            let s: String = self.src[self.pos..self.pos + n].iter().collect();
                            self.pos += n;
                            self.push(Tok::Text(s));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// After a backslash.
    fn ident(&mut self) -> Result<(), ParseError> {
        // \verb<herald>|...<herald>
        if self.starts_with("verb") {
            let mut k = 4;
            while self.peek(k).is_some_and(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | '|')) {
                k += 1;
            }
            let simple_len = {
                let mut j = 0;
                while self.peek(j).is_some_and(is_simple) {
                    j += 1;
                }
                j
            };
            if k > 4 && self.peek(k) == Some('|') && k + 1 > simple_len {
                let herald: String = self.src[self.pos + 4..self.pos + k].iter().collect();
                self.pos += k + 1;
                return self.verbatim(&herald);
            }
        }
        if self.starts_with("startverb") && !self.peek(9).is_some_and(|c| is_simple(c) || c == '/') {
            self.pos += 9;
            return self.verbatim("\\stopverb");
        }
        if self.peek(0) == Some('<') {
            // \<prefix:name> or \<name>
            let save = self.pos;
            self.pos += 1;
            if self.peek(0).is_some_and(is_xml_start) {
                let a = self.take_while(is_xml_cont);
                if self.peek(0) == Some(':') && self.peek(1).is_some_and(is_xml_start) {
                    self.pos += 1;
                    let b = self.take_while(is_xml_cont);
                    if self.peek(0) == Some('>') {
                        self.pos += 1;
                        self.push(Tok::Xml(Some(a), b));
                        return Ok(());
                    }
                } else if self.peek(0) == Some('>') {
                    self.pos += 1;
                    self.push(Tok::Xml(None, a));
                    return Ok(());
                }
            }
            self.pos = save;
        }
        if self.starts_with("xmlns:") && self.peek(6).is_some_and(is_xml_start) {
            self.pos += 6;
            let p = self.take_while(is_xml_cont);
            self.push(Tok::Xmlns(p));
            return Ok(());
        }
        if self.peek(0) == Some('%') {
            self.pos += 1;
            self.push(Tok::Text("%".into()));
            return Ok(());
        }
        let first = self.take_while(is_simple);
        if first.is_empty() {
            match self.peek(0) {
                Some(c @ ('\\' | ',' | '"' | '`' | '_' | ';' | '#' | '{' | '}' | '[' | ']' | ' ' | '|')) => {
                    self.pos += 1;
                    self.push(Tok::Ident(vec![c.to_string()]));
                    return Ok(());
                }
                Some(c) => return Err(self.err(format!("unexpected character after backslash: {c:?}"))),
                None => return Err(self.err("unexpected end of input after backslash")),
            }
        }
        if self.peek(0) == Some('/') {
            let mut path = vec![first];
            while self.peek(0) == Some('/') {
                self.pos += 1;
                path.push(self.take_while(is_simple));
            }
            self.push(Tok::Ident(path));
            return Ok(());
        }
        if first == "put" && self.peek(0) == Some('?') {
            self.pos += 1;
            self.push(Tok::Kw("put?"));
            return Ok(());
        }
        if let Some(kw) = KEYWORDS.iter().find(|k| **k == first) {
            self.push(Tok::Kw(kw));
        } else {
            self.push(Tok::Ident(vec![first]));
        }
        Ok(())
    }

    fn verbatim(&mut self, herald: &str) -> Result<(), ParseError> {
        let start_line = self.line;
        let start = self.pos;
        let hl: Vec<char> = herald.chars().collect();
        loop {
            if self.pos + hl.len() > self.src.len() {
                return Err(ParseError {
                    line: start_line,
                    message: format!("unterminated verbatim (expected {herald})"),
                });
            }
            if self.src[self.pos..self.pos + hl.len()] == hl[..] {
                break;
            }
            self.pos += 1;
        }
        let raw: String = self.src[start..self.pos].iter().collect();
        self.pos += hl.len();
        self.count_newlines(&raw);
        // Forester: trim newlines at both ends, then trailing whitespace.
        let t = raw.trim_matches(|c| c == '\n' || c == '\r');
        let t = t.trim_end();
        self.out.push((Tok::Verbatim(t.to_string()), start_line));
        Ok(())
    }
}

/// Parse a Forester source file into nodes.
pub fn parse(src: &str) -> Result<Vec<Node>, ParseError> {
    let toks = lex(src)?;
    let mut p = Parser { toks, pos: 0 };
    let nodes = p.seq(true)?;
    if p.pos < p.toks.len() {
        return Err(p.err("unbalanced closing delimiter"));
    }
    Ok(nodes)
}

struct Parser {
    toks: Vec<(Tok, u32)>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.0)
    }
    fn line(&self) -> u32 {
        self.toks.get(self.pos).or(self.toks.last()).map(|t| t.1).unwrap_or(1)
    }
    fn err(&self, msg: impl Into<String>) -> ParseError {
        ParseError { line: self.line(), message: msg.into() }
    }
    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|t| t.0.clone());
        self.pos += 1;
        t
    }
    fn expect(&mut self, t: Tok, what: &str) -> Result<(), ParseError> {
        if self.peek() == Some(&t) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(format!("expected {what}")))
        }
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(Tok::Ws(_))) {
            self.pos += 1;
        }
    }

    /// A sequence of nodes up to a closing delimiter or the end. `top` drops
    /// whitespace-only text between nodes as Forester's `ws_list` does.
    fn seq(&mut self, top: bool) -> Result<Vec<Node>, ParseError> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None | Some(Tok::RBrace | Tok::RSquare | Tok::RParen) => break,
                Some(Tok::Ws(_)) if top => {
                    // Keep paragraph breaks at top level (lenient mode): a
                    // blank line separates top-level text runs.
                    let mut s = String::new();
                    while let Some(Tok::Ws(w)) = self.peek() {
                        s.push_str(w);
                        self.pos += 1;
                    }
                    if matches!(out.last(), Some(Node::Text(_))) {
                        push_text(&mut out, &s);
                    } else {
                        out.push(Node::Text(s));
                    }
                }
                _ => {
                    if let Some(n) = self.node()? {
                        match n {
                            Node::Text(s) => push_text(&mut out, &s),
                            n => out.push(n),
                        }
                    }
                }
            }
        }
        if top {
            // Drop whitespace-only text nodes that sit between non-text nodes.
            let n = out.len();
            let mut res = Vec::with_capacity(n);
            for (i, node) in out.into_iter().enumerate() {
                if let Node::Text(s) = &node
                    && s.trim().is_empty()
                {
                    let _ = i;
                    // keep blank-line separators only if they contain a blank line
                    if !s.contains("\n\n") && !s.contains("\n\r\n") {
                        continue;
                    }
                }
                res.push(node);
            }
            return Ok(res);
        }
        Ok(out)
    }

    fn braces(&mut self) -> Result<Vec<Node>, ParseError> {
        self.expect(Tok::LBrace, "`{`")?;
        let body = self.seq(false)?;
        self.expect(Tok::RBrace, "`}`")?;
        Ok(body)
    }

    /// `arg := braces | VERBATIM`.
    fn arg(&mut self) -> Result<Vec<Node>, ParseError> {
        if let Some(Tok::Verbatim(v)) = self.peek() {
            let v = v.clone();
            self.pos += 1;
            return Ok(vec![Node::Verbatim(v)]);
        }
        self.braces()
    }

    /// `txt_arg := { wstext }`.
    fn txt_arg(&mut self) -> Result<String, ParseError> {
        let body = self.braces()?;
        let mut s = String::new();
        flatten_text(&body, &mut s);
        Ok(s.trim().to_string())
    }

    fn ident_path(&mut self) -> Result<Path, ParseError> {
        match self.bump() {
            Some(Tok::Ident(p)) => Ok(p),
            Some(Tok::Kw(k)) => Ok(vec![k.to_string()]),
            _ => {
                self.pos -= 1;
                Err(self.err("expected an identifier"))
            }
        }
    }

    fn binder(&mut self) -> Result<Vec<String>, ParseError> {
        let mut params = Vec::new();
        while self.peek() == Some(&Tok::LSquare) {
            self.pos += 1;
            let name = match self.bump() {
                Some(Tok::Text(t)) => t,
                _ => return Err(self.err("expected a parameter name")),
            };
            self.expect(Tok::RSquare, "`]`")?;
            params.push(name.trim_start_matches('~').to_string());
        }
        Ok(params)
    }

    fn node(&mut self) -> Result<Option<Node>, ParseError> {
        let line = self.line();
        let Some(t) = self.bump() else { return Ok(None) };
        Ok(Some(match t {
            Tok::Text(s) | Tok::Ws(s) => Node::Text(s),
            Tok::Ident(p) => Node::Ident(p, line),
            Tok::HashIdent(s) => Node::HashIdent(s),
            Tok::Hash => Node::Text("#".into()),
            Tok::Tick => Node::Text("'".into()),
            Tok::At => Node::Text("@".into()),
            Tok::Entailed => Node::Text("-:".into()),
            Tok::DxVar(v) => Node::Text(format!("?{v}")),
            Tok::Verbatim(v) => Node::Verbatim(v),
            Tok::HashLBrace | Tok::HashHashLBrace => {
                let display = t == Tok::HashHashLBrace;
                let body = self.seq(false)?;
                self.expect(Tok::RBrace, "`}` closing math")?;
                Node::Math { display, body, line }
            }
            Tok::LBrace => {
                let body = self.seq(false)?;
                self.expect(Tok::RBrace, "`}`")?;
                Node::Group(Delim::Braces, body)
            }
            Tok::LSquare => {
                let body = self.seq(false)?;
                self.expect(Tok::RSquare, "`]`")?;
                Node::Group(Delim::Squares, body)
            }
            Tok::LParen => {
                let body = self.seq(false)?;
                self.expect(Tok::RParen, "`)`")?;
                Node::Group(Delim::Parens, body)
            }
            Tok::RBrace | Tok::RSquare | Tok::RParen => {
                self.pos -= 1;
                return Err(self.err("unexpected closing delimiter"));
            }
            Tok::Xml(p, n) => Node::Xml(p, n),
            Tok::Xmlns(p) => {
                let uri = self.txt_arg()?;
                Node::Xmlns(p, uri)
            }
            Tok::Kw(kw) => match kw {
                "def" | "let" => {
                    let path = self.ident_path()?;
                    let params = self.binder()?;
                    let body = self.arg()?;
                    Node::Def { exported: kw == "def", path, params, body }
                }
                "fun" => {
                    let params = self.binder()?;
                    let body = self.arg()?;
                    Node::Fun(params, body)
                }
                "alloc" => Node::Alloc(self.ident_path()?),
                "import" | "export" => {
                    let target = self.txt_arg()?;
                    Node::Import { target, public: kw == "export" }
                }
                "namespace" => {
                    let p = self.ident_path()?;
                    let body = self.braces()?;
                    Node::Namespace(p, body)
                }
                "open" => Node::Open(self.ident_path()?),
                "scope" => Node::Scope(self.arg()?),
                "put" => {
                    let p = self.ident_path()?;
                    Node::Put(p, self.arg()?)
                }
                "put?" => {
                    let p = self.ident_path()?;
                    Node::Default(p, self.arg()?)
                }
                "get" => Node::Get(self.ident_path()?),
                "subtree" => {
                    let addr = if self.peek() == Some(&Tok::LSquare) {
                        self.pos += 1;
                        let body = self.seq(false)?;
                        self.expect(Tok::RSquare, "`]`")?;
                        let mut s = String::new();
                        flatten_text(&body, &mut s);
                        let s = s.trim().to_string();
                        if s.is_empty() { None } else { Some(s) }
                    } else {
                        None
                    };
                    self.expect(Tok::LBrace, "`{` after \\subtree")?;
                    let body = self.seq(true)?;
                    self.expect(Tok::RBrace, "`}` closing \\subtree")?;
                    Node::Subtree(addr, body)
                }
                "each" => {
                    let var = self.binder()?.into_iter().next().unwrap_or_default();
                    let items = self.arg()?;
                    let body = self.arg()?;
                    Node::Each(var, items, body)
                }
                "datalog" => {
                    self.expect(Tok::LBrace, "`{` after \\datalog")?;
                    self.skip_ws();
                    let seq = self.dx_sequent()?;
                    self.skip_ws();
                    self.expect(Tok::RBrace, "`}` closing \\datalog")?;
                    Node::Datalog(seq)
                }
                other => {
                    // object / patch / call: skip their arguments.
                    while matches!(self.peek(), Some(Tok::LBrace | Tok::LSquare)) {
                        let _ = self.node()?;
                    }
                    Node::Unsupported(other.to_string(), line)
                }
            },
        }))
    }

    fn dx_term(&mut self) -> Result<Option<DxTerm>, ParseError> {
        match self.peek() {
            Some(Tok::DxVar(v)) => {
                let v = v.clone();
                self.pos += 1;
                Ok(Some(DxTerm::Var(v)))
            }
            Some(Tok::Tick) => {
                self.pos += 1;
                Ok(Some(DxTerm::Content(self.arg()?)))
            }
            Some(Tok::At) => {
                self.pos += 1;
                Ok(Some(DxTerm::Uri(self.arg()?)))
            }
            _ => Ok(None),
        }
    }

    fn dx_prop(&mut self) -> Result<DxProp, ParseError> {
        let line = self.line();
        let rel = match self.bump() {
            Some(Tok::Ident(p)) => vec![Node::Ident(p, line)],
            Some(Tok::Tick) => self.arg()?,
            _ => {
                self.pos -= 1;
                return Err(self.err("expected a Datalog relation"));
            }
        };
        let mut args = Vec::new();
        loop {
            self.skip_ws();
            match self.dx_term()? {
                Some(t) => args.push(t),
                None => break,
            }
        }
        Ok(DxProp { rel, args })
    }

    fn dx_braced_props(&mut self) -> Result<Vec<DxProp>, ParseError> {
        let mut props = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() != Some(&Tok::LBrace) {
                break;
            }
            self.pos += 1;
            self.skip_ws();
            props.push(self.dx_prop()?);
            self.skip_ws();
            self.expect(Tok::RBrace, "`}` closing a Datalog proposition")?;
        }
        Ok(props)
    }

    fn dx_sequent(&mut self) -> Result<DxSequent, ParseError> {
        if let Some(Tok::DxVar(v)) = self.peek() {
            let var = v.clone();
            self.pos += 1;
            self.skip_ws();
            self.expect(Tok::Entailed, "`-:`")?;
            let pos = self.dx_braced_props()?;
            self.skip_ws();
            let neg = if self.peek() == Some(&Tok::Hash) {
                self.pos += 1;
                self.dx_braced_props()?
            } else {
                vec![]
            };
            return Ok(DxSequent::Query { var, pos, neg });
        }
        let concl = self.dx_prop()?;
        self.skip_ws();
        self.expect(Tok::Entailed, "`-:`")?;
        let prems = self.dx_braced_props()?;
        Ok(DxSequent::Rule { concl, prems })
    }
}

fn push_text(out: &mut Vec<Node>, s: &str) {
    if let Some(Node::Text(t)) = out.last_mut() {
        t.push_str(s);
    } else {
        out.push(Node::Text(s.to_string()));
    }
}

/// Concatenate the text of nodes (for `txt_arg`-like positions).
pub fn flatten_text(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(s) | Node::Verbatim(s) => out.push_str(s),
            Node::Group(d, b) => {
                out.push_str(d.open());
                flatten_text(b, out);
                out.push_str(d.close());
            }
            Node::Ident(p, _) => {
                out.push('\\');
                out.push_str(&p.join("/"));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_and_paragraph() {
        let n = parse("\\title{Hello}\n\\p{A #{x^2} b}").unwrap();
        assert_eq!(n.len(), 4);
        assert!(matches!(&n[0], Node::Ident(p, 1) if p == &vec!["title".to_string()]));
    }

    #[test]
    fn verbatim_forms() {
        let n = parse("\\p{\\verb!|a{b!}").unwrap();
        let Node::Group(_, b) = &n[1] else { panic!() };
        assert_eq!(b[0], Node::Verbatim("a{b".into()));
        let n = parse("\\pre{\\startverb\n x \\y\n\\stopverb}").unwrap();
        let Node::Group(_, b) = &n[1] else { panic!() };
        assert_eq!(b[0], Node::Verbatim(" x \\y".into()));
        let n = parse("\\meta{bibtex}\\verb<<<|\n@book{}\n<<<").unwrap();
        assert_eq!(n[2], Node::Verbatim("@book{}".into()));
    }

    #[test]
    fn def_with_params() {
        let n = parse("\\def\\lto[a][b]{#{\\a \\multimap \\b}}").unwrap();
        let Node::Def { exported, path, params, .. } = &n[0] else { panic!() };
        assert!(exported);
        assert_eq!(path, &vec!["lto".to_string()]);
        assert_eq!(params, &vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn datalog_query() {
        let n = parse("\\query\\datalog{\n ?X -:\n {\\rel/has-tag ?X '{a}}\n # {\\rel/has-tag ?X '{b}}\n}").unwrap();
        let Node::Datalog(DxSequent::Query { var, pos, neg }) = &n[1] else { panic!("{n:?}") };
        assert_eq!(var, "X");
        assert_eq!(pos.len(), 1);
        assert_eq!(neg.len(), 1);
    }

    #[test]
    fn apostrophes_are_text() {
        let n = parse("\\p{don't '{x} ?y}").unwrap();
        let Node::Group(_, b) = &n[1] else { panic!() };
        let mut s = String::new();
        flatten_text(b, &mut s);
        assert_eq!(s, "don't '{x} ?y");
    }

    #[test]
    fn comments_and_xml() {
        let n = parse("% hi\n\\<html:img>[src]{a}{}").unwrap();
        assert_eq!(n[0], Node::Xml(Some("html".into()), "img".into()));
    }

    #[test]
    fn subtree_addr() {
        let n = parse("\\subtree[foo-0001]{\\title{T}}").unwrap();
        assert!(matches!(&n[0], Node::Subtree(Some(a), _) if a == "foo-0001"));
    }
}
