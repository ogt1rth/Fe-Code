//! Native bounded FindModel/textModelSearch/ReplaceAllCommand subset.
//! All operations inspect supplied strings and produce inert edit plans;
//! they never touch a file, execute a command, or change editor history.
//! Code OSS provenance and compatibility boundaries are in README.

mod replacement;
mod preserve_case;
pub use preserve_case::preserve_match_case;
pub use replacement::Template as ReplacementTemplate;
use regex::{Captures, Regex, RegexBuilder};
use std::borrow::Cow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;

pub const MAX_PATTERN_BYTES: usize = 4096;
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_RESULTS: usize = 10_000;
pub const MAX_CANDIDATES: usize = 100_000;
pub const MAX_REPLACEMENT_BYTES: usize = 64 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 32 * 1024 * 1024;
const MAX_REGEX_COMPILED: usize = 2 * 1024 * 1024;
const MAX_CAPTURE_GROUPS: usize = 100;

// Pinned Code OSS src/vs/editor/common/core/wordHelper.ts.
const WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub wrap: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { regex: false, match_case: false, whole_word: false, wrap: true }
    }
}

#[derive(Debug)]
pub enum Error {
    EmptyQuery,
    PatternTooLarge,
    TextTooLarge,
    InvalidBoundary,
    InvalidRange,
    InvalidOrUnsupportedRegex(String),
    TooManyCaptures,
    CandidateLimit,
    TooManyMatches,
    ReplacementTooLarge,
    OutputTooLarge,
    StalePlan,
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyQuery => write!(f, "Enter text to find."),
            Self::PatternTooLarge => write!(f, "Find pattern exceeds {MAX_PATTERN_BYTES} bytes."),
            Self::TextTooLarge => write!(f, "Find currently supports documents up to {MAX_TEXT_BYTES} bytes."),
            Self::InvalidBoundary => write!(f, "Search cursor is not a valid UTF-8 byte boundary."),
            Self::InvalidRange => write!(f, "Edit or selection range is invalid."),
            Self::InvalidOrUnsupportedRegex(err) => write!(f, "Invalid or unsupported regular expression: {err}"),
            Self::TooManyCaptures => write!(f, "Regex exceeds {MAX_CAPTURE_GROUPS} capture slots."),
            Self::CandidateLimit => write!(f, "Search reached {MAX_CANDIDATES} candidate matches; narrow the pattern."),
            Self::TooManyMatches => write!(f, "Replace All supports at most {MAX_RESULTS} matches per operation; narrow the search."),
            Self::ReplacementTooLarge => write!(f, "Replacement template exceeds {MAX_REPLACEMENT_BYTES} bytes."),
            Self::OutputTooLarge => write!(f, "Replacement result exceeds {MAX_OUTPUT_BYTES} bytes."),
            Self::Cancelled => f.write_str("Search cancelled."),
            Self::StalePlan => write!(f, "The document changed after the replace plan was prepared."),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Half-open byte range in the original document, not normalized text.
    pub bytes: Range<usize>,
    /// Half-open Unicode scalar range.
    pub chars: Range<usize>,
    /// Half-open UTF-16 code-unit range, including original CRLF code units.
    pub utf16: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct FindResults {
    pub matches: Vec<Match>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub bytes: Range<usize>,
    pub replacement: String,
}

#[derive(Debug, Clone)]
pub struct ReplacePlan {
    /// Ascending, nonoverlapping original-byte edits. Touching replacements
    /// are merged, like upstream ReplaceAllCommand.
    pub edits: Vec<Edit>,
    pub match_count: usize,
    source_len: usize,
    source_hash: u64,
}

/// A stale-plan guard, not a cryptographic authenticity or security check.
/// The editor should also verify its document revision before applying edits.
fn text_hash(text: &str) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    hash.finish()
}

impl ReplacePlan {
    pub fn apply(&self, text: &str) -> Result<String, Error> {
        if text.len() != self.source_len || text_hash(text) != self.source_hash {
            return Err(Error::StalePlan);
        }
        let mut out = String::with_capacity(text.len().min(MAX_OUTPUT_BYTES));
        let mut last = 0;
        for edit in &self.edits {
            validate_range(text, &edit.bytes)?;
            if edit.bytes.start < last {
                return Err(Error::InvalidRange);
            }
            push_bounded(&mut out, &text[last..edit.bytes.start])?;
            push_bounded(&mut out, &edit.replacement)?;
            last = edit.bytes.end;
        }
        push_bounded(&mut out, &text[last..])?;
        Ok(out)
    }
}

