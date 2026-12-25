//! Editor indentation on the real document. Preserve EOL bytes, selection
//! direction and pasted tabs. A selected block is one buffer undo transaction.
use fe_buffer::Document;
pub fn apply(
    doc: &mut Document,
    anchor: usize,
    head: usize,
    tab: usize,
    spaces: bool,
    outdent: bool,
) -> Option<(usize, usize)> {
    let tab = tab.clamp(1, 16);
    let lo = head.min(anchor);
    let hi = head.max(anchor);
    let first = doc.line_of_char(lo)?;
    let mut last = doc.line_of_char(hi)?;
    let limit = super::model::MAX;
    // A selection ending in column 1 of the next row does not indent that row.
    if last > first && hi == doc.line_start_char(last)? {
        last -= 1;
    }
    if !outdent && (anchor == head || doc.line_of_char(hi)? == first) {
        let line0 = doc.line_start_char(first)?;
        let curr = super::cursor_columns::status_column(
            doc.line_segment(first, 0, lo - line0)?.chars(),
            tab,
        ) - 1;
        let s = if spaces {
            " ".repeat(tab - curr % tab)
        } else {
            "\t".to_string()
        };
        let a = doc.char_to_byte(lo).ok()?;
        let b = doc.char_to_byte(hi).ok()?;
        if doc.len_bytes() - (b - a) + s.len() > limit {
            return None;
        }
        doc.replace_bytes(a..b, &s).ok()?;
        return Some((lo + s.len(), lo + s.len()));
    }
    let begin = doc.line_start_byte(first)?;
    let end = doc.line_start_byte(last + 1).unwrap_or(doc.len_bytes());
    let whole = doc.text_in_bytes(begin..end).ok()?;
    let mut text = String::with_capacity(whole.len());
    let mut shifts = Vec::new();
    let unit = if spaces {
        " ".repeat(tab)
    } else {
        "\t".to_string()
    };
    let mut magnitude = 0isize;
    for row in first..=last {
        let start = doc.line_start_byte(row)?;
        let finish = doc.line_start_byte(row + 1).unwrap_or(doc.len_bytes());
        let line = &whole[start - begin..finish - begin];
        let cut = if !outdent {
            0
        } else if line.starts_with('\t') {
            1
        } else {
            line.as_bytes()
                .iter()
                .take(tab)
                .take_while(|b| **b == b' ')
                .count()
        };
        shifts.push((doc.line_start_char(row)?, magnitude, cut));
        if !outdent {
            text.push_str(&unit);
            magnitude += unit.len() as isize
        } else {
            magnitude -= cut as isize
        }
        text.push_str(&line[cut..]);
        if text.len() > limit {
            return None;
        }
    }
    if doc.len_bytes() - (end - begin) + text.len() > limit {
        return None;
    }
    let move_pos = |old: usize| {
        if old
            > doc.line_start_char(last).unwrap_or_default()
                + doc.line_chars(last).unwrap_or_default()
        {
            return old.saturating_add_signed(magnitude);
        }
        let n = shifts
            .partition_point(|(at, _, _)| *at <= old)
            .saturating_sub(1);
        let (at, before, cut) = shifts[n];
        let delta = if outdent {
            -(cut.min(old - at) as isize)
        } else {
            unit.len() as isize
        };
        old.saturating_add_signed(before + delta)
    };
    let a = move_pos(anchor);
    let h = move_pos(head);
    doc.replace_bytes(begin..end, &text).ok()?;
    Some((a, h))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inserts_sized_spaces_at_tab_stop() {
        let mut d = Document::from("中x");
        assert_eq!(apply(&mut d, 2, 2, 4, true, false), Some((4, 4)));
        assert_eq!(d.to_string(), "中x  ");
    }
    #[test]
    fn backward_selection_and_crlf_block_form_one_undo() {
        let mut d = Document::from("aa\r\nbb\r\ncc");
        let (a, h) = apply(&mut d, 8, 0, 2, true, false).unwrap();
        assert!(a > h);
        assert_eq!(d.to_string(), "  aa\r\n  bb\r\ncc");
        assert!(d.undo());
        assert_eq!(d.to_string(), "aa\r\nbb\r\ncc");
    }
    #[test]
    fn outdent_does_not_remove_nonleading_whitespace() {
        let mut d = Document::from(" a  b\n\tword");
        let (a, h) = apply(&mut d, 0, 10, 4, true, true).unwrap();
        assert!(a < h);
        assert_eq!(d.to_string(), "a  b\nword");
    }
}
