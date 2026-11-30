//! Recursive-descent parser for the dialect (see the crate README for the grammar).

use std::collections::HashMap;
use std::sync::Arc;

use helia_core::{Diagnostic, Symbol, Term};
use ordered_float::OrderedFloat;

use crate::ast::*;
use crate::error::parse_error;
use crate::lexer::{Tok, Token, lex};

/// Words that cannot be used as relation names.
pub(crate) const RESERVED: &[&str] = &[
    "not",
    "order",
    "by",
    "limit",
    "today",
    "prefix",
    "contains",
    "regex",
    "date-add",
    "days-between",
    "date-key",
    "true",
    "false",
];

pub(crate) struct Parsed {
    pub rules: Vec<Rule>,
    pub query: Option<Query>,
}

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    vars: Vec<String>,
    var_ids: HashMap<String, VarId>,
}

type R<T> = Result<T, Diagnostic>;

pub(crate) fn parse_program(src: &str) -> R<Parsed> {
    let toks = lex(src)?;
    let mut p = Parser { toks, pos: 0, vars: vec![], var_ids: HashMap::new() };
    let mut rules = Vec::new();
    let mut query: Option<Query> = None;
    loop {
        match p.peek().clone() {
            Tok::Eof => break,
            Tok::Dot => {
                p.bump();
            }
            Tok::Var(_) | Tok::QueryArrow => {
                let start = p.cur().range.start;
                let q = p.query()?;
                if query.is_some() {
                    return Err(parse_error(
                        start..q.range.end,
                        "a program may contain at most one query (`-:` with a variable head)",
                    ));
                }
                query = Some(q);
            }
            Tok::Ident(name) if !RESERVED.contains(&name.as_str()) => rules.push(p.rule()?),
            _ => {
                let t = p.cur().clone();
                return Err(parse_error(
                    t.range,
                    format!("expected a rule, a fact or a query, found {}", t.tok.describe()),
                ));
            }
        }
    }
    Ok(Parsed { rules, query })
}

impl Parser {
    fn cur(&self) -> &Token {
        &self.toks[self.pos]
    }
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek2(&self) -> &Tok {
        &self.toks[(self.pos + 1).min(self.toks.len() - 1)].tok
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn prev_end(&self) -> usize {
        if self.pos == 0 { 0 } else { self.toks[self.pos - 1].range.end }
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == kw)
    }
    fn expect(&mut self, tok: Tok, what: &str) -> R<Token> {
        if *self.peek() == tok {
            Ok(self.bump())
        } else {
            let t = self.cur().clone();
            Err(parse_error(t.range, format!("expected {what}, found {}", t.tok.describe())))
        }
    }
    fn err_here(&self, what: &str) -> Diagnostic {
        let t = self.cur();
        parse_error(t.range.clone(), format!("expected {what}, found {}", t.tok.describe()))
    }

    /// Lookahead: do the tokens from here form a query head
    /// (`?A, ?N = count ?X, .. -:`)? Used to end a body atom that is directly
    /// followed by the program's query.
    fn starts_query_head(&self) -> bool {
        let mut i = self.pos;
        let tok = |i: usize| &self.toks[i.min(self.toks.len() - 1)].tok;
        loop {
            match tok(i) {
                Tok::Var(_) => i += 1,
                _ => return false,
            }
            if *tok(i) == Tok::Eq {
                i += 1;
                let is_first_last = matches!(tok(i), Tok::Ident(s) if s == "first" || s == "last");
                if !matches!(tok(i), Tok::Ident(s) if AggKind::from_name(s).is_some()) {
                    return false;
                }
                i += 1;
                if !matches!(tok(i), Tok::Var(_)) {
                    return false;
                }
                i += 1;
                if is_first_last {
                    if !matches!(tok(i), Tok::Ident(s) if s == "by") {
                        return false;
                    }
                    i += 2;
                }
            }
            match tok(i) {
                Tok::Comma => i += 1,
                Tok::QueryArrow => return true,
                _ => return false,
            }
        }
    }

    fn reset_vars(&mut self) {
        self.vars.clear();
        self.var_ids.clear();
    }
    fn var(&mut self, name: &str) -> VarId {
        if let Some(&v) = self.var_ids.get(name) {
            return v;
        }
        let v = self.vars.len();
        self.vars.push(name.to_string());
        self.var_ids.insert(name.to_string(), v);
        v
    }

