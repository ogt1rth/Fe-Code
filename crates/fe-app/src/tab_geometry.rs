//! Source-derived tab advances for native small and virtual editors. Preserve original
//! text (including tabs and line endings), scalar/UTF-16 indices, and syntax
//! section byte ranges. The renderer must consume these widths **before** its
//! normal line-breaking, glyph tessellation and cursor geometry.
//!
//! Adapted from pinned Code-OSS revision 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
//! `src/vs/editor/common/viewLayout/viewLineRenderer.ts` (_renderLine)
//! and `src/vs/base/common/strings.ts` (isFullWidthCharacter), Microsoft
//! Corporation, MIT, see docs/parity/CODE-OSS-LICENSE.txt.
//!
//! This is the ordinary (no injected text/faux indentation or expanded control
//! characters) logical column rule, not an implementation of browser shaping,
//! bidi, or wrapping indentation. UTF-16 units count, and the reference's
//! explicitly full-width BMP ranges occupy two logical cells. Actual native
//! pixel advances belong to the renderer's own font metrics and rounding.

/// Sorted (original UTF-8 byte offset, nonzero number of space cells) for each
/// literal tab. Logical columns carry through syntax sections and wrapped
/// continuations; they reset only on original EOLs, not on visual rows.
/// Invalid settings yield no overrides; the settings registry accepts 1..=100.
pub(crate) fn widths(text: &str, tab_size: u8) -> Vec<(usize, u8)> {
    widths_at(text, tab_size, 0)
}

/// Same logical column rule at an exact clipped origin. Offsets remain local
/// UTF-8 byte coordinates in the unexpanded original fragment.
pub(crate) fn widths_at(text: &str, tab_size: u8, origin_mod: u8) -> Vec<(usize, u8)> {
    if !(1..=100).contains(&tab_size) || !text.as_bytes().contains(&b'\t') {
        return Vec::new();
    }
    let mut result = Vec::new();
    let size = usize::from(tab_size);
    // Only the remainder matters when finding the next tab stop. This also
    // avoids an accumulated column overflow in extraordinarily long lines.
    let mut column_mod = usize::from(origin_mod) % size;
    for (byte, ch) in text.char_indices() {
        match ch {
            '\r' | '\n' => column_mod = 0,
            '\t' => {
                result.push((byte, (size - column_mod) as u8));
                column_mod = 0;
            }
            _ => {
                let cells = logical_cells(ch);
                column_mod = (column_mod + cells) % size;
            }
        }
    }
    result
}

/// Exact ranges from the pinned Code-OSS isFullWidthCharacter predicate. Do
/// not substitute an unrelated Unicode width library: Monaco increments its
/// logical counter for UTF-16 units, including the surrogate pair of an emoji.
fn is_reference_fullwidth(ch: char) -> bool {
    matches!(ch as u32, 0x2e80..=0xd7af | 0xf900..=0xfaff | 0xff01..=0xff5e | 0xffe0..=0xffe6)
}

fn logical_cells(ch: char) -> usize {
    if is_reference_fullwidth(ch) {
        2
    } else {
        ch.len_utf16()
    }
}

// Exact modulo after a logical line segment. A tab establishes a new zero
// remainder regardless of its previous width, so only the suffix after the
// last tab matters. ASCII runs need no per-character Unicode decoding.
fn segment_remainder(text: &str, mut rem: u8, size: u8) -> u8 {
    let suffix = if let Some((_, suffix)) = text.rsplit_once('\t') {
        rem = 0;
        suffix
    } else {
        text
    };
    let size = usize::from(size);
    if suffix.is_ascii() {
        return ((usize::from(rem) + suffix.len()) % size) as u8;
    }
    suffix.chars().fold(rem, |r, ch| {
        ((usize::from(r) + logical_cells(ch)) % size) as u8
    })
}

use eframe::egui;
use fe_buffer::{Document, Snapshot};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    time::Duration,
};

// Existing app document cap. No unbounded line scans on the paint thread.
// 512 row entries exceed the renderer's maximum 400 visible rows. Regular
// checkpoints occupy at most MAX_DOCUMENT_BYTES/STRIDE + MAX_ROWS entries
// across a single valid document (UTF-8 scalar count <= byte count).
const MAX_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;
const MAX_ROWS: usize = 512;
const STRIDE: usize = 4096;
const REVERSE_PROBE: usize = 2048;
const FRAME_SCALARS: usize = 32 * 1024;
const ROW_SCALARS: usize = 8 * 1024;
const BACKGROUND_THRESHOLD: usize = 64 * 1024;

// Exactly one exceptional prefix index worker across all virtual views.
// A stale/replaced/dropped view cancels its job cooperatively; the RAII permit
// releases on failure, successful completion, panic, or canceled thread.
static LARGE_PREFIX_BUSY: AtomicBool = AtomicBool::new(false);
struct Permit;
impl Permit {
    fn acquire() -> Option<Self> {
        LARGE_PREFIX_BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        LARGE_PREFIX_BUSY.store(false, Ordering::Release);
    }
}

