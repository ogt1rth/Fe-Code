// Adapted Microsoft Code-OSS MIT source fixtures at
// src/vs/editor/contrib/wordOperations/test/browser/wordOperations.test.ts
// commit 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d.
use fe_buffer::{Document, Position};
use fe_navigation::{
    delete_word, move_selection,
    Direction::{Left, Right},
    Move, Options, Selection,
    WordMode::{Accessibility, End, Start, StartFast},
};
fn unpipe(marks: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut stops = vec![];
    for ch in marks.chars() {
        if ch == '|' {
            stops.push(text.len());
        } else {
            text.push(ch);
        }
    }
    (text, stops)
}
fn movement(marks: &str, dir: fe_navigation::Direction, mode: fe_navigation::WordMode) {
    let (text, expected) = unpipe(marks);
    let doc = Document::from(text.as_str());
    let (start, end) = if dir == Left {
        (text.len(), 0)
    } else {
        (0, text.len())
    };
    let mut sel = Selection::caret(start);
    let mut stops = vec![];
    for _ in 0..200 {
        let old = sel;
        sel = move_selection(&doc, sel, Move::Word(dir, mode), false, Options::default()).unwrap();
        stops.push(sel.cursor);
        if sel.cursor == end {
            break;
        }
        assert_ne!(sel, old);
    }
    stops.sort_unstable();
    assert_eq!(stops, expected, "{marks}");
}
fn deletion(
    marks: &str,
    dir: fe_navigation::Direction,
    mode: fe_navigation::WordMode,
    heuristics: bool,
) {
    let (text, expected) = unpipe(marks);
    let mut doc = Document::from(text.as_str());
    let mut sel = Selection::caret(if dir == Left { text.len() } else { 0 });
    let mut stops = vec![];
    for _ in 0..200 {
        sel = delete_word(&mut doc, sel, dir, mode, heuristics, Options::default()).unwrap();
        stops.push(if dir == Left {
            doc.len_bytes()
        } else {
            text.len() - doc.len_bytes()
        });
        if doc.len_bytes() == 0 {
            break;
        }
    }
    stops.sort_unstable();
    assert_eq!(stops, expected, "{marks}");
}
#[test]
fn word_left_simple() {
    movement(
        "|    \t|My |First |Line\t \n|\t|My |Second |Line\n|    |Third |Line🐶\n|\n|1",
        Left,
        StartFast,
    );
}
#[test]
fn word_left_issue_832_and_dotted_property() {
    movement(
        "|   |/* |Just |some   |more   |text |a|+= |3 |+|5-|3 |+ |7 |*/  ",
        Left,
        StartFast,
    );
    movement("|deep.|object.|property", Left, StartFast);
}
#[test]
fn word_left_start_and_end() {
    movement(
        "|   |/* |Just |some   |more   |text |a|+= |3 |+|5|-|3 |+ |7 |*/  ",
        Left,
        Start,
    );
    movement("|this|.|is|.|a|.|test", Left, Start);
    movement(
        "|   /*| Just| some|   more|   text| a|+=| 3| +|5|-|3| +| 7| */|  ",
        Left,
        End,
    );
}
#[test]
fn word_right_simple() {
    movement(
        "    \tMy| First| Line|\t |\n\tMy| Second| Line|\n    Third| Line🐶|\n|\n1|",
        Right,
        End,
    );
}
#[test]
fn word_right_issue_832_41199() {
    movement(
        "   /*| Just| some|   more|   text| a|+=| 3| +5|-3| +| 7| */|  |",
        Right,
        End,
    );
    movement("console|.log|(err|)|", Right, End);
}
#[test]
fn word_right_start_51119_64810() {
    movement(
        "   |/* |Just |some   |more   |text |a|+= |3 |+|5|-|3 |+ |7 |*/  |",
        Right,
        Start,
    );
    movement("this|.|is|.|a|.|test|", Right, Start);
    movement("Hello |World|\n|Hei |mailman|", Right, Start);
}
#[test]
fn accessibility_words_skip_punctuation() {
    movement(
        "|   /* |Just |some   |more   |text |a+= |3 +|5-|3 + |7 */  ",
        Left,
        Accessibility,
    );
    movement(
        "   /* |Just |some   |more   |text |a+= |3 +|5-|3 + |7 */  |",
        Right,
        Accessibility,
    );
}
#[test]
fn source_delete_repeated_left() {
    deletion(
        "|   |/* |Just |some |text |a|+= |3 |+|5 |*/|  ",
        Left,
        Start,
        true,
    );
    deletion(
        "|   |/* |Just |some |text |a|+= |3 |+|5 |*/  ",
        Left,
        Start,
        false,
    );
    deletion(
        "|   /*| Just| some| text| a|+=| 3| +|5| */|  ",
        Left,
        End,
        false,
    );
}
#[test]
fn source_delete_repeated_right() {
    deletion(
        "   |/*| |Just| |some| |text| |a|+=| |3| |+|5|-|3| |*/|  |",
        Right,
        End,
        true,
    );
    deletion(
        "   |/* |Just |some |text |a|+= |3 |+|5|-|3 |*/  |",
        Right,
        Start,
        false,
    );
    deletion(
        "   /*| Just| some| text| a|+=| 3| +|5|-|3| */|  |",
        Right,
        End,
        false,
    );
}
fn at(doc: &Document, line: usize, column: usize) -> usize {
    doc.position_to_byte(Position {
        line: line - 1,
        utf16_column: column - 1,
    })
    .unwrap()
}
#[test]
fn deletion_line_join_regressions_24947_3882() {
    let mut doc = Document::from("{\n}");
    let s = Selection::caret(at(&doc, 2, 1));
    delete_word(&mut doc, s, Left, Start, true, Options::default()).unwrap();
    assert_eq!(doc.to_string(), "{}");
    let mut doc = Document::from("A line with text.\n   And another one");
    let s = Selection::caret(at(&doc, 1, 18));
    delete_word(&mut doc, s, Right, End, true, Options::default()).unwrap();
    assert_eq!(doc.to_string(), "A line with text.And another one");
    let mut doc = Document::from("A line with text.\n   And another one");
    let s = Selection::caret(at(&doc, 2, 1));
    delete_word(&mut doc, s, Left, Start, true, Options::default()).unwrap();
    assert_eq!(doc.to_string(), "A line with text.   And another one");
}
#[test]
fn shift_word_preserves_anchor() {
    let doc = Document::from("    \tMy First Line\t \n\tMy Second Line\n    Third Line🐶\n\n1");
    let s = Selection::caret(at(&doc, 5, 2));
    let t = move_selection(
        &doc,
        s,
        Move::Word(Left, StartFast),
        true,
        Options::default(),
    )
    .unwrap();
    assert_eq!(t, Selection::new(at(&doc, 5, 2), at(&doc, 5, 1)));
    let s = Selection::caret(at(&doc, 1, 1));
    let t = move_selection(&doc, s, Move::Word(Right, End), true, Options::default()).unwrap();
    assert_eq!(t, Selection::new(at(&doc, 1, 1), at(&doc, 1, 8)));
}
