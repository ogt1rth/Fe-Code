// Expected highlights are vectors of byte-ranges, including single-span fixtures.
#![allow(clippy::single_range_in_vec_init)]
use fe_quickopen::*;

#[test]
fn scalar_safe_highlights_for_emoji_and_combining() {
    let path = "src/🌱éTest.rs";
    let hit = score_path(path, "🌱T").unwrap();
    assert_eq!(
        hit.ranges
            .iter()
            .map(|r| &path[r.clone()])
            .collect::<Vec<_>>(),
        ["🌱", "T"]
    );
    let c = "🍎 résumé";
    assert_eq!(command_match(c, "resume").unwrap(), vec![5..c.len()]);
}
#[test]
fn no_match_and_bounds() {
    assert!(score_fuzzy("abc", "", true).is_none());
    assert!(score_fuzzy("abc", "z", true).is_none());
    assert!(score_fuzzy(&"x".repeat(4097), "x", true).is_none());
    assert!(score_fuzzy(&"x".repeat(4096), &"x".repeat(128), true).is_none());
    assert!(command_match(&".".repeat(4096), &".".repeat(128)).is_none());
    assert!(score_path("x.rs", "y z").is_none());
    assert!(score_path("foo_bar", "\"foar\"").is_none());
}
#[test]
fn path_order_and_non_overlapping_multiword_matches() {
    let paths = [
        "src/windowActions.ts",
        "src/window.ts",
        "docs/windows.txt",
        "other.txt",
        "src/window/one.txt",
    ];
    let results = rank_paths("window", &paths, 10);
    assert_eq!(results.items[0].index, 1);
    assert!(!results.truncated);
    let path = "src/window.ts";
    let m = score_path(path, "src win").unwrap();
    assert_eq!(m.ranges, vec![0..3, 4..7]);
    let results = rank_paths("src/window.ts", &paths, 1);
    assert_eq!(results.items[0].index, 1);
    assert!(results.items[0].matched.identity);
    assert_eq!(
        rank_paths("", &paths, 2)
            .items
            .iter()
            .map(|h| h.index)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert!(rank_paths("", &paths, 2).truncated);
}
fn c<'a>(id: &'a str, label: &'a str) -> Command<'a> {
    Command {
        id,
        label,
        alias: None,
        recency: None,
        suggested: false,
        developer: false,
    }
}
#[test]
fn commands_filter_prefix_alias_exact_id_and_mru() {
    let mut commands = [
        c("a", "Open: File"),
        c("b", "Git: Pull"),
        c("c", "Open: File"),
        c("editor.close", "Close"),
        c("debug", "Debug"),
    ];
    commands[2].recency = Some(11);
    commands[0].recency = Some(3);
    commands[4].alias = Some("Launch");
    assert_eq!(filter_commands(">gp", &commands, 10).items[0].index, 1);
    let matches = filter_commands("Open", &commands, 10);
    assert_eq!(
        matches.items.iter().map(|h| h.index).collect::<Vec<_>>(),
        [2, 0]
    );
    assert!(matches.items.iter().all(|h| h.show_id));
    let exact = filter_commands("editor.close", &commands, 10);
    assert_eq!(exact.items[0].index, 3);
    assert!(exact.items[0].label_ranges.is_empty());
    let alias = filter_commands("launch", &commands, 10);
    assert_eq!(alias.items[0].index, 4);
    assert_eq!(alias.items[0].alias_ranges, vec![0..6]);
}
#[test]
fn no_stale_results_when_catalog_changes_and_bounded_command_return() {
    let first = [c("a", "Alpha"), c("b", "Beta"), c("c", "Gamma")];
    let second = [c("z", "Zeta"), c("y", "Beta"), c("x", "Gamma")];
    assert_eq!(filter_commands("alpha", &first, 10).items.len(), 1);
    assert!(filter_commands("alpha", &second, 10).items.is_empty());
    let all = filter_commands("", &first, 1);
    assert_eq!(all.items.len(), 1);
    assert!(all.truncated);
}
#[test]
fn repeated_separators_do_not_trigger_exponential_recursion() {
    let target = format!("a{}b", "- ".repeat(1000));
    assert!(command_match(&target, "a b").is_some());
    assert_eq!(command_match(&target, "a z"), None);
}
