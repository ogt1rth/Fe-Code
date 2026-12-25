use fe_buffer::{Document, EditError, Position};

fn logical_lines(text: &str) -> Vec<(usize, &str)> {
    let bytes = text.as_bytes();
    let (mut start, mut cursor) = (0, 0);
    let mut rows = vec![];
    while cursor < bytes.len() {
        if matches!(bytes[cursor], b'\r' | b'\n') {
            rows.push((start, &text[start..cursor]));
            if bytes[cursor] == b'\r' && bytes.get(cursor + 1) == Some(&b'\n') {
                cursor += 1;
            }
            start = cursor + 1;
        }
        cursor += 1;
    }
    rows.push((start, &text[start..]));
    rows
}

fn assert_conversions(doc: &Document, source: &str) {
    let rows = logical_lines(source);
    assert_eq!(doc.line_count(), rows.len());
    for (line, (start, text)) in rows.into_iter().enumerate() {
        assert_eq!(doc.line_text(line).as_deref(), Some(text));
        let mut units = 0;
        for (i, c) in text.char_indices() {
            // Explicitly test interior surrogate code units, not only valid
            // boundaries. A bounded sample below still covers every row.
            let p = Position {
                line,
                utf16_column: units,
            };
            if i % 31 == 0 || c.len_utf16() == 2 || i + c.len_utf8() == text.len() {
                assert_eq!(doc.position_to_byte(p), Ok(start + i));
                assert_eq!(doc.byte_to_position(start + i), Ok(p));
            }
            if c.len_utf16() == 2 {
                assert_eq!(
                    doc.position_to_byte(Position {
                        line,
                        utf16_column: units + 1
                    }),
                    Err(EditError::InsideCodepoint)
                );
            }
            units += c.len_utf16();
        }
        let end = Position {
            line,
            utf16_column: units,
        };
        assert_eq!(doc.position_to_byte(end), Ok(start + text.len()));
        assert_eq!(
            doc.position_to_byte(Position {
                line,
                utf16_column: units + 1
            }),
            Err(EditError::OutOfBounds)
        );
        assert_eq!(doc.text_in_bytes(start..start + text.len()).unwrap(), text);
        if source
            .as_bytes()
            .get(start + text.len()..start + text.len() + 2)
            == Some(b"\r\n")
        {
            let interior = start + text.len() + 1;
            assert_eq!(
                doc.byte_to_position(interior),
                Err(EditError::InsideLineEnding)
            );
            // Raw byte slices, unlike logical positions, permit either CRLF
            // scalar endpoint (existing API contract).
            assert_eq!(doc.text_in_bytes(interior..interior + 1).unwrap(), "\n");
        }
    }
}

#[test]
fn independent_unicode_line_reference_across_leaves_and_mutations() {
    let source = format!(
        "{}\r\n{}\r{}\n\r\n{}",
        "λ🦀e\u{301}".repeat(420),
        "汉".repeat(3000),
        "a".repeat(1021),
        "🙂".repeat(400)
    );
    let mut doc = Document::from(source.as_str());
    assert_conversions(&doc, &source);
    let mut modified = source.clone();
    let where_ = logical_lines(&source)[1].0;
    doc.replace_bytes(where_..where_, "x🦀\r\n").unwrap();
    modified.insert_str(where_, "x🦀\r\n");
    assert_conversions(&doc, &modified);
    assert!(doc.undo());
    assert_conversions(&doc, &source);
    assert!(doc.redo());
    assert_conversions(&doc, &modified);
}

#[test]
fn checked_byte_range_same_and_cross_leaf_with_precise_boundary_errors() {
    let text = "A🦀λ\r\n".repeat(800);
    let doc = Document::from(text.as_str());
    let boundaries = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect::<Vec<_>>();
    for (j, &a) in boundaries.iter().enumerate().step_by(7) {
        let b = boundaries[(j + 513).min(boundaries.len() - 1)];
        assert_eq!(doc.text_in_bytes(a..a).unwrap(), "");
        assert_eq!(doc.text_in_bytes(a..b).unwrap(), text[a..b]);
        assert_eq!(doc.byte_to_char(a), Ok(j));
        if b > a {
            assert_eq!(doc.text_in_bytes(b..a), Err(EditError::ReversedRange));
        }
    }
    for (start, end, err) in [
        (2, 2, EditError::InsideCodepoint),
        (2, text.len() + 1, EditError::InsideCodepoint),
        (0, 2, EditError::InsideCodepoint),
        (0, text.len() + 1, EditError::OutOfBounds),
        (text.len() + 1, text.len() + 1, EditError::OutOfBounds),
    ] {
        assert_eq!(doc.text_in_bytes(start..end), Err(err));
    }
}

#[test]
fn grouped_position_endpoints_match_independent_conversion_through_chunks() {
    let source = format!(
        "prefix{}\r\nend\r{}",
        " λ🦀e\u{301}".repeat(2000),
        "😀z".repeat(8)
    );
    let mut doc = Document::from(source.as_str());
    for _ in 0..2 {
        for row in 0..doc.line_count() {
            let content = doc.line_text(row).unwrap();
            let full = content.encode_utf16().count();
            let positions = content
                .char_indices()
                .scan(0, |units, (byte, ch)| {
                    let at = *units;
                    *units += ch.len_utf16();
                    Some((at, byte))
                })
                .chain([(full, content.len())])
                .collect::<Vec<_>>();
            for j in (0..positions.len()).step_by(29) {
                let (a, a_byte) = positions[j];
                let (b, b_byte) = positions[(j + 47).min(positions.len() - 1)];
                let start = Position {
                    line: row,
                    utf16_column: a,
                };
                let end = Position {
                    line: row,
                    utf16_column: b,
                };
                let span = doc.position_range_to_bytes(start, end).unwrap();
                assert_eq!(
                    span,
                    doc.position_to_byte(start).unwrap()..doc.position_to_byte(end).unwrap()
                );
                assert_eq!(doc.text_in_bytes(span).unwrap(), content[a_byte..b_byte]);
            }
            assert_eq!(doc.line_prefix_chars(row, 0).unwrap().count(), 0);
            let n = content.chars().count().min(11);
            assert_eq!(
                doc.line_prefix_chars(row, n).unwrap().collect::<String>(),
                content.chars().take(n).collect::<String>()
            );
            assert!(doc
                .line_prefix_chars(row, content.chars().count() + 1)
                .is_none());
        }
        let end = Position {
            line: 2,
            utf16_column: 3,
        };
        let start = Position {
            line: 0,
            utf16_column: 3,
        };
        assert_eq!(
            doc.position_range_to_bytes(start, end).unwrap(),
            doc.position_to_byte(start).unwrap()..doc.position_to_byte(end).unwrap()
        );
        assert_eq!(
            doc.position_range_to_bytes(end, start),
            Err(EditError::ReversedRange)
        );
        assert_eq!(
            doc.position_range_to_bytes(
                Position {
                    line: 2,
                    utf16_column: 0
                },
                Position {
                    line: 2,
                    utf16_column: 1
                }
            ),
            Err(EditError::InsideCodepoint)
        );
        assert_eq!(
            doc.position_range_to_bytes(
                Position {
                    line: 1,
                    utf16_column: 2
                },
                Position {
                    line: 1,
                    utf16_column: 5
                }
            ),
            Err(EditError::OutOfBounds)
        );
        doc.replace_bytes(0..0, "🦀").unwrap();
    }
}
