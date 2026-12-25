// Expected highlights are vectors of byte-ranges, including single-span fixtures.
#![allow(clippy::single_range_in_vec_init)]
// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License. See docs/parity/CODE-OSS-LICENSE.txt.
// Adapted test cases from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
// src/vs/base/test/common/fuzzyScorer.test.ts
// src/vs/base/test/common/filters.test.ts
// UTF-8 byte offsets here, not the upstream UTF-16 offsets.
use fe_quickopen::*;

#[test]
fn upstream_fuzzy_scoring_order() {
    let target = "HelLo-World";
    let queries = [
        "HelLo-World",
        "hello-world",
        "HW",
        "hw",
        "H",
        "h",
        "W",
        "Ld",
        "ld",
        "w",
        "L",
        "l",
        "4",
    ];
    let scores: Vec<u64> = queries
        .into_iter()
        .map(|q| score_fuzzy(target, q, true).map_or(0, |m| m.score))
        .collect();
    assert!(scores.windows(2).all(|s| s[0] >= s[1]), "{scores:?}");
}

#[test]
fn upstream_separator_and_noncontiguous_scores() {
    for (target, query, score, ranges) in [
        ("a\\b", "a/b", 36, vec![0..3]),
        ("a/b", "a\\b", 36, vec![0..3]),
        ("i", "İ", 9, vec![0..1]),
        ("abc", "ac", 12, vec![0..1, 2..3]),
    ] {
        let m = score_fuzzy(target, query, true).unwrap();
        assert_eq!(m.score, score);
        assert_eq!(m.ranges, ranges);
    }
}
#[test]
fn upstream_non_fuzzy_cases() {
    let target = "HelLo-World";
    for q in ["HelLo-World", "hello-world", "h", "ello", "ld"] {
        assert!(score_fuzzy(target, q, false).is_some(), "{q}");
    }
    for q in ["HW", "eo"] {
        assert!(score_fuzzy(target, q, false).is_none(), "{q}");
    }
}
#[test]
fn upstream_basename_prefix_camelcase_and_path_identity() {
    let path = "/xyz/some/path/someFile123.txt";
    let offset = path.rfind('/').unwrap() + 1;
    let exact = score_path(path, path).unwrap();
    assert!(exact.identity);
    assert_eq!(exact.ranges, vec![0..path.len()]);
    let prefix = score_path(path, "som").unwrap();
    assert_eq!(prefix.ranges, vec![offset..offset + 3]);
    let camel = score_path(path, "sF").unwrap();
    assert_eq!(
        camel.ranges,
        vec![offset..offset + 1, offset + 4..offset + 5]
    );
    assert!(prefix.score > camel.score);
    let short = score_path("window.ts", "window").unwrap();
    let long = score_path("windowActions.ts", "window").unwrap();
    assert!(short.score > long.score);
}

#[test]
fn upstream_word_prefix_rules_and_separator_equivalence() {
    // MatchesWords cases; command_match first tries an ordinary contiguous
    // substring, just as AbstractCommandsQuickAccessProvider.WORD_FILTER.
    for (q, target, ranges) in [
        ("gp", "Git: Pull", vec![0..1, 5..6]),
        ("g p", "Git: Pull", vec![0..1, 5..6]),
        ("gipu", "Git: Pull", vec![0..2, 5..7]),
        ("gp", "Category: Git: Pull", vec![10..11, 15..16]),
        ("git:pull", "Git-Pull", vec![0..3, 4..8]),
        (".", ":", vec![]),
        ("C++", "C/C++: command", vec![2..5]),
        ("git プル", "git: プル", vec![0..3, 5..11]),
    ] {
        assert_eq!(command_match(target, q), Some(ranges), "{q} {target}");
    }
    for q in ["bar est", "fo ar", "for"] {
        assert_eq!(command_match("foo-bar test", q), None);
    }
    // Ordinary contiguous matches are separately allowed by command filter.
    assert_eq!(command_match("Git: Pull", "ll"), Some(vec![7..9]));
}
#[test]
fn upstream_base_contiguous_accents_adapted_to_utf8() {
    for (q, target) in [
        ("cafe", "café"),
        ("resume", "résumé"),
        ("naive", "naïve"),
        ("aeou", "àéöü"),
        ("cafe", "cafe\u{301}"),
    ] {
        let out = command_match(target, q).unwrap();
        assert_eq!(out, vec![0..target.len()]);
        assert!(out
            .iter()
            .all(|r| target.is_char_boundary(r.start) && target.is_char_boundary(r.end)));
    }
}
