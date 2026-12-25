// Based on Code-OSS bracket matching/cursorTypeEditOperations and published
// built-in language configurations. The Rust implementation intentionally uses
// the bounded Fe Code syntax service, not Monaco/TextMate decorations.
use crate::{EditResult, Error, Language, Selection, MAX_COMMAND_BYTES};
use fe_buffer::Document;
use fe_syntax::{Highlighter, Outcome, Token, TokenKind};
use std::ops::Range;

pub const MAX_BRACKET_BYTES: usize = fe_syntax::MAX_BYTES;
const MAX_TRACKED: usize = 256;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxRegion {
    Code,
    String,
    Comment,
    Unknown,
}

fn tokens_for<'a>(
    text: &str,
    language: Language,
    highlighter: &'a mut Highlighter,
) -> Result<&'a [Token], Error> {
    let _ = highlighter.highlight(language, text);
    if !matches!(highlighter.outcome(), Outcome::Complete | Outcome::Disabled) {
        return Err(Error::SyntaxUnavailable);
    }
    Ok(highlighter.highlight(language, text))
}
fn token_at(tokens: &[Token], offset: usize) -> TokenKind {
    tokens
        .get(tokens.partition_point(|t| t.range.end <= offset))
        .filter(|t| t.range.contains(&offset))
        .map_or(TokenKind::Plain, |t| t.kind)
}
// Error-tolerant grammar capture streams may omit an unterminated string or
// comment entirely. Never interpret such an unexplained delimiter as code.
// This is deliberately conservative: a malformed document may get no pairing
// or bracket match until the lexer can classify its delimiters again.
fn unexplained_delimiter(text: &str, tokens: &[Token], through: usize, lang: Language) -> bool {
    if lang == Language::Plain {
        return false;
    }
    for token in tokens {
        if token.range.start >= through {
            break;
        }
        if matches!(
            token.kind,
            TokenKind::String | TokenKind::Comment | TokenKind::Property
        ) {
            continue;
        }
        let end = token.range.end.min(through);
        for i in token.range.start..end {
            let b = text.as_bytes()[i];
            if b == b'"'
                || b == b'\'' && lang != Language::Rust
                || b == b'`'
                    && matches!(
                        lang,
                        Language::JavaScript
                            | Language::TypeScript
                            | Language::Tsx
                            | Language::Python
                            | Language::Json
                    )
                || b == b'#' && lang == Language::Python
                || b == b'/'
                    && lang != Language::Python
                    && text
                        .as_bytes()
                        .get(i + 1)
                        .is_some_and(|b| *b == b'/' || *b == b'*')
                    && i + 1 < through
            {
                return true;
            }
        }
    }
    false
}
/// The context for a newly typed pair is based on the preceding scalar on the
/// current line (Code-OSS token offset rule); at a line start, inspect the
/// token at that position. This preserves multiline classifications when the
/// syntax service has a complete bounded document. Unknown disables pairing.
pub fn syntax_region(
    doc: &Document,
    caret: usize,
    lang: Language,
    hl: &mut Highlighter,
) -> SyntaxRegion {
    if doc.byte_to_position(caret).is_err() {
        return SyntaxRegion::Unknown;
    }
    if lang == Language::Plain {
        return SyntaxRegion::Code;
    }
    if doc.len_bytes() > MAX_BRACKET_BYTES {
        return SyntaxRegion::Unknown;
    }
    let Ok(text) = doc.text_in_bytes(0..doc.len_bytes()) else {
        return SyntaxRegion::Unknown;
    };
    let Ok(tokens) = tokens_for(&text, lang, hl) else {
        return SyntaxRegion::Unknown;
    };
    let line = doc.byte_to_position(caret).expect("already validated").line;
    let start = doc.line_start_byte(line).unwrap_or(caret);
    let offset = if caret > start {
        text[..caret]
            .char_indices()
            .next_back()
            .map_or(caret, |(i, _)| i)
    } else {
        caret
    };
    match token_at(tokens, offset) {
        TokenKind::Comment => SyntaxRegion::Comment,
        TokenKind::String | TokenKind::Property => SyntaxRegion::String,
        TokenKind::Invalid => SyntaxRegion::Unknown,
        _ if unexplained_delimiter(&text, tokens, caret, lang) => SyntaxRegion::Unknown,
        _ => SyntaxRegion::Code,
    }
}
fn bracket_pair(open: char, lang: Language) -> Option<char> {
    Some(match open {
        '{' => '}',
        '[' => ']',
        '(' if lang != Language::Json => ')',
        _ => return None,
    })
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketMatch {
    pub open: usize,
    pub close: usize,
    pub target: usize,
}
/// Match a bracket at or immediately before the caret. Otherwise return the
/// nearest enclosing pair, or next pair after the caret. Unmatched or crossed
/// delimiters do not create fabricated matches. Strings and comments are not
/// considered brackets for recognized languages.
pub fn matching_bracket(
    doc: &Document,
    caret: usize,
    lang: Language,
    hl: &mut Highlighter,
) -> Result<Option<BracketMatch>, Error> {
    doc.byte_to_position(caret)?;
    if doc.len_bytes() > MAX_BRACKET_BYTES {
        return Err(Error::Limit);
    }
    let text = doc.text_in_bytes(0..doc.len_bytes())?;
    let tokens = tokens_for(&text, lang, hl)?;
    if unexplained_delimiter(&text, tokens, text.len(), lang) {
        return Err(Error::SyntaxUnavailable);
    }
    let mut stack = Vec::<(usize, char)>::new();
    let mut pairs = Vec::<(usize, usize)>::new();
    let mut ti = 0;
    for (offset, c) in text.char_indices() {
        while tokens.get(ti).is_some_and(|t| t.range.end <= offset) {
            ti += 1;
        }
        if tokens.get(ti).is_some_and(|t| {
            matches!(
                t.kind,
                TokenKind::Comment | TokenKind::String | TokenKind::Property | TokenKind::Invalid
            )
        }) {
            continue;
        }
        if let Some(close) = bracket_pair(c, lang) {
            stack.push((offset, close));
        } else if matches!(c, '}' | ']') || (c == ')' && lang != Language::Json) {
            if stack.last().is_some_and(|(_, close)| *close == c) {
                let (open, _) = stack.pop().unwrap();
                pairs.push((open, offset));
            } else {
                stack.clear();
            }
        }
    }
    for probe in [Some(caret), caret.checked_sub(1)].into_iter().flatten() {
        if let Some((open, close)) = pairs
            .iter()
            .copied()
            .find(|&(open, close)| open == probe || close == probe)
        {
            return Ok(Some(BracketMatch {
                open,
                close,
                target: if probe == open { close } else { open },
            }));
        }
    }
    if let Some((open, close)) = pairs
        .iter()
        .copied()
        .filter(|&(open, close)| open < caret && caret < close)
        .max_by_key(|(open, _)| *open)
    {
        return Ok(Some(BracketMatch {
            open,
            close,
            target: close,
        }));
    }
    Ok(pairs
        .into_iter()
        .filter(|(open, _)| *open > caret)
        .min_by_key(|(open, _)| *open)
        .map(|(open, close)| BracketMatch {
            open,
            close,
            target: open,
        }))
}

#[derive(Debug, Clone, Copy)]
struct PairRule {
    close: char,
    allow_string: bool,
    allow_comment: bool,
}
fn auto_pair(lang: Language, open: char) -> Option<PairRule> {
    if lang == Language::Plain {
        return None;
    }
    let mut rule = PairRule {
        close: open,
        allow_string: true,
        allow_comment: true,
    };
    match open {
        '{' => rule.close = '}',
        '[' => rule.close = ']',
        '(' => rule.close = ')',
        '"' => {
            rule.allow_string = false;
            rule.allow_comment = lang != Language::Json;
        }
        '\'' if lang != Language::Rust => {
            rule.allow_string = false;
            rule.allow_comment = lang == Language::Json;
        }
        '`' if lang != Language::Rust => {
            rule.allow_string = false;
            rule.allow_comment = lang == Language::Python;
        }
        _ => return None,
    }
    if lang == Language::Json && matches!(open, '{' | '[' | '(') {
        rule.allow_string = false;
    }
    Some(rule)
}
fn surrounding_pair(lang: Language, open: char) -> Option<char> {
    if open == '<'
        && matches!(
            lang,
            Language::Rust | Language::TypeScript | Language::Tsx | Language::JavaScript
        )
    {
        return Some('>');
    }
    if open == '$'
        && matches!(
            lang,
            Language::TypeScript | Language::Tsx | Language::JavaScript
        )
    {
        return None;
    } // no multi-character/dollar-only handling
    auto_pair(lang, open).map(|r| r.close)
}
fn permitted_before(lang: Language, open: char, next: Option<char>) -> bool {
    let Some(next) = next else {
        return true;
    };
    let set = if matches!(
        lang,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    ) {
        ";:.,=}])>` \r\n\t"
    } else if matches!(open, '\'' | '"' | '`') {
        ";:.,=}])> \r\n\t"
    } else {
        "'\"`;:.,=}])> \r\n\t"
    };
    set.contains(next)
}
fn before_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}
fn previous_char(doc: &Document, offset: usize) -> Result<Option<(usize, char)>, Error> {
    let scalar = doc.byte_to_char(offset)?;
    if scalar == 0 {
        return Ok(None);
    }
    let start = doc.char_to_byte(scalar - 1)?;
    Ok(doc
        .text_in_bytes(start..offset)?
        .chars()
        .next()
        .map(|c| (start, c)))
}
fn next_char(doc: &Document, offset: usize) -> Result<Option<char>, Error> {
    let scalar = doc.byte_to_char(offset)?;
    if scalar == doc.len_chars() {
        return Ok(None);
    }
    let end = doc.char_to_byte(scalar + 1)?;
    Ok(doc.text_in_bytes(offset..end)?.chars().next())
}
#[derive(Debug, Clone)]
struct TrackedPair {
    open_at: usize,
    close_at: usize,
    open: char,
    close: char,
}
/// This state belongs to exactly one document/tab. Clear it when switching docs
/// or after non-typing transactions. One independently observed forward edit
/// can remap positions via exact indexed metadata; undo/redo, missed epochs
/// or unrecorded history drop tracking conservatively.
#[derive(Debug, Default)]
pub struct AutoCloseState {
    revision: Option<u64>,
    epoch: Option<u64>,
    pairs: Vec<TrackedPair>,
}
impl AutoCloseState {
    pub fn clear(&mut self) {
        self.revision = None;
        self.epoch = None;
        self.pairs.clear();
    }
    /// Observe once before handling each frame's input; normal characters can
    /// remain with another editor adapter while a single known edit remaps
    /// previously inserted pair positions. History movement never replays.
    pub fn observe(&mut self, doc: &Document) {
        if self.epoch == Some(doc.change_epoch()) && self.revision == Some(doc.revision()) {
            return;
        }
        let edit = doc.last_edit();
        if let Some(edit) = edit.filter(|e| {
            self.epoch.map(|n| n.wrapping_add(1)) == Some(doc.change_epoch())
                && self.revision == Some(e.before_revision)
                && e.after_revision == doc.revision()
        }) {
            self.remap(edit.old_range, edit.inserted_bytes);
        } else {
            self.pairs.clear();
        }
        self.revision = Some(doc.revision());
        self.epoch = Some(doc.change_epoch());
    }
    fn remap(&mut self, range: Range<usize>, inserted: usize) {
        let delta = inserted as isize - range.len() as isize;
        let map = |pos: usize| {
            if pos < range.start {
                Some(pos)
            } else if pos >= range.end {
                Some(pos.saturating_add_signed(delta))
            } else {
                None
            }
        };
        self.pairs
            .retain_mut(|p| match (map(p.open_at), map(p.close_at)) {
                (Some(open), Some(close)) => {
                    p.open_at = open;
                    p.close_at = close;
                    true
                }
                _ => false,
            });
    }
    fn replace(
        &mut self,
        doc: &mut Document,
        range: Range<usize>,
        text: &str,
    ) -> Result<bool, Error> {
        if range.len() > MAX_COMMAND_BYTES
            || text.len() > MAX_COMMAND_BYTES
            || doc.len_bytes() - range.len() + text.len() > crate::MAX_DOCUMENT_BYTES
        {
            return Err(Error::Limit);
        }
        let changed = doc.replace_bytes(range.clone(), text)?;
        if changed {
            self.remap(range, text.len());
        }
        self.revision = Some(doc.revision());
        self.epoch = Some(doc.change_epoch());
        Ok(changed)
    }
    fn add(&mut self, p: TrackedPair) {
        if self.pairs.len() == MAX_TRACKED {
            self.pairs.remove(0);
        }
        self.pairs.push(p);
    }
    /// True only for a generated-close overtype, pairing, or surround action;
    /// callers may safely leave ordinary key input to their native editor.
    pub fn handles_character(
        &mut self,
        doc: &Document,
        selection: Selection,
        lang: Language,
        typed: char,
        region: SyntaxRegion,
    ) -> Result<bool, Error> {
        selection.validate(doc)?;
        self.observe(doc);
        let range = selection.range();
        if range.len() > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        if !range.is_empty() {
            return Ok(surrounding_pair(lang, typed).is_some());
        }
        let caret = selection.cursor;
        let next = next_char(doc, caret)?;
        if next == Some(typed)
            && self
                .pairs
                .iter()
                .any(|p| p.close_at == caret && p.close == typed)
        {
            return Ok(true);
        }
        let Some(rule) = auto_pair(lang, typed) else {
            return Ok(false);
        };
        let permitted = match region {
            SyntaxRegion::Code => true,
            SyntaxRegion::String => rule.allow_string,
            SyntaxRegion::Comment => rule.allow_comment,
            SyntaxRegion::Unknown => false,
        };
        let before_quote_word =
            matches!(typed, '\'' | '"') && before_word(previous_char(doc, caret)?.map(|(_, c)| c));
        Ok(permitted && !before_quote_word && permitted_before(lang, typed, next))
    }
    /// True only if deleting an explicitly tracked generated pair. Otherwise
    /// native editor backspace should remain untouched.
    pub fn handles_backspace(
        &mut self,
        doc: &Document,
        selection: Selection,
    ) -> Result<bool, Error> {
        selection.validate(doc)?;
        self.observe(doc);
        if !selection.is_empty() {
            return Ok(false);
        }
        let at = selection.cursor;
        let Some((before, ch)) = previous_char(doc, at)? else {
            return Ok(false);
        };
        let next = next_char(doc, at)?;
        Ok(self.pairs.iter().any(|p| {
            p.open_at == before && p.close_at == at && p.open == ch && Some(p.close) == next
        }))
    }
    pub fn type_character(
        &mut self,
        doc: &mut Document,
        selection: Selection,
        lang: Language,
        typed: char,
        region: SyntaxRegion,
    ) -> Result<EditResult, Error> {
        selection.validate(doc)?;
        self.observe(doc);
        let range = selection.range();
        if range.len() > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        if !range.is_empty() {
            if let Some(close) = surrounding_pair(lang, typed) {
                let selected = doc.text_in_bytes(range.clone())?;
                let mut wrapped =
                    String::with_capacity(selected.len() + typed.len_utf8() + close.len_utf8());
                wrapped.push(typed);
                wrapped.push_str(&selected);
                wrapped.push(close);
                let changed = self.replace(doc, range.clone(), &wrapped)?;
                let start = range.start + typed.len_utf8();
                let end = start + selected.len();
                if changed {
                    self.add(TrackedPair {
                        open_at: range.start,
                        close_at: end,
                        open: typed,
                        close,
                    });
                }
                return Ok(EditResult {
                    selection: selection.with_ordered(start, end),
                    changed,
                });
            }
        } else {
            let caret = selection.cursor;
            let next = next_char(doc, caret)?;
            if next == Some(typed) {
                if let Some(id) = self
                    .pairs
                    .iter()
                    .rposition(|p| p.close_at == caret && p.close == typed)
                {
                    self.pairs.remove(id);
                    return Ok(EditResult {
                        selection: Selection::caret(caret + typed.len_utf8()),
                        changed: false,
                    });
                }
            }
            if let Some(rule) = auto_pair(lang, typed) {
                let permitted = match region {
                    SyntaxRegion::Code => true,
                    SyntaxRegion::String => rule.allow_string,
                    SyntaxRegion::Comment => rule.allow_comment,
                    SyntaxRegion::Unknown => false,
                };
                let before_quote_word = matches!(typed, '\'' | '"')
                    && before_word(previous_char(doc, caret)?.map(|(_, c)| c));
                if permitted && !before_quote_word && permitted_before(lang, typed, next) {
                    let mut inserted = String::new();
                    inserted.push(typed);
                    inserted.push(rule.close);
                    let changed = self.replace(doc, range, &inserted)?;
                    let inner = caret + typed.len_utf8();
                    self.add(TrackedPair {
                        open_at: caret,
                        close_at: inner,
                        open: typed,
                        close: rule.close,
                    });
                    return Ok(EditResult {
                        selection: Selection::caret(inner),
                        changed,
                    });
                }
            }
        }
        let caret = range.start + typed.len_utf8();
        let mut encoded = [0u8; 4];
        let changed = self.replace(doc, range, typed.encode_utf8(&mut encoded))?;
        // A manual CR before an existing LF creates a CRLF pair; do not
        // expose a caret between its two bytes.
        let caret = if doc.byte_to_position(caret).is_ok() {
            caret
        } else {
            caret + 1
        };
        Ok(EditResult {
            selection: Selection::caret(caret),
            changed,
        })
    }
    pub fn backspace(
        &mut self,
        doc: &mut Document,
        selection: Selection,
    ) -> Result<EditResult, Error> {
        selection.validate(doc)?;
        self.observe(doc);
        let mut range = selection.range();
        if range.is_empty() {
            let Some((before, ch)) = previous_char(doc, range.start)? else {
                return Ok(EditResult {
                    selection,
                    changed: false,
                });
            };
            if let Some(pair) = self
                .pairs
                .iter()
                .find(|p| p.open_at == before && p.close_at == range.start && p.open == ch)
            {
                if next_char(doc, range.start)? == Some(pair.close) {
                    range.end += pair.close.len_utf8();
                }
            }
            range.start = before;
            if ch == '\n' && previous_char(doc, before)?.is_some_and(|(_, c)| c == '\r') {
                range.start -= 1;
            }
        }
        let at = range.start;
        let changed = self.replace(doc, range, "")?;
        // Deletion between a standalone CR and LF can form CRLF: return the
        // legal caret before that pair rather than splitting it.
        let at = if doc.byte_to_position(at).is_ok() {
            at
        } else {
            at.saturating_sub(1)
        };
        Ok(EditResult {
            selection: Selection::caret(at),
            changed,
        })
    }
}
