//! Fixed-height editor viewport math. The visible/fully visible line semantics
//! are adapted from Code-OSS LinesLayout and related tests (upstream LICENSE).
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! Licensed under the MIT License; see LICENSE-CODE-OSS.txt.
//! Keeps the scroll origin as an integer
//! logical row and a small fractional row offset. This avoids collapsing
//! adjacent lines when the absolute pixel position exceeds f64 precision.
//! No GPU API, document text, or eager per-row layout is stored here.
use std::fmt;
use std::ops::Range;

mod columns;
pub mod wrapped_rows;
pub use columns::LineColumns;

/// Validate dimensions before changing state. The ratio cap keeps operating
/// dimensions finite while preserving usize::MAX logical line counts.
const MIN_LINE_HEIGHT: f64 = 1e-6;
const MAX_LINE_HEIGHT: f64 = 1e6;
const MAX_HEIGHT: f64 = 1e12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    InvalidLineHeight,
    InvalidHeight,
    NonFiniteScroll,
    InvalidRow,
}
impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidLineHeight => "line height must be finite and within 1e-6..=1e6 pixels",
            Self::InvalidHeight => "viewport height must be finite and within 0..=1e12 pixels",
            Self::NonFiniteScroll => "scroll value must be finite",
            Self::InvalidRow => "row not in document",
        })
    }
}
impl std::error::Error for GeometryError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// Best-effort at top (the last rows may be pinned to the bottom).
    Top,
    /// Best-effort in the vertical center.
    Center,
    /// Move the least distance necessary to show a full row. If a row is
    /// taller than the viewport, align its top instead.
    Nearest,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Anchor {
    row: usize,
    // Fraction of one row clipped above the viewport top.
    fraction: f64,
}
impl Anchor {
    const ZERO: Self = Self {
        row: 0,
        fraction: 0.0,
    };
    fn at(row: usize) -> Self {
        Self { row, fraction: 0.0 }
    }
    fn before(self, other: Self) -> bool {
        (self.row, self.fraction) < (other.row, other.fraction)
    }
    fn min(self, other: Self) -> Self {
        if self.before(other) {
            self
        } else {
            other
        }
    }
    fn plus(self, span: f64) -> Self {
        debug_assert!(span >= 0.0);
        let count = span.floor() as usize;
        let frac = self.fraction + span.fract();
        let carry = usize::from(frac >= 1.0);
        match self
            .row
            .checked_add(count)
            .and_then(|n| n.checked_add(carry))
        {
            Some(row) => Self {
                row,
                fraction: frac.fract(),
            },
            None => Self {
                row: usize::MAX,
                fraction: 0.0,
            },
        }
    }
    fn minus(self, span: f64) -> Self {
        debug_assert!(span >= 0.0);
        let count = span.floor() as usize;
        let frac = self.fraction - span.fract();
        let borrow = usize::from(frac < 0.0);
        let Some(row) = self
            .row
            .checked_sub(count)
            .and_then(|n| n.checked_sub(borrow))
        else {
            return Self::ZERO;
        };
        let fraction = if borrow != 0 { frac + 1.0 } else { frac };
        // If resolution is insufficient to represent a tiny negative fractional
        // part plus 1, normalize instead of storing the invalid fraction 1.
        if fraction >= 1.0 {
            Self::at(row.saturating_add(1))
        } else {
            Self { row, fraction }
        }
    }
}
#[derive(Debug, Clone)]
pub struct Viewport {
    line_count: usize,
    line_height: f64,
    height: f64,
    top: Anchor,
}
impl Viewport {
    pub fn new(line_count: usize, line_height: f64, height: f64) -> Result<Self, GeometryError> {
        validate(line_height, height)?;
        Ok(Self {
            line_count,
            line_height,
            height,
            top: Anchor::ZERO,
        })
    }
    pub fn line_count(&self) -> usize {
        self.line_count
    }
    pub fn line_height(&self) -> f64 {
        self.line_height
    }
    pub fn height(&self) -> f64 {
        self.height
    }
    /// Integer row and within-row offset, in pixels.
    pub fn top(&self) -> (usize, f64) {
        (self.top.row, self.top.fraction * self.line_height)
    }
    pub fn set_line_count(&mut self, line_count: usize) {
        self.line_count = line_count;
        self.clamp();
    }
    pub fn set_height(&mut self, height: f64) -> Result<(), GeometryError> {
        validate(self.line_height, height)?;
        self.height = height;
        self.clamp();
        Ok(())
    }
    pub fn set_line_height(&mut self, line_height: f64) -> Result<(), GeometryError> {
        validate(line_height, self.height)?;
        self.line_height = line_height;
        // Preserve fractional anchor, i.e. semantic row position, on zoom.
        self.clamp();
        Ok(())
    }
    pub fn scroll_by(&mut self, delta: f64) -> Result<(), GeometryError> {
        if !delta.is_finite() {
            return Err(GeometryError::NonFiniteScroll);
        }
        let span = delta / self.line_height;
        // Division may overflow with finite input; an infinite span is
        // unambiguously a request past one end.
        self.top = if !span.is_finite() {
            if span > 0.0 {
                self.max_anchor()
            } else {
                Anchor::ZERO
            }
        } else if span >= 0.0 {
            self.top.plus(span)
        } else {
            self.top.minus(-span)
        };
        self.clamp();
        Ok(())
    }
    pub fn scroll_to_line(&mut self, row: usize, align: Align) -> Result<(), GeometryError> {
        if row >= self.line_count {
            return Err(GeometryError::InvalidRow);
        }
        let target = Anchor::at(row);
        let span = self.height / self.line_height;
        self.top = match align {
            Align::Top => target,
            Align::Center => {
                if span > 1.0 {
                    target.minus((span - 1.0) * 0.5)
                } else {
                    target
                }
            }
            Align::Nearest => {
                if target.before(self.top) || span <= 1.0 {
                    target
                } else {
                    let row_end = Anchor::at(row + 1);
                    if self.top.plus(span).before(row_end) {
                        row_end.minus(span)
                    } else {
                        self.top
                    }
                }
            }
        };
        self.clamp();
        Ok(())
    }
    /// Maps vertical scrollbar thumb progress to [0,1]. As with ordinary
    /// scrollbars, progress becomes approximate for >2^53 rows; direct row
    /// navigation and keyboard scrolling still retain exact integer anchors.
    pub fn scrollbar_fraction(&self) -> f64 {
        let max = self.max_anchor();
        if max == Anchor::ZERO {
            return 0.0;
        }
        if self.top == max {
            return 1.0;
        }
        ((self.top.row as f64 + self.top.fraction) / (max.row as f64 + max.fraction))
            .clamp(0.0, 1.0)
    }
    pub fn set_scrollbar_fraction(&mut self, value: f64) -> Result<(), GeometryError> {
        if !value.is_finite() {
            return Err(GeometryError::NonFiniteScroll);
        }
        let max = self.max_anchor();
        self.top = if value <= 0.0 {
            Anchor::ZERO
        } else if value >= 1.0 {
            max
        } else {
            Anchor::ZERO
                .plus(value * (max.row as f64 + max.fraction))
                .min(max)
        };
        Ok(())
    }
    /// Rows intersecting the half-open viewport [0,height); overscan adds
    /// bounded rows on either side. Empty viewport or empty document => empty.
    pub fn visible_rows(&self, overscan: usize) -> Range<usize> {
        if self.height == 0.0 || self.line_count == 0 {
            return self.top.row..self.top.row;
        }
        let bottom = self.top.plus(self.height / self.line_height);
        let end = bottom
            .row
            .saturating_add(usize::from(bottom.fraction > 0.0));
        self.top.row.saturating_sub(overscan)..end.saturating_add(overscan).min(self.line_count)
    }
    /// Rows whose entire fixed-height box lies within the viewport.
    pub fn fully_visible_rows(&self) -> Range<usize> {
        let visible = self.visible_rows(0);
        let first = self
            .top
            .row
            .saturating_add(usize::from(self.top.fraction > 0.0))
            .min(visible.end);
        let bottom = self.top.plus(self.height / self.line_height);
        first..bottom.row.max(first).min(visible.end)
    }
    /// Row intersecting the vertical center. If the center is below the last
    /// row (short document), choose the final row.
    pub fn centered_row(&self) -> Option<usize> {
        if self.line_count == 0 || self.height == 0.0 {
            return None;
        }
        Some(
            self.top
                .plus((self.height * 0.5) / self.line_height)
                .row
                .min(self.line_count - 1),
        )
    }
    /// Hit-test a vertical position against the visible region. Positions
    /// outside it, NaN/inf, or below the last row return None.
    pub fn hit_test(&self, y: f64) -> Option<usize> {
        if !y.is_finite() || y < 0.0 || y >= self.height {
            return None;
        }
        let row = self.top.plus(y / self.line_height).row;
        (row < self.line_count).then_some(row)
    }
    /// Top edge of a logical row in local viewport coordinates, including
    /// negative positions for preceding rows. Does not convert the absolute
    /// document pixel coordinate to float.
    pub fn row_y(&self, row: usize) -> Option<f64> {
        if row >= self.line_count {
            return None;
        }
        let rel = if row >= self.top.row {
            (row - self.top.row) as f64
        } else {
            -((self.top.row - row) as f64)
        };
        Some((rel - self.top.fraction) * self.line_height)
    }
    /// Clip an arbitrary selection of rows to the viewport's visible span.
    /// A reversed/empty selection is empty. Rows are half-open.
    pub fn visible_selection(&self, selection: Range<usize>) -> Range<usize> {
        let visible = self.visible_rows(0);
        let start = selection.start.max(visible.start).min(visible.end);
        start..selection.end.max(start).min(visible.end)
    }
    fn max_anchor(&self) -> Anchor {
        Anchor::at(self.line_count).minus(self.height / self.line_height)
    }
    fn clamp(&mut self) {
        self.top = self.top.min(self.max_anchor());
    }
}
fn validate(line_height: f64, height: f64) -> Result<(), GeometryError> {
    if !(MIN_LINE_HEIGHT..=MAX_LINE_HEIGHT).contains(&line_height) {
        return Err(GeometryError::InvalidLineHeight);
    }
    if !(0.0..=MAX_HEIGHT).contains(&height) {
        return Err(GeometryError::InvalidHeight);
    }
    Ok(())
}
