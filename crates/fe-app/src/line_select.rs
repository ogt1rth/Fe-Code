//! Model-line ranges adapted from Microsoft Code-OSS cursorMoveCommands.ts
//! (line, expandLineSelection) and viewController.ts (startedOnLineNumbers).
//! Copyright (c) Microsoft Corporation; MIT, docs/parity/CODE-OSS-LICENSE.txt.
use fe_buffer::Document;

/// A complete logical line includes its original terminator, except the last
/// one. Scalar endpoints work for both native widgets without rewriting EOLs.
pub fn rows(d: &Document, anchor: usize, head: usize) -> (usize, usize) {
    let last = d.line_count().saturating_sub(1);
    let a = anchor.min(last);
    let h = head.min(last);
    let start = |r| d.line_start_char(r).unwrap_or(d.len_chars());
    let after = |r: usize| {
        d.line_start_char(r.saturating_add(1))
            .unwrap_or(d.len_chars())
    };
    if h < a {
        (after(a), start(h))
    } else {
        (start(a), after(h))
    }
}
pub fn expand(d: &Document, sel: (usize, usize)) -> (usize, usize) {
    let row = |v: usize| d.line_of_char(v.min(d.len_chars())).unwrap_or(0);
    rows(d, row(sel.0.min(sel.1)), row(sel.0.max(sel.1)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_direction_crlf_and_last_line_match_upstream() {
        let d = Document::from("🦀a\r\nb\rc");
        assert_eq!(rows(&d, 0, 0), (0, 4));
        assert_eq!(rows(&d, 1, 0), (6, 0));
        assert_eq!(rows(&d, 2, 2), (6, 7));
        assert_eq!(expand(&d, (1, 1)), (0, 4));
        assert_eq!(expand(&d, (4, 0)), (0, 6));
        assert_eq!(expand(&d, (0, 6)), (0, 7));
        assert_eq!(expand(&Document::default(), (0, 0)), (0, 0));
    }
}
