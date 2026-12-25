//! Code-OSS searchWidget.ts's bounded sample chooses how long to wait for a
//! broad regex. Run only on the existing latest-query worker, never in paint.
//! Tabs/newlines are part of the pinned TypeScript template literal.
use super::MAX_PATTERN_BYTES;
use regex::RegexBuilder;

pub(super) fn multiplier(query: &str) -> u8 {
    const SAMPLE: &str = concat!(
        "\n\t\t\t\t\t\t\t\t~!@#$%^&*()_+",
        "\n\t\t\t\t\t\t\t\t`1234567890-=",
        "\n\t\t\t\t\t\t\t\tqwertyuiop[]\\",
        "\n\t\t\t\t\t\t\t\tQWERTYUIOP{}|",
        "\n\t\t\t\t\t\t\t\tasdfghjkl;'",
        "\n\t\t\t\t\t\t\t\tASDFGHJKL:\"",
        "\n\t\t\t\t\t\t\t\tzxcvbnm,./",
        "\n\t\t\t\t\t\t\t\tZXCVBNM<>? "
    );
    // Invalid or out-of-budget regexes still reach the normal search validator
    // at the base deadline so the user receives the existing inline error.
    if query.len() > MAX_PATTERN_BYTES { return 1; }
    let Ok(re) = RegexBuilder::new(query).size_limit(512 * 1024)
        .dfa_size_limit(512 * 1024).nest_limit(96).build() else { return 1; };
    match re.find_iter(SAMPLE).take(100).count() {
        0..=49 => 1,
        50..=99 => 5,
        _ => 10,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_sample_throttles_wide_and_empty_patterns_but_not_specific_values() {
        assert_eq!(multiplier("specific"), 1);
        assert_eq!(multiplier("[a-zA-Z]"), 5);
        assert_eq!(multiplier(""), 10);
        assert_eq!(multiplier("["), 1);
        assert_eq!(multiplier(&"a".repeat(MAX_PATTERN_BYTES + 1)), 1);
    }
    #[cfg(unix)]
    #[test]
    fn real_worker_classification_is_not_a_search_and_superseding_it_remains_safe() {
        use crate::{SearchKind,SearchOutput,Workspace,WorkspaceSearch};
        use std::{fs,thread,time::{Duration,Instant}};
        let d=tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.rs"),"found").unwrap();
        let worker=WorkspaceSearch::new(Workspace::open(d.path()).unwrap()).unwrap();
        let probe=worker.classify_typed_regex("[a-zA-Z]".into());
        assert_eq!(probe.recv_timeout(Duration::from_secs(3)).unwrap(),5);
        assert!(worker.take_completion().is_none());
        let old=worker.classify_typed_regex(".*".into());
        let id=worker.submit(SearchKind::Text,"found".into(),1);
        drop(old);
        let end=Instant::now()+Duration::from_secs(3);
        let reply=loop {
            if let Some(r)=worker.take_result(){break r;}
            assert!(Instant::now()<end);thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(reply.id,id);
        assert!(matches!(reply.result,Ok(SearchOutput::Text(h)) if h.items.len()==1));
    }

}
