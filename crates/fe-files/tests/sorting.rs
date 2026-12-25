// Comparator cases adapted from Code-OSS FileSorter and comparers tests.
// Copyright (c) Microsoft Corporation. All rights reserved.
// MIT: see ../LICENSE-CODE-OSS.txt.
use fe_files::{
    compare_file_extensions, compare_file_names, ExplorerEntry, ExplorerSort, NameOrder, SortOrder,
};
use std::{
    cmp::Ordering,
    ffi::OsStr,
    time::{Duration, SystemTime},
};
fn names(a: &str, b: &str, o: NameOrder) -> Ordering {
    compare_file_names(OsStr::new(a), OsStr::new(b), o)
}
fn ext(a: &str, b: &str, o: NameOrder) -> Ordering {
    compare_file_extensions(OsStr::new(a), OsStr::new(b), o)
}
#[test]
fn upstream_natural_numeric_and_leading_zero_examples() {
    for (a, b) in [
        ("a2.txt", "a10.txt"),
        ("abc02.txt", "abc002.txt"),
        ("abc.txt1", "abc.txt01"),
        ("abc1.2.txt", "abc1.10.txt"),
        ("Z", "zzz"),
        ("A2.txt", "a10.txt"),
        ("aggregate_repo.go", "aggregate.go"),
        (".aaa_env", ".aaa.env"),
    ] {
        assert_eq!(names(a, b, NameOrder::Default), Ordering::Less, "{a} {b}");
    }
    let huge = format!("x{}", "9".repeat(256));
    let bigger = format!("x1{}", "0".repeat(256));
    assert_eq!(names(&huge, &bigger, NameOrder::Default), Ordering::Less);
}
#[test]
fn unicode_mode_matches_utf16_order_and_numeric_lexical_subcases() {
    for (a, b) in [
        ("Z", "a"),
        ("abc10.txt", "abc2.txt"),
        ("Art", "Artichoke"),
        ("Email", "email"),
        ("email", "Émail"),
        (".aaa.env", ".aaa_env"),
        ("aggregate.go", "aggregate_repo.go"),
        ("😀", "\u{E000}"),
    ] {
        assert_eq!(names(a, b, NameOrder::Unicode), Ordering::Less, "{a} {b}");
    }
}
#[test]
fn type_sort_dotfiles_as_names_and_case_insensitive_extensions() {
    for (a, b) in [
        (".env.local", "a.aaa"),
        ("README", "z.rs"),
        ("z.aaa", "a.bbb"),
        ("a.ext2", "b.ext10"),
        ("a.RS", "b.rs"),
    ] {
        assert_eq!(ext(a, b, NameOrder::Default), Ordering::Less, "{a} {b}");
    }
    assert_eq!(ext("z.A", "a.b", NameOrder::Unicode), Ordering::Less);
}
#[test]
fn explorer_order_by_directory_policy_type_and_reverse() {
    let input = [
        ("z-folder", true),
        ("a.rs", false),
        ("a-folder", true),
        ("b.json", false),
        ("a.txt", false),
    ];
    let sort = |order, reverse| {
        let mut entries = input.map(|(n, d)| ExplorerEntry::new(OsStr::new(n), d));
        let s = ExplorerSort {
            order,
            reverse,
            ..Default::default()
        };
        entries.sort_by(|a, b| s.compare(*a, *b));
        entries
            .iter()
            .map(|e| e.name.to_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sort(SortOrder::Default, false),
        vec!["a-folder", "z-folder", "a.rs", "a.txt", "b.json"]
    );
    assert_eq!(
        sort(SortOrder::FilesFirst, false),
        vec!["a.rs", "a.txt", "b.json", "a-folder", "z-folder"]
    );
    assert_eq!(
        sort(SortOrder::Mixed, false),
        vec!["a-folder", "a.rs", "a.txt", "b.json", "z-folder"]
    );
    assert_eq!(
        sort(SortOrder::Type, false),
        vec!["a-folder", "z-folder", "b.json", "a.rs", "a.txt"]
    );
    assert_eq!(
        sort(SortOrder::Default, true),
        vec!["b.json", "a.txt", "a.rs", "z-folder", "a-folder"]
    );
}
#[test]
fn nesting_and_provided_timestamps_no_filesystem_reads() {
    let mut a = ExplorerEntry::new(OsStr::new("older"), false);
    let mut b = ExplorerEntry::new(OsStr::new("newer"), false);
    a.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
    b.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(2));
    let sort = ExplorerSort {
        order: SortOrder::Modified,
        ..Default::default()
    };
    assert_eq!(sort.compare(a, b), Ordering::Greater);
    a.modified = None;
    assert_eq!(sort.compare(a, b), Ordering::Greater);
    a.has_nests = true;
    assert_eq!(
        ExplorerSort {
            order: SortOrder::FoldersNestsFiles,
            ..Default::default()
        }
        .compare(a, b),
        Ordering::Less
    );
}
#[test]
fn upper_lower_case_grouping_and_total_order_regression() {
    let mut input = vec!["a10.txt", "A2.txt", "A100.txt", "a20.txt"];
    input.sort_by(|a, b| names(a, b, NameOrder::Upper));
    assert_eq!(input, vec!["A2.txt", "A100.txt", "a10.txt", "a20.txt"]);
    input.sort_by(|a, b| names(a, b, NameOrder::Lower));
    assert_eq!(input, vec!["a10.txt", "a20.txt", "A2.txt", "A100.txt"]);
    let cases = [
        "a01b2", "A1B02", "a1b02", "00", "0", "A", "a", "Z", "z", "é", "É", "_", "-", ".", "x2",
        "x10", "世界", "😀",
    ];
    for order in [
        NameOrder::Default,
        NameOrder::Lower,
        NameOrder::Upper,
        NameOrder::Unicode,
    ] {
        for a in cases {
            for b in cases {
                assert_eq!(names(a, b, order), names(b, a, order).reverse());
                for c in cases {
                    if names(a, b, order) != Ordering::Greater
                        && names(b, c, order) != Ordering::Greater
                    {
                        assert_ne!(
                            names(a, c, order),
                            Ordering::Greater,
                            "{a},{b},{c} {order:?}"
                        );
                    }
                }
            }
        }
    }
}
#[cfg(unix)]
#[test]
fn invalid_utf8_name_not_collapsed_to_lossy_alias() {
    use std::os::unix::ffi::OsStrExt;
    let a = OsStr::from_bytes(b"\xff");
    let b = OsStr::from_bytes(b"\xfe");
    assert_ne!(
        compare_file_names(a, b, NameOrder::Default),
        Ordering::Equal
    );
    assert_eq!(
        compare_file_names(OsStr::new("valid"), a, NameOrder::Default),
        Ordering::Less
    );
}
