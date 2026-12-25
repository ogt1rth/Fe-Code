//! Fe Code multi-selection core. Grouping and occurrence semantics adapted from
//! the pinned MIT Code-OSS cursor collection and multicursor controller.
//! No UI, filesystem, clipboard or command execution; checked UTF-8 byte positions.
#![forbid(unsafe_code)]
use fe_buffer::{Document, EditError};
use fe_find::{Finder, Options};
use std::{fmt, ops::Range};

pub const MAX_CURSORS: usize = 1024;
// Both removed/inserted span <= 4 MiB, guaranteeing fe-buffer's normal
// 16 MiB history byte budget can record the whole transaction.
pub const MAX_GROUP_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_OCCURRENCE_BYTES: usize = fe_find::MAX_TEXT_BYTES;
const WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

#[derive(Debug)]
pub enum Error {
    Buffer(EditError),
    Find(fe_find::Error),
    Empty,
    TooManyCursors,
    StaleSelections,
    GroupTooLarge,
    ReplacementCount,
    OccurrenceLimit,
}
impl From<EditError> for Error {
    fn from(e: EditError) -> Self {
        Self::Buffer(e)
    }
}
impl From<fe_find::Error> for Error {
    fn from(e: fe_find::Error) -> Self {
        Self::Find(e)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Buffer(e) => e.fmt(f),
            Self::Find(e) => e.fmt(f),
            Self::Empty => f.write_str("a primary cursor is required"),
            Self::TooManyCursors => write!(f, "at most {MAX_CURSORS} cursors are supported"),
            Self::StaleSelections => {
                f.write_str("document changed; refresh selections before editing")
            }
            Self::GroupTooLarge => {
                write!(f, "multi-cursor edit span exceeds {MAX_GROUP_BYTES} bytes")
            }
            Self::ReplacementCount => f.write_str("replacement count does not match cursor count"),
            Self::OccurrenceLimit => {
                f.write_str("occurrence document or result exceeds search limits")
            }
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// Where selection began. May be greater than cursor.
    pub anchor: usize,
    /// Active end of the selection.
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
    pub fn is_empty(self) -> bool {
        self.anchor == self.cursor
    }
    pub fn is_forward(self) -> bool {
        self.anchor <= self.cursor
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
    fn oriented(range: Range<usize>, forward: bool) -> Self {
        if forward {
            Self::new(range.start, range.end)
        } else {
            Self::new(range.end, range.start)
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OccurrenceOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub wrap: bool,
}
impl Default for OccurrenceOptions {
    fn default() -> Self {
        Self {
            match_case: false,
            whole_word: false,
            wrap: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccurrenceChange {
    Unchanged,
    ExpandedWords,
    Added,
}
/// A grouped edit's before/after selection snapshots for the workbench's
/// bounded per-document undo-caret history. Text undo/redo is owned by Document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditReceipt {
    pub changed: bool,
    pub document_instance: u64,
    pub before_revision: u64,
    pub after_revision: u64,
    pub before: Vec<Selection>,
    pub after: Vec<Selection>,
}
/// Primary first, other cursors in creation order, normalized nonoverlapping.
/// Bound to one particular Document instance. An external edit,
/// including undo+redo back to the same revision, requires a new set() call.
#[derive(Debug, Clone)]
pub struct SelectionSet {
    selections: Vec<Selection>,
    instance: u64,
    revision: u64,
    epoch: u64,
    // A first invocation at a lone caret chooses a case-sensitive whole word;
    // subsequent occurrence invocations maintain that search mode.
    word_session: bool,
}
impl SelectionSet {
    pub fn new(doc: &Document, selections: Vec<Selection>) -> Result<Self, Error> {
        validate(doc, &selections)?;
        Ok(Self {
            selections: normalize(selections),
            instance: doc.instance_id(),
            revision: doc.revision(),
            epoch: doc.change_epoch(),
            word_session: false,
        })
    }
    pub fn selections(&self) -> &[Selection] {
        &self.selections
    }
    pub fn primary(&self) -> Selection {
        self.selections[0]
    }
    pub fn len(&self) -> usize {
        self.selections.len()
    }
    // By invariant a set is never empty, but callers can use the collection API.
    pub fn is_empty(&self) -> bool {
        self.selections.is_empty()
    }
    pub fn is_current(&self, doc: &Document) -> bool {
        self.instance == doc.instance_id()
            && self.revision == doc.revision()
            && self.epoch == doc.change_epoch()
    }
    pub fn set(&mut self, doc: &Document, selections: Vec<Selection>) -> Result<(), Error> {
        let next = Self::new(doc, selections)?;
        *self = next;
        Ok(())
    }
    pub fn add(&mut self, doc: &Document, selection: Selection) -> Result<bool, Error> {
        self.check(doc)?;
        selection.validate(doc)?;
        if self.len() >= MAX_CURSORS {
            return Err(Error::TooManyCursors);
        }
        let mut next = self.selections.clone();
        next.push(selection);
        let next = normalize(next);
        let changed = next != self.selections;
        self.selections = next;
        self.word_session = false;
        Ok(changed)
    }
    pub fn retain_primary(&mut self) {
        self.selections.truncate(1);
        self.word_session = false;
    }
    fn check(&self, doc: &Document) -> Result<(), Error> {
        if !self.is_current(doc) {
            return Err(Error::StaleSelections);
        }
        validate(doc, &self.selections)
    }
    pub fn select_next(
        &mut self,
        doc: &Document,
        options: OccurrenceOptions,
    ) -> Result<OccurrenceChange, Error> {
        self.occurrence(doc, options, false)
    }
    pub fn select_previous(
        &mut self,
        doc: &Document,
        options: OccurrenceOptions,
    ) -> Result<OccurrenceChange, Error> {
        self.occurrence(doc, options, true)
    }
    fn occurrence(
        &mut self,
        doc: &Document,
        mut options: OccurrenceOptions,
        backwards: bool,
    ) -> Result<OccurrenceChange, Error> {
        self.check(doc)?;
        if doc.len_bytes() > MAX_OCCURRENCE_BYTES {
            return Err(Error::OccurrenceLimit);
        }
        let text = doc.to_string();
        if self.selections.iter().any(|s| s.is_empty()) {
            let single = self.len() == 1;
            let expanded = self
                .selections
                .iter()
                .map(|&s| {
                    if s.is_empty() {
                        Ok(word_at(&text, s.cursor)?.map_or(s, |r| Selection::oriented(r, true)))
                    } else {
                        Ok(s)
                    }
                })
                .collect::<Result<Vec<_>, Error>>()?;
            let next = normalize(expanded);
            let changed = next != self.selections;
            if changed {
                self.selections = next;
                self.word_session = single;
                return Ok(OccurrenceChange::ExpandedWords);
            }
            return Ok(OccurrenceChange::Unchanged);
        }
        if self.word_session {
            options.whole_word = true;
            options.match_case = true;
        }
        let query = &text[self.primary().range()];
        let finder = Finder::new(
            query,
            Options {
                regex: false,
                match_case: options.match_case,
                whole_word: options.whole_word,
                wrap: options.wrap,
            },
        )?;
        // Keep arbitrary mixed explicit selections intact, instead of guessing
        // that their primary selected text represents the rest of them.
        for s in &self.selections[1..] {
            let selected = &text[s.range()];
            if !finder
                .find_next(selected, 0, None)?
                .is_some_and(|m| m.bytes == (0..selected.len()))
            {
                return Ok(OccurrenceChange::Unchanged);
            }
        }
        let hits = finder.find_all(&text)?;
        if hits.truncated {
            return Err(Error::OccurrenceLimit);
        }
        let last = self
            .selections
            .last()
            .expect("primary cursor exists")
            .range();
        // Candidate ranges must not overlap any already-selected bytes. Use
        // sorted intervals and binary search, not O(cursors × matches).
        let mut used = self
            .selections
            .iter()
            .map(|s| s.range())
            .collect::<Vec<_>>();
        used.sort_unstable_by_key(|r| r.start);
        let available = |r: &Range<usize>| {
            let i = used.partition_point(|old| old.end <= r.start);
            used.get(i).is_none_or(|old| old.start >= r.end)
        };
        let mut ordered = hits
            .matches
            .iter()
            .filter(|m| available(&m.bytes))
            .map(|m| &m.bytes);
        // Two bounded passes for wrap rather than searching from a duplicate.
        let next = if backwards {
            ordered
                .clone()
                .rev()
                .find(|r| r.end <= last.start)
                .or_else(|| options.wrap.then(|| ordered.next_back()).flatten())
        } else {
            ordered
                .clone()
                .find(|r| r.start >= last.end)
                .or_else(|| options.wrap.then(|| ordered.next()).flatten())
        };
        let Some(range) = next.cloned() else {
            return Ok(OccurrenceChange::Unchanged);
        };
        if self.len() >= MAX_CURSORS {
            return Err(Error::TooManyCursors);
        }
        let selection = Selection::oriented(range, true);
        selection.validate(doc)?;
        self.selections.push(selection);
        Ok(OccurrenceChange::Added)
    }

    /// Select all literal occurrences using the primary selection (or current
    /// word at the primary caret). Preserve the primary identity where the
    /// global match stream contains that range, then append in document order.
    pub fn select_all(
        &mut self,
        doc: &Document,
        mut options: OccurrenceOptions,
    ) -> Result<OccurrenceChange, Error> {
        self.check(doc)?;
        if doc.len_bytes() > MAX_OCCURRENCE_BYTES {
            return Err(Error::OccurrenceLimit);
        }
        let text = doc.to_string();
        let mut primary = self.primary();
        if primary.is_empty() {
            let Some(range) = word_at(&text, primary.cursor)? else {
                return Ok(OccurrenceChange::Unchanged);
            };
            primary = Selection::oriented(range, true);
            options.match_case = true;
            options.whole_word = true;
        }
        let finder = Finder::new(
            &text[primary.range()],
            Options {
                regex: false,
                match_case: options.match_case,
                whole_word: options.whole_word,
                wrap: true,
            },
        )?;
        let hits = finder.find_all(&text)?;
        if hits.truncated || hits.matches.len() > MAX_CURSORS {
            return Err(Error::TooManyCursors);
        }
        let mut next = vec![primary];
        let span = primary.range();
        for m in hits.matches {
            // Preserve the selected primary even if its partial occurrence
            // overlaps a leftmost non-overlapping match from the search.
            if m.bytes.end <= span.start || m.bytes.start >= span.end {
                let s = Selection::oriented(m.bytes, true);
                s.validate(doc)?;
                next.push(s);
            }
        }
        if next.len() > MAX_CURSORS {
            return Err(Error::TooManyCursors);
        }
        let changed = next != self.selections;
        let expanded = next.len() == 1 && self.primary().is_empty();
        self.selections = next;
        self.word_session = false;
        Ok(if !changed {
            OccurrenceChange::Unchanged
        } else if expanded {
            OccurrenceChange::ExpandedWords
        } else {
            OccurrenceChange::Added
        })
    }

    /// Same inserted text at every selected range/caret.
    pub fn replace_all(&mut self, doc: &mut Document, text: &str) -> Result<EditReceipt, Error> {
        self.check(doc)?;
        let ranges = self.selections.clone();
        apply_group(self, doc, &ranges, &vec![text; ranges.len()])
    }
    /// Multi-cursor paste pieces are distributed by document order, not cursor
    /// creation order (Code-OSS #2205). Explicit pieces must match cursor count.
    pub fn paste_in_document_order(
        &mut self,
        doc: &mut Document,
        text: &[&str],
    ) -> Result<EditReceipt, Error> {
        self.check(doc)?;
        if text.len() != self.len() {
            return Err(Error::ReplacementCount);
        }
        let ranges = self.selections.clone();
        let mut order = (0..ranges.len()).collect::<Vec<_>>();
        order.sort_unstable_by_key(|&i| ranges[i].range().start);
        let mut by_cursor = vec![""; ranges.len()];
        for (i, value) in order.into_iter().zip(text.iter().copied()) {
            by_cursor[i] = value;
        }
        apply_group(self, doc, &ranges, &by_cursor)
    }
    pub fn delete_backward(&mut self, doc: &mut Document) -> Result<EditReceipt, Error> {
        self.delete(doc, true)
    }
    pub fn delete_forward(&mut self, doc: &mut Document) -> Result<EditReceipt, Error> {
        self.delete(doc, false)
    }
    fn delete(&mut self, doc: &mut Document, backwards: bool) -> Result<EditReceipt, Error> {
        self.check(doc)?;
        let mut expanded = self.selections.clone();
        for sel in &mut expanded {
            if !sel.is_empty() {
                continue;
            }
            let ch = doc.byte_to_char(sel.cursor)?;
            // Carets from a mouse click or programmatic selection can be
            // inside a cluster, not just at its edge. Pick *both* boundaries
            // before normalization so coincident expansions merge once.
            let (lo, hi) = if backwards && ch > 0 {
                let lo = doc.previous_grapheme(ch)?;
                (lo, doc.next_grapheme(lo)?)
            } else if !backwards && ch < doc.len_chars() {
                let hi = doc.next_grapheme(ch)?;
                (doc.previous_grapheme(hi)?, hi)
            } else {
                continue;
            };
            let lo = doc.char_to_byte(lo)?;
            let hi = doc.char_to_byte(hi)?;
            *sel = if backwards { Selection::new(hi, lo) } else { Selection::new(lo, hi) };
        }
        let expanded = normalize(expanded);
        apply_group(self, doc, &expanded, &vec![""; expanded.len()])
    }
}
fn validate(doc: &Document, selections: &[Selection]) -> Result<(), Error> {
    if selections.is_empty() {
        return Err(Error::Empty);
    }
    if selections.len() > MAX_CURSORS {
        return Err(Error::TooManyCursors);
    }
    for &s in selections {
        s.validate(doc)?;
    }
    Ok(())
}
/// Port of CursorCollection.normalize's ordered-range overlap rules:
/// touch if one is collapsed; nonempty ranges must genuinely overlap.
/// Earliest cursor identity survives. The most recently added overlapping
/// cursor contributes direction, otherwise preserve the winner direction.
fn normalize(selections: Vec<Selection>) -> Vec<Selection> {
    if selections.len() < 2 {
        return selections;
    }
    let latest = selections.len() - 1;
    let mut order = selections.into_iter().enumerate().collect::<Vec<_>>();
    order.sort_unstable_by_key(|(i, s)| (s.range().start, s.range().end, *i));
    let mut merged: Vec<(usize, Selection, bool)> = vec![];
    for (id, selection) in order {
        if let Some((prev_id, prev, includes_latest)) = merged.last_mut() {
            let a = prev.range();
            let b = selection.range();
            let intersects = if prev.is_empty() || selection.is_empty() {
                b.start <= a.end
            } else {
                b.start < a.end
            };
            if intersects {
                let forward = if id == latest {
                    selection.is_forward()
                } else if *includes_latest || *prev_id < id {
                    prev.is_forward()
                } else {
                    selection.is_forward()
                };
                *prev = Selection::oriented(a.start.min(b.start)..a.end.max(b.end), forward);
                *prev_id = (*prev_id).min(id);
                *includes_latest |= id == latest;
                continue;
            }
        }
        merged.push((id, selection, id == latest));
    }
    merged.sort_unstable_by_key(|(id, _, _)| *id);
    merged.into_iter().map(|(_, sel, _)| sel).collect()
}
fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n') || WORD_SEPARATORS.contains(c)
}
fn word_at(text: &str, byte: usize) -> Result<Option<Range<usize>>, Error> {
    // A huge unbroken line must not be scanned once for every caret.
    // The selected word must fit the reusable find engine's query bound.
    let mut start = byte;
    let mut end = byte;
    for ch in text[..byte].chars().rev().take_while(|c| !is_separator(*c)) {
        start -= ch.len_utf8();
        if end - start > fe_find::MAX_PATTERN_BYTES {
            return Err(Error::OccurrenceLimit);
        }
    }
    for ch in text[byte..].chars().take_while(|c| !is_separator(*c)) {
        end += ch.len_utf8();
        if end - start > fe_find::MAX_PATTERN_BYTES {
            return Err(Error::OccurrenceLimit);
        }
    }
    Ok((start != end).then_some(start..end))
}

fn apply_group(
    set: &mut SelectionSet,
    doc: &mut Document,
    selections: &[Selection],
    replacements: &[&str],
) -> Result<EditReceipt, Error> {
    validate(doc, selections)?;
    let before_revision = doc.revision();
    let before = set.selections.clone();
    debug_assert_eq!(selections.len(), replacements.len());
    let mut order = (0..selections.len()).collect::<Vec<_>>();
    order.sort_unstable_by_key(|&i| selections[i].range().start);
    let start = selections[order[0]].range().start;
    let end = selections[*order.last().unwrap()].range().end;
    if end - start > MAX_GROUP_BYTES {
        return Err(Error::GroupTooLarge);
    }
    // Preflight all allocations and all original ranges before mutating.
    let mut size = end - start;
    for (s, r) in selections.iter().zip(replacements) {
        size = size
            .checked_sub(s.range().len())
            .ok_or(Error::GroupTooLarge)?;
        size = size.checked_add(r.len()).ok_or(Error::GroupTooLarge)?;
    }
    if size > MAX_GROUP_BYTES {
        return Err(Error::GroupTooLarge);
    }
    let old = doc.text_in_bytes(start..end)?;
    let mut inserted = String::with_capacity(size);
    let mut last = start;
    let mut after = vec![Selection::caret(0); selections.len()];
    for i in order {
        let r = selections[i].range();
        inserted.push_str(&old[last - start..r.start - start]);
        inserted.push_str(replacements[i]);
        after[i] = Selection::caret(start + inserted.len());
        last = r.end;
    }
    inserted.push_str(&old[last - start..]);
    let changed = doc.replace_bytes(start..end, &inserted)?;
    // The only possible newly-invalid caret is between CR and LF when
    // adjacent replacements synthesize a line break. Snap past its LF.
    for s in &mut after {
        if matches!(
            doc.byte_to_position(s.cursor),
            Err(EditError::InsideLineEnding)
        ) {
            *s = Selection::caret(s.cursor + 1);
        }
    }
    set.selections = normalize(after);
    set.revision = doc.revision();
    set.epoch = doc.change_epoch();
    set.word_session = false;
    Ok(EditReceipt {
        changed,
        document_instance: doc.instance_id(),
        before_revision,
        after_revision: set.revision,
        before,
        after: set.selections.clone(),
    })
}
