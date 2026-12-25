// Behavioral fixtures adapted from Microsoft Code-OSS
// src/vs/editor/contrib/multicursor/test/browser/multicursor.test.ts
// commit 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d, MIT.
use fe_buffer::{Document, Position};
use fe_selection::{
    OccurrenceChange as Change, OccurrenceOptions as Options, Selection, SelectionSet,
};

fn selection(doc: &Document, l1: usize, c1: usize, l2: usize, c2: usize) -> Selection {
    let byte = |line, column| {
        doc.position_to_byte(Position {
            line: line - 1,
            utf16_column: column - 1,
        })
        .unwrap()
    };
    Selection::new(byte(l1, c1), byte(l2, c2))
}
fn assert_sel(doc: &Document, set: &SelectionSet, ranges: &[[usize; 4]]) {
    let expected = ranges
        .iter()
        .map(|r| selection(doc, r[0], r[1], r[2], r[3]))
        .collect::<Vec<_>>();
    assert_eq!(set.selections(), expected);
}

#[test]
fn issue_2205_reverse_order_multicursor_paste() {
    let mut doc = Document::from("abc\ndef");
    let initial = vec![selection(&doc, 2, 1, 2, 1), selection(&doc, 1, 1, 1, 1)];
    let mut set = SelectionSet::new(&doc, initial.clone()).unwrap();
    let receipt = set.paste_in_document_order(&mut doc, &["1", "2"]).unwrap();
    assert_eq!(doc.to_string(), "1abc\n2def");
    assert_sel(&doc, &set, &[[2, 2, 2, 2], [1, 2, 1, 2]]);
    assert_eq!(receipt.before, initial);
    assert!(receipt.changed);
    assert!(doc.undo());
    assert_eq!(doc.to_string(), "abc\ndef");
    assert!(!doc.undo());
    assert!(doc.redo());
    assert_eq!(doc.to_string(), "1abc\n2def");
}
#[test]
fn issue_8817_cancel_preserves_primary() {
    let doc = Document::from("var x = (3 * 5)\nvar y = (3 * 5)\nvar z = (3 * 5)");
    let primary = selection(&doc, 2, 9, 2, 16);
    let mut set = SelectionSet::new(&doc, vec![primary]).unwrap();
    assert_eq!(
        set.select_previous(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_eq!(
        set.select_previous(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_sel(&doc, &set, &[[2, 9, 2, 16], [1, 9, 1, 16], [3, 9, 3, 16]]);
    set.retain_primary();
    assert_eq!(set.primary(), primary);
    assert_eq!(set.len(), 1);
}
#[test]
fn multiline_and_issue_23541_crlf() {
    for eol in ["\n", "\r\n"] {
        let doc = Document::from(["", "qwe", "rty", "", "qwe", "", "rty", "qwe", "rty"].join(eol));
        let mut set = SelectionSet::new(&doc, vec![selection(&doc, 2, 1, 3, 4)]).unwrap();
        assert_eq!(
            set.select_next(&doc, Options::default()).unwrap(),
            Change::Added
        );
        assert_sel(&doc, &set, &[[2, 1, 3, 4], [8, 1, 9, 4]]);
        set.retain_primary();
        assert_sel(&doc, &set, &[[2, 1, 3, 4]]);
    }
}
#[test]
fn issue_6661_touching_ranges_stay_separate_and_type() {
    let mut doc = Document::from("abcabc\nabc\nabcabc");
    let mut set = SelectionSet::new(&doc, vec![selection(&doc, 1, 1, 1, 4)]).unwrap();
    for _ in 0..4 {
        assert_eq!(
            set.select_next(&doc, Options::default()).unwrap(),
            Change::Added
        );
    }
    assert_sel(
        &doc,
        &set,
        &[
            [1, 1, 1, 4],
            [1, 4, 1, 7],
            [2, 1, 2, 4],
            [3, 1, 3, 4],
            [3, 4, 3, 7],
        ],
    );
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Unchanged
    );
    let receipt = set.replace_all(&mut doc, "z").unwrap();
    assert_eq!(doc.to_string(), "zz\nz\nzz");
    assert_sel(
        &doc,
        &set,
        &[
            [1, 2, 1, 2],
            [1, 3, 1, 3],
            [2, 2, 2, 2],
            [3, 2, 3, 2],
            [3, 3, 3, 3],
        ],
    );
    assert_eq!(receipt.after, set.selections());
    assert!(doc.undo());
    assert_eq!(doc.to_string(), "abcabc\nabc\nabcabc");
    assert!(!doc.undo());
}
#[test]
fn single_collapsed_expands_then_adds_and_exhausts() {
    let doc = Document::from("abc pizza\nabc house\nabc bar");
    let mut set = SelectionSet::new(&doc, vec![selection(&doc, 1, 2, 1, 2)]).unwrap();
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::ExpandedWords
    );
    assert_sel(&doc, &set, &[[1, 1, 1, 4]]);
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_sel(&doc, &set, &[[1, 1, 1, 4], [2, 1, 2, 4]]);
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_sel(&doc, &set, &[[1, 1, 1, 4], [2, 1, 2, 4], [3, 1, 3, 4]]);
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Unchanged
    );
}
#[test]
fn mixed_collapsed_expand_first() {
    let doc = Document::from("abc pizza\nabc house\nabc bar");
    for input in [[[1, 1, 1, 4], [2, 2, 2, 2]], [[1, 2, 1, 2], [2, 1, 2, 4]]] {
        let mut set = SelectionSet::new(
            &doc,
            input
                .iter()
                .map(|r| selection(&doc, r[0], r[1], r[2], r[3]))
                .collect(),
        )
        .unwrap();
        assert_eq!(
            set.select_next(&doc, Options::default()).unwrap(),
            Change::ExpandedWords
        );
        assert_sel(&doc, &set, &[[1, 1, 1, 4], [2, 1, 2, 4]]);
        assert_eq!(
            set.select_next(&doc, Options::default()).unwrap(),
            Change::Added
        );
        assert_sel(&doc, &set, &[[1, 1, 1, 4], [2, 1, 2, 4], [3, 1, 3, 4]]);
    }
}
#[test]
fn all_collapsed_different_words_expand_without_guessing() {
    let doc = Document::from("abc pizza\nabc house\nabc bar");
    let mut set = SelectionSet::new(
        &doc,
        vec![
            selection(&doc, 1, 6, 1, 6),
            selection(&doc, 2, 6, 2, 6),
            selection(&doc, 3, 6, 3, 6),
        ],
    )
    .unwrap();
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::ExpandedWords
    );
    assert_sel(&doc, &set, &[[1, 5, 1, 10], [2, 5, 2, 10], [3, 5, 3, 8]]);
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Unchanged
    );
}
#[test]
fn issue_20651_case_insensitive_selected_occurrence() {
    let doc = Document::from("test\ntestte\nTest\ntestte\ntest");
    let mut set = SelectionSet::new(&doc, vec![selection(&doc, 1, 1, 1, 5)]).unwrap();
    for _ in 0..4 {
        assert_eq!(
            set.select_next(&doc, Options::default()).unwrap(),
            Change::Added
        );
    }
    assert_sel(
        &doc,
        &set,
        &[
            [1, 1, 1, 5],
            [2, 1, 2, 5],
            [3, 1, 3, 5],
            [4, 1, 4, 5],
            [5, 1, 5, 5],
        ],
    );
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Unchanged
    );
}
#[test]
fn selected_text_honors_case_and_whole_word_options() {
    let doc = Document::from("foo\nFOObar\nfoobar\nFOO\nfoo");
    for (match_case, whole_word, next) in [
        (false, false, 2),
        (false, true, 4),
        (true, false, 3),
        (true, true, 5),
    ] {
        let mut set = SelectionSet::new(&doc, vec![selection(&doc, 1, 1, 1, 4)]).unwrap();
        let opts = Options {
            match_case,
            whole_word,
            wrap: true,
        };
        assert_eq!(set.select_next(&doc, opts).unwrap(), Change::Added);
        assert_sel(&doc, &set, &[[1, 1, 1, 4], [next, 1, next, 4]]);
    }
}
#[test]
fn collapsed_word_search_is_case_sensitive_whole_word() {
    let doc = Document::from("foo\nFOObar\nfoobar\nFOO\nfoo");
    let mut set = SelectionSet::new(&doc, vec![selection(&doc, 1, 2, 1, 2)]).unwrap();
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::ExpandedWords
    );
    assert_eq!(
        set.select_next(&doc, Options::default()).unwrap(),
        Change::Added
    );
    assert_sel(&doc, &set, &[[1, 1, 1, 4], [5, 1, 5, 4]]);
}
