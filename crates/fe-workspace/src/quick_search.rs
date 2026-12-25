//! Stream the actual workspace's bounded, ignored/no-follow traversal through
//! the Code - OSS-derived Quick Open matcher. No literal prefilter, no project
//! execution, no unbounded file list or new traversal implementation.
use super::*;
use fe_quickopen::{compare_path_matches, score_path, FuzzyMatch};
use std::{cmp::Ordering as Cmp, collections::BinaryHeap,ops::Range};

const CANDIDATE_BUDGET: usize = 20_000;
const SCORING_BUDGET: usize = 8 * 1024 * 1024;
const QUERY_SCALARS: usize = 128;
const TARGET_SCALARS: usize = 4096;

/// Original UTF-8 byte spans, translated once by the ranking worker to the
/// two strings actually displayed by Quick Open. The path separator is not
/// visible in either span set. No scoring work is repeated by a paint frame.
#[derive(Debug,Clone,Default,PartialEq,Eq)]
pub struct FileMatchRanges {
    pub label: Vec<Range<usize>>,
    pub parent: Vec<Range<usize>>,
}
impl FileMatchRanges {
    fn from_score(path:&Path,ranges:Vec<Range<usize>>) -> Self {
        let Some(raw)=path.to_str() else {return Self::default();};
        let label_start=raw.len()-path.file_name().and_then(|n|n.to_str()).unwrap_or(raw).len();
        let parent_end=path.parent().and_then(Path::to_str).unwrap_or("").len();
        let mut out=Self::default();
        for r in ranges {
            // The scorer validated UTF-8; neither clipped boundary can be
            // inside a scalar because both are original path components.
            if r.start>=r.end || r.end>raw.len() || !raw.is_char_boundary(r.start) || !raw.is_char_boundary(r.end) { continue; }
            let a=r.start.max(label_start);
            if a<r.end {out.label.push(a-label_start..r.end-label_start);}
            let b=r.end.min(parent_end);
            if r.start<b {out.parent.push(r.start..b);}
        }
        out
    }
}

struct Ranked {
    path: PathBuf,
    // Invariant: path is valid Unicode before this record is constructed.
    matched: FuzzyMatch,
    order: usize,
}
impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Cmp {
        compare_path_matches(
            self.path.to_str().expect("validated path"),
            &self.matched,
            other.path.to_str().expect("validated path"),
            &other.matched,
        )
        .then(self.order.cmp(&other.order))
    }
}
impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Cmp> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Ranked {}

