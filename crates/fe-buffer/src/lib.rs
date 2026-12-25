//! An indexed UTF-8 document for Fe Code. Public edit ranges use **bytes**, not
//! scalar values, grapheme clusters or UTF-16. Use the checked conversions below
//! at UI and language-server boundaries. LF, CRLF, and standalone CR are preserved verbatim.
#![forbid(unsafe_code)]
mod eol;
mod graphemes;
pub use eol::{normalize_insert, normalize_insert_bounded};
use ropey::{Rope, RopeSlice};
use std::{
    collections::VecDeque,
    fmt, io,
    ops::Range,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        OnceLock,
    },
};

const UNDO_BYTES: usize = 16 * 1024 * 1024;
const UNDO_EDITS: usize = 2_048;
// Identifies independently constructed buffers even when path, text and
// revision/epoch are identical (e.g. reopen or external replacement).
static NEXT_DOCUMENT_INSTANCE: AtomicU64 = AtomicU64::new(1);
fn next_document_instance() -> u64 {
    NEXT_DOCUMENT_INSTANCE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("Document instance identity space exhausted")
}

/// A zero-based logical line and UTF-16 code-unit column, as used by default in LSP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub utf16_column: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    OutOfBounds,
    ReversedRange,
    InsideCodepoint,
    InsideLineEnding,
}
impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfBounds => "position outside document or line",
            Self::ReversedRange => "range ends before it starts",
            Self::InsideCodepoint => "position splits a Unicode scalar",
            Self::InsideLineEnding => "position splits a CRLF line ending",
        })
    }
}
impl std::error::Error for EditError {}

/// Metadata of the most recent forward edit, if it remains in bounded history.
/// No contents are copied. Undo/redo and unrecorded edits expose no such delta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedEdit {
    pub before_revision: u64,
    pub after_revision: u64,
    pub old_range: Range<usize>,
    pub inserted_bytes: usize,
}

