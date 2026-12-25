use fe_buffer::{Document, EditError, Position};

#[test]
fn exact_leaf_utf16_ranges_against_scalar_reference() {
    for content in [
        "a".repeat(112) + "🦀" + &"z".repeat(79),
        "λ🦀e\u{301}".repeat(350),
        "ASCII and 日本語 😀".repeat(130),
    ] {
        let source = format!("prefix\r\n{content}\r\nnext");
        let doc = Document::from(source.as_str());
        let base = "prefix\r\n".len();
        let mut map = vec![Some(0usize)];
        for (i, ch) in content.char_indices() {
            if ch.len_utf16() == 2 {
                map.push(None);
            }
            map.push(Some(i + ch.len_utf8()));
        }
        for (u, &byte) in map.iter().enumerate() {
            let p = Position {
                line: 1,
                utf16_column: u,
            };
            assert_eq!(
                doc.position_to_byte(p),
                byte.map(|b| base + b).ok_or(EditError::InsideCodepoint)
            );
            if let Some(a) = byte {
                for units in [0usize, 1, 15, 16, 31, 32, 63, 64, 255, 256, 257] {
                    let end = Position {
                        line: 1,
                        utf16_column: u + units,
                    };
                    let expect = map
                        .get(u + units)
                        .ok_or(EditError::OutOfBounds)
                        .and_then(|x| x.ok_or(EditError::InsideCodepoint))
                        .map(|b| base + a..base + b);
                    assert_eq!(
                        doc.position_range_to_bytes(p, end),
                        expect,
                        "start {u}, delta {units}"
                    );
                }
            }
        }
    }
}
