//! Workspace search compiles once per request and streams bounded UTF-8
//! matches without running external programs. Exact literals scan whole-file
//! byte windows, indexing only lines that can contribute results; regex and
//! other options retain their original per-line semantics.
use super::{invalid, MAX_PATTERN_BYTES};
use memchr::{memchr2, memmem::Finder};
use regex::{Regex, RegexBuilder};
use std::{io, ops::Range, sync::atomic::{AtomicBool, Ordering}};

// Checking cancellation before each bounded substring scan avoids an
// uninterruptible whole-file search. The overlapping prefix of the next
// scan preserves literals crossing the 8 KiB window boundary.
const LITERAL_SCAN_BYTES: usize = 8 * 1024;

/// Native Search view switches. Defaults match the workbench's insensitive
/// literal search; `Workspace::search_text` retains its exact-literal API.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// Cheap stale-result hint, not an identity or content-authentication token.
/// Capture a line only once even if the search returns many matches in it.
/// A rope-backed UI can check it without allocating a contiguous string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchLine {
    scalars: usize,
    fingerprint: u64,
}
impl SearchLine {
    pub(super) fn from_chars(chars: impl Iterator<Item = char>) -> Self {
        let mut scalars = 0;
        let mut fingerprint = 0xcbf29ce484222325u64;
        for scalar in chars {
            scalars += 1;
            fingerprint = (fingerprint ^ u64::from(u32::from(scalar))).wrapping_mul(0x100000001b3);
        }
        Self { scalars, fingerprint }
    }
    pub fn scalar_len(self) -> usize { self.scalars }
    pub fn matches(self, chars: impl Iterator<Item = char>) -> bool {
        self == Self::from_chars(chars)
    }
}

pub(super) enum Matcher<'a> {
    Exact { needle: &'a str, finder: Box<Finder<'a>> },
    Pattern(Regex),
}

impl<'a> Matcher<'a> {
    pub(super) fn new(query: &'a str, opts: TextSearchOptions) -> io::Result<Self> {
        if query.is_empty() || query.len() > MAX_PATTERN_BYTES || query.contains(['\r', '\n']) {
            return Err(invalid(
                "Enter a nonempty single-line search within the pattern limit.",
            ));
        }
        if opts.match_case && !opts.whole_word && !opts.regex {
            return Ok(Self::Exact { needle: query, finder: Box::new(Finder::new(query.as_bytes())) });
        }
        let mut pattern = if opts.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        if opts.whole_word {
            if opts.regex {
                // A '\\b' adjacent to a quantifier in the *source* is not a
                // reliable word test. Require nonword neighbors outside the
                // actual match, whether the expression ends in '+', '}', etc.
                pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
            } else {
                // Literal punctuation at the edge is intentional; e.g. do
                // not require a word boundary directly after the '+' in C++.
                let is_word_edge = |c: char| c == '_' || c.is_alphanumeric();
                let left = if query.starts_with(is_word_edge) { r"\b" } else { "" };
                let right = if query.ends_with(is_word_edge) { r"\b" } else { "" };
                pattern = format!("{left}(?:{pattern}){right}");
            }
        }
        let compiled = RegexBuilder::new(&pattern)
            .case_insensitive(!opts.match_case)
            .size_limit(2 * 1024 * 1024)
            .dfa_size_limit(2 * 1024 * 1024)
            .nest_limit(64)
            .build()
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Invalid or unsupported search expression: {e}"),
                )
            })?;
        Ok(Self::Pattern(compiled))
    }

    pub(super) fn exact_literal(&self)->bool{matches!(self,Self::Exact{..})}

    /// Stop iteration immediately on a result-count or cancellation bound.
    pub(super) fn visit(&self, line: &str, mut visit: impl FnMut(Range<usize>) -> bool) -> bool {
        match self {
            Self::Exact { needle, finder } => finder
                .find_iter(line.as_bytes())
                .all(|at| visit(at..at + needle.len())),
            Self::Pattern(re) => re.find_iter(line).all(|m| visit(m.range())),
        }
    }

    /// Enumerate exact original one-based lines and byte ranges within those
    /// lines. The caller owns the same hit cap, preview and source-line hash.
    /// Cancelled or callback-limited iteration returns false.
    pub(super) fn visit_file<'text>(
        &self,
        text: &'text str,
        cancel: &AtomicBool,
        mut visit: impl FnMut(usize, &'text str, Range<usize>) -> bool,
    ) -> bool {
        if let Self::Exact { needle, finder } = self {
            return visit_literal_file(needle, finder, text, cancel, visit);
        }
        // This original line iterator matters for regex anchors and empty
        // lines, including standalone CR and CRLF. Do not use the literal
        // whole-file strategy for regex, whole-word or insensitive modes.
        let lines = text.split_inclusive('\n').flat_map(|part| {
            part.strip_suffix("\r\n")
                .or_else(|| part.strip_suffix('\n'))
                .or_else(|| part.strip_suffix('\r'))
                .unwrap_or(part)
                .split('\r')
        });
        for (i,line) in lines.enumerate() {
            if cancel.load(Ordering::Relaxed)
                || !self.visit(line, |range| !cancel.load(Ordering::Relaxed) && visit(i+1,line,range))
            {
                return false;
            }
        }
        !cancel.load(Ordering::Relaxed)
    }
}

