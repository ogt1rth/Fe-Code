//! Port of Code-OSS AbstractGotoLineQuickAccessProvider.parsePosition,
//! src/vs/editor/contrib/quickAccess/browser/gotoLineQuickAccess.ts.
//! Copyright (c) Microsoft Corporation, MIT; see docs/parity/CODE-OSS-LICENSE.txt.
//! Returns a Unicode scalar index suitable for either native editor. No byte slicing or edits.
use fe_buffer::Document;
use fe_viewport::LineColumns;
const MAX_COLUMN_LINE: usize = 64 * 1024;
fn integer(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    let n = body.bytes().take_while(|b| b.is_ascii_digit()).count();
    (n != 0).then(|| {
        s[..s.len() - body.len() + n]
            .parse::<i64>()
            .unwrap_or(if s.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            })
    })
}
pub fn target(doc: &Document, value: &str, tabs: usize, zero: bool) -> Result<usize, &'static str> {
    // Caller strips the first ':' in the Quick Access UI; another ':' selects offset mode.
    let value = value.trim();
    if let Some(v) = value.strip_prefix(':') {
        let mut offset = integer(v).ok_or("Type a character offset.")?;
        let reverse = offset < 0;
        if !zero {
            offset = offset.saturating_sub(offset.signum());
        }
        if reverse {
            offset = offset.saturating_add(doc.len_utf16_units() as i64);
        }
        return Ok(doc.caret_at_utf16(offset.max(0) as usize));
    }
    let mut parts = value.split([',', ':', '#']);
    let raw = parts
        .next()
        .and_then(integer)
        .ok_or("Type a line number, optionally followed by :column.")?;
    let count = doc.line_count() as i64;
    let row = (if raw < 0 {
        count.saturating_add(1).saturating_add(raw)
    } else {
        raw
    })
    .clamp(1, count) as usize
        - 1;
    let start = doc.line_start_char(row).expect("validated");
    let Some(raw) = parts.next().and_then(integer) else {
        return Ok(start);
    };
    if doc.line_chars(row).unwrap_or(0) > MAX_COLUMN_LINE {
        return Err(
            "For lines over 65,536 characters, use a line number without a column or use ::offset.",
        );
    }
    let text = doc.line_text(row).expect("validated");
    let layout = LineColumns::new(&text, tabs.clamp(1, 256)).expect("valid tab size");
    let max = layout.visible_col_from_byte(text.len()).unwrap_or(0) as i64 + 1;
    let visual = (if raw < 0 {
        max.saturating_add(raw)
    } else {
        raw
    })
    .clamp(1, max) as usize
        - 1;
    let byte = layout.byte_from_visible_col(visual);
    Ok(start + text[..byte].chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Adapted from src/vs/editor/contrib/quickAccess/test/browser/gotoLineQuickAccess.test.ts.
    #[test]
    fn upstream_lines_and_offsets() {
        let d = Document::from("line 1\nline 2\nline 3\nline 4\nline 5");
        for (q, expected, z) in [
            ("-100", 0, false),
            ("-1", 28, false),
            ("100", 28, false),
            ("2:-5", 8, false),
            ("2:-1", 12, false),
            ("2:100", 13, false),
            ("-1#6", 33, false),
            ("2,4", 10, false),
            (" 2 : 3 ", 9, false),
            (":-10", 25, false),
            (":-1", 34, false),
            (":10", 9, false),
            (":-10", 24, true),
            (":-1", 33, true),
            (":10", 10, true),
        ] {
            assert_eq!(target(&d, q, 4, z), Ok(expected), "{q} {z}");
        }
    }
    #[test]
    fn upstream_tabs_and_utf16_boundary() {
        let d = Document::from("\tline 1\n\t\tline 2\n\tline 3");
        for (q, index) in [
            ("1:1", 0),
            ("1:3", 0),
            ("1:4", 1),
            ("1:-5", 2),
            ("2:8", 10),
            ("2:11", 12),
        ] {
            assert_eq!(target(&d, q, 4, false), Ok(index), "{q}");
        }
        let d = Document::from("😀\r\nB");
        assert_eq!(target(&d, ":1", 4, true), Ok(0));
        assert_eq!(target(&d, ":3", 4, true), Ok(1));
        assert_eq!(target(&d, ":4", 4, true), Ok(3));
    }
}
