// Fixed-height cases adapted from Code-OSS LinesLayout and CursorColumns.
// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License; see ../LICENSE-CODE-OSS.txt.
use fe_viewport::{Align, GeometryError, LineColumns, Viewport};

#[test]
fn upstream_line_offsets_and_hit_boundaries() {
    // LinesLayout 1: ten rows at 10px, no view zones.
    let v = Viewport::new(10, 10.0, 100.0).unwrap();
    for n in 0..10 {
        assert_eq!(v.row_y(n), Some((n * 10) as f64));
    }
    for (offset, row) in [
        (0, 1),
        (1, 1),
        (5, 1),
        (9, 1),
        (10, 2),
        (11, 2),
        (15, 2),
        (19, 2),
        (20, 3),
        (21, 3),
        (29, 3),
    ] {
        assert_eq!(v.hit_test(offset as f64), Some(row - 1));
    }
    assert_eq!(v.hit_test(-0.01), None);
    assert_eq!(v.hit_test(100.0), None);
}
#[test]
fn upstream_visible_data_subset_normalized_to_half_open_ranges() {
    // LinesLayout getLinesViewportData 1: initial window cases before the
    // inserted view zone. Omit the unsupported whitespace geometry.
    for (top, visible, full) in [
        (0.0, 0..5, 0..5),
        (1.0, 0..6, 1..5),
        (5.0, 0..6, 1..5),
        (10.0, 1..6, 1..6),
    ] {
        let mut v = Viewport::new(10, 10.0, 50.0).unwrap();
        v.scroll_by(top).unwrap();
        assert_eq!(v.visible_rows(0), visible.clone());
        assert_eq!(v.fully_visible_rows(), full);
        for row in visible {
            assert!((v.row_y(row).unwrap() - ((row * 10) as f64 - top)).abs() < 1e-10);
        }
    }
}
#[test]
fn clip_selection_and_overscan() {
    let mut v = Viewport::new(100, 20.0, 45.0).unwrap();
    v.scroll_to_line(10, Align::Top).unwrap();
    v.scroll_by(5.0).unwrap();
    assert_eq!(v.visible_rows(0), 10..13);
    assert_eq!(v.visible_rows(2), 8..15);
    assert_eq!(v.visible_rows(usize::MAX), 0..100);
    assert_eq!(v.fully_visible_rows(), 11..12);
    assert_eq!(v.visible_selection(9..12), 10..12);
    assert_eq!(v.visible_selection(12..90), 12..13);
    assert!(v.visible_selection(0..1).is_empty());
    assert!(v.visible_selection(90..99).is_empty());
    assert_eq!(v.centered_row(), Some(11));
    assert_eq!(v.hit_test(0.0), Some(10));
    assert_eq!(v.hit_test(15.0), Some(11));
}
#[test]
fn cursor_reveal_nearest_center_top_and_exact_edges() {
    let mut v = Viewport::new(100, 20.0, 100.0).unwrap();
    v.scroll_to_line(2, Align::Nearest).unwrap();
    assert_eq!(v.top(), (0, 0.0));
    v.scroll_to_line(5, Align::Nearest).unwrap();
    assert_eq!(v.top(), (1, 0.0));
    v.scroll_by(5.0).unwrap();
    v.scroll_to_line(1, Align::Nearest).unwrap();
    assert_eq!(v.top(), (1, 0.0));
    v.scroll_to_line(99, Align::Top).unwrap();
    assert_eq!(v.top(), (95, 0.0));
    v.scroll_to_line(50, Align::Center).unwrap();
    assert_eq!(v.top(), (48, 0.0));
    assert_eq!(v.centered_row(), Some(50));
    assert_eq!(
        v.scroll_to_line(100, Align::Nearest),
        Err(GeometryError::InvalidRow)
    );
}
#[test]
fn many_rows_are_precise_at_end_of_usize_range() {
    let count = usize::MAX;
    let mut v = Viewport::new(count, 16.0, 40.0).unwrap();
    // Scroll origin much larger than the exact integer range of f64.
    v.scroll_to_line(count - 10, Align::Top).unwrap();
    assert_eq!(v.top(), (count - 10, 0.0));
    v.scroll_by(1.0).unwrap();
    assert_eq!(v.top(), (count - 10, 1.0));
    assert_eq!(v.row_y(count - 9), Some(15.0));
    assert_eq!(v.hit_test(15.0), Some(count - 9));
    assert_eq!(v.visible_rows(0), count - 10..count - 7);
    v.scroll_by(16.0).unwrap();
    assert_eq!(v.top(), (count - 9, 1.0));
    v.scroll_by(-17.0).unwrap();
    assert_eq!(v.top(), (count - 10, 0.0));
    v.set_scrollbar_fraction(1.0).unwrap();
    assert_eq!(v.top(), (count - 3, 8.0));
    assert_eq!(v.visible_rows(0), count - 3..count);
    assert_eq!(v.scrollbar_fraction(), 1.0);
    v.scroll_by(1e250).unwrap();
    assert_eq!(v.top(), (count - 3, 8.0));
    v.scroll_by(-1e250).unwrap();
    assert_eq!(v.top(), (0, 0.0));
}
#[test]
fn shrink_and_zoom_clamp_valid_origin() {
    let mut v = Viewport::new(100, 10.0, 24.0).unwrap();
    v.scroll_to_line(90, Align::Top).unwrap();
    v.scroll_by(2.0).unwrap();
    v.set_line_height(20.0).unwrap();
    assert!((v.top().1 - 4.0).abs() < 1e-12);
    assert_eq!(v.top().0, 90);
    v.set_line_count(12);
    assert!((v.top().1 - 16.0).abs() < 1e-9);
    assert_eq!(v.top().0, 10);
    v.set_height(1000.0).unwrap();
    assert_eq!(v.top(), (0, 0.0));
    v.set_line_count(0);
    assert!(v.visible_rows(5).is_empty());
    assert_eq!(v.hit_test(0.0), None);
    assert_eq!(v.centered_row(), None);
}
#[test]
fn short_and_zero_height_and_tall_row_viewports() {
    let mut v = Viewport::new(1, 20.0, 60.0).unwrap();
    v.scroll_by(9.0).unwrap();
    assert_eq!(v.top(), (0, 0.0));
    assert_eq!(v.hit_test(20.0), None);
    v.set_line_count(100);
    v.set_height(3.0).unwrap();
    v.scroll_to_line(40, Align::Nearest).unwrap();
    assert!(v.fully_visible_rows().is_empty());
    assert_eq!(v.visible_rows(0), 40..41);
    v.set_height(0.0).unwrap();
    v.set_scrollbar_fraction(1.0).unwrap();
    assert!(v.visible_rows(100).is_empty());
    assert!(v.fully_visible_rows().is_empty());
    assert_eq!(v.hit_test(0.0), None);
}
#[test]
fn invalid_geometry_does_not_mutate() {
    assert!(Viewport::new(100, f64::NAN, 10.0).is_err());
    assert!(Viewport::new(100, 0.0, 10.0).is_err());
    assert!(Viewport::new(100, 1.0, f64::INFINITY).is_err());
    let mut v = Viewport::new(100, 20.0, 42.0).unwrap();
    v.scroll_by(100.0).unwrap();
    let old = v.top();
    assert!(v.scroll_by(f64::NAN).is_err());
    assert!(v.set_line_height(-1.0).is_err());
    assert!(v.set_height(-1.0).is_err());
    assert!(v.set_scrollbar_fraction(f64::INFINITY).is_err());
    assert_eq!(v.top(), old);
}
#[test]
fn upstream_cursor_columns_tab_nearest_and_statusbar() {
    // VS Code's columns are 1-based UTF-16; ASCII cases map to byte+1.
    let c = LineColumns::new("\t\tvar x = 3;", 4).unwrap();
    for (byte, expected) in [0, 4, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]
        .into_iter()
        .enumerate()
    {
        assert_eq!(c.visible_col_from_byte(byte), Some(expected));
    }
    for (x, byte) in [
        (0, 0),
        (1, 0),
        (2, 0),
        (3, 1),
        (4, 1),
        (5, 1),
        (6, 1),
        (7, 2),
        (8, 2),
        (9, 3),
    ] {
        assert_eq!(c.byte_from_visible_col(x), byte);
    }
    let c = LineColumns::new("\ttab", 4).unwrap();
    for (byte, col) in [(0, 1), (1, 5), (2, 6), (3, 7), (4, 8)] {
        assert_eq!(c.statusbar_col_from_byte(byte), Some(col));
    }
}
#[test]
fn unicode_columns_never_split_grapheme_or_utf16_surrogate() {
    let text = "📚az";
    let c = LineColumns::new(text, 4).unwrap();
    for (visible, byte) in [(0, 0), (1, 0), (2, 4), (3, 5), (4, 6), (100, 6)] {
        assert_eq!(c.byte_from_visible_col(visible), byte);
    }
    assert_eq!(c.utf16_from_byte(4), Some(2));
    assert_eq!(c.byte_from_utf16(1), None);
    assert_eq!(c.byte_from_utf16(2), Some(4));
    assert_eq!(c.statusbar_col_from_byte(4), Some(2));
    let text = "e\u{301}何\t👨‍👩‍👧‍👦";
    let c = LineColumns::new(text, 4).unwrap();
    assert_eq!(c.visible_col_from_byte(1), None);
    assert_eq!(c.visible_col_from_byte(3), Some(1));
    assert_eq!(c.visible_col_from_byte(6), Some(3));
    assert_eq!(c.visible_col_from_byte(7), Some(4));
    assert_eq!(c.visible_col_from_byte(text.len()), Some(6));
    assert_eq!(c.byte_from_visible_col(5), 7);
    assert_eq!(c.byte_from_visible_col(6), text.len());
}