/// A forward-only lazy line cursor. For files with no literal matches no
/// line scanning occurs at all. CRLF contributes one separator; CR or LF
/// on its own contributes one, exactly like the original line iterator.
struct LiteralLines<'text> {
    bytes: &'text [u8],
    line: usize,
    start: usize,
    end: usize,
}
impl<'text> LiteralLines<'text> {
    fn new(bytes: &'text [u8]) -> Self {
        Self { bytes, line:1, start:0, end:memchr2(b'\r',b'\n',bytes).unwrap_or(bytes.len()) }
    }
    fn advance_to(&mut self, at: usize, cancel: &AtomicBool) -> bool {
        while at >= self.end && self.end < self.bytes.len() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let crlf = self.bytes[self.end]==b'\r' && self.bytes.get(self.end+1)==Some(&b'\n');
            self.start=self.end+1+usize::from(crlf);
            self.line+=1;
            self.end=self.start+memchr2(b'\r',b'\n',&self.bytes[self.start..])
                .unwrap_or(self.bytes.len()-self.start);
        }
        debug_assert!(at>=self.start && at<self.end);
        !cancel.load(Ordering::Relaxed)
    }
}

fn visit_literal_file<'text>(
    needle: &str,
    finder: &Finder<'_>,
    text: &'text str,
    cancel: &AtomicBool,
    mut visit: impl FnMut(usize, &'text str, Range<usize>) -> bool,
) -> bool {
    let bytes=text.as_bytes();
    let width=needle.len();
    // The validated exact literal is nonempty valid UTF-8 with neither CR
    // nor LF. In valid UTF-8 text it can only match at scalar boundaries
    // and wholly within a logical line, never across one of its separators.
    debug_assert!(width>0 && !needle.contains(['\r','\n']));
    let mut cursor=None;
    let mut from=0;
    while from<bytes.len() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let step=(from+LITERAL_SCAN_BYTES).min(bytes.len());
        let scan_end=(step+width-1).min(bytes.len());
        let Some(relative)=finder.find(&bytes[from..scan_end]) else {
            from=step;
            continue;
        };
        let at=from+relative;
        let end=at+width;
        let cursor=cursor.get_or_insert_with(||LiteralLines::new(bytes));
        if !cursor.advance_to(at,cancel) {
            return false;
        }
        debug_assert!(end<=cursor.end);
        let line=&text[cursor.start..cursor.end];
        let range=at-cursor.start..end-cursor.start;
        debug_assert_eq!(line.get(range.clone()),Some(needle));
        if !visit(cursor.line,line,range) {
            return false;
        }
        // The original str::match_indices scanner returned disjoint matches.
        from=end;
    }
    !cancel.load(Ordering::Relaxed)
}

#[cfg(test)]
mod literal_tests {
    use super::*;