    fn query(&mut self) -> R<Query> {
        self.reset_vars();
        let start = self.cur().range.start;
        let mut columns: Vec<(String, HeadArg)> = Vec::new();
        let mut agg_result_vars = Vec::new();
        loop {
            match self.peek().clone() {
                Tok::QueryArrow => {
                    self.bump();
                    break;
                }
                Tok::Comma if !columns.is_empty() => {
                    self.bump();
                }
                Tok::Var(name) => {
                    let t = self.bump();
                    if columns.iter().any(|(c, _)| *c == name) {
                        return Err(parse_error(t.range, format!("duplicate result column `?{name}`")));
                    }
                    if *self.peek() == Tok::Eq {
                        self.bump();
                        let agg = self.agg()?;
                        let v = self.var(&name);
                        agg_result_vars.push((v, t.range.clone()));
                        columns.push((name, HeadArg::Agg(agg)));
                    } else {
                        let v = self.var(&name);
                        columns.push((name, HeadArg::Var(v)));
                    }
                }
                _ => return Err(self.err_here("a result variable or `-:`")),
            }
        }
        // Remember which variables so far were created only by aggregates.
        let body = self.body()?;
        for (v, range) in &agg_result_vars {
            if body.iter().any(|l| l.vars().contains(v)) {
                return Err(parse_error(
                    range.clone(),
                    format!("aggregate result `?{}` must not also appear in the query body", self.vars[*v]),
                ));
            }
        }
        let has_agg = !agg_result_vars.is_empty();
        let mut order = Vec::new();
        let mut limit = None;
        if self.is_kw("order") {
            self.bump();
            if !self.is_kw("by") {
                return Err(self.err_here("`by` after `order`"));
            }
            self.bump();
            loop {
                let t = self.cur().clone();
                let Tok::Var(name) = t.tok else {
                    return Err(self.err_here("a variable to order by"));
                };
                self.bump();
                let is_col = columns.iter().any(|(c, _)| *c == name);
                let Some(&v) = self.var_ids.get(&name) else {
                    return Err(parse_error(t.range, format!("`?{name}` in `order by` does not occur in the query")));
                };
                if has_agg && !is_col {
                    return Err(parse_error(
                        t.range,
                        format!("with aggregates, `order by` may only use result columns; `?{name}` is not one"),
                    ));
                }
                let dir = if self.is_kw("desc") {
                    self.bump();
                    Dir::Desc
                } else {
                    if self.is_kw("asc") {
                        self.bump();
                    }
                    Dir::Asc
                };
                order.push((v, dir));
                if *self.peek() == Tok::Comma {
                    self.bump();
                } else {
                    break;
                }
            }
        }
        if self.is_kw("limit") {
            self.bump();
            let t = self.cur().clone();
            match t.tok {
                Tok::Int(n) if n >= 0 => {
                    self.bump();
                    limit = Some(n as usize);
                }
                _ => return Err(self.err_here("a non-negative integer after `limit`")),
            }
        }
        if *self.peek() == Tok::Dot {
            self.bump();
        }
        Ok(Query { columns, body, order, limit, vars: std::mem::take(&mut self.vars), range: start..self.prev_end() })
    }

    fn agg(&mut self) -> R<Agg> {
        let t = self.cur().clone();
        let kind = match &t.tok {
            Tok::Ident(s) => AggKind::from_name(s),
            _ => None,
        };
        let Some(kind) = kind else {
            return Err(self.err_here("an aggregate (`count`, `sum`, `min`, `max`, `first`, `last`, `collect`)"));
        };
        self.bump();
        let var = self.agg_var()?;
        let key = if matches!(kind, AggKind::First | AggKind::Last) {
            if !self.is_kw("by") {
                return Err(self.err_here(&format!(
                    "`by ?Key` after `{} ?X`",
                    if kind == AggKind::First { "first" } else { "last" }
                )));
            }
            self.bump();
            Some(self.agg_var()?)
        } else {
            None
        };
        Ok(Agg { kind, var, key })
    }

    fn agg_var(&mut self) -> R<VarId> {
        match self.peek().clone() {
            Tok::Var(n) => {
                self.bump();
                Ok(self.var(&n))
            }
            _ => Err(self.err_here("a variable")),
        }
    }

