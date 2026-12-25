use fe_buffer::{Document, EditError};
use unicode_segmentation::UnicodeSegmentation;

// Compare the rope's local queries, including non-boundary starting positions,
// to a single contiguous segmentation of the complete text.
fn assert_boundaries(text: &str, points: impl IntoIterator<Item = usize>) {
    let d = Document::from(text);
    let mut boundaries = vec![0];
    let mut at = 0;
    for cluster in text.graphemes(true) {
        at += cluster.chars().count();
        boundaries.push(at);
    }
    for point in points {
        let i = boundaries.partition_point(|&x| x < point);
        let j = boundaries.partition_point(|&x| x <= point);
        let prev = boundaries[i.saturating_sub(1)];
        let next = boundaries.get(j).copied().unwrap_or(at);
        assert_eq!(d.previous_grapheme(point), Ok(prev), "previous at {point}");
        assert_eq!(d.next_grapheme(point), Ok(next), "next at {point}");
    }
    assert_eq!(d.next_grapheme(at + 1), Err(EditError::OutOfBounds));
    assert_eq!(d.previous_grapheme(at + 1), Err(EditError::OutOfBounds));
}

#[test]
fn handles_edges_and_interior_positions_across_scripts_and_endings() {
    for text in ["", "\r\nA\nB\rC", "e\u{301}xक्‍षि🇮🇳👩🏽‍💻👨‍👨‍👦한국어🦀"] {
        assert_boundaries(text, 0..=text.chars().count());
    }
}

#[test]
fn multi_leaf_cluster_and_precontext_are_independent_of_rope_boundaries() {
    let input = format!(
        "x{}Q\r\n{}x{}́z",
        "\u{0301}".repeat(2000),
        "🇮🇳".repeat(512),
        "👩🏽‍💻".repeat(128),
    );
    let d = Document::from(input.as_str());
    assert!(d.chunks().count() > 5);
    let mut points = vec![0, 1, 2000, 2001, d.len_chars()];
    let mut end = 0;
    for leaf in d.chunks() {
        end += leaf.chars().count();
        points.extend(end.saturating_sub(4)..=end.saturating_add(4).min(d.len_chars()));
    }
    assert_boundaries(&input, points);
}