struct Edit {
    start: usize, // Scalar offset, stable in each edit's before/after state.
    before: u64,
    after: u64,
    removed: Box<str>,
    inserted: Box<str>,
}
impl Edit {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// The rope indexes bytes, lines, scalar values and UTF-16 units. Undo memory
/// is limited by both edit count and recorded string bytes, not document size.
/// An edit larger than the byte budget succeeds but resets history.
pub struct Document {
    instance_id: u64,
    text: Rope,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    undo_bytes: usize,
    rev: u64,
    saved: u64,
    next_rev: u64,
    change_epoch: u64,
    last_forward: bool,
    byte_budget: usize,
    edit_budget: usize,
    long_line: LongLineCache,
    initial_eol: OnceLock<&'static str>,
}
// Bounded, read-only, opportunistic index for repeatedly queried long lines.
// Leaf-boundary checkpoints remain valid precisely until the next mutation;
// no text is copied. At most one index per document, per mutation epoch.
// OnceLock provides a lock-free published hit and synchronized single build.
const INDEX_MIN_BYTES: usize = 4 * 1024;
const INDEX_MAX_BYTES: usize = 256 * 1024;
const INDEX_MIN_COLUMN: usize = 512;
const INDEX_MAX_POINTS: usize = 1024;
// Cold construction costs several microseconds. Gate it on sustained
// requests, rather than rebuilding on ordinary short edit/read bursts.
const INDEX_HITS: usize = 32;
const COUNT_MASK: usize = 63;
struct LongLineCache {
    candidate: AtomicUsize,
    ready: OnceLock<Option<LineIndex>>,
}
impl Default for LongLineCache {
    fn default() -> Self {
        Self {
            candidate: AtomicUsize::new(usize::MAX),
            ready: OnceLock::new(),
        }
    }
}
impl LongLineCache {
    fn invalidate(&mut self) {
        let _ = self.ready.take();
        *self.candidate.get_mut() = usize::MAX;
    }
    /// Low bits count qualifying requests, high bits identify the same line.
    /// Concurrent misses may change which line becomes indexed, but never
    /// affect the correctness of a result. No allocation or lock on a miss.
    fn repeat_line(&self, line: usize) -> bool {
        let Some(key) = line.checked_mul(COUNT_MASK + 1) else {
            return false;
        };
        if key == usize::MAX & !COUNT_MASK {
            return false;
        }
        self.candidate
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
                Some(if old != usize::MAX && old & !COUNT_MASK == key {
                    key | ((old & COUNT_MASK) + 1).min(COUNT_MASK)
                } else {
                    key | 1
                })
            })
            .is_ok_and(|old| {
                old != usize::MAX
                    && old & !COUNT_MASK == key
                    && (old & COUNT_MASK) + 1 >= INDEX_HITS
            })
    }
}
#[derive(Clone, Copy)]
struct LeafPoint {
    units: usize,
    byte: usize,
}
struct LineIndex {
    line: usize,
    epoch: u64,
    start: usize,
    bytes: usize,
    units: usize,
    // None means the entire line is ASCII: every UTF-16 column is a byte.
    points: Option<Box<[LeafPoint]>>,
}
impl LineIndex {
    fn build(line: usize, epoch: u64, start: usize, content: RopeSlice<'_>) -> Option<Self> {
        let bytes = content.len_bytes();
        let units = content.len_utf16_cu();
        if !(INDEX_MIN_BYTES..=INDEX_MAX_BYTES).contains(&bytes) {
            return None;
        }
        let points = if bytes == units {
            None
        } else {
            // Capacity and peak construction storage are both explicitly bounded.
            let mut checkpoints = Vec::with_capacity(INDEX_MAX_POINTS);
            let (mut byte, mut unit) = (0, 0);
            for chunk in content.chunks().filter(|c| !c.is_empty()) {
                if checkpoints.len() == INDEX_MAX_POINTS {
                    return None;
                }
                checkpoints.push(LeafPoint { units: unit, byte });
                byte += chunk.len();
                unit += str_indices::utf16::count(chunk);
            }
            if byte != bytes || unit != units || checkpoints.is_empty() {
                return None;
            }
            Some(checkpoints.into_boxed_slice())
        };
        Some(Self {
            line,
            epoch,
            start,
            bytes,
            units,
            points,
        })
    }
    /// Result is None only if indexed and actual leaf boundaries disagree;
    /// caller falls back to the ordinary checked lookup rather than guessing.
    fn resolve(&self, text: &Rope, col: usize) -> Option<Result<usize, EditError>> {
        if col > self.units {
            return Some(Err(EditError::OutOfBounds));
        }
        if col == self.units {
            return Some(Ok(self.start + self.bytes));
        }
        let Some(points) = &self.points else {
            return Some(Ok(self.start + col));
        };
        let i = points.partition_point(|p| p.units <= col).checked_sub(1)?;
        let p = points[i];
        let next = points.get(i + 1).copied().unwrap_or(LeafPoint {
            units: self.units,
            byte: self.bytes,
        });
        let delta = col - p.units;
        let abs = self.start + p.byte;
        if next.byte - p.byte == next.units - p.units {
            // ASCII leaf segment requires no string traversal.
            return Some(Ok(abs + delta));
        }
        let (chunk, chunk_start, _, _) = text.get_chunk_at_byte(abs)?;
        let offset = abs.checked_sub(chunk_start)?;
        let part = chunk.get(offset..offset + (next.byte - p.byte))?;
        match leaf_utf16_offset(part, delta, false) {
            Ok(Some(b)) => Some(Ok(abs + b)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
    /// Combined operation used by the real LSP range adapter. When both
    /// endpoints lie in a cached leaf, check them against one borrowed string
    /// segment and reuse the first offset for the second.
    fn resolve_range(
        &self,
        text: &Rope,
        a: usize,
        b: usize,
    ) -> Option<Result<Range<usize>, EditError>> {
        if a > self.units {
            return Some(Err(EditError::OutOfBounds));
        }
        let same_or_ascii = self.points.as_ref();
        if let Some(points) = same_or_ascii {
            if a < self.units {
                let i = points.partition_point(|p| p.units <= a).checked_sub(1)?;
                let point = points[i];
                let next = points.get(i + 1).copied().unwrap_or(LeafPoint {
                    units: self.units,
                    byte: self.bytes,
                });
                if b <= next.units {
                    let abs = self.start + point.byte;
                    let da = a - point.units;
                    let db = b - point.units;
                    if next.byte - point.byte == next.units - point.units {
                        return Some(Ok(abs + da..abs + db));
                    }
                    let (chunk, chunk_start, _, _) = text.get_chunk_at_byte(abs)?;
                    let offset = abs.checked_sub(chunk_start)?;
                    let part = chunk.get(offset..offset + (next.byte - point.byte))?;
                    let first = match leaf_utf16_offset(part, da, false) {
                        Ok(Some(v)) => v,
                        Ok(None) => return None,
                        Err(e) => return Some(Err(e)),
                    };
                    let last = match leaf_utf16_offset(&part[first..], db - da, false) {
                        Ok(Some(v)) => first + v,
                        Ok(None) => return None,
                        Err(e) => return Some(Err(e)),
                    };
                    return Some(Ok(abs + first..abs + last));
                }
            }
        }
        let first = match self.resolve(text, a)? {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let second = match self.resolve(text, b)? {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        Some(Ok(first..second))
    }
}
impl Default for Document {
    fn default() -> Self {
        Self::from("")
    }
}
impl From<&str> for Document {
    fn from(value: &str) -> Self {
        Self::with_rope(Rope::from_str(value))
    }
}
impl From<String> for Document {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}
impl fmt::Display for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.text.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}
/// Immutable text baseline. Ropey's persistent tree shares the original nodes
/// on capture; editing copies only affected paths. It carries no undo history.
#[derive(Clone)]
pub struct Snapshot {
    text: Rope,
}
impl Snapshot {
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.text.chunks()
    }
    pub fn matches(&self, text: &str) -> bool {
        if text.len() != self.text.len_bytes() {
            return false;
        }
        let mut suffix = text;
        for chunk in self.chunks() {
            let Some(rest) = suffix.strip_prefix(chunk) else {
                return false;
            };
            suffix = rest;
        }
        suffix.is_empty()
    }
}
/// The final chunk is already indexed by Ropey. Check only the line's
/// terminator, with a fallback if CR and LF cross a leaf boundary.
fn line_ending_bytes(raw: &RopeSlice<'_>) -> usize {
    let len = raw.len_bytes();
    if len == 0 {
        return 0;
    }
    let (last, _, _, _) = raw.chunk_at_byte(len);
    match last.as_bytes().last() {
        Some(b'\n')
            if last.ends_with("\r\n")
                || (last.len() == 1 && len > 1 && raw.byte(len - 2) == b'\r') =>
        {
            2
        }
        Some(b'\r' | b'\n') => 1,
        _ => 0,
    }
}
/// Resolve a UTF-16 column within one UTF-8 string leaf. None means the
/// request extends past this leaf; callers must use the indexed fallback.
fn leaf_utf16_offset(
    part: &str,
    units: usize,
    check_line: bool,
) -> Result<Option<usize>, EditError> {
    if units == 0 {
        return Ok(Some(0));
    }
    // ASCII prefix is already a byte offset. Avoid UTF-16 counting entirely.
    if let Some(prefix) = part.as_bytes().get(..units).filter(|p| p.is_ascii()) {
        if check_line && prefix.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            return Err(EditError::OutOfBounds);
        }
        return Ok(Some(units));
    }
    let offset = str_indices::utf16::to_byte_idx(part, units);
    let prefix = part.get(..offset).ok_or(EditError::InsideCodepoint)?;
    // Preserve error ordering: crossing a logical line is invalid even if
    // the target would also be inside a surrogate in a subsequent line.
    if check_line && (prefix.contains('\r') || prefix.contains('\n')) {
        return Err(EditError::OutOfBounds);
    }
    if offset == part.len() {
        return Ok((str_indices::utf16::count(part) == units).then_some(offset));
    }
    if part[offset..]
        .chars()
        .next()
        .is_some_and(|c| c.len_utf16() == 2)
        && str_indices::utf16::from_byte_idx(part, offset) != units
    {
        return Err(EditError::InsideCodepoint);
    }
    Ok(Some(offset))
}
impl Document {
    fn with_rope(text: Rope) -> Self {
        Self {
            instance_id: next_document_instance(),
            text,
            undo: VecDeque::new(),
            redo: vec![],
            undo_bytes: 0,
            rev: 0,
            saved: 0,
            next_rev: 1,
            change_epoch: 0,
            last_forward: false,
            byte_budget: UNDO_BYTES,
            edit_budget: UNDO_EDITS,
            long_line: LongLineCache::default(),
            initial_eol: OnceLock::new(),
        }
    }
    pub fn new() -> Self {
        Self::default()
    }
    /// New-line preference, derived from the original file without rewriting
    /// any existing separators. Port of Code-OSS PieceTreeTextBufferFactory
    /// _getEOL (MIT, Microsoft; see docs/parity/CODE-OSS-LICENSE.txt). The rope
    /// already counts logical separators including CRLF; count each CR once.
    /// Lazy: documents never displayed or edited incur no extra content scan.
    pub fn preferred_eol(&self) -> &'static str {
        self.initial_eol.get_or_init(|| {
            let total = self.text.len_lines().saturating_sub(1);
            if total == 0 {
                return if cfg!(windows) { "\r\n" } else { "\n" };
            }
            let cr: usize = self
                .text
                .chunks()
                .map(|chunk| memchr::memchr_iter(b'\r', chunk.as_bytes()).count())
                .sum();
            if cr > total / 2 {
                "\r\n"
            } else {
                "\n"
            }
        })
    }
    /// Read UTF-8 without first materializing a second whole-file string.
    pub fn from_reader(reader: impl io::Read) -> io::Result<Self> {
        Rope::from_reader(reader).map(Self::with_rope)
    }
    /// Writing and acknowledging a successful save are deliberately separate.
    pub fn write_to(&self, writer: impl io::Write) -> io::Result<()> {
        self.text.write_to(writer)
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
        }
    }
    pub fn len_bytes(&self) -> usize {
        self.text.len_bytes()
    }
    pub fn len_chars(&self) -> usize {
        self.text.len_chars()
    }
    /// Number of UTF-16 code units used by the Code-OSS document offset model.
    pub fn len_utf16_units(&self) -> usize {
        self.text.len_utf16_cu()
    }
    /// Bounded raw UTF-16 offset to a valid caret (round down inside surrogate pairs or CRLF).
    /// Neither the full document nor a multi-megabyte line is materialized.
    pub fn caret_at_utf16(&self, offset: usize) -> usize {
        let scalar = self
            .text
            .utf16_cu_to_char(offset.min(self.text.len_utf16_cu()));
        let row = self.text.char_to_line(scalar);
        let start = self.text.line_to_char(row);
        scalar.min(start + self.line_chars(row).unwrap_or(0))
    }
    pub fn line_count(&self) -> usize {
        self.text.len_lines()
    }
    /// Process-local, nonreused identity of this Document instance. Creating
    /// a replacement buffer produces a new identity even at revision/epoch 0;
    /// editing, saving, undoing and redoing retain the original identity.
    pub fn instance_id(&self) -> u64 {
        self.instance_id
    }
    pub fn revision(&self) -> u64 {
        self.rev
    }
    /// Monotonic mutation epoch including successful undo and redo. No-op edits do not increment.
    pub fn change_epoch(&self) -> u64 {
        self.change_epoch
    }
    /// Metadata for a recorded edit directly applied (not an undo/redo).
    /// A bounded history may not retain the edit; callers must handle None.
    pub fn last_edit(&self) -> Option<AppliedEdit> {
        if !self.last_forward {
            return None;
        }
        let e = self.undo.back()?;
        if e.after != self.rev {
            return None;
        }
        let start = self.text.char_to_byte(e.start);
        Some(AppliedEdit {
            before_revision: e.before,
            after_revision: e.after,
            old_range: start..start + e.removed.len(),
            inserted_bytes: e.inserted.len(),
        })
    }
    pub fn is_dirty(&self) -> bool {
        self.rev != self.saved
    }
    pub fn mark_saved(&mut self) {
        self.saved = self.rev;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.text.chunks()
    }
    pub fn line_start_byte(&self, line: usize) -> Option<usize> {
        (line < self.line_count()).then(|| self.text.line_to_byte(line))
    }
    fn line_content(&self, line: usize) -> Option<RopeSlice<'_>> {
        let raw = self.text.get_line(line)?;
        let eol = line_ending_bytes(&raw);
        if eol == 0 {
            Some(raw)
        } else {
            // LF/CRLF/CR are ASCII and cannot split a scalar.
            Some(raw.byte_slice(..raw.len_bytes() - eol))
        }
    }
    /// The line without its line ending, including an empty final line if present.
    pub fn line_text(&self, line: usize) -> Option<String> {
        Some(self.line_content(line)?.to_string())
    }
    /// Scalar count of line content without its LF/CRLF/CR terminator.
    pub fn line_chars(&self, line: usize) -> Option<usize> {
        Some(self.line_content(line)?.len_chars())
    }
    /// Resolve a zero-based editor position to a scalar caret, clamped to line content.
    pub fn caret_at_line_utf16(&self, line: usize, column: usize) -> usize {
        let row = line.min(self.line_count() - 1);
        let content = self.line_content(row).expect("clamped row exists");
        self.text.line_to_char(row) + content.utf16_cu_to_char(column.min(content.len_utf16_cu()))
    }
    /// Copy at most max_chars scalar values from the requested line. No whole-line allocation.
    /// A starting scalar greater than the line length is out of range.
    pub fn line_segment(&self, line: usize, start_char: usize, max_chars: usize) -> Option<String> {
        let content = self.line_content(line)?;
        if start_char > content.len_chars() {
            return None;
        }
        let end = start_char + max_chars.min(content.len_chars() - start_char);
        Some(content.slice(start_char..end).to_string())
    }
    /// Iterate a checked scalar prefix of the line without copying or
    /// flattening its text (for example, status columns with tab stops).
    pub fn line_prefix_chars(
        &self,
        line: usize,
        scalar_count: usize,
    ) -> Option<impl Iterator<Item = char> + '_> {
        let content = self.line_content(line)?;
        if scalar_count > content.len_chars() {
            return None;
        }
        Some(content.slice(..scalar_count).chars())
    }
    pub fn line_of_char(&self, scalar: usize) -> Option<usize> {
        self.text.try_char_to_line(scalar).ok()
    }
    pub fn line_start_char(&self, line: usize) -> Option<usize> {
        (line < self.line_count()).then(|| self.text.line_to_char(line))
    }
    pub fn char_to_byte(&self, scalar: usize) -> Result<usize, EditError> {
        self.text
            .try_char_to_byte(scalar)
            .map_err(|_| EditError::OutOfBounds)
    }
    pub fn byte_to_char(&self, byte: usize) -> Result<usize, EditError> {
        let (chunk, start_byte, start_char, _) = self
            .text
            .get_chunk_at_byte(byte)
            .ok_or(EditError::OutOfBounds)?;
        let relative = byte - start_byte;
        if !chunk.is_char_boundary(relative) {
            return Err(EditError::InsideCodepoint);
        }
        // The indexed leaf already carries its global scalar offset. Avoid a
        // second tree traversal to round-trip the byte boundary.
        Ok(start_char + ropey::str_utils::byte_to_char_idx(chunk, relative))
    }
    fn cached_long_line(&self, pos: Position) -> Option<&LineIndex> {
        if pos.utf16_column < INDEX_MIN_COLUMN {
            return None;
        }
        let index = if let Some(ready) = self.long_line.ready.get() {
            ready.as_ref()?
        } else {
            // Several qualifying requests for the same line before
            // constructing a map. Isolated and ordinary editing reads stay
            // uncached; construction is paid within repeated real requests.
            if !self.long_line.repeat_line(pos.line) {
                return None;
            }
            let line = self.line_content(pos.line)?;
            if !(INDEX_MIN_BYTES..=INDEX_MAX_BYTES).contains(&line.len_bytes()) {
                self.long_line
                    .candidate
                    .store(usize::MAX, Ordering::Relaxed);
                return None;
            }
            let start = self.line_start_byte(pos.line)?;
            self.long_line
                .ready
                .get_or_init(|| LineIndex::build(pos.line, self.change_epoch, start, line))
                .as_ref()?
        };
        if index.line != pos.line || index.epoch != self.change_epoch {
            return None;
        }
        Some(index)
    }
    pub fn position_to_byte(&self, pos: Position) -> Result<usize, EditError> {
        if pos.line >= self.line_count() {
            return Err(EditError::OutOfBounds);
        }
        if let Some(result) = self
            .cached_long_line(pos)
            .and_then(|i| i.resolve(&self.text, pos.utf16_column))
        {
            return result;
        }
        self.position_to_byte_uncached(pos)
    }
    fn position_to_byte_uncached(&self, pos: Position) -> Result<usize, EditError> {
        let (leaf, leaf_byte, leaf_char, leaf_line) = self
            .text
            .get_chunk_at_line_break(pos.line)
            .ok_or(EditError::OutOfBounds)?;
        let local_start = ropey::str_utils::line_to_byte_idx(leaf, pos.line - leaf_line);
        let base = leaf_byte + local_start;
        if pos.utf16_column == 0 {
            return Ok(base);
        }
        // Typical short lines and offsets are already in this indexed leaf.
        // Scan only that leaf; no full-line slicing or allocation.
        let suffix = &leaf[local_start..];
        if pos.utf16_column >= 32 && pos.utf16_column <= suffix.len() {
            if let Some(offset) = leaf_utf16_offset(suffix, pos.utf16_column, true)? {
                return Ok(base + offset);
            }
        } else if pos.utf16_column <= suffix.len() {
            let mut units = 0;
            for (i, ch) in suffix.char_indices() {
                if units == pos.utf16_column {
                    return Ok(base + i);
                }
                if matches!(ch, '\r' | '\n') {
                    return Err(EditError::OutOfBounds);
                }
                units += ch.len_utf16();
                if units > pos.utf16_column {
                    return Err(EditError::InsideCodepoint);
                }
            }
            if units == pos.utf16_column {
                return Ok(base + suffix.len());
            }
        }
        // Crossing a leaf: convert through the rope's global UTF-16 index
        // instead of extracting/trimming the entire logical line.
        let start_char = leaf_char + ropey::str_utils::byte_to_char_idx(leaf, local_start);
        let units = self
            .text
            .char_to_utf16_cu(start_char)
            .checked_add(pos.utf16_column)
            .ok_or(EditError::OutOfBounds)?;
        let scalar = self
            .text
            .try_utf16_cu_to_char(units)
            .map_err(|_| EditError::OutOfBounds)?;
        let (chunk, chunk_byte, chunk_char, chunk_line) = self
            .text
            .get_chunk_at_char(scalar)
            .ok_or(EditError::OutOfBounds)?;
        let relative = ropey::str_utils::char_to_byte_idx(chunk, scalar - chunk_char);
        let absolute = chunk_byte + relative;
        if chunk_line + ropey::str_utils::byte_to_line_idx(chunk, relative) != pos.line {
            return Err(EditError::OutOfBounds);
        }
        // Logical positions never point inside a CRLF, even if split over
        // two leaves. Check only on actual LF boundaries.
        if chunk.as_bytes().get(relative) == Some(&b'\n')
            && absolute > 0
            && (if relative > 0 {
                chunk.as_bytes()[relative - 1]
            } else {
                self.text.byte(absolute - 1)
            }) == b'\r'
        {
            return Err(EditError::OutOfBounds);
        }
        // UTF-16 to scalar rounds down only for supplementary characters.
        // Normal character targets need no extra index roundtrip.
        if chunk[relative..]
            .chars()
            .next()
            .is_some_and(|ch| ch.len_utf16() == 2)
            && self.text.char_to_utf16_cu(scalar) != units
        {
            return Err(EditError::InsideCodepoint);
        }
        Ok(absolute)
    }
    /// Strict UTF-16 line/column range conversion for two related endpoints,
    /// such as an LSP diagnostic or text edit. Short same-line spans walk
    /// bounded adjacent UTF-8 scalars starting from the already indexed first
    /// endpoint, avoiding an independent line/UTF16 tree lookup for the second.
    pub fn position_range_to_bytes(
        &self,
        start: Position,
        end: Position,
    ) -> Result<Range<usize>, EditError> {
        if (end.line, end.utf16_column) < (start.line, start.utf16_column) {
            return Err(EditError::ReversedRange);
        }
        // Same-line, high-column repeated requests can resolve both
        // endpoints from the same immutable map. A miss counts once.
        let first = if start.line == end.line
            && start.line < self.line_count()
            && start.utf16_column >= INDEX_MIN_COLUMN
        {
            if let Some(result) = self
                .cached_long_line(start)
                .and_then(|i| i.resolve_range(&self.text, start.utf16_column, end.utf16_column))
            {
                return result;
            }
            self.position_to_byte_uncached(start)?
        } else {
            self.position_to_byte(start)?
        };
        if end.line == start.line {
            let units = end.utf16_column - start.utf16_column;
            if units == 0 {
                return Ok(first..first);
            }
            // Indexed independent endpoint for long or multi-line spans.
            // At most 256 UTF-16 units/1 KiB for the adjacent-scalar path.
            if units <= 256 {
                if units >= 16 {
                    let (chunk, start, _, _) = self
                        .text
                        .get_chunk_at_byte(first)
                        .ok_or(EditError::OutOfBounds)?;
                    if let Some(offset) = leaf_utf16_offset(&chunk[first - start..], units, true)? {
                        return Ok(first..first + offset);
                    }
                }
                let (chunks, byte_start, _, _) = self.text.chunks_at_byte(first);
                let mut remaining = units;
                let mut at = first;
                let mut skip = first - byte_start;
                for chunk in chunks {
                    let part = &chunk[skip..];
                    skip = 0;
                    for ch in part.chars() {
                        if matches!(ch, '\r' | '\n') {
                            return Err(EditError::OutOfBounds);
                        }
                        if ch.len_utf16() > remaining {
                            return Err(EditError::InsideCodepoint);
                        }
                        remaining -= ch.len_utf16();
                        at += ch.len_utf8();
                        if remaining == 0 {
                            return Ok(first..at);
                        }
                    }
                }
                return Err(EditError::OutOfBounds);
            }
        }
        Ok(first..self.position_to_byte(end)?)
    }
    pub fn byte_to_position(&self, byte: usize) -> Result<Position, EditError> {
        let scalar = self.byte_to_char(byte)?;
        let line = self.text.char_to_line(scalar);
        let column = scalar - self.text.line_to_char(line);
        let content = self
            .line_content(line)
            .expect("char_to_line returns an existing line");
        if column > content.len_chars() {
            return Err(EditError::InsideLineEnding);
        }
        Ok(Position {
            line,
            utf16_column: content.char_to_utf16_cu(column),
        })
    }
    /// Return only the requested visible span instead of flattening a whole document.
    pub fn text_in_bytes(&self, range: Range<usize>) -> Result<String, EditError> {
        if range.end < range.start {
            return Err(EditError::ReversedRange);
        }
        let (chunk, chunk_start, _, _) = self
            .text
            .get_chunk_at_byte(range.start)
            .ok_or(EditError::OutOfBounds)?;
        let local_start = range.start - chunk_start;
        if !chunk.is_char_boundary(local_start) {
            return Err(EditError::InsideCodepoint);
        }
        let local_end = range.end - chunk_start;
        if local_end <= chunk.len() {
            return chunk
                .get(local_start..local_end)
                .map(str::to_owned)
                .ok_or(EditError::InsideCodepoint);
        }
        // Spanning multiple leaves is still an indexed rope slice, not
        // flattened document text. Preserve the endpoint-specific errors.
        let (end_chunk, end_start, _, _) = self
            .text
            .get_chunk_at_byte(range.end)
            .ok_or(EditError::OutOfBounds)?;
        if !end_chunk.is_char_boundary(range.end - end_start) {
            return Err(EditError::InsideCodepoint);
        }
        Ok(self.text.byte_slice(range).to_string())
    }
    /// Replaces a byte range atomically. Invalid ranges make no change.
    /// Returns false for identical content, without disturbing redo or the saved mark.
    pub fn replace_bytes(
        &mut self,
        range: Range<usize>,
        inserted: &str,
    ) -> Result<bool, EditError> {
        if range.end < range.start {
            return Err(EditError::ReversedRange);
        }
        let start = self.byte_to_char(range.start)?;
        let end = self.byte_to_char(range.end)?;
        let old = self.text.slice(start..end);
        if old == inserted {
            return Ok(false);
        }
        // Fix the preferred writer mode before the original text changes.
        self.preferred_eol();
        let record = old
            .len_bytes()
            .checked_add(inserted.len())
            .is_some_and(|n| n <= self.byte_budget)
            && self.edit_budget > 0;
        let new_rev = self.next_rev;
        let edit = record.then(|| Edit {
            start,
            before: self.rev,
            after: new_rev,
            removed: old.to_string().into_boxed_str(),
            inserted: inserted.into(),
        });
        self.redo.clear();
        self.apply(start..end, inserted);
        self.rev = new_rev;
        self.next_rev += 1;
        self.change_epoch = self.change_epoch.wrapping_add(1);
        self.last_forward = record;
        if let Some(edit) = edit {
            self.undo_bytes += edit.bytes();
            self.undo.push_back(edit);
            while self.undo_bytes > self.byte_budget || self.undo.len() > self.edit_budget {
                self.undo_bytes -= self.undo.pop_front().unwrap().bytes();
            }
        } else {
            self.undo.clear();
            self.undo_bytes = 0;
        }
        Ok(true)
    }
    /// Adapter for native controls that supply whole text only. Scans once for
    /// unchanged prefix/suffix and records only the changed span. Prefer range
    /// edits in latency-sensitive input paths.
    pub fn replace_text(&mut self, text: &str) -> bool {
        let prefix: usize = self
            .text
            .chars()
            .zip(text.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        if prefix == text.len() && prefix == self.len_bytes() {
            return false;
        }
        let max_suffix = (text.len() - prefix).min(self.len_bytes() - prefix);
        let mut suffix = 0;
        for (a, b) in self
            .text
            .chars_at(self.len_chars())
            .reversed()
            .zip(text[prefix..].chars().rev())
        {
            if a != b || a.len_utf8() > max_suffix - suffix {
                break;
            }
            suffix += a.len_utf8();
        }
        self.replace_bytes(
            prefix..self.len_bytes() - suffix,
            &text[prefix..text.len() - suffix],
        )
        .expect("scalar-aligned common prefix/suffix")
    }
    fn apply(&mut self, range: Range<usize>, inserted: &str) {
        // All real forward mutations, undo and redo pass through apply. Drop
        // derived absolute byte offsets even when a revision is restored.
        self.long_line.invalidate();
        let start = range.start;
        if !range.is_empty() {
            self.text.remove(range);
        }
        if !inserted.is_empty() {
            self.text.insert(start, inserted);
        }
    }
    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop_back() else {
            return false;
        };
        self.undo_bytes -= e.bytes();
        self.apply(e.start..e.start + e.inserted.chars().count(), &e.removed);
        self.rev = e.before;
        self.change_epoch = self.change_epoch.wrapping_add(1);
        self.last_forward = false;
        self.redo.push(e);
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        self.apply(e.start..e.start + e.removed.chars().count(), &e.inserted);
        self.rev = e.after;
        self.change_epoch = self.change_epoch.wrapping_add(1);
        self.last_forward = false;
        self.undo_bytes += e.bytes();
        self.undo.push_back(e);
        true
    }
}

