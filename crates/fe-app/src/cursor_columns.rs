// Adapted from Microsoft Code-OSS src/vs/editor/common/core/cursorColumns.ts
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT; see docs/parity/CODE-OSS-LICENSE.txt.
//
// Equivalent to toStatusbarColumn at Unicode scalar boundaries. Fe Code's
// widget supplies a zero-based scalar index instead of a one-based UTF-16 index.
pub fn status_column(prefix: impl Iterator<Item = char>, tab: usize) -> usize {
    let size = tab.max(1);
    prefix.fold(0usize, |col, c| {
        if c == '\t' {
            col + size - col % size
        } else {
            col + 1
        }
    }) + 1
}
/// Cache the last queried prefix: stationary carets must not rescan a very long
/// line on every paint. A changed document, tab width, or caret invalidates it.
type CaretKey = (u64, u64, u64, usize, usize, usize);
#[derive(Default)]
pub struct StatusCache {
    last: Option<(CaretKey, usize)>,
}
impl StatusCache {
    pub fn get(
        &mut self,
        id: u64,
        doc: &fe_buffer::Document,
        row: usize,
        scalar: usize,
        tab: usize,
    ) -> usize {
        let key = (id, doc.instance_id(), doc.change_epoch(), row, scalar, tab);
        if let Some((previous, col)) = self.last {
            if previous == key {
                return col;
            }
        }
        let col = doc
            .line_prefix_chars(row, scalar)
            .map_or(scalar.saturating_add(1), |chars| status_column(chars, tab));
        self.last = Some((key, col));
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_never_reuses_an_old_revision_tab_setting_or_file() {
        let mut a = fe_buffer::Document::from("\tX\n");
        let b = fe_buffer::Document::from(" X\n");
        let mut cache = StatusCache::default();
        assert_eq!(cache.get(1, &a, 0, 1, 4), 5);
        assert_eq!(cache.get(1, &a, 0, 1, 2), 3);
        assert_eq!(cache.get(1, &b, 0, 1, 2), 2);
        assert_eq!(cache.get(2, &b, 0, 1, 2), 2);
        a.replace_bytes(0..1, " ").unwrap();
        assert_eq!(cache.get(1, &a, 0, 1, 4), 2);
    }
    #[test]
    fn upstream_statusbar_cases() {
        for (s, n, expected) in [
            ("    spaces", 4, 5),
            ("\ttab", 0, 1),
            ("\ttab", 1, 5),
            ("\ttab", 4, 8),
            ("𐌀𐌁𐌂𐌃", 2, 3),
            ("𐌀\tX", 2, 5),
        ] {
            assert_eq!(status_column(s.chars().take(n), 4), expected)
        }
    }
}