// Release the single worker permit *before* waking the editor, even if
// grammar-independent prefix traversal panics or native thread spawn fails.
struct WorkerGuard {
    permit: Option<Permit>,
    ctx: egui::Context,
}
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        drop(self.permit.take());
        self.ctx.request_repaint();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stamp {
    instance: u64,
    epoch: u64,
    size: u8,
}
impl Stamp {
    fn of(doc: &Document, size: u8) -> Self {
        Self {
            instance: doc.instance_id(),
            epoch: doc.change_epoch(),
            size,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Point {
    scalar: usize,
    rem: u8,
}
impl Point {
    const ZERO: Self = Self { scalar: 0, rem: 0 };
}
struct RowIndex {
    regular: Vec<Point>,
    last: Point,
    reverse_probed: Option<usize>,
    touched: u64,
    worker_failed: bool,
}
impl RowIndex {
    fn new(touched: u64) -> Self {
        Self {
            regular: vec![Point::ZERO],
            last: Point::ZERO,
            reverse_probed: None,
            touched,
            worker_failed: false,
        }
    }
    fn base(&self, target: usize) -> Point {
        let i = self
            .regular
            .partition_point(|p| p.scalar <= target)
            .saturating_sub(1);
        let base = self.regular[i];
        if self.last.scalar >= base.scalar && self.last.scalar <= target {
            self.last
        } else {
            base
        }
    }
    fn checkpoint(&mut self, p: Point) {
        debug_assert_eq!(p.scalar % STRIDE, 0);
        match self.regular.binary_search_by_key(&p.scalar, |p| p.scalar) {
            Ok(i) => debug_assert_eq!(self.regular[i], p),
            Err(i) => self.regular.insert(i, p),
        }
    }
}

// Distribute a fixed paint-thread scalar budget across all visible rows.
// A pathological first row cannot spend the budget reserved for siblings.
// Rows with no clipped tab need zero prefix scans, leaving their share for
// later rows. Every requested row gets deterministic progress when a worker
// is occupied (or unable to start).
pub(crate) struct FrameBudget {
    remaining: usize,
    rows_left: usize,
    row_left: usize,
}
impl FrameBudget {
    fn new(rows: usize) -> Self {
        Self {
            remaining: FRAME_SCALARS,
            rows_left: rows.max(1),
            row_left: 0,
        }
    }
    pub(crate) fn begin_row(&mut self) {
        self.row_left = (self.remaining / self.rows_left.max(1)).min(ROW_SCALARS);
        self.rows_left = self.rows_left.saturating_sub(1);
    }
    fn available(&self) -> usize {
        self.row_left.min(self.remaining)
    }
    fn spend(&mut self, n: usize) {
        debug_assert!(n <= self.available());
        self.row_left -= n;
        self.remaining -= n;
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Alignment {
    Ready(Vec<(usize, u8)>),
    Pending,
    Unavailable,
}

struct Build {
    regular: Vec<Point>,
    last: Point,
}
struct Background {
    stamp: Stamp,
    row: usize,
    target: usize,
    cancel: Arc<AtomicBool>,
    receiver: Receiver<Option<Build>>,
}
impl Drop for Background {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

/// Actual immutable source traversal on the exceptional background job.
/// Collect only STRIDE checkpoints, not copied source or a per-glyph array.
/// Stop promptly on cancellation between rope leaves.
fn build_prefix(
    snapshot: Snapshot,
    start: usize,
    end: usize,
    base: Point,
    target: usize,
    size: u8,
    cancel: &AtomicBool,
) -> Option<Build> {
    if start > end {
        return None;
    }
    let mut at = 0usize;
    let mut point = base;
    let mut regular = Vec::new();
    for chunk in snapshot.chunks() {
        if cancel.load(Ordering::Acquire) {
            return None;
        }
        let chunk_end = at.checked_add(chunk.len())?;
        if chunk_end > start && at < end {
            let local_start = start.saturating_sub(at);
            let local_end = end.min(chunk_end) - at;
            let slice = chunk.get(local_start..local_end)?;
            for ch in slice.chars() {
                point.rem = if ch == '\t' {
                    0
                } else {
                    ((usize::from(point.rem) + logical_cells(ch)) % usize::from(size)) as u8
                };
                point.scalar += 1;
                if point.scalar.is_multiple_of(STRIDE) {
                    regular.push(point);
                }
            }
        }
        at = chunk_end;
        if at >= end {
            break;
        }
    }
    drop(snapshot);
    if cancel.load(Ordering::Acquire) || point.scalar != target {
        return None;
    }
    Some(Build {
        regular,
        last: point,
    })
}

/// Per-view, revision-keyed logical context for horizontally clipped tabs.
/// The common case takes at most one bounded segment behind the visible
/// fragment. Long prefixes build once, incrementally or on the single
/// exceptional worker; a repeated frame never re-scans an indexed prefix.
#[derive(Default)]
pub(crate) struct PrefixCache {
    stamp: Option<Stamp>,
    rows: BTreeMap<usize, RowIndex>,
    counter: u64,
    background: Option<Background>,
}
impl PrefixCache {
    pub(crate) fn begin_frame(
        &mut self,
        doc: &Document,
        size: u8,
        visible_rows: usize,
    ) -> FrameBudget {
        let stamp = Stamp::of(doc, size);
        if self.stamp != Some(stamp) {
            self.rows.clear();
            self.background = None; // cancellation on old doc/epoch/size
            self.stamp = Some(stamp);
        }
        self.poll();
        FrameBudget::new(visible_rows)
    }
    fn poll(&mut self) {
        let Some(job) = self.background.as_ref() else {
            return;
        };
        let output = match job.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(None),
            Err(TryRecvError::Empty) => None,
        };
        if let Some(output) = output {
            let job = self.background.take().unwrap();
            if self.stamp == Some(job.stamp) {
                if let Some(row) = self.rows.get_mut(&job.row) {
                    match output {
                        Some(result) => {
                            for point in result.regular {
                                row.checkpoint(point);
                            }
                            if result.last.scalar >= row.last.scalar {
                                row.last = result.last;
                            }
                        }
                        None => row.worker_failed = true,
                    }
                }
            }
        }
    }
    fn touch(&mut self, row: usize) {
        self.counter = self.counter.saturating_add(1);
        if !self.rows.contains_key(&row) && self.rows.len() >= MAX_ROWS {
            // Do not cancel/discard the bounded current worker's row just
            // because another view line scrolled into this pane.
            let working = self.background.as_ref().map(|j| j.row);
            if let Some(old) = self
                .rows
                .iter()
                .filter(|(id, _)| Some(**id) != working)
                .min_by_key(|(_, r)| r.touched)
                .map(|(id, _)| *id)
            {
                self.rows.remove(&old);
            }
        }
        self.rows
            .entry(row)
            .or_insert_with(|| RowIndex::new(self.counter))
            .touched = self.counter;
    }
    fn start_background(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        row: usize,
        base: Point,
        target: usize,
        size: u8,
    ) -> bool {
        if self.background.is_some() {
            return false;
        }
        let Some(permit) = Permit::acquire() else {
            return false;
        };
        let Some(line_start) = doc.line_start_char(row) else {
            return false;
        };
        let Ok(start) = doc.char_to_byte(line_start + base.scalar) else {
            return false;
        };
        let Ok(end) = doc.char_to_byte(line_start + target) else {
            return false;
        };
        let stamp = Stamp::of(doc, size);
        let snapshot = doc.snapshot();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, receiver) = mpsc::sync_channel(1);
        let guard = WorkerGuard {
            permit: Some(permit),
            ctx: ctx.clone(),
        };
        if std::thread::Builder::new()
            .name("fe-tab-prefix".into())
            .spawn(move || {
                let _guard = guard;
                let result = build_prefix(snapshot, start, end, base, target, size, &flag);
                if !flag.load(Ordering::Acquire) {
                    let _ = tx.send(result);
                }
                // Guard wakes the next waiting view even if this original
                // view closed or the background calculation failed.
            })
            .is_ok()
        {
            self.background = Some(Background {
                stamp,
                row,
                target,
                cancel,
                receiver,
            });
            true
        } else {
            self.rows.get_mut(&row).unwrap().worker_failed = true;
            false
        }
    }
    fn remainder(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        row: usize,
        target: usize,
        size: u8,
        budget: &mut FrameBudget,
    ) -> Option<u8> {
        if target == 0 {
            return Some(0);
        }
        if self.stamp != Some(Stamp::of(doc, size)) || target > doc.line_chars(row)? {
            return None;
        }
        self.touch(row);
        let index = self.rows.get_mut(&row).unwrap();
        let mut base = index.base(target);
        if base.scalar == target {
            return Some(base.rem);
        }
        // Typical clipped code has a preceding literal tab within a few
        // cells. Find that reset directly; no need to walk from column zero.
        let available = budget.available();
        if (target - base.scalar > STRIDE || target - base.scalar > available)
            && index.reverse_probed != Some(target)
            && available >= 2
        {
            let count = target.min(REVERSE_PROBE).min(available / 2);
            let preceding = doc.line_segment(row, target - count, count)?;
            budget.spend(count);
            index.reverse_probed = Some(target);
            if let Some((_, suffix)) = preceding.rsplit_once('\t') {
                let rem = segment_remainder(suffix, 0, size);
                index.last = Point {
                    scalar: target,
                    rem,
                };
                return Some(rem);
            }
            if count == target {
                let rem = segment_remainder(&preceding, 0, size);
                index.last = Point {
                    scalar: target,
                    rem,
                };
                return Some(rem);
            }
        }
        // A long unresolved prefix is exceptional. The process-wide worker
        // can compute it from an immutable checked range without blocking
        // native input. Other visible rows still get their per-pass budget.
        if self
            .background
            .as_ref()
            .is_some_and(|job| job.row == row && job.target >= target)
            && target - base.scalar > budget.available()
        {
            return None;
        }
        if target - base.scalar > BACKGROUND_THRESHOLD
            && !index.worker_failed
            && self.start_background(ctx, doc, row, base, target, size)
        {
            return None;
        }
        let index = self.rows.get_mut(&row).unwrap();
        while base.scalar < target && budget.available() > 0 {
            let next = (base.scalar / STRIDE + 1) * STRIDE;
            let count = (target - base.scalar)
                .min(next - base.scalar)
                .min(budget.available());
            let segment = doc.line_segment(row, base.scalar, count)?;
            budget.spend(count);
            base = Point {
                scalar: base.scalar + count,
                rem: segment_remainder(&segment, base.rem, size),
            };
            if base.scalar.is_multiple_of(STRIDE) {
                index.checkpoint(base);
            }
            index.last = base;
        }
        (base.scalar == target).then_some(base.rem)
    }
    pub(crate) fn overrides(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        row: usize,
        start: usize,
        text: &str,
        budget: &mut FrameBudget,
    ) -> Alignment {
        if !text.as_bytes().contains(&b'\t') {
            return Alignment::Ready(Vec::new());
        }
        let Some(stamp) = self.stamp else {
            return Alignment::Unavailable;
        };
        let size = stamp.size;
        if !(1..=100).contains(&size) || stamp != Stamp::of(doc, size) {
            return Alignment::Unavailable;
        }
        if start == 0 {
            return Alignment::Ready(widths(text, size));
        }
        if doc.len_bytes() > MAX_DOCUMENT_BYTES || doc.line_chars(row).is_none_or(|n| start > n) {
            return Alignment::Unavailable;
        }
        match self.remainder(ctx, doc, row, start, size, budget) {
            Some(rem) => Alignment::Ready(widths_at(text, size, rem)),
            None => Alignment::Pending,
        }
    }
    pub(crate) fn repaint_pending(&self, ctx: &egui::Context, row: usize) {
        // The background worker posts its own completion wake. A small
        // bounded cadence is only needed for incremental sibling progress
        // or when another view owns the global permit.
        if self.background.as_ref().is_none_or(|job| job.row != row) {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

/// Use egui's actual glyph shaping and cursor math with literal-tab advances
/// supplied before layout. No spaces are inserted and no scalar index moves.
pub(crate) fn row_galley(
    ui: &egui::Ui,
    text: String,
    font: &egui::FontId,
    color: egui::Color32,
    tab_width_overrides: Vec<(usize, u8)>,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text, font.clone(), color, f32::INFINITY);
    job.tab_width_overrides = tab_width_overrides;
    ui.fonts(|f| f.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_stops_use_preceding_columns_and_original_eols() {
        let text = "\tA\tB\t\t\r\n x\t\n\rZ\t";
        for (tab, expected) in [
            (2, vec![2, 1, 1, 2, 2, 1]),
            (4, vec![4, 3, 3, 4, 2, 3]),
            (8, vec![8, 7, 7, 8, 6, 7]),
        ] {
            let plan = widths(text, tab);
            assert_eq!(
                plan.iter().map(|(_, cells)| *cells).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                plan.iter().map(|(byte, _)| *byte).collect::<Vec<_>>(),
                text.match_indices('\t')
                    .map(|(byte, _)| byte)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn unicode_reference_cells_preserve_original_byte_offsets() {
        let text = "é\t界\t😀\ta\u{0301}\tＡ\t￦\tｦ\t";
        let expected = vec![3, 2, 2, 2, 2, 2, 3];
        let plan = widths(text, 4);
        assert_eq!(plan.iter().map(|(_, n)| *n).collect::<Vec<_>>(), expected);
        for &(byte, _) in &plan {
            assert!(text.is_char_boundary(byte));
            assert_eq!(text.as_bytes()[byte], b'\t');
        }
        assert_eq!(plan.len(), text.matches('\t').count());
    }

    #[test]
    fn invalid_and_tabless_inputs_do_not_allocate_override_entries() {
        assert!(widths("ABC\t", 0).is_empty());
        assert!(widths("ABC\t", 101).is_empty());
        assert!(widths("界😀", 4).is_empty());
        assert_eq!(widths("abc\t\t", 1), vec![(3, 1), (4, 1)]);
        assert_eq!(widths("abc\t\t", 100), vec![(3, 97), (4, 100)]);
    }
}

#[cfg(test)]
mod actual_egui_layout {
    use super::widths;
    use eframe::egui::{
        self as e,
        text::{LayoutJob, LayoutSection},
        Color32, FontId, TextFormat,
    };
    const EPS: f32 = 0.002;
    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < EPS, "{a} != {b}");
    }
    fn fmt(color: Color32) -> TextFormat {
        let mut f = TextFormat::simple(FontId::monospace(14.), color);
        f.line_height = Some(22.);
        f
    }
    fn job(text: &str, size: u8, wrap: f32) -> LayoutJob {
        let mut j = LayoutJob::single_section(text.into(), fmt(Color32::WHITE));
        j.wrap.max_width = wrap;
        j.round_output_size_to_nearest_ui_point = false;
        j.tab_width_overrides = widths(text, size);
        j
    }
    fn run(ctx: &e::Context, events: Vec<e::Event>, f: impl FnOnce(&e::Context)) -> e::FullOutput {
        let mut f = Some(f);
        ctx.run(
            e::RawInput {
                screen_rect: Some(e::Rect::from_min_size(e::Pos2::ZERO, e::vec2(800., 400.))),
                events,
                ..Default::default()
            },
            |c| f.take().unwrap()(c),
        )
    }
    #[test]
    fn native_glyph_boundaries_match_expanded_space_geometry_without_expanded_text() {
        for scale in [1., 1.5, 2.] {
            let ctx = e::Context::default();
            ctx.set_pixels_per_point(scale);
            let _ = run(&ctx, vec![], |ctx| {
                ctx.fonts(|f| {
                    for size in [2, 4, 8] {
                        let txt = "a\t界\t😀\t\tZ\t\n\tB";
                        let j = job(txt, size, f32::INFINITY);
                        let mut expanded = String::new();
                        let mut map = vec![];
                        for (b, ch) in txt.char_indices() {
                            if ch == '\t' {
                                let n = j
                                    .tab_width_overrides
                                    .iter()
                                    .find(|(i, _)| *i == b)
                                    .unwrap()
                                    .1;
                                map.push((expanded.chars().count(), n as usize));
                                expanded.push_str(&" ".repeat(n as usize));
                            } else {
                                expanded.push(ch);
                            }
                        }
                        let g = f.layout_job(j.clone());
                        let expected = f.layout_job(job(&expanded, size, f32::INFINITY));
                        assert_eq!(g.text(), txt);
                        assert_eq!(g.job.sections, j.sections);
                        assert_eq!(g.rows.len(), 2);
                        assert_eq!(
                            g.rows
                                .iter()
                                .map(|r| r.char_count_including_newline())
                                .sum::<usize>(),
                            txt.chars().count()
                        );
                        let mut expanded_index = 0;
                        let mut count = 0;
                        let expected_glyphs: Vec<_> =
                            expected.rows.iter().flat_map(|r| r.glyphs.iter()).collect();
                        for row in &g.rows {
                            for (i, glyph) in row.glyphs.iter().enumerate() {
                                near(glyph.pos.x, expected_glyphs[expanded_index].pos.x);
                                if glyph.chr == '\t' {
                                    let n = map[count].1;
                                    count += 1;
                                    let cell = (f.glyph_width(&FontId::monospace(14.), ' ')
                                        * g.pixels_per_point)
                                        .round()
                                        / g.pixels_per_point;
                                    near(glyph.advance_width, n as f32 * cell);
                                    near(row.x_offset(i + 1), glyph.max_x());
                                    let before = glyph.pos.x + glyph.advance_width * 0.25;
                                    let after = glyph.pos.x + glyph.advance_width * 0.75;
                                    assert_eq!(row.char_at(before), i);
                                    assert_eq!(row.char_at(after), i + 1);
                                    let a = g.cursor_from_pos(e::vec2(before, row.rect.center().y));
                                    let b = g.cursor_from_pos(e::vec2(after, row.rect.center().y));
                                    assert_eq!(b.ccursor.index, a.ccursor.index + 1);
                                    expanded_index += n;
                                } else {
                                    expanded_index += 1;
                                }
                            }
                        }
                        assert_eq!(expanded_index, expected_glyphs.len());
                    }
                })
            });
        }
    }
    #[test]
    fn styled_tab_is_one_native_glyph_before_wrap_and_keeps_original_syntax_offsets() {
        let ctx = e::Context::default();
        let _ = run(&ctx, vec![], |ctx| {
            ctx.fonts(|f| {
                let text = "abc\txy\t\tZ\t\n界\t😀\tZ";
                let mut j = job(text, 8, 60.);
                let mut tab_style = fmt(Color32::YELLOW);
                tab_style.background = Color32::DARK_BLUE;
                tab_style.underline = e::Stroke::new(1.0, Color32::RED);
                j.sections = vec![
                    LayoutSection {
                        leading_space: 0.,
                        byte_range: 0..3,
                        format: fmt(Color32::GREEN),
                    },
                    LayoutSection {
                        leading_space: 0.,
                        byte_range: 3..4,
                        format: tab_style,
                    },
                    LayoutSection {
                        leading_space: 0.,
                        byte_range: 4..text.len(),
                        format: fmt(Color32::LIGHT_BLUE),
                    },
                ];
                let g = f.layout_job(j.clone());
                assert_eq!(g.job.text, text);
                assert_eq!(g.job.sections, j.sections);
                let mut reconstructed = String::new();
                let mut tabs = vec![];
                for row in &g.rows {
                    for glyph in &row.glyphs {
                        reconstructed.push(glyph.chr);
                        if glyph.chr == '\t' {
                            tabs.push(glyph.advance_width);
                        }
                    }
                    if row.ends_with_newline {
                        reconstructed.push('\n');
                    }
                    assert!(row.visuals.mesh.is_valid());
                }
                assert_eq!(reconstructed, text);
                assert!(g.rows.len() > 2);
                let unwrapped = f.layout_job({
                    let mut j = j.clone();
                    j.wrap.max_width = f32::INFINITY;
                    j
                });
                assert_eq!(
                    tabs,
                    unwrapped
                        .rows
                        .iter()
                        .flat_map(|r| &r.glyphs)
                        .filter(|g| g.chr == '\t')
                        .map(|g| g.advance_width)
                        .collect::<Vec<_>>()
                );
                let styled = g
                    .rows
                    .iter()
                    .flat_map(|r| &r.glyphs)
                    .find(|g| g.section_index == 1)
                    .unwrap();
                assert_eq!(styled.chr, '\t');
                let mut default = j.clone();
                default.tab_width_overrides.clear();
                let vanilla = f.layout_job(default);
                assert_ne!(vanilla.rows, g.rows);
                let mut narrow = j.clone();
                narrow.tab_width_overrides = widths(text, 2);
                let other = f.layout_job(narrow);
                assert_ne!(other.rows, g.rows);
                assert_eq!(other.text(), text);
                // Cache includes width overrides; re-request exact old job.
                let again = f.layout_job(j);
                assert!(std::sync::Arc::ptr_eq(&again, &g));
            })
        });
    }
    #[test]
    fn default_or_invalid_overrides_leave_native_fixed_width_and_text_unchanged() {
        let ctx = e::Context::default();
        let _ = run(&ctx, vec![], |ctx| {
            ctx.fonts(|f| {
                let text = "X\tY";
                let mut j = job(text, 4, f32::INFINITY);
                j.tab_width_overrides.clear();
                let vanilla = f.layout_job(j.clone());
                let raw = f.glyph_width(&FontId::monospace(14.), '\t');
                near(vanilla.rows[0].glyphs[1].advance_width, raw);
                for entries in [vec![(1, 0)], vec![(1, 101)], vec![(0, 2)]] {
                    j.tab_width_overrides = entries;
                    let other = f.layout_job(j.clone());
                    assert_eq!(other.rows, vanilla.rows);
                    assert_eq!(other.text(), text);
                }
            })
        });
    }
    fn widget(
        ctx: &e::Context,
        source: &mut String,
        events: Vec<e::Event>,
        offset: Option<f32>,
    ) -> (e::text_edit::TextEditOutput, e::FullOutput) {
        let mut out = None;
        let full = run(ctx, events, |ctx| {
            e::CentralPanel::default().show(ctx, |ui| {
                let mut scroll = e::ScrollArea::horizontal()
                    .max_width(200.)
                    .auto_shrink([false, false]);
                if let Some(x) = offset {
                    scroll = scroll.horizontal_scroll_offset(x);
                }
                scroll.show(ui, |ui| {
                    let mut layouter = |ui: &e::Ui, s: &str, _: f32| {
                        ui.fonts(|f| f.layout_job(job(s, 8, f32::INFINITY)))
                    };
                    let response = e::TextEdit::multiline(source)
                        .id(e::Id::new("tab-fixture"))
                        .font(e::TextStyle::Monospace)
                        .layouter(&mut layouter)
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    out = Some(response);
                });
            });
        });
        (out.unwrap(), full)
    }
    #[test]
    fn native_textedit_pointer_cursor_and_copy_original_tab_in_scrolled_widget() {
        let ctx = e::Context::default();
        let mut text = format!("1234567890123\tZ{}\n", "a".repeat(100)).repeat(3);
        let original = text.clone();
        let (initial, _) = widget(&ctx, &mut text, vec![], Some(0.));
        let (o, _) = widget(&ctx, &mut text, vec![], Some(100.));
        let row = &o.galley.rows[0];
        let tab = &row.glyphs[13];
        assert_eq!(tab.chr, '\t');
        assert!(
            o.galley_pos.x < initial.galley_pos.x - 50.,
            "actual scroll: {:?} -> {:?}",
            initial.galley_pos,
            o.galley_pos
        );
        for (fraction, index) in [(0.25, 13), (0.75, 14)] {
            let point = o.galley_pos
                + e::vec2(
                    tab.pos.x + tab.advance_width * fraction,
                    row.rect.center().y,
                );
            assert!(
                o.text_clip_rect.contains(point),
                "point {point:?}, clip {:?}",
                o.text_clip_rect
            );
            let (clicked, _) = widget(
                &ctx,
                &mut text,
                vec![
                    e::Event::PointerMoved(point),
                    e::Event::PointerButton {
                        pos: point,
                        button: e::PointerButton::Primary,
                        pressed: true,
                        modifiers: e::Modifiers::NONE,
                    },
                ],
                Some(100.),
            );
            assert_eq!(clicked.cursor_range.unwrap().primary.ccursor.index, index);
            let _ = widget(
                &ctx,
                &mut text,
                vec![e::Event::PointerButton {
                    pos: point,
                    button: e::PointerButton::Primary,
                    pressed: false,
                    modifiers: e::Modifiers::NONE,
                }],
                Some(100.),
            );
        }
        let id = e::Id::new("tab-fixture");
        let mut state = e::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(e::text::CCursorRange::two(
            e::text::CCursor::new(13),
            e::text::CCursor::new(14),
        )));
        e::TextEdit::store_state(&ctx, id, state);
        ctx.memory_mut(|m| m.request_focus(id));
        let (copied, full) = widget(&ctx, &mut text, vec![e::Event::Copy], Some(100.));
        assert_eq!(copied.cursor_range.unwrap().as_sorted_char_range(), 13..14);
        assert_eq!(full.platform_output.copied_text, "\t");
        assert_eq!(text, original);
    }
}

#[cfg(test)]
mod clipped_context_tests {
    use super::*;
    use std::time::Instant;
    fn expected(
        doc: &Document,
        row: usize,
        start: usize,
        text: &str,
        size: u8,
    ) -> Vec<(usize, u8)> {
        let full = doc.line_text(row).unwrap();
        let origin = full
            .char_indices()
            .nth(start)
            .map_or(full.len(), |(b, _)| b);
        widths(&full, size)
            .into_iter()
            .filter(|(b, _)| *b >= origin && *b < origin + text.len())
            .map(|(b, w)| (b - origin, w))
            .collect()
    }
    fn query(
        cache: &mut PrefixCache,
        c: &egui::Context,
        doc: &Document,
        row: usize,
        start: usize,
        text: &str,
        size: u8,
    ) -> (Alignment, usize) {
        let mut budget = cache.begin_frame(doc, size, 1);
        budget.begin_row();
        let result = cache.overrides(c, doc, row, start, text, &mut budget);
        (result, FRAME_SCALARS - budget.remaining)
    }
    #[test]
    fn every_unicode_clip_matches_reference_full_row_tab_stops() {
        let c = egui::Context::default();
        let d = Document::from("A界😀\tB\téé\tＡ\t\tZ\r\n\t界\t🙂x\t\rx\tY");
        let mut cache = PrefixCache::default();
        for size in [2, 4, 8] {
            for row in 0..d.line_count() {
                for start in 0..=d.line_chars(row).unwrap() {
                    let frag = d.line_segment(row, start, 7).unwrap();
                    let (got, spent) = query(&mut cache, &c, &d, row, start, &frag, size);
                    assert_eq!(got, Alignment::Ready(expected(&d, row, start, &frag, size)));
                    assert!(spent <= ROW_SCALARS);
                }
            }
        }
    }
    #[test]
    fn nearby_prior_tab_fast_path_memoizes_far_origin_and_tabless_cost_is_zero() {
        let c = egui::Context::default();
        let d = Document::from(format!("{}\t界😀xx\tZ", "a".repeat(200_000)));
        let start = 200_005;
        let frag = d.line_segment(0, start, 10).unwrap();
        let mut cache = PrefixCache::default();
        let (got, spent) = query(&mut cache, &c, &d, 0, start, &frag, 8);
        assert_eq!(got, Alignment::Ready(expected(&d, 0, start, &frag, 8)));
        assert!(spent <= REVERSE_PROBE && spent > 0);
        assert_eq!(query(&mut cache, &c, &d, 0, start, &frag, 8).1, 0);
        assert_eq!(
            query(&mut cache, &c, &d, 0, 199_999, "tabless", 8),
            (Alignment::Ready(vec![]), 0)
        );
        assert!(cache.background.is_none());
    }
    #[test]
    fn mutation_settings_and_model_identity_reset_exact_cached_columns() {
        let c = egui::Context::default();
        let mut d = Document::from("界abc\tZ");
        let mut cache = PrefixCache::default();
        assert_eq!(
            query(&mut cache, &c, &d, 0, 4, "\tZ", 4).0,
            Alignment::Ready(vec![(0, 3)])
        );
        d.replace_bytes(0.."界".len(), "A").unwrap();
        assert_eq!(
            query(&mut cache, &c, &d, 0, 4, "\tZ", 4).0,
            Alignment::Ready(vec![(0, 4)])
        );
        assert_eq!(
            query(&mut cache, &c, &d, 0, 4, "\tZ", 2).0,
            Alignment::Ready(vec![(0, 2)])
        );
        let replacement = Document::from("界abc\tZ");
        assert_eq!(
            query(&mut cache, &c, &replacement, 0, 4, "\tZ", 4).0,
            Alignment::Ready(vec![(0, 3)])
        );
    }
    fn wait_permit() -> Permit {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(p) = Permit::acquire() {
                return p;
            }
            assert!(Instant::now() < deadline, "prefix worker permit leaked");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn global_worker_busy_sibling_rows_make_bounded_cached_forward_progress() {
        let _busy = wait_permit();
        let c = egui::Context::default();
        let n = 80_000;
        let d = Document::from(format!("{}\tX\n{}\tY", "A".repeat(n), "界".repeat(n)));
        let mut cache = PrefixCache::default();
        let mut previous = [0, 0];
        let mut completed = [false, false];
        let mut spent_total = 0;
        for _ in 0..30 {
            let mut budget = cache.begin_frame(&d, 8, 2);
            for row in 0..2 {
                budget.begin_row();
                let frag = d.line_segment(row, n, 2).unwrap();
                match cache.overrides(&c, &d, row, n, &frag, &mut budget) {
                    Alignment::Ready(got) => {
                        assert_eq!(got, expected(&d, row, n, &frag, 8));
                        completed[row] = true;
                    }
                    Alignment::Pending => {
                        let progress = cache.rows[&row].last.scalar;
                        assert!(progress > previous[row], "sibling row must not be starved");
                        previous[row] = progress;
                    }
                    Alignment::Unavailable => panic!("bounded ordinary document"),
                }
            }
            let spent = FRAME_SCALARS - budget.remaining;
            assert!(spent <= FRAME_SCALARS);
            spent_total += spent;
            if completed == [true, true] {
                break;
            }
        }
        assert_eq!(completed, [true, true]);
        assert!(spent_total <= n * 2 + REVERSE_PROBE * 2);
        let (_, spent) = query(&mut cache, &c, &d, 0, n, "\tX", 8);
        assert_eq!(spent, 0);
        assert!(cache.background.is_none());
    }
    #[test]
    fn worker_traverses_checked_unicode_range_and_cancel_never_returns_partial_points() {
        let d = Document::from(format!("prior\r\n{}\tZ", "界😀a".repeat(30_000)));
        let row = 1;
        let target = 90_000;
        let start = d.line_start_byte(row).unwrap();
        let end = d
            .char_to_byte(d.line_start_char(row).unwrap() + target)
            .unwrap();
        let cancel = AtomicBool::new(false);
        let result =
            build_prefix(d.snapshot(), start, end, Point::ZERO, target, 8, &cancel).unwrap();
        let full = d.line_text(row).unwrap();
        let full_prefix = full.char_indices().nth(target).unwrap().0;
        assert_eq!(
            result.last.rem,
            segment_remainder(&full[..full_prefix], 0, 8)
        );
        assert_eq!(result.regular.len(), target / STRIDE);
        for point in result.regular.iter().take(10) {
            let b = full.char_indices().nth(point.scalar).unwrap().0;
            assert_eq!(point.rem, segment_remainder(&full[..b], 0, 8));
        }
        cancel.store(true, Ordering::Release);
        assert!(build_prefix(d.snapshot(), start, end, Point::ZERO, target, 8, &cancel).is_none());
    }
    #[test]
    fn actual_background_result_cached_and_replacement_cancels_obsolete_owner() {
        let c = egui::Context::default();
        let d = Document::from(format!("{}\tZ", "界a".repeat(55_000)));
        let target = 110_000;
        let mut cache = PrefixCache::default();
        cache.begin_frame(&d, 8, 1);
        cache.touch(0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cache.start_background(&c, &d, 0, Point::ZERO, target, 8) {
            assert!(
                Instant::now() < deadline,
                "could not obtain bounded background permit"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(cache.background.is_some());
        loop {
            let (got, _) = query(&mut cache, &c, &d, 0, target, "\tZ", 8);
            if let Alignment::Ready(widths) = got {
                assert_eq!(widths, expected(&d, 0, target, "\tZ", 8));
                // A reverse fast-probe may be attempted during the worker;
                // once resolved, the next identical query is allocation-free.
                assert_eq!(query(&mut cache, &c, &d, 0, target, "\tZ", 8).1, 0);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "exact prefix worker did not complete"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // Simulate an in-flight obsolete result deterministically, independent
        // of how quickly the actual prior native worker completed.
        let old = Stamp::of(&d, 8);
        let flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        cache.background = Some(Background {
            stamp: old,
            row: 0,
            target,
            cancel: flag.clone(),
            receiver: rx,
        });
        tx.send(Some(Build {
            regular: vec![],
            last: Point {
                scalar: target,
                rem: 1,
            },
        }))
        .unwrap();
        let replacement = Document::from("A界\tZ");
        let (got, _) = query(&mut cache, &c, &replacement, 0, 2, "\tZ", 8);
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(got, Alignment::Ready(vec![(0, 5)]));
        assert!(cache.background.is_none());
    }
    #[test]
    fn many_scrolled_rows_keep_cache_metadata_bounded() {
        let c = egui::Context::default();
        let d = Document::from("a\tZ\n".repeat(MAX_ROWS + 20));
        let mut cache = PrefixCache::default();
        for row in 0..d.line_count() - 1 {
            assert_eq!(
                query(&mut cache, &c, &d, row, 1, "\tZ", 4).0,
                Alignment::Ready(vec![(0, 3)])
            );
        }
        assert_eq!(cache.rows.len(), MAX_ROWS);
        assert_eq!(
            cache.rows.values().map(|r| r.regular.len()).sum::<usize>(),
            MAX_ROWS
        );
    }
}

#[cfg(test)]
mod clipped_native_shape_tests {
    use super::*;
    #[test]
    fn configured_clipped_native_glyph_advances_match_full_row_at_2_4_8_cells() {
        let c = egui::Context::default();
        let text = "A界😀B\tX\t中\tY";
        let d = Document::from(text);
        let mut cache = PrefixCache::default();
        let _ = c.run(egui::RawInput::default(), |c| {
            egui::CentralPanel::default().show(c, |ui| {
                let font = egui::FontId::monospace(14.);
                for size in [2, 4, 8] {
                    let full = row_galley(
                        ui,
                        text.into(),
                        &font,
                        egui::Color32::WHITE,
                        widths(text, size),
                    );
                    for start in 1..d.len_chars() {
                        let frag = d.line_segment(0, start, 100).unwrap();
                        let mut budget = cache.begin_frame(&d, size, 1);
                        budget.begin_row();
                        let Alignment::Ready(overrides) =
                            cache.overrides(c, &d, 0, start, &frag, &mut budget)
                        else {
                            panic!("short logical line must resolve immediately")
                        };
                        let clipped =
                            row_galley(ui, frag.clone(), &font, egui::Color32::WHITE, overrides);
                        assert_eq!(clipped.text(), frag);
                        assert_eq!(clipped.rows[0].glyphs.len(), frag.chars().count());
                        let full_row = &full.rows[0];
                        let clipped_row = &clipped.rows[0];
                        let origin = full_row.x_offset(start);
                        for (i, glyph) in clipped_row.glyphs.iter().enumerate() {
                            if glyph.chr == '\t' {
                                assert!(
                                    (glyph.advance_width
                                        - full_row.glyphs[start + i].advance_width)
                                        .abs()
                                        < 0.002
                                );
                                assert!(
                                    (clipped_row.x_offset(i)
                                        - (full_row.x_offset(start + i) - origin))
                                        .abs()
                                        < 0.01
                                );
                                let a = glyph.pos.x + glyph.advance_width * 0.25;
                                let b = glyph.pos.x + glyph.advance_width * 0.75;
                                assert_eq!(clipped_row.char_at(a), i);
                                assert_eq!(clipped_row.char_at(b), i + 1);
                            }
                        }
                    }
                }
            });
        });
    }
}