impl Workspace {
    /// Fuzzy Quick Open for the selected root. Results retain original PathBuf
    /// identities. Uses the existing traversal's no-follow backend, nested
    /// ignores, visitation/depth limits, skipped-entry counts and cancel token.
    /// Ranking keeps only top-K results, independent of traversal order.
    pub fn quick_find_files(
        &self,
        query: &str,
        limit: usize,
        cancel: &AtomicBool,
    ) -> io::Result<SearchResults<PathBuf>> {
        self.quick_find_limited(query, limit, cancel, CANDIDATE_BUDGET, SCORING_BUDGET)
    }
    fn quick_find_limited(
        &self,
        query: &str,
        limit: usize,
        cancel: &AtomicBool,
        candidate_budget: usize,
        scoring_budget: usize,
    ) -> io::Result<SearchResults<PathBuf>> {
        self.quick_page(query,limit,cancel,candidate_budget,scoring_budget,false).map(|(hits,_)|hits)
    }
    pub(super) fn quick_with_ranges(&self,query:&str,limit:usize,cancel:&AtomicBool)
        ->io::Result<(SearchResults<PathBuf>,Vec<FileMatchRanges>)> {
        self.quick_page(query,limit,cancel,CANDIDATE_BUDGET,SCORING_BUDGET,true)
    }
    fn quick_page(&self,query:&str,limit:usize,cancel:&AtomicBool,candidate_budget:usize,scoring_budget:usize,
                  decorations:bool)->io::Result<(SearchResults<PathBuf>,Vec<FileMatchRanges>)> {
        if query.len() > QUERY_SCALARS * 4 || query.chars().count() > QUERY_SCALARS {
            return Err(invalid("Quick Open accepts up to 128 Unicode characters."));
        }
        let limit = limit.min(MAX_HITS);
        if limit == 0 {
            return Ok((SearchResults {
                items: vec![],
                truncated: true,
                cancelled: cancel.load(Ordering::Relaxed),
                skipped: 0,
            },vec![]));
        }
        let empty = query.trim().is_empty();
        let mut candidates = 0usize;
        let mut work = 0usize;
        let mut heap = BinaryHeap::new();
        let mut unranked = Vec::new();
        let mut overflow = false;
        // This walk's items stay empty: the generic result count is deliberately
        // decoupled from the actual top-K heap to avoid premature termination.
        let result = self.walk::<()>(1, cancel, |entry, state, _, _| {
            if candidates >= candidate_budget {
                state.truncated = true;
                return;
            }
            candidates += 1;
            let Some(path) = entry.path.to_str() else {
                state.skipped += 1;
                return;
            };
            if path.len() > TARGET_SCALARS * 4 || path.chars().count() > TARGET_SCALARS {
                state.skipped += 1;
                return;
            }
            if empty {
                if unranked.len() < limit {
                    unranked.push(entry.path.clone());
                } else {
                    state.truncated = true;
                }
                return;
            }
            // Score basename and fallback full path, reserve both work costs
            // before doing either. Byte lengths upper-bound scalar counts.
            work = work.saturating_add(
                2usize
                    .saturating_mul(path.len().max(1))
                    .saturating_mul(query.len().max(1)),
            );
            if work > scoring_budget {
                state.truncated = true;
                return;
            }
            let Some(matched) = score_path(path, query) else {
                return;
            };
            if cancel.load(Ordering::Relaxed) {
                state.cancelled = true;
                return;
            }
            let candidate = Ranked {
                path: entry.path.clone(),
                matched,
                order: candidates,
            };
            if heap.len() < limit {
                heap.push(candidate);
            } else {
                overflow = true;
                if heap
                    .peek()
                    .is_some_and(|worst| candidate.cmp(worst).is_lt())
                {
                    heap.pop();
                    heap.push(candidate);
                }
            }
        })?;
        let mut ranges=Vec::new();
        let items=if empty {
            if decorations {ranges.resize_with(unranked.len(),FileMatchRanges::default);}
            unranked
        } else {
            let mut paths=Vec::with_capacity(heap.len());
            if decorations {ranges.reserve(heap.len());}
            for ranked in heap.into_sorted_vec() {
                if decorations {ranges.push(FileMatchRanges::from_score(&ranked.path,ranked.matched.ranges));}
                paths.push(ranked.path);
            }
            paths
        };
        Ok((SearchResults {
            items,
            truncated: result.truncated || overflow,
            cancelled: result.cancelled || cancel.load(Ordering::Relaxed),
            skipped: result.skipped,
        },ranges))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn fuzzy_traversal_ranks_after_earlier_matches_without_literal_prefilter() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("z")).unwrap();
        fs::write(d.path().join("windowLongActions.ts"), "").unwrap();
        fs::write(d.path().join("z/window.ts"), "").unwrap();
        fs::write(d.path().join("someThing.rs"), "").unwrap();
        let ws = Workspace::open(d.path()).unwrap();
        let cancel = AtomicBool::new(false);
        let ranked = ws.quick_find_files("window", 1, &cancel).unwrap();
        assert_eq!(ranked.items, vec![PathBuf::from("z/window.ts")]);
        assert!(ranked.truncated);
        let fuzzy = ws.quick_find_files("sth", 5, &cancel).unwrap();
        assert!(fuzzy.items.contains(&PathBuf::from("someThing.rs")));
    }
    #[test]
    fn quick_open_respects_nested_ignores_and_never_follows_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.rs"), "").unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(root.path().join("src/.gitignore"), "secret.rs\n").unwrap();
        fs::write(root.path().join("src/secret.rs"), "ignored").unwrap();
        fs::write(root.path().join("src/safe.rs"), "").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("external")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.rs"),
            root.path().join("secret.rs"),
        )
        .unwrap();
        let ws = Workspace::open(root.path()).unwrap();
        let cancel = AtomicBool::new(false);
        assert!(ws
            .quick_find_files("secret", 100, &cancel)
            .unwrap()
            .items
            .is_empty());
        assert_eq!(
            ws.quick_find_files("safe", 100, &cancel).unwrap().items,
            vec![PathBuf::from("src/safe.rs")]
        );
    }
    #[test]
    fn cancellation_and_small_budgets_are_visible() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("abc.rs"), "").unwrap();
        fs::write(d.path().join("abcd.rs"), "").unwrap();
        let ws = Workspace::open(d.path()).unwrap();
        let cancel = AtomicBool::new(true);
        let stopped = ws.quick_find_files("abc", 2, &cancel).unwrap();
        assert!(stopped.cancelled);
        assert!(stopped.items.is_empty());
        cancel.store(false, Ordering::Relaxed);
        let budget = ws
            .quick_find_limited("abc", 10, &cancel, 1, usize::MAX)
            .unwrap();
        assert!(budget.truncated);
        assert_eq!(budget.items.len(), 1);
        let budget = ws.quick_find_limited("abc", 10, &cancel, 10, 1).unwrap();
        assert!(budget.truncated);
        assert!(budget.items.is_empty());
        assert!(ws.quick_find_files(&"x".repeat(129), 10, &cancel).is_err());
    }
}