    fn rule(&mut self) -> R<Rule> {
        self.reset_vars();
        let start = self.cur().range.start;
        let Tok::Ident(name) = self.bump().tok else { unreachable!("checked by caller") };
        let mut args = Vec::new();
        loop {
            let t = self.cur().clone();
            match &t.tok {
                Tok::Var(n) => {
                    self.bump();
                    let v = self.var(n);
                    args.push(HeadArg::Var(v));
                }
                Tok::Wild => return Err(parse_error(t.range, "`_` is not allowed in a rule head")),
                Tok::LParen => {
                    self.bump();
                    let agg = self.agg()?;
                    self.expect(Tok::RParen, "`)` after aggregate")?;
                    args.push(HeadArg::Agg(agg));
                }
                _ => match self.try_const()? {
                    Some(c) => args.push(HeadArg::Const(c)),
                    None => break,
                },
            }
        }
        let body = match self.peek() {
            Tok::RuleArrow | Tok::QueryArrow => {
                self.bump();
                self.body()?
            }
            _ => {
                // A fact: must be ground.
                if args.iter().any(|a| !matches!(a, HeadArg::Const(_))) {
                    return Err(parse_error(
                        start..self.prev_end(),
                        format!("fact `{name}` must be ground (or add `<- body` to make it a rule)"),
                    ));
                }
                if *self.peek() == Tok::Dot {
                    self.bump();
                }
                Vec::new()
            }
        };
        let range = start..self.prev_end();
        if *self.peek() == Tok::Dot {
            self.bump();
        }
        // Aggregate result variables must not appear in the body (they are fresh).
        Ok(Rule { head: Symbol::new(&name), args, body, vars: std::mem::take(&mut self.vars), range })
    }

