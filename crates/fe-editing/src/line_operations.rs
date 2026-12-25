//! Whole-line actions adapted from pinned MIT Code-OSS linesOperations.
//! All requested ranges are validated and grouped into one bounded document
//! replacement. Selection columns use UTF-16 at the model boundary.
use super::{Error, Selection, MAX_COMMAND_BYTES, MAX_COMMAND_LINES, MAX_DOCUMENT_BYTES};
use fe_buffer::{Document, EditError, Position};
use std::{collections::BTreeSet, ops::Range};

const MAX_LINE_SELECTIONS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEditResult {
    /// Selections returned in action order; delete-lines uses source document
    /// operation order after merging overlapping/adjacent logical line spans.
    pub selections: Vec<Selection>,
    pub changed: bool,
}

#[derive(Clone, Copy, Debug)]
struct SelectedLines {
    start: usize,
    end: usize,
    cursor: Position,
}
fn selected_lines(doc: &Document, selection: Selection) -> Result<SelectedLines, Error> {
    let anchor = doc.byte_to_position(selection.anchor)?;
    let cursor = doc.byte_to_position(selection.cursor)?;
    let (first, last) = if selection.anchor <= selection.cursor {
        (anchor, cursor)
    } else {
        (cursor, anchor)
    };
    let end_at_next_start = first.line < last.line && last.utf16_column == 0;
    Ok(SelectedLines {
        start: first.line,
        end: last.line - usize::from(end_at_next_start),
        cursor,
    })
}
fn check_limits(doc: &Document, selections: &[Selection]) -> Result<(), Error> {
    if doc.len_bytes() > MAX_DOCUMENT_BYTES || selections.len() > MAX_LINE_SELECTIONS {
        return Err(Error::Limit);
    }
    Ok(())
}
fn line_start(doc: &Document, line: usize) -> Result<usize, Error> {
    doc.line_start_byte(line)
        .ok_or(EditError::OutOfBounds.into())
}
fn line_end(doc: &Document, line: usize) -> Result<usize, Error> {
    let start = doc.line_start_char(line).ok_or(EditError::OutOfBounds)?;
    let count = doc.line_chars(line).ok_or(EditError::OutOfBounds)?;
    Ok(doc.char_to_byte(start + count)?)
}
fn at_clamped_column(doc: &Document, line: usize, column: usize) -> Result<usize, Error> {
    let max = doc.byte_to_position(line_end(doc, line)?)?.utf16_column;
    let col = column.min(max);
    match doc.position_to_byte(Position {
        line,
        utf16_column: col,
    }) {
        // The former active column can land within a surrogate on the newly
        // selected line. Snap to its beginning, never split UTF-8.
        Err(EditError::InsideCodepoint) => Ok(doc.position_to_byte(Position {
            line,
            utf16_column: col - 1,
        })?),
        other => Ok(other?),
    }
}
struct LineReplacement {
    range: Range<usize>,
    text: String,
}
/// Commit only after bounds, ordering and size are known. The unchanged
/// material between disjoint operations is copied once from the rope, not the
/// entire document; the existing bounded history records a single undo.
fn apply_edits(doc: &mut Document, edits: &[LineReplacement]) -> Result<bool, Error> {
    if edits.is_empty() {
        return Ok(false);
    }
    let span = edits[0].range.start..edits.last().unwrap().range.end;
    if span.end < span.start || span.len() > MAX_COMMAND_BYTES {
        return Err(Error::Limit);
    }
    let mut output_size = span.len();
    let mut last = span.start;
    for e in edits {
        if e.range.start < last || e.range.end < e.range.start || e.range.end > span.end {
            return Err(EditError::ReversedRange.into());
        }
        // Exact checked scalar/CRLF endpoints before any mutation.
        doc.byte_to_position(e.range.start)?;
        doc.byte_to_position(e.range.end)?;
        output_size = output_size
            .checked_sub(e.range.len())
            .and_then(|n| n.checked_add(e.text.len()))
            .ok_or(Error::Limit)?;
        last = e.range.end;
    }
    if output_size > MAX_COMMAND_BYTES
        || doc
            .len_bytes()
            .checked_sub(span.len())
            .and_then(|n| n.checked_add(output_size))
            .is_none_or(|n| n > MAX_DOCUMENT_BYTES)
    {
        return Err(Error::Limit);
    }
    let old = doc.text_in_bytes(span.clone())?;
    let mut result = String::with_capacity(output_size);
    last = span.start;
    for e in edits {
        result.push_str(&old[last - span.start..e.range.start - span.start]);
        result.push_str(&e.text);
        last = e.range.end;
    }
    result.push_str(&old[last - span.start..]);
    Ok(doc.replace_bytes(span, &result)?)
}
fn valid_caret_after_edit(doc: &Document, byte: usize) -> usize {
    // Mixed bare-CR and LF can become a CRLF after removing intervening rows.
    // Both original scalar endpoints were valid, but a new interior caret
    // must snap past the newly joined LF.
    if matches!(doc.byte_to_position(byte), Err(EditError::InsideLineEnding)) {
        byte + 1
    } else {
        byte
    }
}

