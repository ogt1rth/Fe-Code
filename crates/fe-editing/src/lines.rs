// Based on Microsoft's Code-OSS shiftCommand.ts and lineCommentCommand.ts.
// See LICENSE-Code-OSS.txt and README.md for exact upstream revision and scope.
use crate::{EditResult, Error, Language, Selection, MAX_COMMAND_BYTES, MAX_COMMAND_LINES};
use fe_buffer::Document;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndentOptions {
    pub tab_size: usize,
    pub indent_size: usize,
    pub insert_spaces: bool,
    pub use_tab_stops: bool,
}
impl Default for IndentOptions {
    fn default() -> Self {
        Self {
            tab_size: 4,
            indent_size: 4,
            insert_spaces: true,
            use_tab_stops: true,
        }
    }
}
impl IndentOptions {
    fn valid(self) -> bool {
        (1..=32).contains(&self.tab_size) && (1..=32).contains(&self.indent_size)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommentOptions {
    /// Code-OSS normalizes insertion points using indentSize.
    pub indent_size: usize,
    pub insert_space: bool,
    pub ignore_empty_lines: bool,
}
impl Default for CommentOptions {
    fn default() -> Self {
        Self {
            indent_size: 4,
            insert_space: true,
            ignore_empty_lines: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentMode {
    Toggle,
    Add,
    Remove,
}
#[derive(Debug, Clone, Copy)]
pub struct CommentSpec<'a> {
    pub marker: &'a str,
    pub no_indent: bool,
}
#[derive(Debug)]
struct Line {
    start: usize,
    text: String,
}
struct Lines {
    items: Vec<Line>,
}
fn selected_lines(doc: &Document, selection: Selection) -> Result<Lines, Error> {
    selection.validate(doc)?;
    let range = selection.range();
    let start = doc.byte_to_position(range.start)?.line;
    let end_pos = doc.byte_to_position(range.end)?;
    let end = if start < end_pos.line && end_pos.utf16_column == 0 {
        end_pos.line - 1
    } else {
        end_pos.line
    };
    let count = end - start + 1;
    let first = doc.line_start_byte(start).ok_or(Error::Limit)?;
    let last = doc.line_start_byte(end + 1).unwrap_or(doc.len_bytes());
    if count > MAX_COMMAND_LINES || last - first > MAX_COMMAND_BYTES {
        return Err(Error::Limit);
    }
    let items = (start..=end)
        .map(|line| {
            Ok(Line {
                start: doc.line_start_byte(line).ok_or(Error::Limit)?,
                text: doc.line_text(line).ok_or(Error::Limit)?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Lines { items })
}
fn leading(text: &str) -> usize {
    text.as_bytes()
        .iter()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count()
}
fn next_column(col: usize, b: u8, size: usize) -> usize {
    if b == b'\t' {
        col + size - col % size
    } else {
        col + 1
    }
}
fn visible_column(leading: &str, size: usize) -> usize {
    leading.bytes().fold(0, |col, b| next_column(col, b, size))
}
struct Change {
    range: Range<usize>,
    insert: String,
}
#[derive(Default)]
struct Changes {
    edits: Vec<Change>,
    added: usize,
}
impl Changes {
    fn push(&mut self, range: Range<usize>, insert: String) -> Result<(), Error> {
        self.added = self.added.checked_add(insert.len()).ok_or(Error::Limit)?;
        if self.added > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        self.edits.push(Change { range, insert });
        Ok(())
    }
    fn repeat(&mut self, range: Range<usize>, token: char, count: usize) -> Result<(), Error> {
        if self.added.saturating_add(count) > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        self.push(range, token.to_string().repeat(count))
    }
    /// Transform caret positions as one tracked selection. A nonempty selection's
    /// sorted start sticks to text following inserts, sorted end to preceding
    /// text. Shift commands can additionally preserve the original start column.
    fn map_offset(&self, offset: usize, right: bool) -> usize {
        let mut delta = 0isize;
        for edit in &self.edits {
            let r = &edit.range;
            if offset < r.start {
                break;
            }
            if offset > r.end || offset == r.end && !r.is_empty() {
                delta += edit.insert.len() as isize - r.len() as isize;
                continue;
            }
            let within = if r.is_empty() {
                if right {
                    edit.insert.len()
                } else {
                    0
                }
            } else {
                (offset - r.start).min(edit.insert.len())
            };
            return r.start.saturating_add_signed(delta) + within;
        }
        offset.saturating_add_signed(delta)
    }
    fn commit(
        self,
        doc: &mut Document,
        selected: Selection,
        preserve_start: Option<usize>,
        force_caret: Option<usize>,
    ) -> Result<EditResult, Error> {
        if self.edits.is_empty() {
            return Ok(EditResult {
                selection: selected,
                changed: false,
            });
        }
        let range = selected.range();
        let mut start = self.map_offset(range.start, true);
        let end = self.map_offset(range.end, selected.is_empty());
        if let Some(cap) = preserve_start {
            start = start.min(cap);
        }
        let mapped = force_caret.map_or_else(
            || selected.with_ordered(start, end.max(start)),
            Selection::caret,
        );
        let from = self.edits.first().unwrap().range.start;
        let to = self.edits.last().unwrap().range.end;
        if to - from > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        let old = doc.text_in_bytes(from..to)?;
        let removed = self.edits.iter().map(|e| e.range.len()).sum::<usize>();
        let expected = old
            .len()
            .checked_sub(removed)
            .and_then(|n| n.checked_add(self.added))
            .ok_or(Error::Limit)?;
        if expected > MAX_COMMAND_BYTES
            || doc.len_bytes() - old.len() + expected > crate::MAX_DOCUMENT_BYTES
        {
            return Err(Error::Limit);
        }
        let mut output = String::with_capacity(expected);
        let mut p = from;
        for change in self.edits {
            output.push_str(&old[p - from..change.range.start - from]);
            output.push_str(&change.insert);
            p = change.range.end;
        }
        output.push_str(&old[p - from..]);
        let changed = doc.replace_bytes(from..to, &output)?;
        // All replacements operate on ASCII prefixes and preserve original EOL.
        // As a defensive postcondition, both remapped carets remain legal.
        debug_assert!(mapped.validate(doc).is_ok());
        Ok(EditResult {
            selection: if changed { mapped } else { selected },
            changed,
        })
    }
}
pub fn indent(
    doc: &mut Document,
    selection: Selection,
    opts: IndentOptions,
) -> Result<EditResult, Error> {
    shift(doc, selection, opts, false)
}
pub fn outdent(
    doc: &mut Document,
    selection: Selection,
    opts: IndentOptions,
) -> Result<EditResult, Error> {
    shift(doc, selection, opts, true)
}
fn shift(
    doc: &mut Document,
    selection: Selection,
    opts: IndentOptions,
    unshift: bool,
) -> Result<EditResult, Error> {
    if !opts.valid() {
        return Err(Error::InvalidOptions);
    }
    let lines = selected_lines(doc, selection)?;
    let range = selection.range();
    let mut edits = Changes::default();
    let mut preserve_start = None;
    let mut force_caret = None;
    for (i, line) in lines.items.iter().enumerate() {
        if line.text.is_empty() && (unshift || lines.items.len() != 1) {
            continue;
        }
        let indent_end = leading(&line.text);
        if unshift && indent_end == 0 {
            continue;
        }
        let (end, token, count) = if opts.use_tab_stops {
            let col = visible_column(&line.text[..indent_end], opts.tab_size);
            let size = if opts.insert_spaces {
                opts.indent_size
            } else {
                opts.tab_size
            };
            let desired = if unshift {
                col.saturating_sub(1) / size * size
            } else {
                (col / size + 1) * size
            };
            (
                indent_end,
                if opts.insert_spaces { ' ' } else { '\t' },
                if opts.insert_spaces {
                    desired
                } else {
                    desired / size
                },
            )
        } else if unshift {
            let limit = indent_end.min(opts.indent_size);
            let amount = line.text.as_bytes()[..limit]
                .iter()
                .position(|&c| c == b'\t')
                .map_or(limit, |p| p + 1);
            (amount, ' ', 0)
        } else {
            (
                0,
                if opts.insert_spaces { ' ' } else { '\t' },
                if opts.insert_spaces {
                    opts.indent_size
                } else {
                    1
                },
            )
        };
        if i == 0 && !selection.is_empty() && range.start <= line.start + end {
            preserve_start = Some(range.start);
        }
        if selection.is_empty() && opts.use_tab_stops && indent_end == line.text.len() {
            force_caret = Some(line.start + count);
        }
        // If normalization yields identical prefix this line has no edit.
        let same =
            line.text[..end].len() == count && line.text[..end].bytes().all(|b| b == token as u8);
        if !same {
            edits.repeat(line.start..line.start + end, token, count)?;
        }
    }
    edits.commit(doc, selection, preserve_start, force_caret)
}

pub fn toggle_line_comment(
    doc: &mut Document,
    selection: Selection,
    lang: Language,
    opts: CommentOptions,
) -> Result<EditResult, Error> {
    let marker = match lang {
        Language::Rust
        | Language::JavaScript
        | Language::TypeScript
        | Language::Tsx
        | Language::Json => "//",
        Language::Python => "#",
        Language::Plain => return Err(Error::UnsupportedLanguage),
    };
    line_comment(
        doc,
        selection,
        CommentSpec {
            marker,
            no_indent: false,
        },
        opts,
        CommentMode::Toggle,
    )
}
fn marker_at(text: &str, offset: usize, marker: &str) -> bool {
    text.as_bytes()
        .get(offset..offset + marker.len())
        .is_some_and(|b| b.eq_ignore_ascii_case(marker.as_bytes()))
}
pub fn line_comment(
    doc: &mut Document,
    selection: Selection,
    spec: CommentSpec<'_>,
    opts: CommentOptions,
    mode: CommentMode,
) -> Result<EditResult, Error> {
    if !(1..=32).contains(&opts.indent_size)
        || spec.marker.is_empty()
        || spec.marker.len() > 32
        || !spec
            .marker
            .bytes()
            .all(|b| b.is_ascii_graphic() || b == b' ')
        || spec.marker.trim().is_empty()
    {
        return Err(Error::InvalidOptions);
    }
    let lines = selected_lines(doc, selection)?;
    let only_whitespace = lines
        .items
        .iter()
        .all(|line| leading(&line.text) == line.text.len());
    let ignore_blank = opts.ignore_empty_lines && !(only_whitespace && mode == CommentMode::Toggle);
    let remove = match mode {
        CommentMode::Add => false,
        CommentMode::Remove => true,
        CommentMode::Toggle => {
            !only_whitespace
                && lines
                    .items
                    .iter()
                    .filter(|line| leading(&line.text) < line.text.len())
                    .all(|line| {
                        let at = if spec.no_indent {
                            0
                        } else {
                            leading(&line.text)
                        };
                        marker_at(&line.text, at, spec.marker)
                    })
        }
    };
    let mut changes = Changes::default();
    if remove {
        for line in &lines.items {
            let at = if spec.no_indent {
                0
            } else {
                leading(&line.text)
            };
            let ws = leading(&line.text) == line.text.len();
            if ignore_blank && ws {
                continue;
            }
            if !marker_at(&line.text, at, spec.marker) {
                continue;
            }
            let end = at + spec.marker.len();
            let space = opts.insert_space
                && !spec.marker.ends_with(' ')
                && line.text.as_bytes().get(end) == Some(&b' ');
            changes.push(
                line.start + at..line.start + end + usize::from(space),
                String::new(),
            )?;
        }
    } else {
        let relevant = |line: &Line| !ignore_blank || leading(&line.text) < line.text.len();
        let min = lines
            .items
            .iter()
            .filter(|line| relevant(line))
            .map(|line| {
                if spec.no_indent {
                    0
                } else {
                    visible_column(&line.text[..leading(&line.text)], opts.indent_size)
                }
            })
            .min();
        if let Some(min) = min {
            let target = min / opts.indent_size * opts.indent_size;
            for line in lines.items.iter().filter(|line| relevant(line)) {
                let mut at = 0;
                let mut col = 0;
                for b in line.text.as_bytes()[..leading(&line.text)].iter().copied() {
                    if col >= target {
                        break;
                    }
                    let next = next_column(col, b, opts.indent_size);
                    if next > target {
                        break;
                    }
                    col = next;
                    at += 1;
                }
                let mut token = spec.marker.to_owned();
                if opts.insert_space && !token.ends_with(' ') {
                    token.push(' ');
                }
                changes.push(line.start + at..line.start + at, token)?;
            }
        }
    }
    changes.commit(doc, selection, None, None)
}
