//! Code OSS replacePattern.ts semantics for static strings, capture indexes,
//! escaped text and capture case operations, adapted to Rust Unicode scalars.

use crate::{Error,MAX_OUTPUT_BYTES,MAX_REPLACEMENT_BYTES};
use regex::Captures;

#[derive(Clone, Copy)]
enum CaseOp { UpperOne, UpperAll, LowerOne, LowerAll }

enum Piece {
    Literal(String),
    Capture { index: usize, ops: Vec<CaseOp> },
}

/// Bounded replacement template shared by Editor Find and reviewed Search.
pub struct Template { pieces: Vec<Piece> }

impl Template {
    pub fn new(source: &str, regex: bool) -> Result<Self, Error> {
        if source.len() > MAX_REPLACEMENT_BYTES { return Err(Error::ReplacementTooLarge); }
        if !regex {
            return Ok(Self { pieces: vec![Piece::Literal(source.to_owned())] });
        }
        let mut pieces = Vec::new();
        let mut literal = String::new();
        let mut ops = Vec::new();
        let mut chars = source.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('\\') => literal.push('\\'),
                    Some('n') => literal.push('\n'),
                    Some('t') => literal.push('\t'),
                    Some('u') => ops.push(CaseOp::UpperOne),
                    Some('U') => ops.push(CaseOp::UpperAll),
                    Some('l') => ops.push(CaseOp::LowerOne),
                    Some('L') => ops.push(CaseOp::LowerAll),
                    Some(other) => { literal.push('\\'); literal.push(other); }
                    None => literal.push('\\'),
                },
                '$' => {
                    let Some(next) = chars.peek().copied() else { literal.push('$'); break };
                    if next == '$' {
                        chars.next();
                        literal.push('$');
                        continue;
                    }
                    let index = if next == '&' || next == '0' {
                        chars.next();
                        0
                    } else if ('1'..='9').contains(&next) {
                        chars.next();
                        let mut n = next.to_digit(10).unwrap() as usize;
                        if let Some(digit) = chars.peek().copied().filter(|c| c.is_ascii_digit()) {
                            chars.next();
                            n = n * 10 + digit.to_digit(10).unwrap() as usize;
                        }
                        n
                    } else {
                        literal.push('$');
                        // Consume and preserve the next scalar verbatim, as
                        // upstream does when dollar is not a replacement token.
                        literal.push(chars.next().unwrap());
                        continue;
                    };
                    if !literal.is_empty() {
                        pieces.push(Piece::Literal(std::mem::take(&mut literal)));
                    }
                    pieces.push(Piece::Capture { index, ops: std::mem::take(&mut ops) });
                }
                other => literal.push(other),
            }
        }
        if !literal.is_empty() { pieces.push(Piece::Literal(literal)); }
        Ok(Self { pieces })
    }

    pub fn expand(&self, captures: &Captures<'_>) -> Result<String, Error> {
        self.expand_capped(captures,MAX_OUTPUT_BYTES)
    }
    /// Stop before allocating beyond a smaller caller-owned preview budget.
    pub fn expand_capped(&self,captures:&Captures<'_>,limit:usize)->Result<String,Error>{
        let limit=limit.min(MAX_OUTPUT_BYTES);
        let mut out = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Literal(s) => append(&mut out, s,limit)?,
                Piece::Capture { index, ops } => {
                    let (captured, suffix) = substitute(*index, captures);
                    if ops.is_empty() {
                        append(&mut out, &captured,limit)?;
                        append(&mut out, &suffix,limit)?;
                    } else {
                        let mut operation = 0;
                        for ch in captured.chars().chain(suffix.chars()) {
                            match ops.get(operation) {
                                Some(CaseOp::UpperOne) => {
                                    for upper in ch.to_uppercase() { append_char(&mut out, upper,limit)?; }
                                    operation += 1;
                                }
                                Some(CaseOp::LowerOne) => {
                                    for lower in ch.to_lowercase() { append_char(&mut out, lower,limit)?; }
                                    operation += 1;
                                }
                                Some(CaseOp::UpperAll) => {
                                    for upper in ch.to_uppercase() { append_char(&mut out, upper,limit)?; }
                                }
                                Some(CaseOp::LowerAll) => {
                                    for lower in ch.to_lowercase() { append_char(&mut out, lower,limit)?; }
                                }
                                None => append_char(&mut out, ch,limit)?,
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

fn append(out:&mut String,text:&str,limit:usize)->Result<(),Error>{
    if out.len().saturating_add(text.len())>limit{return Err(Error::OutputTooLarge);}
    out.push_str(text);Ok(())
}
fn append_char(out: &mut String, ch: char,limit:usize) -> Result<(), Error> {
    let mut buf = [0; 4];
    append(out, ch.encode_utf8(&mut buf),limit)
}

// Code OSS fallback: $10 is group 10 when present, otherwise group 1 + '0'
// when present, otherwise literal "$10". Existing unmatched groups are empty.
fn substitute<'a>(index: usize, captures: &Captures<'a>) -> (StringPart<'a>, String) {
    if index == 0 {
        return (StringPart::Borrowed(captures.get(0).unwrap().as_str()), String::new());
    }
    if index < captures.len() {
        return (StringPart::Borrowed(captures.get(index).map_or("", |m| m.as_str())), String::new());
    }
    if index >= 10 && index / 10 < captures.len() {
        let text = captures.get(index / 10).map_or("", |m| m.as_str());
        return (StringPart::Borrowed(text), (index % 10).to_string());
    }
    (StringPart::Owned(format!("${index}")), String::new())
}

enum StringPart<'a> {
    Borrowed(&'a str),
    Owned(String),
}
impl std::ops::Deref for StringPart<'_> {
    type Target = str;
    fn deref(&self) -> &str {
        match self { Self::Borrowed(s) => s, Self::Owned(s) => s.as_str() }
    }
}
