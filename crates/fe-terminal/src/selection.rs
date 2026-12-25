//! Selection over the existing bounded physical terminal viewport. It never
//! reads a clipboard, process, file or changes the emulator. Positions are
//! linear cell boundaries rather than UTF-16 indexes in a flattened transcript.
use super::Viewport;
use super::history::{append_clipboard_text,clipboard_newline};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellBoundary {
    pub row: u16,
    pub col: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSelection {
    start: CellBoundary,
    end: CellBoundary,
    rows: u16,
    cols: u16,
}

impl TextSelection {
    pub fn new(view: &Viewport, a: CellBoundary, b: CellBoundary) -> Option<Self> {
        let valid = |p: CellBoundary| p.row < view.rows && p.col <= view.cols;
        if !valid(a) || !valid(b) || a == b { return None; }
        let mut start = a.min(b);
        let mut end = a.max(b);
        let start_row = view.row(start.row)?;
        let end_row = view.row(end.row)?;
        // Include the whole wide cell, never its continuation in isolation.
        if start_row.get(start.col as usize).is_some_and(|c| c.continuation) {
            start.col = start.col.saturating_sub(1);
        }
        if end_row.get(end.col as usize).is_some_and(|c| c.continuation) {
            end.col = end.col.saturating_add(1).min(view.cols);
        }
        Some(Self { start, end, rows: view.rows, cols: view.cols })
    }

    /// Default pinned terminal.integrated.wordSeparators; retain colons
    /// for file:line:col links. Separators select one visible cell.
    pub fn word(view: &Viewport, at: CellBoundary) -> Option<Self> {
        let row = view.row(at.row)?;
        let mut cell = at.col.min(view.cols.saturating_sub(1)) as usize;
        if row.get(cell)?.continuation { cell = cell.saturating_sub(1); }
        const SEPARATORS: &str = " ()[]{}',\"\u{60}─‘’“”|";
        let separator = |index: usize| {
            row.get(index).is_none_or(|c| {
                !c.continuation && (c.text.is_empty() || c.text.chars().next().is_none_or(|ch| SEPARATORS.contains(ch)))
            })
        };
        let (mut lo, mut hi) = (cell, cell + 1 + usize::from(row[cell].wide));
        if !separator(cell) {
            while lo > 0 && !separator(lo - 1) { lo -= 1; }
            while hi < row.len() && !separator(hi) { hi += 1; }
        }
        Self::new(view, CellBoundary { row: at.row, col: lo as u16 }, CellBoundary { row: at.row, col: hi.min(row.len()) as u16 })
    }

    /// Triple click selects a logical line's visible soft-wrapped rows.
    pub fn line(view: &Viewport, row: u16) -> Option<Self> {
        view.row(row)?;
        let mut start = row;
        while start > 0 && view.wrapped_rows.get((start - 1) as usize) == Some(&true) {
            start -= 1;
        }
        let mut end = row;
        while end + 1 < view.rows && view.wrapped_rows.get(end as usize) == Some(&true) {
            end += 1;
        }
        Self::new(view, CellBoundary { row: start, col: 0 }, CellBoundary { row: end, col: view.cols })
    }

    pub fn row_span(&self, row: u16) -> Option<std::ops::Range<u16>> {
        if row < self.start.row || row > self.end.row { return None; }
        let start = if row == self.start.row { self.start.col } else { 0 };
        let end = if row == self.end.row { self.end.col } else { self.cols };
        Some(start..end)
    }

    /// Copy in reading order, omit untouched trailing blank cells, join
    /// soft-wrapped rows, and never duplicate a wide glyph.
    pub fn text(&self, view: &Viewport) -> Option<String> {
        if (view.rows, view.cols) != (self.rows, self.cols) { return None; }
        let mut output = String::new();
        for row in self.start.row..=self.end.row {
            let span = self.row_span(row)?;
            let cells = view.row(row)?.get(span.start as usize..span.end as usize)?;
            let retained = cells.iter().rposition(|c| !c.text.is_empty()).map_or(0, |i| i + 1);
            for c in &cells[..retained] {
                if c.continuation { continue; }
                if c.text.is_empty() { output.push(' '); } else { append_clipboard_text(&mut output,&c.text); }
            }
            if row != self.end.row && view.wrapped_rows.get(row as usize) != Some(&true) {
                output.push_str(clipboard_newline());
            }
        }
        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TerminalModel, TerminalSize};

    #[test]
    fn copy_wide_unicode_and_soft_wrap_without_duplicate_or_fake_newlines() {
        let mut model = TerminalModel::new(TerminalSize::new(4, 6).unwrap());
        model.process("ab犬cdEF\r\nxy".as_bytes()).unwrap();
        let view = model.viewport();
        assert!(view.wrapped_rows[0]);
        let make = |row, col| CellBoundary { row, col };
        let selection = TextSelection::new(&view, make(2, 2), make(0, 3)).unwrap();
        assert_eq!(selection.row_span(0), Some(2..6));
        assert_eq!(selection.text(&view).as_deref(), Some("犬cdEF\nxy"));
        assert_eq!(TextSelection::line(&view, 1).unwrap().text(&view).as_deref(), Some("ab犬cdEF"));
        assert_eq!(TextSelection::new(&view, make(0, 2), make(0, 3)).unwrap().text(&view).as_deref(), Some("犬"));
    }

    #[test]
    fn word_selection_preserves_file_location_colons_and_stale_geometry_refuses() {
        let mut model = TerminalModel::new(TerminalSize::new(3, 24).unwrap());
        model.process(b"open file.rs:10:5 now").unwrap();
        let view = model.viewport();
        let sel = TextSelection::word(&view, CellBoundary { row: 0, col: 9 }).unwrap();
        assert_eq!(sel.text(&view).as_deref(), Some("file.rs:10:5"));
        let generation = view.generation;
        model.resize(TerminalSize::new(4, 24).unwrap());
        let next = model.viewport();
        assert_ne!(next.generation, generation);
        assert!(sel.text(&next).is_none());
    }
}
