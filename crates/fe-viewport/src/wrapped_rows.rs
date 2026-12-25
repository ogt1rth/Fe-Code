//! View-row projection inspired by RSCode dafea1fcdf7d9282d90fbd74d361bcbfd6827402,
//! native/crates/app/src/editor/word_wrap.rs::ViewStarts (Apache-2.0).
//! See LICENSE-RSCODE.txt, NOTICE-RSCODE.txt and WRAPPED_ROWS.md.
//! Changed design: bounded sparse 128-line counts + lazily allocated Fenwick
//! summaries, separate exact visible break map and pending geometry. Retains
//! Fe's Rope as canonical text. No GUI, text flattening or external crate.
use std::collections::{BTreeMap, BTreeSet};
const CHUNK: usize = 128;
pub const MAX_MODEL_LINES: usize = 16 * 1024 * 1024 + 1;
pub const MAX_VIEW_ROWS: usize = 64 * 1024 * 1024;
pub const MAX_CHANGED_LINES: usize = 131_072;
pub const MAX_CHANGED_CHUNKS: usize = 8_192;
pub const MAX_OUT_OF_ORDER: usize = 8_192;
pub const MAX_BATCH: usize = 512;
pub const MAX_SEGMENTS_PER_LINE: u32 = 1_048_576;
pub const MAX_DETAIL_LINES: usize = 512;
pub const MAX_DETAIL_BOUNDARIES: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewKey {
    pub instance: u64,
    pub epoch: u64,
    pub view: u64,
    /// Monotonic per-view generation, changed on width/font/scale/wrap or
    /// geometry-affecting decoration/inlay changes. Old worker replies fail.
    pub layout: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    Bounds,
    Limit,
    Order,
    InvalidBreaks,
    Pending,
    Hidden,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelProjection {
    pub first_view_row: usize,
    pub count: u32,
    /// Unknown counts are provisional 1; never present these as exact wraps.
    pub count_known: bool,
    /// Exact start index only when all preceding logical rows are known.
    pub prefix_known: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewProjection {
    pub model_line: usize,
    pub continuation: u32,
    pub count_known: bool,
    pub prefix_known: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Affinity {
    Next,
    Previous,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollAnchor {
    pub model_line: usize,
    pub utf16_column: usize,
    pub affinity: Affinity,
    pub fraction: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RestoredAnchor {
    pub view_row: usize,
    pub fraction: f64,
    pub prefix_known: bool,
}

/// UTF-16 boundaries provided by real, measured glyph geometry. Empty line
/// has [0,0]. The caller validates EVERY boundary against canonical rope
/// scalar/grapheme/line constraints before publishing. This type does not
/// pretend to be a text shaper or accept guessed break positions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Breaks {
    boundaries: Box<[usize]>,
}
impl Breaks {
    pub fn new(utf16_len: usize, boundaries: Vec<usize>) -> Result<Self, Error> {
        if boundaries.len() > MAX_DETAIL_BOUNDARIES
            || boundaries.len() < 2
            || boundaries.first() != Some(&0)
            || boundaries.last() != Some(&utf16_len)
            || (utf16_len != 0 && boundaries.windows(2).any(|b| b[0] >= b[1]))
            || (utf16_len == 0 && boundaries.len() != 2)
        {
            return Err(Error::InvalidBreaks);
        }
        Ok(Self {
            boundaries: boundaries.into_boxed_slice(),
        })
    }
    pub fn count(&self) -> u32 {
        (self.boundaries.len() - 1) as u32
    }
    pub fn segment(&self, continuation: u32) -> Option<std::ops::Range<usize>> {
        let i = continuation as usize;
        Some(*self.boundaries.get(i)?..*self.boundaries.get(i.checked_add(1)?)?)
    }
    pub fn segment_for_column(&self, column: usize, affinity: Affinity) -> Result<u32, Error> {
        if column > *self.boundaries.last().unwrap() {
            return Err(Error::Bounds);
        }
        if self.count() == 1 {
            return Ok(0);
        }
        let i = match affinity {
            Affinity::Next => self.boundaries.partition_point(|&v| v <= column),
            Affinity::Previous => self.boundaries.partition_point(|&v| v < column),
        }
        .saturating_sub(1);
        Ok(i.min(self.count() as usize - 1) as u32)
    }
}

pub struct WrappedRows {
    key: ViewKey,
    model_lines: usize,
    // A line not in this sparse map projects to one row. Zero is valid for
    // a known hidden/folded line (caller explicitly supplied that decision).
    chunks: BTreeMap<usize, Vec<(u8, u32)>>,
    changed_lines: usize,
    // Fenwick tree of signed (actual count - one) for chunks. Baseline
    // logical rows computed arithmetically. Lazily allocated on first delta.
    sums: Vec<i64>,
    delta: i64,
    known_prefix: usize,
    // Visible exact rows arriving ahead of a sequential background scan.
    known_future: BTreeSet<usize>,
    details: BTreeMap<usize, Breaks>,
    detail_boundaries: usize,
}
impl WrappedRows {
    pub fn new(key: ViewKey, model_lines: usize) -> Result<Self, Error> {
        if model_lines > MAX_MODEL_LINES {
            return Err(Error::Limit);
        }
        Ok(Self {
            key,
            model_lines,
            chunks: BTreeMap::new(),
            changed_lines: 0,
            sums: vec![],
            delta: 0,
            known_prefix: 0,
            known_future: BTreeSet::new(),
            details: BTreeMap::new(),
            detail_boundaries: 0,
        })
    }
    pub fn key(&self) -> ViewKey {
        self.key
    }
    fn chunks_len(&self) -> usize {
        self.model_lines.div_ceil(CHUNK)
    }
    fn base_rows(&self, end_chunk: usize) -> usize {
        (end_chunk * CHUNK).min(self.model_lines)
    }
    fn as_view_rows(&self, base: usize, delta: i64) -> usize {
        (base as i64 + delta) as usize
    }
    pub fn view_rows(&self) -> usize {
        self.as_view_rows(self.model_lines, self.delta)
    }
    pub fn complete(&self) -> bool {
        self.known_prefix == self.model_lines
    }
    pub fn known_prefix(&self) -> usize {
        self.known_prefix
    }
    pub fn is_known(&self, line: usize) -> bool {
        line < self.model_lines && (line < self.known_prefix || self.known_future.contains(&line))
    }
    fn chunk_delta_before(&self, mut end_chunk: usize) -> i64 {
        if self.sums.is_empty() {
            return 0;
        }
        let mut d = 0;
        while end_chunk > 0 {
            d += self.sums[end_chunk];
            end_chunk &= end_chunk - 1;
        }
        d
    }
    fn count_unchecked(&self, line: usize) -> u32 {
        self.chunks
            .get(&(line / CHUNK))
            .and_then(|items| {
                items
                    .binary_search_by_key(&((line % CHUNK) as u8), |&(at, _)| at)
                    .ok()
                    .map(|i| items[i].1)
            })
            .unwrap_or(1)
    }
    pub fn model_to_view(&self, line: usize) -> Result<ModelProjection, Error> {
        if line >= self.model_lines {
            return Err(Error::Bounds);
        }
        let chunk = line / CHUNK;
        let local = (line % CHUNK) as u8;
        let prior = self.chunk_delta_before(chunk)
            + self.chunks.get(&chunk).map_or(0, |items| {
                items
                    .iter()
                    .take_while(|&&(at, _)| at < local)
                    .map(|&(_, count)| i64::from(count) - 1)
                    .sum()
            });
        Ok(ModelProjection {
            first_view_row: self.as_view_rows(line, prior),
            count: self.count_unchecked(line),
            count_known: self.is_known(line),
            prefix_known: line <= self.known_prefix,
        })
    }
    pub fn view_to_model(&self, row: usize) -> Result<ViewProjection, Error> {
        if row >= self.view_rows() {
            return Err(Error::Bounds);
        }
        if self.sums.is_empty() {
            return Ok(ViewProjection {
                model_line: row,
                continuation: 0,
                count_known: self.is_known(row),
                prefix_known: row <= self.known_prefix,
            });
        }
        // Fenwick binary lifting: seek the greatest completed chunk whose
        // projected exclusive end <= row; handles whole hidden chunks.
        let limit = self.chunks_len();
        let mut i = 0;
        let mut d = 0i64;
        let mut step = 1usize;
        while step <= limit / 2 {
            step *= 2
        }
        while step > 0 {
            let next = i + step;
            if next <= limit {
                let nd = d + self.sums[next];
                if self.as_view_rows(self.base_rows(next), nd) <= row {
                    i = next;
                    d = nd;
                }
            }
            step /= 2;
        }
        let mut rest = row - self.as_view_rows(self.base_rows(i), d);
        let start = i * CHUNK;
        let end = (start + CHUNK).min(self.model_lines);
        let mut items = self.chunks.get(&i).into_iter().flatten().peekable();
        for line in start..end {
            let count = if items
                .peek()
                .is_some_and(|&&(offset, _)| offset as usize == line - start)
            {
                items.next().unwrap().1
            } else {
                1
            };
            if rest < count as usize {
                return Ok(ViewProjection {
                    model_line: line,
                    continuation: rest as u32,
                    count_known: self.is_known(line),
                    prefix_known: line <= self.known_prefix,
                });
            }
            rest -= count as usize;
        }
        Err(Error::Bounds)
    }
    /// Publish exact counts in strictly increasing line order. The caller may
    /// compute a bounded visible batch or sequential background batch. All
    /// checks precede any mutation. A false estimate is never a known count.
    pub fn apply_counts(&mut self, key: ViewKey, updates: &[(usize, u32)]) -> Result<(), Error> {
        if key != self.key {
            return Err(Error::Stale);
        }
        if updates.len() > MAX_BATCH {
            return Err(Error::Limit);
        }
        let mut changed = self.changed_lines as i64;
        let mut chunk_count = self.chunks.len() as i64;
        let mut delta = self.delta;
        let mut group: Option<(usize, usize, i64)> = None;
        let mut future = self.known_future.clone();
        let mut prefix = self.known_prefix;
        let mut previous = None;
        for &(line, count) in updates {
            if line >= self.model_lines {
                return Err(Error::Bounds);
            }
            if count > MAX_SEGMENTS_PER_LINE {
                return Err(Error::Limit);
            }
            if previous.is_some_and(|p| p >= line) {
                return Err(Error::Order);
            }
            previous = Some(line);
            let chunk = line / CHUNK;
            if group.is_none_or(|(at, _, _)| at != chunk) {
                if let Some((_, before, after)) = group.take() {
                    chunk_count += i64::from(after > 0) - i64::from(before > 0);
                }
                let n = self.chunks.get(&chunk).map_or(0, Vec::len);
                group = Some((chunk, n, n as i64));
            }
            let old = self.count_unchecked(line);
            let entries = i64::from(count != 1) - i64::from(old != 1);
            changed += entries;
            group.as_mut().unwrap().2 += entries;
            delta += i64::from(count) - i64::from(old);
            if line >= prefix {
                future.insert(line);
            }
        }
        if let Some((_, before, after)) = group {
            chunk_count += i64::from(after > 0) - i64::from(before > 0);
        }
        while future.remove(&prefix) {
            prefix += 1;
        }
        let rows = self.model_lines as i64 + delta;
        if !(0..=MAX_CHANGED_LINES as i64).contains(&changed)
            || !(0..=MAX_CHANGED_CHUNKS as i64).contains(&chunk_count)
            || !(0..=MAX_VIEW_ROWS as i64).contains(&rows)
            || future.len() > MAX_OUT_OF_ORDER
        {
            return Err(Error::Limit);
        }
        if self.sums.is_empty() && changed > 0 {
            self.sums = vec![0; self.chunks_len() + 1];
        }
        for &(line, count) in updates {
            let old = self.count_unchecked(line);
            if old == count {
                continue;
            }
            let chunk = line / CHUNK;
            let offset = (line % CHUNK) as u8;
            let items = self.chunks.entry(chunk).or_default();
            match items.binary_search_by_key(&offset, |&(at, _)| at) {
                Ok(i) => {
                    if count == 1 {
                        items.remove(i);
                    } else {
                        items[i].1 = count;
                    }
                }
                Err(i) => {
                    if count != 1 {
                        items.insert(i, (offset, count));
                    }
                }
            }
            if items.is_empty() {
                self.chunks.remove(&chunk);
            }
            let mut i = chunk + 1;
            while i < self.sums.len() {
                self.sums[i] += i64::from(count) - i64::from(old);
                i += i & i.wrapping_neg();
            }
            // A changed count invalidates precisely this line's old details.
            self.drop_detail(line);
        }
        self.changed_lines = changed as usize;
        self.delta = delta;
        self.known_prefix = prefix;
        self.known_future = future;
        if self.changed_lines == 0 {
            self.sums.clear();
            self.sums.shrink_to_fit();
        }
        Ok(())
    }
    fn drop_detail(&mut self, line: usize) {
        if let Some(b) = self.details.remove(&line) {
            self.detail_boundaries -= b.boundaries.len();
        }
    }
    /// Explicit bounded visible-detail eviction. Summary counts stay exact.
    pub fn forget_detail(&mut self, key: ViewKey, line: usize) -> Result<(), Error> {
        if key != self.key {
            return Err(Error::Stale);
        }
        if line >= self.model_lines {
            return Err(Error::Bounds);
        }
        self.drop_detail(line);
        Ok(())
    }
    /// Publish a fully verified, measured line's breaks and its exact count;
    /// the caller can replace old widths with refinement within the same key.
    pub fn publish_detail(
        &mut self,
        key: ViewKey,
        line: usize,
        breaks: Breaks,
    ) -> Result<(), Error> {
        if key != self.key {
            return Err(Error::Stale);
        }
        let existing = self.details.get(&line);
        let n = self.detail_boundaries - existing.map_or(0, |b| b.boundaries.len())
            + breaks.boundaries.len();
        if n > MAX_DETAIL_BOUNDARIES
            || self.details.len() + usize::from(existing.is_none()) > MAX_DETAIL_LINES
        {
            return Err(Error::Limit);
        }
        self.apply_counts(key, &[(line, breaks.count())])?;
        self.drop_detail(line);
        self.detail_boundaries += breaks.boundaries.len();
        self.details.insert(line, breaks);
        Ok(())
    }
    pub fn segment(&self, line: usize, continuation: u32) -> Result<std::ops::Range<usize>, Error> {
        let p = self.model_to_view(line)?;
        if !p.count_known {
            return Err(Error::Pending);
        }
        if p.count == 0 {
            return Err(Error::Hidden);
        }
        self.details
            .get(&line)
            .ok_or(Error::Pending)?
            .segment(continuation)
            .ok_or(Error::Bounds)
    }
    /// Capture the actual UTF16 start of the top painted wrapped segment.
    /// Never infer a pending row boundary from width or a scalar guess.
    pub fn capture_anchor(&self, view_row: usize, fraction: f64) -> Result<ScrollAnchor, Error> {
        if !fraction.is_finite() || !(0.0..1.0).contains(&fraction) {
            return Err(Error::Bounds);
        }
        let p = self.view_to_model(view_row)?;
        let range = self.segment(p.model_line, p.continuation)?;
        Ok(ScrollAnchor {
            model_line: p.model_line,
            utf16_column: range.start,
            affinity: Affinity::Next,
            fraction,
        })
    }
    /// Restore a caller-remapped logical anchor after count/refined break
    /// updates or into a fresh index with changed layout/revision key.
    pub fn restore_anchor(&self, a: ScrollAnchor) -> Result<RestoredAnchor, Error> {
        if !a.fraction.is_finite() || !(0.0..1.0).contains(&a.fraction) {
            return Err(Error::Bounds);
        }
        let p = self.model_to_view(a.model_line)?;
        if !p.count_known {
            return Err(Error::Pending);
        }
        if p.count == 0 {
            return Err(Error::Hidden);
        }
        let continuation = self
            .details
            .get(&a.model_line)
            .ok_or(Error::Pending)?
            .segment_for_column(a.utf16_column, a.affinity)?;
        Ok(RestoredAnchor {
            view_row: p.first_view_row + continuation as usize,
            fraction: a.fraction,
            prefix_known: p.prefix_known,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: ViewKey = ViewKey {
        instance: 1,
        epoch: 1,
        view: 7,
        layout: 2,
    };
    fn compare(x: &WrappedRows, counts: &[u32]) {
        let mut view = 0;
        for (line, &count) in counts.iter().enumerate() {
            let p = x.model_to_view(line).unwrap();
            assert_eq!((p.first_view_row, p.count), (view, count));
            assert!(p.prefix_known && p.count_known);
            for i in 0..count {
                let q = x.view_to_model(view).unwrap();
                assert_eq!((q.model_line, q.continuation), (line, i));
                view += 1;
            }
        }
        assert_eq!(x.view_rows(), view);
        assert_eq!(x.view_to_model(view), Err(Error::Bounds));
    }
    #[test]
    fn hidden_chunk_and_known_updates_match_dense_reference() {
        let mut x = WrappedRows::new(KEY, 400).unwrap();
        let mut counts: Vec<u32> = (0..400)
            .map(|i| {
                if (128..256).contains(&i) {
                    0
                } else {
                    1 + i as u32 % 5
                }
            })
            .collect();
        x.apply_counts(KEY, &counts.iter().copied().enumerate().collect::<Vec<_>>())
            .unwrap();
        assert!(x.complete());
        compare(&x, &counts);
        x.apply_counts(KEY, &[(127, 9), (128, 1), (255, 7), (256, 0), (399, 0)])
            .unwrap();
        for (l, c) in [(127, 9), (128, 1), (255, 7), (256, 0), (399, 0)] {
            counts[l] = c;
        }
        compare(&x, &counts);
        x.apply_counts(KEY, &(0..400).map(|l| (l, 1)).collect::<Vec<_>>())
            .unwrap();
        compare(&x, &vec![1; 400]);
        assert!(x.sums.is_empty());
        assert!(x.chunks.is_empty());
    }
    #[test]
    fn late_count_before_scroll_anchor_preserves_utf16_boundary() {
        let mut x = WrappedRows::new(KEY, 500).unwrap();
        x.publish_detail(KEY, 9, Breaks::new(20, vec![0, 5, 11, 20]).unwrap())
            .unwrap();
        assert_eq!(x.view_rows(), 502);
        assert!(!x.model_to_view(9).unwrap().prefix_known);
        let anchor = x.capture_anchor(10, 0.4).unwrap();
        assert_eq!(anchor.utf16_column, 5);
        x.apply_counts(KEY, &[(0, 4), (1, 0), (8, 2)]).unwrap();
        let got = x.restore_anchor(anchor).unwrap();
        assert_eq!((got.view_row, got.fraction), (13, 0.4));
        // A different measured layout with unchanged line count but refined breaks.
        x.publish_detail(KEY, 9, Breaks::new(20, vec![0, 4, 8, 20]).unwrap())
            .unwrap();
        assert_eq!(x.restore_anchor(anchor).unwrap().view_row, 13);
        x.forget_detail(KEY, 9).unwrap();
        assert_eq!(x.restore_anchor(anchor), Err(Error::Pending));
        assert_eq!(x.model_to_view(9).unwrap().count, 3);
    }
    #[test]
    fn exact_break_affinity_and_empty_line() {
        let b = Breaks::new(10, vec![0, 3, 7, 10]).unwrap();
        assert_eq!(b.segment_for_column(3, Affinity::Previous), Ok(0));
        assert_eq!(b.segment_for_column(3, Affinity::Next), Ok(1));
        assert_eq!(b.segment_for_column(10, Affinity::Next), Ok(2));
        assert_eq!(Breaks::new(0, vec![0, 0]).unwrap().segment(0), Some(0..0));
        assert_eq!(
            Breaks::new(10, vec![0, 7, 3, 10]),
            Err(Error::InvalidBreaks)
        );
    }
    #[test]
    fn stale_and_invalid_batches_are_atomic() {
        let mut x = WrappedRows::new(KEY, 3).unwrap();
        x.apply_counts(KEY, &[(0, 2)]).unwrap();
        let old = x.view_rows();
        let prior = x.known_prefix();
        let stale = ViewKey { epoch: 2, ..KEY };
        assert_eq!(x.apply_counts(stale, &[(1, 3)]), Err(Error::Stale));
        assert_eq!(x.apply_counts(KEY, &[(1, 4), (3, 1)]), Err(Error::Bounds));
        assert_eq!(x.apply_counts(KEY, &[(1, 4), (1, 1)]), Err(Error::Order));
        assert_eq!(
            x.apply_counts(KEY, &[(1, MAX_SEGMENTS_PER_LINE + 1)]),
            Err(Error::Limit)
        );
        assert_eq!((x.view_rows(), x.known_prefix()), (old, prior));
        assert_eq!(x.segment(1, 0), Err(Error::Pending));
        let mut fresh = WrappedRows::new(stale, 3).unwrap();
        assert_eq!(fresh.apply_counts(KEY, &[(0, 2)]), Err(Error::Stale));
        assert_eq!(fresh.view_rows(), 3);
    }
    #[test]
    fn huge_empty_projection_allocates_no_dense_index() {
        let x = WrappedRows::new(KEY, MAX_MODEL_LINES).unwrap();
        assert_eq!(x.view_rows(), MAX_MODEL_LINES);
        assert!(x.sums.is_empty() && x.chunks.is_empty() && x.details.is_empty());
        assert_eq!(
            x.view_to_model(MAX_MODEL_LINES - 1).unwrap().model_line,
            MAX_MODEL_LINES - 1
        );
        assert!(matches!(
            WrappedRows::new(KEY, MAX_MODEL_LINES + 1),
            Err(Error::Limit)
        ));
    }
    #[test]
    fn all_hidden_and_exclusive_boundary_are_exact() {
        let mut index = WrappedRows::new(KEY, 256).unwrap();
        index
            .apply_counts(KEY, &(0..256).map(|line| (line, 0)).collect::<Vec<_>>())
            .unwrap();
        assert!(index.complete());
        assert_eq!(index.view_rows(), 0);
        assert_eq!(index.view_to_model(0), Err(Error::Bounds));
        assert_eq!(index.model_to_view(129).unwrap().first_view_row, 0);
        assert_eq!(index.segment(129, 0), Err(Error::Hidden));
        index.apply_counts(KEY, &[(200, 2)]).unwrap();
        assert_eq!(index.view_rows(), 2);
        assert_eq!(
            index.view_to_model(0).unwrap(),
            ViewProjection {
                model_line: 200,
                continuation: 0,
                count_known: true,
                prefix_known: true,
            }
        );
        assert_eq!(index.view_to_model(1).unwrap().continuation, 1);
        assert_eq!(index.view_to_model(2), Err(Error::Bounds));
    }

    #[test]
    fn cumulative_view_limit_and_detail_limit_fail_before_mutating() {
        let mut index = WrappedRows::new(KEY, 96).unwrap();
        let excessive = (0..64)
            .map(|line| (line, MAX_SEGMENTS_PER_LINE))
            .collect::<Vec<_>>();
        assert_eq!(index.apply_counts(KEY, &excessive), Err(Error::Limit));
        assert_eq!(index.view_rows(), 96);
        assert_eq!(index.known_prefix(), 0);
        assert!(index.sums.is_empty() && index.chunks.is_empty());
        let excessive_batch = vec![(0, 2); MAX_BATCH + 1];
        assert_eq!(index.apply_counts(KEY, &excessive_batch), Err(Error::Limit));

        let breaks = Breaks::new(
            MAX_DETAIL_BOUNDARIES - 1,
            (0..MAX_DETAIL_BOUNDARIES).collect(),
        )
        .unwrap();
        index.publish_detail(KEY, 0, breaks).unwrap();
        assert_eq!(index.detail_boundaries, MAX_DETAIL_BOUNDARIES);
        let stale = ViewKey {
            layout: KEY.layout + 1,
            ..KEY
        };
        assert_eq!(index.forget_detail(stale, 0), Err(Error::Stale));
        let total = index.view_rows();
        assert_eq!(
            index.publish_detail(KEY, 1, Breaks::new(1, vec![0, 1]).unwrap()),
            Err(Error::Limit)
        );
        assert_eq!(index.segment(0, 0), Ok(0..1));
        assert_eq!(index.segment(1, 0), Err(Error::Pending));
        assert_eq!(index.view_rows(), total);
        index.forget_detail(KEY, 0).unwrap();
        index
            .publish_detail(KEY, 1, Breaks::new(1, vec![0, 1]).unwrap())
            .unwrap();
        assert_eq!(index.segment(1, 0), Ok(0..1));
        assert_eq!(
            index.model_to_view(0).unwrap().count,
            (MAX_DETAIL_BOUNDARIES - 1) as u32
        );
    }

    #[test]
    fn seeded_sparse_counts_inverse_and_exact_prefix() {
        let mut x = WrappedRows::new(KEY, 1025).unwrap();
        let mut counts = vec![1u32; 1025];
        for a in (0..counts.len()).step_by(MAX_BATCH) {
            let end = (a + MAX_BATCH).min(counts.len());
            x.apply_counts(KEY, &(a..end).map(|l| (l, 1)).collect::<Vec<_>>())
                .unwrap();
        }
        let mut seed = 19u32;
        for _ in 0..200 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let line = seed as usize % counts.len();
            let count = (seed >> 24) % 8;
            x.apply_counts(KEY, &[(line, count)]).unwrap();
            counts[line] = count;
        }
        compare(&x, &counts);
    }
}