    fn try_const(&mut self) -> R<Option<Term>> {
        let t = self.cur().clone();
        let term = match &t.tok {
            Tok::Str(s) => Term::str(s),
            Tok::Int(i) => Term::Int(*i),
            Tok::Float(f) => Term::Float(OrderedFloat(*f)),
            Tok::Date(d) => Term::Date(*d),
            Tok::DateTime(d) => Term::DateTime(*d),
            Tok::Ident(s) if s == "true" => Term::Bool(true),
            Tok::Ident(s) if s == "false" => Term::Bool(false),
            Tok::Minus => match self.peek2().clone() {
                Tok::Int(i) => {
                    self.bump();
                    Term::Int(-i)
                }
                Tok::Float(f) => {
                    self.bump();
                    Term::Float(OrderedFloat(-f))
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        self.bump();
        Ok(Some(term))
    }

    fn body(&mut self) -> R<Vec<Literal>> {
        let mut lits = vec![self.literal()?];
        while *self.peek() == Tok::Comma {
            self.bump();
            if matches!(self.peek(), Tok::Dot | Tok::Eof) || self.is_kw("order") || self.is_kw("limit") {
                break;
            }
            lits.push(self.literal()?);
        }
        Ok(lits)
    }

    fn literal(&mut self) -> R<Literal> {
        let start = self.cur().range.start;
        let negated = if self.is_kw("not") {
            self.bump();
            true
        } else {
            false
        };
        let kind = match self.peek().clone() {
            Tok::Ident(name) if matches!(name.as_str(), "prefix" | "contains" | "regex") => {
                self.bump();
                let a = self.unary()?;
                let b = self.unary()?;
                let pred = match name.as_str() {
                    "prefix" => StrPred::Prefix,
                    "contains" => StrPred::Contains,
                    _ => {
                        let compiled = match &b {
                            Expr::Const(t) => {
                                let pat = t.as_text().ok_or_else(|| {
                                    parse_error(start..self.prev_end(), "regex pattern must be a string")
                                })?;
                                Some(Arc::new(regex_lite::Regex::new(pat).map_err(|e| {
                                    parse_error(start..self.prev_end(), format!("invalid regex {pat:?}: {e}"))
                                })?))
                            }
                            _ => None,
                        };
                        StrPred::Regex(compiled)
                    }
                };
                LitKind::Str(pred, a, b)
            }
            Tok::Ident(name) if !RESERVED.contains(&name.as_str()) => {
                self.bump();
                let mut args = Vec::new();
                loop {
                    let t = self.cur().clone();
                    match &t.tok {
                        Tok::Var(_) if self.starts_query_head() => break,
                        Tok::Var(n) => {
                            self.bump();
                            args.push(Arg::Var(self.var(n)));
                        }
                        Tok::Wild => {
                            self.bump();
                            args.push(Arg::Wild);
                        }
                        _ => match self.try_const()? {
                            Some(c) => args.push(Arg::Const(c)),
                            None => break,
                        },
                    }
                }
                LitKind::Atom(Atom { rel: Symbol::new(&name), args })
            }
            Tok::Ident(name) if name == "not" => return Err(self.err_here("a literal after `not`")),
            Tok::Ident(name) if matches!(name.as_str(), "order" | "limit" | "by") => {
                return Err(self.err_here("a literal"));
            }
            _ => {
                let l = self.expr()?;
                let op = match self.peek() {
                    Tok::Eq => CmpOp::Eq,
                    Tok::Ne => CmpOp::Ne,
                    Tok::Lt => CmpOp::Lt,
                    Tok::Le => CmpOp::Le,
                    Tok::Gt => CmpOp::Gt,
                    Tok::Ge => CmpOp::Ge,
                    _ => return Err(self.err_here("a comparison operator (`=`, `!=`, `<`, `<=`, `>`, `>=`)")),
                };
                self.bump();
                let r = self.expr()?;
                LitKind::Cmp(op, l, r)
            }
        };
        Ok(Literal { negated, kind, range: start..self.prev_end() })
    }

    fn expr(&mut self) -> R<Expr> {
        let mut l = self.mul()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => ArithOp::Add,
                Tok::Minus => ArithOp::Sub,
                _ => break,
            };
            self.bump();
            let r = self.mul()?;
            l = Expr::Arith(op, Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn mul(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        while *self.peek() == Tok::Star {
            self.bump();
            let r = self.unary()?;
            l = Expr::Arith(ArithOp::Mul, Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn unary(&mut self) -> R<Expr> {
        match self.peek().clone() {
            Tok::Ident(f) if f == "date-key" => {
                self.bump();
                Ok(Expr::DateKey(Box::new(self.unary()?)))
            }
            Tok::Ident(f) if f == "date-add" || f == "days-between" => {
                self.bump();
                let a = self.unary()?;
                let b = self.unary()?;
                Ok(if f == "date-add" {
                    Expr::DateAdd(Box::new(a), Box::new(b))
                } else {
                    Expr::DaysBetween(Box::new(a), Box::new(b))
                })
            }
            Tok::Minus if !matches!(self.peek2(), Tok::Int(_) | Tok::Float(_)) => {
                self.bump();
                let e = self.unary()?;
                Ok(Expr::Arith(ArithOp::Sub, Box::new(Expr::Const(Term::Int(0))), Box::new(e)))
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> R<Expr> {
        let t = self.cur().clone();
        match &t.tok {
            Tok::Var(n) => {
                self.bump();
                Ok(Expr::Var(self.var(n)))
            }
            Tok::Ident(s) if s == "today" => {
                self.bump();
                Ok(Expr::Today)
            }
            Tok::LParen => {
                self.bump();
                let e = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                Ok(e)
            }
            Tok::Wild => Err(parse_error(t.range, "`_` is only allowed as an atom argument")),
            _ => match self.try_const()? {
                Some(c) => Ok(Expr::Const(c)),
                None => Err(self.err_here("an expression")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_examples_parse() {
        let p = parse_program(
            r#"
            ?X, ?Due -:
              todo ?X "pending" ?Due,
              tag ?X "project-a",
              not tag ?X "icebox",
              ?Due <= date-add today 7
            order by ?Due
            limit 20
            "#,
        )
        .unwrap();
        let q = p.query.unwrap();
        assert_eq!(q.columns.len(), 2);
        assert_eq!(q.body.len(), 4);
        assert_eq!(q.limit, Some(20));
        let p = parse_program(r#"overdue ?X ?Due <- todo ?X "pending" ?Due, ?Due < today"#).unwrap();
        assert_eq!(p.rules.len(), 1);
        assert!(p.query.is_none());
    }

    #[test]
    fn multiple_rules_without_terminators() {
        let p = parse_program("a ?X <- b ?X\n a ?X <- c ?X, d ?X\n e \"x\" 1\n f ?X -: a ?X.\n g 2.").unwrap();
        assert_eq!(p.rules.len(), 5);
        assert!(p.rules[2].body.is_empty());
        // A query directly after a rule body.
        let p = parse_program("a ?X <- b ?X\n?Y, ?N = count ?Z -: a ?Y, c ?Y ?Z").unwrap();
        assert_eq!(p.rules.len(), 1);
        let q = p.query.unwrap();
        assert_eq!(q.columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), vec!["Y".to_string(), "N".to_string()]);
    }

    #[test]
    fn errors_have_ranges() {
        let e = match parse_program("?X -: tag ?X \"a\" ,, ") {
            Err(e) => e,
            Ok(_) => panic!(),
        };
        assert_eq!(e.span.unwrap().range, 18..19);
        assert!(parse_program("?X -: a ?X ?X -: b ?X").is_err());
        assert!(parse_program("f ?X").is_err());
        assert!(parse_program("?X -: regex ?X \"(\"").is_err());
    }
}
