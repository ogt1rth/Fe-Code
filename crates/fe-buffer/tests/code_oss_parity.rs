// Copyright (c) 2015 - present Microsoft Corporation
// Licensed under the MIT License; see ../LICENSE-Code-OSS.txt.
// Adapted from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d
// src/vs/editor/test/common/model/pieceTreeTextBuffer/pieceTreeTextBuffer.test.ts
// suite('prefix sum for line feed'). Converted source's 1-based coordinates to
// Fe Code's 0-based line + UTF-16 column contract.
use fe_buffer::{Document, Position};
fn pos(line: usize, column: usize) -> Position {
    Position {
        line: line - 1,
        utf16_column: column - 1,
    }
}
#[test]
fn prefix_sum_basic() {
    let doc = Document::from("1\n2\n3\n4");
    assert_eq!(doc.line_count(), 4);
    for (offset, line, column) in [
        (0, 1, 1),
        (1, 1, 2),
        (2, 2, 1),
        (3, 2, 2),
        (4, 3, 1),
        (5, 3, 2),
        (6, 4, 1),
    ] {
        assert_eq!(doc.byte_to_position(offset).unwrap(), pos(line, column));
        assert_eq!(doc.position_to_byte(pos(line, column)).unwrap(), offset);
    }
}
#[test]
fn prefix_sum_append_and_insert() {
    let mut doc = Document::from("a\nb\nc\nde");
    doc.replace_bytes(8..8, "fh\ni\njk").unwrap();
    assert_eq!(doc.line_count(), 6);
    assert_eq!(doc.byte_to_position(9).unwrap(), pos(4, 4));
    assert_eq!(doc.position_to_byte(pos(1, 1)).unwrap(), 0);
    let mut doc = Document::from("a\nb\nc\nde");
    doc.replace_bytes(7..7, "fh\ni\njk").unwrap();
    assert_eq!(doc.line_count(), 6);
    for (offset, line, column) in [
        (6, 4, 1),
        (7, 4, 2),
        (8, 4, 3),
        (9, 4, 4),
        (12, 6, 1),
        (13, 6, 2),
        (14, 6, 3),
    ] {
        assert_eq!(doc.byte_to_position(offset).unwrap(), pos(line, column));
        assert_eq!(doc.position_to_byte(pos(line, column)).unwrap(), offset);
    }
}
#[test]
fn prefix_sum_delete() {
    let mut doc = Document::from("a\nb\nc\ndefh\ni\njk");
    doc.replace_bytes(7..9, "").unwrap();
    assert_eq!(doc.to_string(), "a\nb\nc\ndh\ni\njk");
    assert_eq!(doc.line_count(), 6);
}