    fn old_literal(text:&str,needle:&str)->Vec<(usize,String,Range<usize>)>{
        text.split_inclusive('\n').flat_map(|part|{
            part.strip_suffix("\r\n").or_else(||part.strip_suffix('\n'))
                .or_else(||part.strip_suffix('\r')).unwrap_or(part).split('\r')
        }).enumerate().flat_map(|(i,line)|{
            line.match_indices(needle).map(move |(at,matched)|(i+1,line.to_owned(),at..at+matched.len()))
        }).collect()
    }
    fn fast_literal(text:&str,needle:&str)->Vec<(usize,String,Range<usize>)>{
        let matcher=Matcher::new(needle,TextSearchOptions{match_case:true,..Default::default()}).unwrap();
        let mut result=Vec::new();
        assert!(matcher.visit_file(text,&AtomicBool::new(false),|number,line,range|{
            result.push((number,line.to_owned(),range));true
        }));
        result
    }

    #[test]
    fn whole_file_literal_matches_prior_line_scanner_for_mixed_endings_and_utf8(){
        let texts=["", "aaa", "\r\naaa\r\r\naaaaaa\r", "🦀针🦀针🦀针\r\né\u{301}é\u{301}\rneedle\n", "\r\r\n\nxxx\r", "C++ literal C++\r\nC+", "x\r\ny\r\nz"];
        for text in texts{
            for needle in ["aaa","a","针🦀","🦀","é\u{301}","C++","needle","xxx","x","not here"]{
                assert_eq!(fast_literal(text,needle),old_literal(text,needle),"{text:?} {needle:?}");
            }
        }
    }

    #[test]
    fn literals_touch_or_cross_every_scan_window_boundary_without_duplicates(){
        let needle="🦀针needle";
        for offset in LITERAL_SCAN_BYTES-needle.len()..=LITERAL_SCAN_BYTES+needle.len(){
            let text=format!("{}{}{}\r\n{}\r{}\n",
                "x".repeat(offset),needle,needle,"y".repeat(LITERAL_SCAN_BYTES+1),needle);
            assert_eq!(fast_literal(&text,needle),old_literal(&text,needle),"byte offset {offset}");
        }
        // Maximum allowed literal can cross the same boundary and contain
        // multibyte scalars throughout. Nonoverlap is still exact.
        let long="λ".repeat(MAX_PATTERN_BYTES/2);
        let text=format!("{}{}{}\r\n{}","x".repeat(LITERAL_SCAN_BYTES-2047),long,long,long);
        assert_eq!(fast_literal(&text,&long),old_literal(&text,&long));
        let many=format!("{}aaaaaa\r\naaaa","x".repeat(LITERAL_SCAN_BYTES-1));
        assert_eq!(fast_literal(&many,"aaa"),old_literal(&many,"aaa"));
    }

    #[test]
    fn literal_scan_stops_on_callback_limit_and_cancellation_including_empty_match_set(){
        let matcher=Matcher::new("hit",TextSearchOptions{match_case:true,..Default::default()}).unwrap();
        let cancel=AtomicBool::new(false);
        let text=format!("hit{}\r\nhit hit","x".repeat(LITERAL_SCAN_BYTES*3));
        let mut count=0;
        assert!(!matcher.visit_file(&text,&cancel,|_,_,_|{count+=1;false}));
        assert_eq!(count,1);
        let mut cancelled_count=0;
        assert!(!matcher.visit_file(&text,&cancel,|_,_,_|{
            cancelled_count+=1;
            cancel.store(true,Ordering::Relaxed);
            true
        }));
        assert_eq!(cancelled_count,1);
        assert!(!matcher.visit_file(&"x".repeat(LITERAL_SCAN_BYTES*3),&cancel,|_,_,_|panic!("pre-cancelled search produced a result")));
        cancel.store(false,Ordering::Relaxed);
        assert!(matcher.visit_file(&"x".repeat(LITERAL_SCAN_BYTES*3),&cancel,|_,_,_|panic!("absent literal matched")));
    }
}