#[cfg(test)]
mod span_tests {
    use super::*;
    use std::time::{Duration,Instant};
    #[test]
    fn path_identity_splits_utf8_label_and_parent_without_the_separator() {
        let path=Path::new("λ/École.rs");
        let raw=path.to_str().unwrap();
        let score=score_path(raw,raw).unwrap();
        let result=FileMatchRanges::from_score(path,score.ranges);
        assert_eq!(result.parent.as_slice(),std::slice::from_ref(&(0.."λ".len())));
        assert_eq!(result.label.as_slice(),std::slice::from_ref(&(0.."École.rs".len())));
        let mark=0..4;
        let file=FileMatchRanges::from_score(Path::new("main.rs"),std::iter::once(mark.clone()).collect());
        assert_eq!(file.label.as_slice(),std::slice::from_ref(&mark));
        assert!(file.parent.is_empty());
    }

    #[test]
    fn real_worker_keeps_ranked_paths_and_byte_spans_together() {
        let d=tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("source")).unwrap();
        std::fs::write(d.path().join("source/Module.rs"),"").unwrap();
        let worker=WorkspaceSearch::new(Workspace::open(d.path()).unwrap()).unwrap();
        for query in ["src/mod","Md",""] {
            let id=worker.submit(SearchKind::Files,query.into(),10);
            let until=Instant::now()+Duration::from_secs(5);
            let reply=loop {
                if let Some(reply)=worker.take_result(){break reply;}
                assert!(Instant::now()<until);
                std::thread::sleep(Duration::from_millis(2));
            };
            assert_eq!(id,reply.id);
            let SearchOutput::Files(hits)=reply.result.unwrap() else {panic!("file request returned text")};
            assert_eq!(hits.items,vec![PathBuf::from("source/Module.rs")]);
            let marks=&reply.file_ranges[0];
            let extract=|s:&str,rs:&[Range<usize>]|rs.iter().map(|r|&s[r.clone()]).collect::<String>();
            if query=="src/mod" {assert_eq!(extract("source",&marks.parent),"src");assert_eq!(extract("Module.rs",&marks.label),"Mod");}
            else if query=="Md" {assert!(marks.parent.is_empty());assert_eq!(extract("Module.rs",&marks.label),"Md");}
            else {assert!(marks.label.is_empty()&&marks.parent.is_empty());}
        }
    }
}