/// Explicit Trim Trailing Whitespace: remove trailing ASCII spaces and tabs
/// throughout the document, including on cursor lines. Remap each endpoint to
/// its surviving content, preserving input order and selection direction.
pub fn trim_trailing_whitespace(
    doc: &mut Document,
    selections: &[Selection],
) -> Result<LineEditResult, Error> {
    check_limits(doc, selections)?;
    for s in selections {
        s.validate(doc)?;
    }
    let mut edits = Vec::new();
    let mut removed = vec![0];
    let mut run_start = None;
    let mut previous = None;
    let mut follows_cr = false;
    // A final synthetic line ending flushes whitespace on an unterminated line.
    let bytes = doc.chunks().flat_map(str::bytes).chain(std::iter::once(b'\n'));
    for (i, byte) in bytes.enumerate() {
        match byte {
            b' ' | b'\t' if run_start.is_none() => {
                run_start = Some(i);
                follows_cr = previous == Some(b'\r');
            }
            b' ' | b'\t' => {}
            b'\r' | b'\n' => {
                if let Some(start) = run_start.take() {
                    if edits.len() == MAX_COMMAND_LINES {
                        return Err(Error::Limit);
                    }
                    // In a mixed-EOL file, trimming "\r  \n" would merge two
                    // logical line endings. Upgrade the right LF to CRLF.
                    let separator = if follows_cr && byte == b'\n' && i < doc.len_bytes() {
                        "\r"
                    } else {
                        ""
                    };
                    removed.push(removed[edits.len()] + (i - start) - separator.len());
                    edits.push(LineReplacement {
                        range: start..i,
                        text: separator.into(),
                    });
                }
            }
            _ => run_start = None,
        }
        previous = Some(byte);
    }
    let map = |byte: usize| {
        let i = edits.partition_point(|e| e.range.end < byte);
        let clamped = edits.get(i).map_or(byte, |e| byte.min(e.range.start));
        clamped - removed[i]
    };
    let mapped = selections.iter().map(|s| Selection {
        anchor: map(s.anchor),
        cursor: map(s.cursor),
    }).collect();
    let changed = apply_edits(doc, &edits)?;
    Ok(LineEditResult {
        selections: finish_selections(doc, mapped),
        changed,
    })
}