pub struct Finder {
    compiled: Regex,
    options: Options,
    multiline: bool,
}

impl Finder {
    pub fn new(pattern: &str, options: Options) -> Result<Self, Error> {
        if pattern.is_empty() { return Err(Error::EmptyQuery); }
        if pattern.len() > MAX_PATTERN_BYTES { return Err(Error::PatternTooLarge); }
        // The text model searches LF-normalized text. Literal line endings
        // therefore use the same normalization as the document.
        let literal = if options.regex { None } else { Some(normalize(pattern).text.into_owned()) };
        let multiline = if options.regex {
            is_multiline_regex(pattern)
        } else {
            literal.as_ref().unwrap().contains('\n')
        };
        let compiled_source = match literal {
            Some(text) => regex::escape(&text),
            None => pattern.to_owned(),
        };
        let compiled = RegexBuilder::new(&compiled_source)
            .case_insensitive(!options.match_case)
            .multi_line(multiline)
            .size_limit(MAX_REGEX_COMPILED)
            .dfa_size_limit(MAX_REGEX_COMPILED)
            .nest_limit(64)
            .build()
            .map_err(|err| Error::InvalidOrUnsupportedRegex(err.to_string()))?;
        if compiled.captures_len() > MAX_CAPTURE_GROUPS {
            return Err(Error::TooManyCaptures);
        }
        Ok(Self { compiled, options, multiline })
    }

    pub fn find_all(&self, text: &str) -> Result<FindResults, Error> {
        self.find_all_cancellable(text, || false)
    }

