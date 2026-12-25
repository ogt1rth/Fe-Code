// Tab and nearest-boundary rules adapted from Code-OSS CursorColumns.
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT License: see LICENSE-CODE-OSS.txt for upstream notice.
//
// Uses UTF-8 byte offsets instead of model UTF-16 columns, and Unicode
// grapheme/width tables rather than approximating width by the first code point.
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Approximate monospace layout geometry over one logical line. Not suitable
/// for RTL visual ordering, proportional fonts, ligatures, or exact GPU glyph
/// positions. No line breaks may appear in the input. No eager offset table.
#[derive(Debug, Clone, Copy)]
pub struct LineColumns<'a> {
    text: &'a str,
    tab_size: usize,
}
impl<'a> LineColumns<'a> {
    /// Tab size must be 1..=256. Rendering tabs advances to the next strict
    /// multiple; it does not expand every tab to a constant width.
    pub fn new(text: &'a str, tab_size: usize) -> Option<Self> {
        if !(1..=256).contains(&tab_size) || text.contains(['\r', '\n']) {
            return None;
        }
        Some(Self { text, tab_size })
    }
    fn next(self, col: usize, grapheme: &str) -> usize {
        col.saturating_add(if grapheme == "\t" {
            self.tab_size - col % self.tab_size
        } else {
            UnicodeWidthStr::width(grapheme)
        })
    }
    /// Return zero-based visible column at a grapheme boundary (UTF-8 bytes).
    /// Do not place a cursor in a multibyte scalar or combining sequence.
    pub fn visible_col_from_byte(self, byte: usize) -> Option<usize> {
        if !self.text.is_char_boundary(byte) {
            return None;
        }
        let mut col = 0;
        for (offset, grapheme) in self.text.grapheme_indices(true) {
            if byte == offset {
                return Some(col);
            }
            if byte < offset {
                return None;
            }
            col = self.next(col, grapheme);
        }
        (byte == self.text.len()).then_some(col)
    }
    /// Get a UTF-8 grapheme boundary nearest a visible column. For a tie
    /// choose the earlier boundary, matching Code-OSS tab hit-testing.
    pub fn byte_from_visible_col(self, target: usize) -> usize {
        if target == 0 {
            return 0;
        }
        let mut col = 0;
        for (offset, g) in self.text.grapheme_indices(true) {
            let next = self.next(col, g);
            if target <= next {
                return if next - target < target - col {
                    offset + g.len()
                } else {
                    offset
                };
            }
            col = next;
        }
        self.text.len()
    }
    /// One-based status-bar column counts each Unicode scalar (not visual
    /// widths), except for tabs which expand to the next tab stop.
    pub fn statusbar_col_from_byte(self, byte: usize) -> Option<usize> {
        let prefix = self.text.get(..byte)?;
        let mut col = 0usize;
        for ch in prefix.chars() {
            col = col.saturating_add(if ch == '\t' {
                self.tab_size - col % self.tab_size
            } else {
                1
            });
        }
        Some(col.saturating_add(1))
    }
    /// Convert a UTF-8 scalar boundary into a zero-based UTF-16 code-unit
    /// index. Code-OSS's one-based model column is this value plus one.
    pub fn utf16_from_byte(self, byte: usize) -> Option<usize> {
        Some(self.text.get(..byte)?.encode_utf16().count())
    }
    /// Reject an index inside a surrogate pair rather than invent a byte
    /// offset that cannot exist in a UTF-8 document.
    pub fn byte_from_utf16(self, target: usize) -> Option<usize> {
        let mut units = 0;
        for (byte, c) in self.text.char_indices() {
            if units == target {
                return Some(byte);
            }
            if units > target {
                return None;
            }
            units += c.len_utf16();
        }
        (units == target).then_some(self.text.len())
    }
}