/// Delete all touched logical lines. Like Code-OSS DeleteLinesAction, an
/// ordered multiline selection ending at column zero excludes its final row;
/// removing the last block also removes the preceding line ending. Adjacent
/// and overlapping blocks merge before editing. Cursor columns come from the
/// first sorted operation in each block and clamp on the surviving row.
/// Nested arbitrary input ranges retain their full union rather than shrink.
pub fn delete_lines(doc: &mut Document, selections: &[Selection]) -> Result<LineEditResult, Error> {
    check_limits(doc, selections)?;
    let mut operations = selections
        .iter()
        .map(|&s| selected_lines(doc, s))
        .collect::<Result<Vec<_>, _>>()?;
    if operations.is_empty() {
        return Ok(LineEditResult {
            selections: vec![],
            changed: false,
        });
    }
    if doc.len_bytes() == 0 {
        return Ok(LineEditResult {
            selections: vec![Selection::caret(0)],
            changed: false,
        });
    }
    // Stable sort: Code-OSS uses start, then end; equal spans retain input order.
    operations.sort_by_key(|b| (b.start, b.end));
    let mut merged: Vec<SelectedLines> = Vec::new();
    for b in operations {
        if let Some(prev) = merged.last_mut() {
            if b.start <= prev.end.saturating_add(1) {
                prev.end = prev.end.max(b.end);
                continue;
            }
        }
        merged.push(b);
    }
    let touched: usize = merged.iter().map(|b| b.end - b.start + 1).sum();
    if touched > MAX_COMMAND_LINES {
        return Err(Error::Limit);
    }
    let mut removed_before = 0usize;
    let mut carets = vec![];
    let mut edits = vec![];
    for b in merged {
        let at_end = b.end + 1 == doc.line_count();
        let (start, end, target) = if !at_end {
            let next = line_start(doc, b.end + 1)?;
            let target = at_clamped_column(doc, b.end + 1, b.cursor.utf16_column)?;
            (line_start(doc, b.start)?, next, Some((target, true)))
        } else if b.start > 0 {
            let row = b.start - 1;
            let target = at_clamped_column(doc, row, b.cursor.utf16_column)?;
            (line_end(doc, row)?, doc.len_bytes(), Some((target, false)))
        } else {
            (0, doc.len_bytes(), None)
        };
        let n = end - start;
        // Precompute offsets of surviving original line content before
        // mutation. No failing model conversion can publish a partial group.
        let caret = if let Some((target, after_current)) = target {
            target
                .checked_sub(removed_before + if after_current { n } else { 0 })
                .ok_or(Error::Limit)?
        } else {
            0
        };
        carets.push(caret);
        edits.push(LineReplacement {
            range: start..end,
            text: String::new(),
        });
        removed_before += n;
    }
    let changed = apply_edits(doc, &edits)?;
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for byte in carets {
        let byte = valid_caret_after_edit(doc, byte);
        if seen.insert(byte) {
            result.push(Selection::caret(byte));
        }
    }
    Ok(LineEditResult {
        selections: result,
        changed,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineDirection {
    Up,
    Down,
}

struct LineGroup {
    start: usize,
    end: usize,
    members: Vec<usize>,
}
fn line_groups(
    doc: &Document,
    selections: &[Selection],
    merge_adjacent: bool,
) -> Result<Vec<LineGroup>, Error> {
    check_limits(doc, selections)?;
    let mut sorted = selections
        .iter()
        .enumerate()
        .map(|(i, &s)| Ok((i, selected_lines(doc, s)?)))
        .collect::<Result<Vec<_>, Error>>()?;
    sorted.sort_by_key(|(i, b)| (b.start, b.end, *i));
    let mut groups: Vec<LineGroup> = vec![];
    for (i, s) in sorted {
        if let Some(previous) = groups.last_mut() {
            if s.start <= previous.end.saturating_add(usize::from(merge_adjacent)) {
                previous.end = previous.end.max(s.end);
                previous.members.push(i);
                continue;
            }
        }
        groups.push(LineGroup {
            start: s.start,
            end: s.end,
            members: vec![i],
        });
    }
    if groups.iter().map(|g| g.end - g.start + 1).sum::<usize>() > MAX_COMMAND_LINES {
        return Err(Error::Limit);
    }
    Ok(groups)
}
fn row_range(doc: &Document, first: usize, last: usize) -> Result<Range<usize>, Error> {
    let start = line_start(doc, first)?;
    let end = line_end(doc, last)?;
    if end - start > MAX_COMMAND_BYTES {
        return Err(Error::Limit);
    }
    Ok(start..end)
}
fn row_ending(doc: &Document, line: usize) -> Result<String, Error> {
    if line + 1 < doc.line_count() {
        return Ok(doc.text_in_bytes(line_end(doc, line)?..line_start(doc, line + 1)?)?);
    }
    if line > 0 {
        return Ok(doc.text_in_bytes(line_end(doc, line - 1)?..line_start(doc, line)?)?);
    }
    Ok(doc.preferred_eol().into())
}
fn adjacent_ascii(doc: &Document, byte: usize, before: bool) -> Result<Option<u8>, Error> {
    let ch = doc.byte_to_char(byte)?;
    let range = if before {
        if ch == 0 {
            return Ok(None);
        }
        doc.char_to_byte(ch - 1)?..byte
    } else {
        if ch == doc.len_chars() {
            return Ok(None);
        }
        byte..doc.char_to_byte(ch + 1)?
    };
    if range.len() == 1 {
        Ok(doc.text_in_bytes(range)?.as_bytes().first().copied())
    } else {
        Ok(None)
    }
}
/// Adding a separator between empty lines can otherwise cause a surviving
/// bare CR and LF to be interpreted as one CRLF. Prefer the existing local
/// style, but use CRLF at the added/reordered separator in that edge case
/// to maintain the requested number of logical rows.
fn safe_separator(preferred: &str, left: Option<u8>, right: Option<u8>) -> &str {
    if (left == Some(b'\r') && preferred.starts_with('\n'))
        || (preferred.ends_with('\r') && right == Some(b'\n'))
    {
        "\r\n"
    } else {
        preferred
    }
}
fn finish_selections(doc: &Document, values: Vec<Selection>) -> Vec<Selection> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter_map(|s| {
            let s = Selection {
                anchor: valid_caret_after_edit(doc, s.anchor),
                cursor: valid_caret_after_edit(doc, s.cursor),
            };
            seen.insert((s.anchor, s.cursor)).then_some(s)
        })
        .collect()
}

/// Copy whole selected lines. Down keeps the tracked original selection in the
/// lower duplicate and Up in the upper duplicate, as CopyLinesCommand does.
/// Overlapping touched rows are copied once; adjacent disjoint blocks remain
/// separate copies. Member selections retain anchor direction and original
/// input order/primary identity. End-at-next-line selections keep the boundary
/// just after the corresponding copied block.
pub fn copy_lines(
    doc: &mut Document,
    selections: &[Selection],
    direction: LineDirection,
) -> Result<LineEditResult, Error> {
    let groups = line_groups(doc, selections, false)?;
    let mut output = selections.to_vec();
    let mut edits = Vec::new();
    let mut inserted_before = 0usize;
    for group in groups {
        let range = row_range(doc, group.start, group.end)?;
        let preferred = row_ending(doc, group.end)?;
        // Check the size before copying any potentially large selected text.
        if inserted_before
            .checked_add(range.len())
            .and_then(|n| n.checked_add(2))
            .is_none_or(|n| n > MAX_COMMAND_BYTES)
        {
            return Err(Error::Limit);
        }
        let block = doc.text_in_bytes(range.clone())?;
        let (insert_at, separator, insertion) = match direction {
            LineDirection::Down => {
                let left =
                    block
                        .as_bytes()
                        .last()
                        .copied()
                        .or(adjacent_ascii(doc, range.start, true)?);
                let right = adjacent_ascii(doc, range.start, false)?;
                let sep = safe_separator(&preferred, left, right);
                let mut text = String::with_capacity(block.len() + sep.len());
                text.push_str(&block);
                text.push_str(sep);
                (range.start, sep.len(), text)
            }
            LineDirection::Up => {
                let left = adjacent_ascii(doc, range.end, true)?;
                let right = block
                    .as_bytes()
                    .first()
                    .copied()
                    .or(adjacent_ascii(doc, range.end, false)?);
                let sep = safe_separator(&preferred, left, right);
                let mut text = String::with_capacity(block.len() + sep.len());
                text.push_str(sep);
                text.push_str(&block);
                (range.end, sep.len(), text)
            }
        };
        let n = insertion.len();
        let shift = inserted_before
            + if direction == LineDirection::Down {
                n
            } else {
                0
            };
        for i in group.members {
            let s = selections[i];
            let map = |byte: usize| {
                if direction == LineDirection::Up && byte > range.end {
                    // The excluded next-row start is now the beginning of the
                    // lower copy, rather than the following original row.
                    range.end + inserted_before + separator
                } else {
                    byte + shift
                }
            };
            output[i] = Selection {
                anchor: map(s.anchor),
                cursor: map(s.cursor),
            };
        }
        edits.push(LineReplacement {
            range: insert_at..insert_at,
            text: insertion,
        });
        inserted_before += n;
    }
    let changed = apply_edits(doc, &edits)?;
    Ok(LineEditResult {
        selections: finish_selections(doc, output),
        changed,
    })
}

/// Move contiguous logical lines over the neighbouring line. This is the
/// Code-OSS non-auto-indent behavior (shouldAutoIndent false). Adjacent or
/// overlapping requested rows move as one group, avoiding conflicting edits.
/// Reordered content retains its UTF-16 columns and anchor direction.
/// Original positional line endings are retained unless a mixed CR/LF
/// adjacency requires a CRLF separator to keep logical rows distinct.
pub fn move_lines(
    doc: &mut Document,
    selections: &[Selection],
    direction: LineDirection,
) -> Result<LineEditResult, Error> {
    let groups = line_groups(doc, selections, true)?;
    let mut output = selections.to_vec();
    let mut edits = Vec::new();
    let mut added_before = 0usize;
    let mut touched = 0usize;
    let mut planned_bytes = 0usize;
    for group in groups {
        // MoveLinesCommand checks the original selection end (before
        // excluding column zero) for the document-bottom no-op.
        let edge = match direction {
            LineDirection::Up => group.start == 0,
            LineDirection::Down => {
                group.end + 1 == doc.line_count()
                    || group.members.iter().any(|&i| {
                        doc.byte_to_position(selections[i].range().end)
                            .is_ok_and(|p| p.line + 1 == doc.line_count())
                    })
            }
        };
        if edge {
            for i in group.members {
                output[i] = Selection {
                    anchor: selections[i].anchor + added_before,
                    cursor: selections[i].cursor + added_before,
                };
            }
            continue;
        }
        let (first, last) = match direction {
            LineDirection::Up => (group.start - 1, group.end),
            LineDirection::Down => (group.start, group.end + 1),
        };
        let range = row_range(doc, first, last)?;
        let count = last - first + 1;
        touched = touched.checked_add(count).ok_or(Error::Limit)?;
        planned_bytes = planned_bytes.checked_add(range.len()).ok_or(Error::Limit)?;
        if touched > MAX_COMMAND_LINES || planned_bytes > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        let mut texts = Vec::with_capacity(count);
        let mut starts = Vec::with_capacity(count);
        let mut endings = Vec::with_capacity(count - 1);
        for row in first..=last {
            let start = line_start(doc, row)?;
            let end = line_end(doc, row)?;
            starts.push(start);
            texts.push(doc.text_in_bytes(start..end)?);
            if row < last {
                endings.push(doc.text_in_bytes(end..line_start(doc, row + 1)?)?);
            }
        }
        let mut order = (0..count).collect::<Vec<_>>();
        match direction {
            LineDirection::Up => order.rotate_left(1),
            LineDirection::Down => order.rotate_right(1),
        }
        let prev = adjacent_ascii(doc, range.start, true)?;
        let next = adjacent_ascii(doc, range.end, false)?;
        let mut replacement = String::with_capacity(range.len());
        // Map each original row to its new content start in this replacement.
        let mut relocated = vec![0usize; count];
        for (new_row, &old_row) in order.iter().enumerate() {
            relocated[old_row] = replacement.len();
            replacement.push_str(&texts[old_row]);
            if let Some(eol) = endings.get(new_row) {
                let left = replacement.as_bytes().last().copied().or(prev);
                let right_row = order[new_row + 1];
                let right = texts[right_row]
                    .as_bytes()
                    .first()
                    .copied()
                    .or(if new_row + 2 == count { next } else { None });
                replacement.push_str(safe_separator(eol, left, right));
            }
        }
        // Content lengths are unchanged. Mixed-ending protection can add a
        // CR to a separator; it never removes original content or shrinks it.
        let extra = replacement
            .len()
            .checked_sub(range.len())
            .ok_or(Error::Limit)?;
        planned_bytes = planned_bytes.checked_add(extra).ok_or(Error::Limit)?;
        if planned_bytes > MAX_COMMAND_BYTES {
            return Err(Error::Limit);
        }
        for i in group.members {
            let map = |byte: usize| -> Result<usize, Error> {
                let pos = doc.byte_to_position(byte)?;
                let absolute = range.start + added_before;
                if pos.line >= group.start && pos.line <= group.end {
                    let row = pos.line - first;
                    return Ok(absolute + relocated[row] + byte - starts[row]);
                }
                // Excluded ordered end at the next row's column zero.
                if pos.line == group.end + 1 && pos.utf16_column == 0 {
                    if direction == LineDirection::Up {
                        return Ok(absolute + relocated[0]);
                    }
                    // After the moved block at the end of the swapped range.
                    // Source bottom-no-op logic guarantees a next row exists.
                    return Ok(line_start(doc, last + 1)? + added_before + extra);
                }
                Err(EditError::OutOfBounds.into())
            };
            output[i] = Selection {
                anchor: map(selections[i].anchor)?,
                cursor: map(selections[i].cursor)?,
            };
        }
        edits.push(LineReplacement {
            range,
            text: replacement,
        });
        added_before += extra;
    }
    let changed = apply_edits(doc, &edits)?;
    Ok(LineEditResult {
        selections: finish_selections(doc, output),
        changed,
    })
}

// Source-derived ReverseLinesAction, DeleteDuplicateLinesAction and JoinLinesAction.
// The planner consumes immutable, directed UTF-16 model positions. This adapter
// owns Fe's bounded Rope ranges, exact separators, cursor tracking and one undo
// transaction. Source/provenance and the independent fixture gate are preserved
// in the private line-action packet; existing LICENSE-Code-OSS.txt applies.
use crate::line_actions as action_plan;
struct PlanDocument<'a> {
    total: usize,
    first: usize,
    rows: Vec<String>,
    utf16_lengths: Vec<usize>,
    eol: &'a str,
}
impl action_plan::Lines for PlanDocument<'_> {
    fn count(&self) -> usize {
        self.total
    }
    fn content(&self, one_based: usize) -> Option<std::borrow::Cow<'_, str>> {
        let idx = one_based.checked_sub(1)?.checked_sub(self.first)?;
        self.rows.get(idx).map(|row| std::borrow::Cow::Borrowed(row.as_str()))
    }
    fn utf16_len(&self, one_based: usize) -> Option<usize> {
        self.utf16_lengths.get(one_based.checked_sub(1)?.checked_sub(self.first)?).copied()
    }
    fn eol(&self) -> &str {
        self.eol
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum WholeLineAction {
    Reverse,
    RemoveDuplicates,
    Join,
}
fn plan_error(e: action_plan::Error) -> Error {
    use action_plan::Error::*;
    match e {
        BudgetExceeded => Error::Limit,
        OverlappingEdits => EditError::ReversedRange.into(),
        InvalidModel | InvalidSelection => EditError::OutOfBounds.into(),
    }
}
fn to_plan_position(p: Position) -> action_plan::Position {
    action_plan::Position {
        line: p.line + 1,
        column: p.utf16_column + 1,
    }
}

/// Return the exact UTF-8 boundary at or before a UTF-16 offset into a
/// replacement. Used only for an upstream editor-delegated tracked selection.
fn clamped_utf16_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > offset {
            return byte;
        }
    }
    text.len()
}
fn line_action(
    doc: &mut Document,
    selections: &[Selection],
    action: WholeLineAction,
) -> Result<LineEditResult, Error> {
    check_limits(doc, selections)?;
    if selections.is_empty() {
        return Ok(LineEditResult { selections: vec![], changed: false });
    }
    let positions = selections
        .iter()
        .map(|s| Ok(action_plan::Selection {
            anchor: to_plan_position(doc.byte_to_position(s.anchor)?),
            active: to_plan_position(doc.byte_to_position(s.cursor)?),
        }))
        .collect::<Result<Vec<_>, Error>>()?;
    let global = action != WholeLineAction::Join
        && positions.len() == 1
        && positions[0].anchor.line == positions[0].active.line;
    let (first, last) = if global {
        (0, doc.line_count() - 1)
    } else {
        positions.iter().fold((usize::MAX, 0usize), |(first, last), s| {
            let lo = s.anchor.line.min(s.active.line) - 1;
            let hi = s.anchor.line.max(s.active.line) - 1;
            let join_next = action == WholeLineAction::Join && lo == hi && hi + 1 < doc.line_count();
            (first.min(lo), last.max(hi + usize::from(join_next)))
        })
    };
    // Preflight source work, not just output bytes: very large selected or
    // widely separated lines are refused before any line-text allocations.
    if last - first + 1 > MAX_COMMAND_LINES {
        return Err(Error::Limit);
    }
    row_range(doc, first, last)?;
    // The upstream model normalizes one EOL. Fe preserves source bytes. Use
    // the actual selected span's EOL, never normalize a mixed-EOL span behind
    // the user's back. Bare-CR-only spans are supported as well.
    let eol = if first < last { row_ending(doc, first)? } else { "\n".into() };
    for line in first..last {
        if row_ending(doc, line)? != eol {
            return Err(Error::MixedLineEndings);
        }
    }
    let rows = (first..=last)
        .map(|line| doc.line_text(line).ok_or(EditError::OutOfBounds))
        .collect::<Result<Vec<_>, _>>()?;
    let utf16_lengths = rows.iter().map(|line| line.encode_utf16().count()).collect();
    let view = PlanDocument { total: doc.line_count(), first, rows, utf16_lengths, eol: &eol };
    // The upstream deduplicator computes line offsets in increasing source
    // order; Fe keeps primary first (even for non-monotonic cursor creation).
    // Sort the plan inputs and restore the final primary/member order.
    let mut order: Vec<_> = (0..positions.len()).collect();
    if action == WholeLineAction::RemoveDuplicates {
        order.sort_by_key(|&i| {
            let s = positions[i];
            (s.anchor.min(s.active), s.anchor.max(s.active), i)
        });
    }
    let input: Vec<_> = order.iter().map(|&i| positions[i]).collect();
    let action_plan::ActionPlan { replacements, selections: mut output } = match action {
        WholeLineAction::Reverse => {
            let result = action_plan::reverse_lines(&view, &input, MAX_COMMAND_BYTES).map_err(plan_error)?;
            action_plan::ActionPlan { replacements: result.replacements, selections: Some(result.selections) }
        }
        WholeLineAction::RemoveDuplicates => action_plan::delete_duplicate_lines(&view, &input, MAX_COMMAND_BYTES).map_err(plan_error)?,
        WholeLineAction::Join => action_plan::join_lines(&view, &input, MAX_COMMAND_BYTES).map_err(plan_error)?,
    };
    if action == WholeLineAction::RemoveDuplicates {
        if let Some(states) = output.as_mut() {
            let mut restored = positions.clone();
            for (&source, &state) in order.iter().zip(states.iter()) {
                restored[source] = state;
            }
            *states = restored;
        }
    }
    let mut edits: Vec<_> = replacements.into_iter().map(|p| {
        let range = row_range(doc, p.first - 1, p.last - 1)?;
        let left = adjacent_ascii(doc, range.start, true)?;
        let right = adjacent_ascii(doc, range.end, false)?;
        let initial = p.text.as_bytes().first().copied().or(right);
        let final_byte = p.text.as_bytes().last().copied().or(left);
        // A mixed-EOL boundary outside an otherwise uniform edit must not
        // silently merge newly adjacent bare CR + LF into one line break.
        if (left == Some(b'\r') && initial == Some(b'\n'))
            || (final_byte == Some(b'\r') && right == Some(b'\n')) {
            return Err(Error::MixedLineEndings);
        }
        Ok(LineReplacement { range, text: p.text })
    }).collect::<Result<Vec<_>, Error>>()?;
    edits.sort_by_key(|p| p.range.start);
    // In whole-document deduplication, Code-OSS leaves selection mapping to
    // its always-growing tracked interval markers (oneCursor.ts and
    // intervalTree.ts nodeAcceptEdit, same pin). For a shrinking replacement
    // at byte zero, these retain each original UTF-16 offset within the common
    // length and clamp at replacement end. Empty carets remain empty.
    let tracked = if output.is_none() && global && edits.len() == 1 {
        let edit = &edits[0];
        let anchor = doc.text_in_bytes(0..selections[0].anchor)?.encode_utf16().count();
        let active = doc.text_in_bytes(0..selections[0].cursor)?.encode_utf16().count();
        Some(Selection {
            anchor: clamped_utf16_byte(&edit.text, anchor),
            cursor: clamped_utf16_byte(&edit.text, active),
        })
    } else { None };
    let changed = apply_edits(doc, &edits)?;
    let mapped = if let Some(states) = output {
        states.into_iter().map(|s| {
            let convert = |p: action_plan::Position| at_clamped_column(
                doc, (p.line - 1).min(doc.line_count() - 1), p.column - 1,
            );
            Ok(Selection { anchor: convert(s.anchor)?, cursor: convert(s.active)? })
        }).collect::<Result<Vec<_>, Error>>()?
    } else {
        tracked.into_iter().collect()
    };
    Ok(LineEditResult {
        changed,
        selections: finish_selections(doc, mapped),
    })
}

/// Reverse complete touched logical lines (whole document for a lone
/// single-row selection), retaining selection direction/count and an empty EOF.
pub fn reverse_lines(doc: &mut Document, selections: &[Selection]) -> Result<LineEditResult, Error> {
    line_action(doc, selections, WholeLineAction::Reverse)
}
/// Retain first exact occurrence of each touched line; no Unicode
/// normalization or whitespace folding.
pub fn delete_duplicate_lines(doc: &mut Document, selections: &[Selection]) -> Result<LineEditResult, Error> {
    line_action(doc, selections, WholeLineAction::RemoveDuplicates)
}
/// Join touched lines with Code-OSS indentation and whitespace rules.
pub fn join_lines(doc: &mut Document, selections: &[Selection]) -> Result<LineEditResult, Error> {
    line_action(doc, selections, WholeLineAction::Join)
}