#[cfg(test)]
mod budget_tests {
    use super::Document;
    #[test]
    fn truncates_history_by_count_and_bytes() {
        let mut d = Document::new();
        d.edit_budget = 2;
        d.byte_budget = 3;
        for s in ["a", "b", "cc"] {
            let n = d.len_bytes();
            d.replace_bytes(n..n, s).unwrap();
        }
        assert!(d.undo());
        assert!(d.undo());
        assert!(!d.undo());
        assert_eq!(d.to_string(), "a");
        assert!(d.redo());
        assert!(d.redo());
        d.replace_text("a very large replacement");
        assert!(!d.can_undo());
        assert!(!d.can_redo());
        assert!(d.is_dirty());
        d.replace_bytes(0..1, "I").unwrap();
        assert!(d.undo());
        assert_eq!(d.to_string(), "a very large replacement");
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn saved_baseline_shares_the_rope_tree_and_remains_exact_after_edit() {
        let original = "abc😀\r\n".repeat(32_768);
        let mut doc = Document::from(original.as_str());
        let saved = doc.snapshot();
        assert!(saved.text.is_instance(&doc.text));
        assert!(saved.matches(&original));
        doc.replace_bytes(0..1, "x").unwrap();
        assert!(!saved.text.is_instance(&doc.text));
        assert!(saved.matches(&original));
        assert!(!saved.matches(&doc.to_string()));
        assert!(doc.undo());
        assert!(saved.matches(&doc.to_string()));
    }
}

#[cfg(test)]
mod long_line_cache_tests {
    use super::*;
    fn p(line: usize, col: usize) -> Position {
        Position {
            line,
            utf16_column: col,
        }
    }
    fn warm(doc: &Document, line: usize, col: usize) -> usize {
        let mut result = 0;
        for _ in 0..INDEX_HITS {
            result = doc.position_to_byte(p(line, col)).unwrap();
        }
        result
    }
    #[test]
    fn indexed_unicode_and_ascii_invalidation_before_mutation_undo_redo() {
        let line = " λ🦀".repeat(3000);
        let source = format!("header\r\n{line}\r\ntail");
        let mut doc = Document::from(source.as_str());
        let begin = "header\r\n".len();
        let target = 800usize;
        assert_eq!(warm(&doc, 1, target), begin + target / 4 * " λ🦀".len());
        let index = doc.long_line.ready.get().unwrap().as_ref().unwrap();
        assert!(index.points.as_ref().unwrap().len() <= INDEX_MAX_POINTS);
        assert!(index.bytes <= INDEX_MAX_BYTES);
        assert_eq!(
            doc.position_to_byte(p(1, target + 3)),
            Err(EditError::InsideCodepoint)
        );
        assert_eq!(
            doc.position_to_byte(p(1, line.encode_utf16().count() + 1)),
            Err(EditError::OutOfBounds)
        );
        let prior = doc.change_epoch();
        // A no-op does not invalidate an index or alter document history.
        assert!(!doc.replace_bytes(0..0, "").unwrap());
        assert_eq!(
            doc.long_line.ready.get().unwrap().as_ref().unwrap().epoch,
            prior
        );
        // Change a previous logical row, shifting every global byte offset.
        doc.replace_bytes(0..0, "🦀").unwrap();
        assert!(doc.long_line.ready.get().is_none());
        assert_eq!(warm(&doc, 1, target), begin + 4 + target / 4 * " λ🦀".len());
        assert!(doc.undo());
        assert!(doc.long_line.ready.get().is_none());
        assert_eq!(warm(&doc, 1, target), begin + target / 4 * " λ🦀".len());
        assert!(doc.redo());
        assert!(doc.long_line.ready.get().is_none());
        assert_eq!(warm(&doc, 1, target), begin + 4 + target / 4 * " λ🦀".len());
        // Editing the indexed line itself also invalidates the absolute map.
        doc.replace_bytes(begin + 4..begin + 4, "x").unwrap();
        assert!(doc.long_line.ready.get().is_none());
        assert_eq!(
            warm(&doc, 1, target + 1),
            begin + 5 + target / 4 * " λ🦀".len()
        );
        let ascii = Document::from("x".repeat(10000));
        assert_eq!(warm(&ascii, 0, 512), 512);
        assert!(ascii
            .long_line
            .ready
            .get()
            .unwrap()
            .as_ref()
            .unwrap()
            .points
            .is_none());
    }
    #[test]
    fn one_index_per_document_epoch_and_bounded_ineligible_lines() {
        let first = "x".repeat(8000);
        let doc = Document::from(format!("{first}\n{}", "y".repeat(8000)));
        for _ in 0..INDEX_HITS - 1 {
            doc.position_to_byte(p(0, 700)).unwrap();
        }
        assert!(doc.long_line.ready.get().is_none());
        assert_eq!(doc.position_to_byte(p(0, 700)), Ok(700));
        assert_eq!(warm(&doc, 1, 700), 8701);
        assert_eq!(doc.long_line.ready.get().unwrap().as_ref().unwrap().line, 0);
        let huge = Document::from("a".repeat(INDEX_MAX_BYTES + 1));
        assert_eq!(warm(&huge, 0, 700), 700);
        assert!(huge.long_line.ready.get().is_none());
        let short = Document::from("a".repeat(INDEX_MIN_BYTES - 1));
        assert_eq!(warm(&short, 0, 700), 700);
        assert!(short.long_line.ready.get().is_none());
    }
    #[test]
    fn new_document_never_inherits_a_previous_instances_cached_offsets() {
        let first = Document::from(" λ🦀".repeat(3000));
        let second = Document::from("a".repeat(12000));
        assert_eq!(first.revision(), second.revision());
        assert_eq!(first.change_epoch(), second.change_epoch());
        assert_ne!(first.instance_id(), second.instance_id());
        assert_eq!(warm(&first, 0, 800), 1400);
        assert!(second.long_line.ready.get().is_none());
        assert_eq!(warm(&second, 0, 800), 800);
        assert_eq!(first.position_to_byte(p(0, 800)), Ok(1400));
    }
    #[test]
    fn lock_free_published_index_is_send_sync_and_concurrent_read_correct() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Document>();
        let doc = Document::from(" λ🦀".repeat(3000));
        std::thread::scope(|s| {
            for j in 0..4usize {
                let d = &doc;
                s.spawn(move || {
                    for i in 0..64usize {
                        let col = (300 + j * 64 + i) * 4;
                        assert_eq!(d.position_to_byte(p(0, col)), Ok(col / 4 * " λ🦀".len()));
                    }
                });
            }
        });
        assert!(doc.long_line.ready.get().is_some());
    }
}