    /// Cancel a background count at bounded traversal points. An aborted
    /// search returns no partial match list; the caller may reissue it for
    /// its latest source/query identity. A single regex call is not preempted.
    pub fn find_all_cancellable(
        &self,
        text: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<FindResults, Error> {
        let mut result = FindResults { matches: Vec::new(), truncated: false };
        self.scan_cancellable(text, cancelled, |found, _| {
            if result.matches.len() == MAX_RESULTS {
                result.truncated = true;
                return Ok(false);
            }
            result.matches.push(found);
            Ok(true)
        })?;
        Ok(result)
    }

    /// Find a match at or after `from_byte`. Skip an exact current selection
    /// on this pass; if wrapping is enabled it may be selected again after
    /// the end. This also makes zero-length matches advance.
    pub fn find_next(&self, text: &str, from_byte: usize, current: Option<&Range<usize>>) -> Result<Option<Match>, Error> {
        validate_offset(text, from_byte)?;
        if let Some(range) = current { validate_range(text, range)?; }
        let mut first = None;
        let mut hit = None;
        self.scan(text, |found, _| {
            if first.is_none() { first = Some(found.clone()); }
            if found.bytes.start >= from_byte && current != Some(&found.bytes) {
                hit = Some(found);
                Ok(false)
            } else {
                Ok(true)
            }
        })?;
        Ok(hit.or_else(|| self.options.wrap.then_some(first).flatten()))
    }

    /// Find a match ending at or before `from_byte`, moving in reverse.
    /// With wrapping enabled, use the last match when no earlier one exists.
    pub fn find_previous(&self, text: &str, from_byte: usize, current: Option<&Range<usize>>) -> Result<Option<Match>, Error> {
        validate_offset(text, from_byte)?;
        if let Some(range) = current { validate_range(text, range)?; }
        let mut prior = None;
        let mut last = None;
        self.scan(text, |found, _| {
            if found.bytes.end <= from_byte && current != Some(&found.bytes) {
                prior = Some(found.clone());
            }
            if found.bytes.start > from_byte && (prior.is_some() || !self.options.wrap) {
                return Ok(false);
            }
            last = Some(found);
            Ok(true)
        })?;
        Ok(prior.or_else(|| self.options.wrap.then_some(last).flatten()))
    }

    /// Like FindModel's Replace action, change only an exact selected match.
    /// A nonmatching selection returns None; caller may move to the next hit.
    pub fn replace_one(&self, text: &str, current: &Range<usize>, replacement: &str) -> Result<Option<Edit>, Error> {
        check_text(text)?;
        validate_range(text, current)?;
        let template = replacement::Template::new(replacement, self.options.regex)?;
        let eol = eol_style(text);
        let mut edit = None;
        self.scan(text, |found, captures| {
            if &found.bytes == current {
                let value = conform_eol(template.expand(captures)?, eol)?;
                if text.len().saturating_sub(found.bytes.len()).saturating_add(value.len()) > MAX_OUTPUT_BYTES {
                    return Err(Error::OutputTooLarge);
                }
                edit = Some(Edit { bytes: found.bytes, replacement: value });
                return Ok(false);
            }
            Ok(found.bytes.start <= current.start)
        })?;
        Ok(edit)
    }

    /// Create all replacements from one immutable snapshot, never a partially
    /// applied prefix. Limit errors therefore cannot leave a half-edited document.
    pub fn replace_all(&self, text: &str, replacement: &str) -> Result<ReplacePlan, Error> {
        check_text(text)?;
        let template = replacement::Template::new(replacement, self.options.regex)?;
        let eol = eol_style(text);
        let mut plan = ReplacePlan {
            edits: Vec::new(), match_count: 0, source_len: text.len(), source_hash: text_hash(text),
        };
        let mut replacement_bytes = 0usize;
        let mut removed_bytes = 0usize;
        self.scan(text, |found, captures| {
            if plan.match_count >= MAX_RESULTS { return Err(Error::TooManyMatches); }
            let value = conform_eol(template.expand(captures)?, eol)?;
            replacement_bytes = replacement_bytes.saturating_add(value.len());
            removed_bytes = removed_bytes.saturating_add(found.bytes.len());
            if replacement_bytes > MAX_OUTPUT_BYTES {
                return Err(Error::OutputTooLarge);
            }
            plan.match_count += 1;
            if let Some(previous) = plan.edits.last_mut().filter(|prev| prev.bytes.end == found.bytes.start) {
                previous.bytes.end = found.bytes.end;
                push_bounded(&mut previous.replacement, &value)?;
            } else {
                plan.edits.push(Edit { bytes: found.bytes, replacement: value });
            }
            Ok(true)
        })?;
        if text.len().saturating_sub(removed_bytes).saturating_add(replacement_bytes) > MAX_OUTPUT_BYTES {
            return Err(Error::OutputTooLarge);
        }
        Ok(plan)
    }

    fn scan(&self, original: &str, visit: impl FnMut(Match, &Captures<'_>) -> Result<bool, Error>) -> Result<(), Error> {
        self.scan_cancellable(original, || false, visit)
    }

    fn scan_cancellable(
        &self,
        original: &str,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(Match, &Captures<'_>) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        if cancelled() { return Err(Error::Cancelled); }
        check_text(original)?;
        let normalized = normalize(original);
        if cancelled() { return Err(Error::Cancelled); }
        let text = normalized.text.as_ref();
        let mut offsets = Offsets::new(original);
        let mut candidates = 0usize;
        let mut segment_scan = |segment: &str, base: usize| -> Result<bool, Error> {
            let mut pos = 0;
            while pos <= segment.len() {
                if cancelled() { return Err(Error::Cancelled); }
                let captures = self.compiled.captures_at(segment, pos);
                if cancelled() { return Err(Error::Cancelled); }
                let Some(captures) = captures else { break };
                let raw = captures.get(0).expect("group zero always exists");
                candidates += 1;
                if candidates > MAX_CANDIDATES { return Err(Error::CandidateLimit); }
                let normalized_range = base + raw.start()..base + raw.end();
                if !self.options.whole_word || whole_word(text, &normalized_range) {
                    let start = normalized.original_offset(normalized_range.start);
                    let end = normalized.original_offset(normalized_range.end);
                    let (char_start, utf16_start) = offsets.at(start);
                    let (char_end, utf16_end) = offsets.at(end);
                    let hit = Match { bytes: start..end, chars: char_start..char_end, utf16: utf16_start..utf16_end };
                    if !visit(hit, &captures)? { return Ok(false); }
                }
                // Port the Code OSS Searcher zero-width progression: stop once
                // a hit reaches the segment end, otherwise advance by one scalar
                // only if the match consumed no code units. A hit ending before
                // the segment end may be followed by an empty match at that end.
                if raw.end() == segment.len() { break; }
                pos = if raw.is_empty() {
                    raw.end() + segment[raw.end()..].chars().next().expect("end checked").len_utf8()
                } else { raw.end() };
            }
            Ok(true)
        };
        if self.multiline {
            segment_scan(text, 0)?;
        } else {
            let mut base = 0;
            for line in text.split('\n') {
                if !segment_scan(line, base)? { break; }
                base += line.len() + 1;
            }
        }
        if cancelled() { return Err(Error::Cancelled); }
        Ok(())
    }
}

fn check_text(text: &str) -> Result<(), Error> {
    if text.len() > MAX_TEXT_BYTES { Err(Error::TextTooLarge) } else { Ok(()) }
}

fn validate_offset(text: &str, offset: usize) -> Result<(), Error> {
    check_text(text)?;
    if !text.is_char_boundary(offset) { Err(Error::InvalidBoundary) } else { Ok(()) }
}

fn validate_range(text: &str, range: &Range<usize>) -> Result<(), Error> {
    if range.start > range.end || range.end > text.len()
        || !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end)
    {
        Err(Error::InvalidRange)
    } else { Ok(()) }
}

/// Adapted isMultilineRegexSource heuristic from Code OSS textModelSearch.ts.
fn is_multiline_regex(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        if ch == '\n' { return true; }
        if ch == '\\' && matches!(chars.next(), Some('n' | 'r' | 'W')) {
            return true;
        }
    }
    false
}

fn separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n') || WORD_SEPARATORS.contains(c)
}

