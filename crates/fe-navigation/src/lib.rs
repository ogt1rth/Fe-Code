//! Code-OSS word and logical-line navigation, translated to checked Rust UTF-8
//! byte endpoints. No browser, global keyboard hooks, or outside-file I/O.
#![forbid(unsafe_code)]
use fe_buffer::{Document, EditError};
use std::{fmt, ops::Range};

pub const DEFAULT_WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";
pub const MAX_SCAN_SCALARS: usize = 16_384;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Buffer(EditError),
    ScanLimit,
}
impl From<EditError> for Error {
    fn from(e: EditError) -> Self {
        Self::Buffer(e)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Buffer(e) => e.fmt(f),
            Self::ScanLimit => {
                f.write_str("word/indentation extends beyond the bounded cursor scan")
            }
        }
    }
}
impl std::error::Error for Error {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}
impl Selection {
    pub const fn new(anchor: usize, cursor: usize) -> Self {
        Self { anchor, cursor }
    }
    pub const fn caret(byte: usize) -> Self {
        Self::new(byte, byte)
    }
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    pub fn from_chars(doc: &Document, anchor: usize, cursor: usize) -> Result<Self, Error> {
        let s = Self::new(doc.char_to_byte(anchor)?, doc.char_to_byte(cursor)?);
        s.validate(doc)?;
        Ok(s)
    }
    pub fn to_chars(self, doc: &Document) -> Result<(usize, usize), Error> {
        self.validate(doc)?;
        Ok((
            doc.byte_to_char(self.anchor)?,
            doc.byte_to_char(self.cursor)?,
        ))
    }
    fn validate(self, doc: &Document) -> Result<(), Error> {
        doc.byte_to_position(self.anchor)?;
        doc.byte_to_position(self.cursor)?;
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordMode {
    Start,
    StartFast,
    End,
    Accessibility,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Word(Direction, WordMode),
    Home,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
}
#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    pub word_separators: &'a str,
    pub multicursor: bool,
}
impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            word_separators: DEFAULT_WORD_SEPARATORS,
            multicursor: false,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Regular,
    Separator,
    Whitespace,
}
fn classify(ch: char, options: Options<'_>) -> Class {
    if matches!(ch, ' ' | '\t') {
        Class::Whitespace
    } else if options.word_separators.contains(ch) {
        Class::Separator
    } else {
        Class::Regular
    }
}
#[derive(Debug, Clone, Copy)]
struct Word {
    start: usize,
    end: usize,
    kind: Class,
    neighbor: Class,
}
/// A window is local to one logical line; byte offsets at its edges are never
/// guessed when a word or whitespace run extends outside the copied slice.
struct Window {
    text: String,
    base: usize,
    cursor: usize,
    left_clipped: bool,
    right_clipped: bool,
}
impl Window {
    fn at(doc: &Document, line: usize, column: usize) -> Result<Self, Error> {
        let length = doc.line_chars(line).ok_or(EditError::OutOfBounds)?;
        let first = column.saturating_sub(MAX_SCAN_SCALARS);
        let end = column.saturating_add(MAX_SCAN_SCALARS).min(length);
        let line_start = doc.line_start_char(line).ok_or(EditError::OutOfBounds)?;
        let base = doc.char_to_byte(line_start + first)?;
        let absolute = doc.char_to_byte(line_start + column)?;
        let text = doc
            .line_segment(line, first, end - first)
            .ok_or(EditError::OutOfBounds)?;
        Ok(Self {
            text,
            base,
            cursor: absolute - base,
            left_clipped: first > 0,
            right_clipped: end < length,
        })
    }
    fn previous(&self, pos: usize, options: Options<'_>) -> Result<Option<Word>, Error> {
        let mut kind = None;
        for (i, ch) in self.text[..pos].char_indices().rev() {
            let class = classify(ch, options);
            match kind {
                None if class != Class::Whitespace => kind = Some(class),
                Some(k) if k != class => {
                    let start = i + ch.len_utf8();
                    return Ok(Some(Word {
                        start,
                        end: self.find_end(start, k, options)?,
                        kind: k,
                        neighbor: class,
                    }));
                }
                _ => {}
            }
        }
        if self.left_clipped {
            return Err(Error::ScanLimit);
        }
        match kind {
            Some(k) => Ok(Some(Word {
                start: 0,
                end: self.find_end(0, k, options)?,
                kind: k,
                neighbor: Class::Whitespace,
            })),
            None => Ok(None),
        }
    }
    fn next(&self, pos: usize, options: Options<'_>) -> Result<Option<Word>, Error> {
        let mut kind = None;
        for (i, ch) in self.text[pos..].char_indices() {
            let i = pos + i;
            let class = classify(ch, options);
            match kind {
                None if class != Class::Whitespace => kind = Some(class),
                Some(k) if k != class => {
                    return Ok(Some(Word {
                        start: self.find_start(i, k, options)?,
                        end: i,
                        kind: k,
                        neighbor: class,
                    }));
                }
                _ => {}
            }
        }
        if self.right_clipped {
            return Err(Error::ScanLimit);
        }
        match kind {
            Some(k) => Ok(Some(Word {
                start: self.find_start(self.text.len(), k, options)?,
                end: self.text.len(),
                kind: k,
                neighbor: Class::Whitespace,
            })),
            None => Ok(None),
        }
    }
    fn find_end(&self, start: usize, kind: Class, options: Options<'_>) -> Result<usize, Error> {
        for (i, ch) in self.text[start..].char_indices() {
            if classify(ch, options) != kind {
                return Ok(start + i);
            }
        }
        if self.right_clipped {
            Err(Error::ScanLimit)
        } else {
            Ok(self.text.len())
        }
    }
    fn find_start(&self, end: usize, kind: Class, options: Options<'_>) -> Result<usize, Error> {
        for (i, ch) in self.text[..end].char_indices().rev() {
            if classify(ch, options) != kind {
                return Ok(i + ch.len_utf8());
            }
        }
        if self.left_clipped {
            Err(Error::ScanLimit)
        } else {
            Ok(0)
        }
    }
}
fn location(doc: &Document, byte: usize) -> Result<(usize, usize, usize), Error> {
    let line = doc.byte_to_position(byte)?.line;
    let column =
        doc.byte_to_char(byte)? - doc.line_start_char(line).ok_or(EditError::OutOfBounds)?;
    Ok((
        line,
        column,
        doc.line_chars(line).ok_or(EditError::OutOfBounds)?,
    ))
}
fn line_end(doc: &Document, line: usize) -> Result<usize, Error> {
    Ok(doc.char_to_byte(
        doc.line_start_char(line).ok_or(EditError::OutOfBounds)?
            + doc.line_chars(line).ok_or(EditError::OutOfBounds)?,
    )?)
}
fn word_move(
    doc: &Document,
    byte: usize,
    direction: Direction,
    mode: WordMode,
    options: Options<'_>,
) -> Result<usize, Error> {
    let (mut line, mut column, length) = location(doc, byte)?;
    let mut down = false;
    match direction {
        Direction::Left if column == 0 && line > 0 => {
            line -= 1;
            column = doc.line_chars(line).unwrap_or(0);
        }
        Direction::Right if column == length && line + 1 < doc.line_count() => {
            line += 1;
            column = 0;
            down = true;
        }
        _ => {}
    }
    let w = Window::at(doc, line, column)?;
    let mut found = match direction {
        Direction::Left => w.previous(w.cursor, options)?,
        Direction::Right => w.next(w.cursor, options)?,
    };
    let dest = match direction {
        Direction::Left => {
            match mode {
                WordMode::Start => {}
                WordMode::StartFast => {
                    if let Some(word) = found.filter(|k| {
                        !options.multicursor
                            && k.kind == Class::Separator
                            && k.end - k.start == 1
                            && k.neighbor == Class::Regular
                    }) {
                        found = w.previous(word.start, options)?;
                    }
                }
                WordMode::Accessibility => {
                    while let Some(word) = found.filter(|k| k.kind == Class::Separator) {
                        found = w.previous(word.start, options)?;
                    }
                }
                WordMode::End => {
                    if let Some(word) = found.filter(|k| w.cursor <= k.end) {
                        found = w.previous(word.start, options)?;
                    }
                }
            }
            found.map_or(0, |word| {
                if mode == WordMode::End {
                    word.end
                } else {
                    word.start
                }
            })
        }
        Direction::Right => {
            match mode {
                WordMode::End => {
                    if let Some(word) = found.filter(|k| {
                        k.kind == Class::Separator
                            && k.end - k.start == 1
                            && k.neighbor == Class::Regular
                    }) {
                        found = w.next(word.end, options)?;
                    }
                }
                WordMode::Accessibility => {
                    while let Some(word) = found
                        .filter(|k| k.kind == Class::Separator || (!down && k.start <= w.cursor))
                    {
                        found = w.next(word.end, options)?;
                    }
                }
                _ => {
                    if let Some(word) = found.filter(|k| !down && w.cursor >= k.start) {
                        found = w.next(word.end, options)?;
                    }
                }
            }
            found.map_or(w.text.len(), |word| {
                if mode == WordMode::End {
                    word.end
                } else {
                    word.start
                }
            })
        }
    };
    Ok(w.base + dest)
}
pub fn move_selection(
    doc: &Document,
    sel: Selection,
    movement: Move,
    extend: bool,
    options: Options<'_>,
) -> Result<Selection, Error> {
    sel.validate(doc)?;
    let byte = sel.cursor;
    let dest = match movement {
        Move::Word(direction, mode) => word_move(doc, byte, direction, mode, options)?,
        Move::DocumentStart => 0,
        Move::DocumentEnd => doc.len_bytes(),
        Move::LineStart => {
            let (line, _, _) = location(doc, byte)?;
            doc.line_start_byte(line).unwrap()
        }
        Move::LineEnd => {
            let (line, _, _) = location(doc, byte)?;
            line_end(doc, line)?
        }
        Move::Home => {
            let (line, _, length) = location(doc, byte)?;
            let start = doc.line_start_byte(line).unwrap();
            let prefix = doc.line_segment(line, 0, MAX_SCAN_SCALARS).unwrap();
            let first = prefix
                .char_indices()
                .find(|(_, c)| !matches!(c, ' ' | '\t'))
                .map(|(i, _)| i);
            let nonblank = match first {
                Some(i) => start + i,
                None if length > MAX_SCAN_SCALARS => return Err(Error::ScanLimit),
                None => start,
            };
            if byte == nonblank {
                start
            } else {
                nonblank
            }
        }
    };
    Ok(if extend {
        Selection::new(sel.anchor, dest)
    } else {
        Selection::caret(dest)
    })
}
/// Deletion differs from movement at line boundaries and around whitespace:
/// right-delete joins the next line up to its first word; left-delete at
/// column 1 removes precisely the line ending. No pairing heuristics are guessed.
pub fn delete_word_range(
    doc: &Document,
    sel: Selection,
    direction: Direction,
    mode: WordMode,
    whitespace_heuristics: bool,
    options: Options<'_>,
) -> Result<Option<Range<usize>>, Error> {
    sel.validate(doc)?;
    if sel.anchor != sel.cursor {
        return Ok(Some(sel.range()));
    }
    let byte = sel.cursor;
    if (direction == Direction::Left && byte == 0)
        || (direction == Direction::Right && byte == doc.len_bytes())
    {
        return Ok(None);
    }
    let (line, column, length) = location(doc, byte)?;
    let w = Window::at(doc, line, column)?;
    match direction {
        Direction::Left => {
            if whitespace_heuristics {
                let n = w.text[..w.cursor]
                    .chars()
                    .rev()
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .count();
                if n > 1 {
                    if n == w.cursor && w.left_clipped {
                        return Err(Error::ScanLimit);
                    }
                    return Ok(Some(byte - n..byte));
                }
            }
            let mut prev = w.previous(w.cursor, options)?;
            if mode == WordMode::End {
                if let Some(word) = prev.filter(|k| w.cursor <= k.end) {
                    prev = w.previous(word.start, options)?;
                }
            }
            let start = if let Some(word) = prev {
                w.base
                    + if mode == WordMode::End {
                        word.end
                    } else {
                        word.start
                    }
            } else if column > 0 {
                doc.line_start_byte(line).unwrap()
            } else {
                line_end(doc, line - 1)?
            };
            Ok(Some(start..byte))
        }
        Direction::Right => {
            if whitespace_heuristics {
                let n = w.text[w.cursor..]
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .count();
                if n > 0 {
                    if w.cursor + n == w.text.len() && w.right_clipped {
                        return Err(Error::ScanLimit);
                    }
                    return Ok(Some(byte..byte + n));
                }
            }
            let mut next = w.next(w.cursor, options)?;
            if mode != WordMode::End {
                if let Some(word) = next.filter(|k| w.cursor >= k.start) {
                    next = w.next(word.end, options)?;
                }
            }
            let end = if let Some(word) = next {
                w.base
                    + if mode == WordMode::End {
                        word.end
                    } else {
                        word.start
                    }
            } else if column < length || line + 1 == doc.line_count() {
                line_end(doc, line)?
            } else {
                let next = Window::at(doc, line + 1, 0)?;
                if let Some(word) = next.next(0, options)? {
                    next.base + word.start
                } else {
                    line_end(doc, line + 1)?
                }
            };
            Ok(Some(byte..end))
        }
    }
}
pub fn delete_word(
    doc: &mut Document,
    sel: Selection,
    direction: Direction,
    mode: WordMode,
    whitespace_heuristics: bool,
    options: Options<'_>,
) -> Result<Selection, Error> {
    let Some(range) = delete_word_range(doc, sel, direction, mode, whitespace_heuristics, options)?
    else {
        return Ok(sel);
    };
    let start = range.start;
    doc.replace_bytes(range, "")?;
    let caret = if matches!(
        doc.byte_to_position(start),
        Err(EditError::InsideLineEnding)
    ) {
        start + 1
    } else {
        start
    };
    Ok(Selection::caret(caret))
}
