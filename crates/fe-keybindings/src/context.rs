//! Checked subset of Code-OSS context-key expressions. No eval or command execution.
use crate::Error;
use std::{collections::HashMap, fmt};
const MAX_EXPR_BYTES: usize = 2048;
const MAX_EXPR_TERMS: usize = 128;
const MAX_DEPTH: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    String(String),
    Int(i64),
    Strings(Vec<String>),
}
impl Value {
    fn truthy(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::String(s) => !s.is_empty(),
            Self::Int(n) => *n != 0,
            Self::Strings(_) => true,
        }
    }
    fn eq_string(&self, test: &str) -> bool {
        match self {
            Self::String(s) => s == test,
            Self::Int(n) => test.parse::<i64>() == Ok(*n),
            Self::Bool(b) => test.parse::<i64>() == Ok(i64::from(*b)),
            Self::Strings(_) => false,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Context {
    values: HashMap<String, Value>,
}
impl Context {
    pub fn set(&mut self, key: impl Into<String>, value: Value) {
        self.values.insert(key.into(), value);
    }
    pub fn set_bool(&mut self, key: impl Into<String>, value: bool) {
        self.set(key, Value::Bool(value));
    }
    pub fn set_string(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.set(key, Value::String(value.into()));
    }
    pub fn set_int(&mut self, key: impl Into<String>, value: i64) {
        self.set(key, Value::Int(value));
    }
    pub fn set_strings(&mut self, key: impl Into<String>, value: Vec<String>) {
        self.set(key, Value::Strings(value));
    }
    pub fn unset(&mut self, key: &str) {
        self.values.remove(key);
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Atom {
    Has(String),
    Eq(String, String),
    In(String, String),
}
impl Atom {
    fn evaluate(&self, ctx: &Context) -> bool {
        match self {
            Self::Has(k) => ctx.get(k).is_some_and(Value::truthy),
            Self::Eq(k, v) => ctx.get(k).is_some_and(|x| x.eq_string(v)),
            Self::In(k, list) => {
                matches!((ctx.get(k),ctx.get(list)),(Some(Value::String(s)),Some(Value::Strings(values))) if values.contains(s))
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Expr {
    Bool(bool),
    Atom(Atom, bool), // negated flag
    All(Vec<Expr>),
    Any(Vec<Expr>),
}
impl Expr {
    fn eval(&self, ctx: &Context) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Atom(atom, neg) => atom.evaluate(ctx) != *neg,
            Self::All(items) => items.iter().all(|i| i.eval(ctx)),
            Self::Any(items) => items.iter().any(|i| i.eval(ctx)),
        }
    }
    fn negated(self) -> Self {
        match self {
            Self::Bool(b) => Self::Bool(!b),
            Self::Atom(a, n) => Self::Atom(a, !n),
            Self::All(items) => Self::joined(false, items.into_iter().map(Self::negated).collect()),
            Self::Any(items) => Self::joined(true, items.into_iter().map(Self::negated).collect()),
        }
    }
    fn joined(all: bool, items: Vec<Expr>) -> Self {
        let mut flat = Vec::new();
        for item in items {
            match item {
                Expr::Bool(b) if b != all => return Expr::Bool(b),
                Expr::Bool(_) => {}
                Expr::All(v) if all => flat.extend(v),
                Expr::Any(v) if !all => flat.extend(v),
                other => flat.push(other),
            }
        }
        flat.sort();
        flat.dedup();
        // The adjacent equal atoms with opposed signs are complement pairs.
        if flat.windows(2).any(
            |pair| matches!((&pair[0],&pair[1]),(Expr::Atom(a,x),Expr::Atom(b,y)) if a==b && x!=y),
        ) {
            return Expr::Bool(!all);
        }
        match flat.len() {
            0 => Self::Bool(all),
            1 => flat.pop().expect("non-empty"),
            _ if all => Self::All(flat),
            _ => Self::Any(flat),
        }
    }
    // Sound, bounded structural implication. Unlike a Boolean SAT search this
    // deliberately returns false when inclusion is not established cheaply.
    fn implies(&self, other: &Self, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        if self == other || *self == Self::Bool(false) || *other == Self::Bool(true) {
            return true;
        }
        if let Self::Any(parts) = self {
            return parts.iter().all(|x| x.implies(other, budget));
        }
        if let Self::All(parts) = other {
            return parts.iter().all(|x| self.implies(x, budget));
        }
        if let Self::All(parts) = self {
            if parts.iter().any(|x| x.implies(other, budget)) {
                return true;
            }
        }
        if let Self::Any(parts) = other {
            return parts.iter().any(|x| self.implies(x, budget));
        }
        false
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct When(Expr);
impl Default for When {
    fn default() -> Self {
        Self(Expr::Bool(true))
    }
}
impl When {
    pub fn parse(source: &str) -> Result<Self, Error> {
        if source.len() > MAX_EXPR_BYTES {
            return Err(Error::new("context expression too long"));
        }
        if source.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut parser = Parser {
            tokens: lex(source)?,
            cursor: 0,
            terms: 0,
        };
        let expr = parser.any(0)?;
        if parser.peek().is_some() {
            return Err(Error::new("unexpected context expression token"));
        }
        Ok(Self(expr))
    }
    /// Compose an untrusted, limited boolean condition with an independent
    /// caller-owned guard. Validate all tokens (including dead branches) before
    /// normalization; an unknown, negated context must not become a match.
    pub(crate) fn guarded_booleans(source: &str, allowed: &[&str], guard: &When) -> Result<Self, Error> {
        if source.len() > MAX_EXPR_BYTES {
            return Err(Error::new("context expression too long"));
        }
        let tokens = lex(source)?;
        for (index, token) in tokens.iter().enumerate() {
            match token {
                Lex::Word(s) if ["true", "false"].contains(&s.as_str())
                    || allowed.contains(&s.as_str()) => {}
                Lex::Eq | Lex::Ne if matches!(tokens.get(index+1), Some(Lex::Word(v)) if v == "true" || v == "false") => {}
                Lex::And | Lex::Or | Lex::Not | Lex::LParen | Lex::RParen => {}
                _ => return Err(Error::new("unsupported contributed context key or operand")),
            }
        }
        let condition = Self::parse(source)?;
        Ok(Self(Expr::joined(true, vec![guard.0.clone(), condition.0])))
    }
    pub fn evaluate(&self, context: &Context) -> bool {
        self.0.eval(context)
    }
    pub fn is_never(&self) -> bool {
        self.0 == Expr::Bool(false)
    }
    pub fn implies(&self, other: &Self) -> bool {
        self.0.implies(&other.0, &mut 2048)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Lex {
    Word(String),
    Quoted(String),
    Eq,
    Ne,
    And,
    Or,
    Not,
    LParen,
    RParen,
}
fn lex(source: &str) -> Result<Vec<Lex>, Error> {
    let mut i = 0;
    let mut out = vec![];
    while i < source.len() {
        let ch = source[i..].chars().next().expect("character boundary");
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        let rest = &source[i..];
        let (token, n) = if rest.starts_with("&&") {
            (Lex::And, 2)
        } else if rest.starts_with("||") {
            (Lex::Or, 2)
        } else if rest.starts_with("===") {
            (Lex::Eq, 3)
        } else if rest.starts_with("!==") {
            (Lex::Ne, 3)
        } else if rest.starts_with("==") {
            (Lex::Eq, 2)
        } else if rest.starts_with("!=") {
            (Lex::Ne, 2)
        } else if ch == '!' || ch == '(' || ch == ')' {
            (
                match ch {
                    '!' => Lex::Not,
                    '(' => Lex::LParen,
                    _ => Lex::RParen,
                },
                1,
            )
        } else if ch == '\'' || ch == '"' {
            let mut end = None;
            let mut value = String::new();
            let mut chars = rest[ch.len_utf8()..].char_indices();
            while let Some((idx, c)) = chars.next() {
                if c == ch {
                    end = Some(ch.len_utf8() + idx + c.len_utf8());
                    break;
                }
                if c == '\\' {
                    match chars.next() {
                        Some((_, escaped)) if escaped == ch || escaped == '\\' => {
                            value.push(escaped)
                        }
                        _ => return Err(Error::new("unsupported quoted escape")),
                    }
                } else {
                    value.push(c);
                }
            }
            (
                Lex::Quoted(value),
                end.ok_or_else(|| Error::new("unterminated quoted value"))?,
            )
        } else if ch == '='
            || ch == '&'
            || ch == '|'
            || ch == '<'
            || ch == '>'
            || ch == '/'
            || ch == '~'
        {
            return Err(Error::new("unsupported context operator"));
        } else {
            let n = rest
                .char_indices()
                .take_while(|(_, c)| {
                    !c.is_whitespace()
                        && !['!', '(', ')', '=', '&', '|', '<', '>', '\'', '"', '/', '~']
                            .contains(c)
                })
                .map(|(_, c)| c.len_utf8())
                .sum::<usize>();
            if n == 0 {
                return Err(Error::new("invalid context token"));
            }
            (Lex::Word(rest[..n].to_owned()), n)
        };
        out.push(token);
        i += n;
        if out.len() > MAX_EXPR_TERMS * 4 {
            return Err(Error::new("too many context expression tokens"));
        }
    }
    Ok(out)
}
struct Parser {
    tokens: Vec<Lex>,
    cursor: usize,
    terms: usize,
}
impl Parser {
    fn peek(&self) -> Option<&Lex> {
        self.tokens.get(self.cursor)
    }
    fn take(&mut self) -> Option<Lex> {
        let token = self.tokens.get(self.cursor)?.clone();
        self.cursor += 1;
        Some(token)
    }
    fn eat(&mut self, token: &Lex) -> bool {
        if self.peek() == Some(token) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }
    fn any(&mut self, depth: usize) -> Result<Expr, Error> {
        let mut items = vec![self.all(depth)?];
        while self.eat(&Lex::Or) {
            items.push(self.all(depth)?);
        }
        Ok(Expr::joined(false, items))
    }
    fn all(&mut self, depth: usize) -> Result<Expr, Error> {
        let mut items = vec![self.unary(depth)?];
        while self.eat(&Lex::And) {
            items.push(self.unary(depth)?);
        }
        Ok(Expr::joined(true, items))
    }
    fn unary(&mut self, depth: usize) -> Result<Expr, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::new("context expression nested too deeply"));
        }
        if self.eat(&Lex::Not) {
            return Ok(self.unary(depth + 1)?.negated());
        }
        if self.eat(&Lex::LParen) {
            let expr = self.any(depth + 1)?;
            if !self.eat(&Lex::RParen) {
                return Err(Error::new("missing closing parenthesis"));
            }
            return Ok(expr);
        }
        self.terms += 1;
        if self.terms > MAX_EXPR_TERMS {
            return Err(Error::new("too many context terms"));
        }
        let Some(Lex::Word(key)) = self.take() else {
            return Err(Error::new("expected context key"));
        };
        if key == "true" || key == "false" {
            return Ok(Expr::Bool(key == "true"));
        }
        if self.peek() == Some(&Lex::Eq) || self.peek() == Some(&Lex::Ne) {
            let negated = self.take() == Some(Lex::Ne);
            match self.take() {
                Some(Lex::Word(v)) if v == "true" || v == "false" => {
                    return Ok(Expr::Atom(Atom::Has(key), negated ^ (v == "false")))
                }
                Some(Lex::Word(v) | Lex::Quoted(v)) => {
                    return Ok(Expr::Atom(Atom::Eq(key, v), negated))
                }
                _ => return Err(Error::new("expected context comparison value")),
            }
        }
        let op = match self.peek() {
            Some(Lex::Word(s)) if s == "in" || s == "not" => self.take(),
            _ => None,
        };
        if let Some(Lex::Word(op)) = op {
            let negated = op == "not";
            if negated && !self.eat(&Lex::Word("in".into())) {
                return Err(Error::new("expected 'not in'"));
            }
            let Some(Lex::Word(list) | Lex::Quoted(list)) = self.take() else {
                return Err(Error::new("expected context collection key"));
            };
            return Ok(Expr::Atom(Atom::In(key, list), negated));
        }
        Ok(Expr::Atom(Atom::Has(key), false))
    }
}
impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn print(expr: &Expr, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match expr {
                Expr::Bool(b) => write!(f, "{b}"),
                Expr::Atom(Atom::Has(k), neg) => write!(f, "{}{k}", if *neg { "!" } else { "" }),
                Expr::Atom(Atom::Eq(k, v), neg) => write!(
                    f,
                    "{k} {} '{}'",
                    if *neg { "!=" } else { "==" },
                    v.replace('\\', "\\\\").replace('\'', "\\'")
                ),
                Expr::Atom(Atom::In(k, v), neg) => write!(
                    f,
                    "{k} {} '{}'",
                    if *neg { "not in" } else { "in" },
                    v.replace('\\', "\\\\").replace('\'', "\\'")
                ),
                Expr::All(parts) | Expr::Any(parts) => {
                    let op = if matches!(expr, Expr::All(_)) {
                        " && "
                    } else {
                        " || "
                    };
                    f.write_str("(")?;
                    for (i, p) in parts.iter().enumerate() {
                        if i > 0 {
                            f.write_str(op)?;
                        }
                        print(p, f)?;
                    }
                    f.write_str(")")
                }
            }
        }
        print(&self.0, f)
    }
}