// Adapted from Code OSS's left/rightIsWordBoundary, including separators
// *inside* the matched text. Underscores and other scalars not explicitly
// classified by the default word separator list remain word characters.
fn whole_word(text: &str, range: &Range<usize>) -> bool {
    let first = text[range.clone()].chars().next();
    let last = text[range.clone()].chars().next_back();
    let before = text[..range.start].chars().next_back();
    let after = text[range.end..].chars().next();
    let left = before.is_none_or(separator) || first.is_some_and(separator);
    let right = after.is_none_or(separator) || last.is_some_and(separator);
    left && right
}

struct Offsets<'a> {
    text: &'a str,
    byte: usize,
    chars: usize,
    utf16: usize,
}

impl<'a> Offsets<'a> {
    fn new(text: &'a str) -> Self { Self { text, byte: 0, chars: 0, utf16: 0 } }
    fn at(&mut self, byte: usize) -> (usize, usize) {
        // Matches are visited in ascending, nonoverlapping order.
        for ch in self.text[self.byte..byte].chars() {
            self.chars += 1;
            self.utf16 += ch.len_utf16();
        }
        self.byte = byte;
        (self.chars, self.utf16)
    }
}

struct Normalized<'a> {
    text: Cow<'a, str>,
    /// Each entry is the normalized offset immediately after a CRLF pair.
    removed_after: Vec<u32>,
}
impl Normalized<'_> {
    fn original_offset(&self, byte: usize) -> usize {
        byte + self.removed_after.partition_point(|offset| *offset as usize <= byte)
    }
}
fn normalize(text: &str) -> Normalized<'_> {
    if !text.as_bytes().contains(&b'\r') {
        return Normalized { text: Cow::Borrowed(text), removed_after: Vec::new() };
    }
    let mut out = Vec::with_capacity(text.len());
    let mut removed_after = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let byte = text.as_bytes()[i];
        if byte == b'\r' {
            out.push(b'\n');
            if text.as_bytes().get(i + 1) == Some(&b'\n') {
                removed_after.push(out.len() as u32);
                i += 1;
            }
        } else { out.push(byte); }
        i += 1;
    }
    Normalized { text: Cow::Owned(String::from_utf8(out).expect("ASCII line-ending normalization preserves UTF-8")), removed_after }
}

#[derive(Clone, Copy)]
enum Eol { CrLf, Cr, Other }
fn eol_style(text: &str) -> Eol {
    let mut crlf = false;
    let mut cr = false;
    let mut lf = false;
    let mut bytes = text.bytes().peekable();
    while let Some(b) = bytes.next() {
        match b {
            b'\r' if bytes.peek() == Some(&b'\n') => { bytes.next(); crlf = true; }
            b'\r' => cr = true,
            b'\n' => lf = true,
            _ => {}
        }
    }
    match (crlf, cr, lf) {
        (true, false, false) => Eol::CrLf,
        (false, true, false) => Eol::Cr,
        _ => Eol::Other,
    }
}
fn conform_eol(value: String, eol: Eol) -> Result<String, Error> {
    let delimiter = match eol { Eol::CrLf => "\r\n", Eol::Cr => "\r", Eol::Other => return Ok(value) };
    if !value.contains('\n') && !value.contains('\r') { return Ok(value); }
    let normalized = normalize(&value);
    let mut out = String::with_capacity(value.len());
    for (index, line) in normalized.text.split('\n').enumerate() {
        if index > 0 { push_bounded(&mut out, delimiter)?; }
        push_bounded(&mut out, line)?;
    }
    Ok(out)
}

pub(crate) fn push_bounded(out: &mut String, text: &str) -> Result<(), Error> {
    if out.len().saturating_add(text.len()) > MAX_OUTPUT_BYTES {
        return Err(Error::OutputTooLarge);
    }
    out.push_str(text);
    Ok(())
}
