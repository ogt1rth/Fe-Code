// Copyright (c) Microsoft Corporation. All rights reserved.
// Licensed under the MIT License. See docs/parity/CODE-OSS-LICENSE.txt.
//
// Selected algorithms adapted from microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d:
// src/vs/base/common/fuzzyScorer.ts (scoreFuzzy, doScoreFuzzy, computeCharScore,
// scoreSeparatorAtPos, doScoreItemFuzzy, doScoreItemFuzzySingle/Multiple)
// src/vs/base/common/filters.ts (matchesBaseContiguousSubString, matchesWords,
// charactersMatch, nextWord)
// src/vs/platform/quickinput/browser/commandsQuickAccess.ts (direct matching and
// non-TFIDF ordering). Rust-specific byte ranges, limits, and Unicode adaptation.
#![forbid(unsafe_code)]
use std::ops::Range;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

const MAX_QUERY: usize = 128;
const MAX_TARGET: usize = 4096;
const MAX_PIECES: usize = 16;
const MAX_CELLS: usize = 256 * 1024;
const MAX_ITEMS: usize = 20_000;
const MAX_RESULT_COUNT: usize = 1_000;
const MAX_BATCH_CELLS: usize = 8 * 1024 * 1024;
const PATH_IDENTITY_SCORE: u64 = 1 << 18;
const LABEL_PREFIX_SCORE_THRESHOLD: u64 = 1 << 17;
const LABEL_SCORE_THRESHOLD: u64 = 1 << 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: u64,
    /// UTF-8 byte ranges inside the original target. Sorted and coalesced.
    pub ranges: Vec<Range<usize>>,
    /// Full-path identity is sorted before nonidentity scores even for multiword input.
    pub identity: bool,
}
#[derive(Clone, Copy)]
struct Scalar {
    raw: char,
    lower: char,
    start: usize,
    end: usize,
}
fn scalars(s: &str, limit: usize) -> Option<Vec<Scalar>> {
    // Bound input before allocating. A UTF-8 scalar is at most four bytes.
    if s.len() > limit * 4 {
        return None;
    }
    let mut out = Vec::new();
    for (start, raw) in s.char_indices() {
        if out.len() >= limit {
            return None;
        }
        out.push(Scalar {
            raw,
            lower: raw.to_lowercase().next().unwrap_or(raw),
            start,
            end: start + raw.len_utf8(),
        });
    }
    Some(out)
}
fn path_sep(c: char) -> bool {
    c == '/' || c == '\\'
}
fn same(a: Scalar, b: Scalar) -> bool {
    a.lower == b.lower || (path_sep(a.lower) && path_sep(b.lower))
}
fn separator_bonus(c: char) -> u64 {
    match c {
        '/' | '\\' => 5,
        '_' | '-' | '.' | ' ' | '\'' | '"' | ':' => 4,
        _ => 0,
    }
}
fn char_score(query: Scalar, target: &[Scalar], i: usize, run: u16) -> u64 {
    let mut score = 1 + u64::from(query.raw == target[i].raw);
    let run = u64::from(run);
    score += run.min(3) * 6 + run.saturating_sub(3) * 3;
    if i == 0 {
        score += 8;
    } else {
        let separator = separator_bonus(target[i - 1].raw);
        if separator > 0 {
            score += separator;
        } else if target[i].raw.is_ascii_uppercase() && run == 0 {
            score += 2;
        }
    }
    score
}
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut result: Vec<Range<usize>> = Vec::new();
    for r in ranges {
        if let Some(last) = result.last_mut() {
            if last.end >= r.start {
                last.end = last.end.max(r.end);
                continue;
            }
        }
        result.push(r);
    }
    result
}

/// Upstream dynamic-programming fuzzy scorer with original scoring weights.
/// Uses two score/run rows plus one bit per cell for reconstructing matches.
/// Unicode indexing is scalar-based rather than JavaScript UTF-16. Simple
/// lowercase expansion uses the first lower scalar, preserving the original
/// full character's byte span. This is not locale-sensitive full case folding.
pub fn score_fuzzy(target: &str, query: &str, allow_non_contiguous: bool) -> Option<FuzzyMatch> {
    let t = scalars(target, MAX_TARGET)?;
    let q = scalars(query, MAX_QUERY)?;
    let n = t.len();
    let m = q.len();
    if m == 0 || m > n || n.checked_mul(m)? > MAX_CELLS {
        return None;
    }
    // The upstream subsequence rejection avoids touching a matrix on impossible queries.
    let mut found = 0;
    for &c in &t {
        if found < m && same(q[found], c) {
            found += 1;
        }
    }
    if found != m {
        return None;
    }
    // For exact mode take real contiguous candidate windows. This preserves
    // the original character weighting while forbidding scatter even if a
    // previous greedy matrix cell happens to have an equal score.
    if !allow_non_contiguous {
        let mut best = None;
        for i in 0..=n - m {
            if q.iter().zip(&t[i..i + m]).all(|(&a, &b)| same(a, b)) {
                let score = q
                    .iter()
                    .enumerate()
                    .map(|(j, &c)| char_score(c, &t, i + j, j as u16))
                    .sum();
                if best
                    .as_ref()
                    .is_none_or(|old: &FuzzyMatch| score >= old.score)
                {
                    best = Some(FuzzyMatch {
                        score,
                        ranges: std::iter::once(t[i].start..t[i + m - 1].end).collect(),
                        identity: false,
                    });
                }
            }
        }
        return best;
    }
    let mut choices = vec![false; n * m];
    let mut prev_score = vec![0u64; n];
    let mut prev_run = vec![0u16; n];
    let mut score = vec![0u64; n];
    let mut run = vec![0u16; n];
    for (j, &qc) in q.iter().enumerate() {
        for i in 0..n {
            let left = if i > 0 { score[i - 1] } else { 0 };
            score[i] = left;
            run[i] = 0;
            if !same(qc, t[i]) {
                continue;
            }
            let diagonal = if j > 0 && i > 0 { prev_score[i - 1] } else { 0 };
            if j > 0 && diagonal == 0 {
                continue;
            }
            let sequence = if j > 0 && i > 0 { prev_run[i - 1] } else { 0 };
            let candidate = diagonal + char_score(qc, &t, i, sequence);
            if candidate >= left {
                choices[j * n + i] = true;
                score[i] = candidate;
                run[i] = sequence + 1;
            }
        }
        std::mem::swap(&mut prev_score, &mut score);
        std::mem::swap(&mut prev_run, &mut run);
    }
    let result = prev_score[n - 1];
    if result == 0 {
        return None;
    }
    let mut ranges = Vec::with_capacity(m);
    let (mut j, mut i) = (m, n);
    while j > 0 && i > 0 {
        i -= 1;
        if choices[(j - 1) * n + i] {
            ranges.push(t[i].start..t[i].end);
            j -= 1;
        }
    }
    if j > 0 {
        return None;
    }
    Some(FuzzyMatch {
        score: result,
        ranges: merge_ranges(ranges),
        identity: false,
    })
}

/// File quick-open scoring: full-path identity; filename prefix with length
/// boost; filename fuzzy; finally full path fuzzy. A slash-containing query
/// prefers the full path. Space-separated pieces all have to match.
/// Range offsets refer to the entire caller-provided path, not a basename.
pub fn score_path(path: &str, query: &str) -> Option<FuzzyMatch> {
    if path.is_empty()
        || path.len() > MAX_TARGET * 4
        || query.len() > MAX_QUERY * 4
        || path.chars().count() > MAX_TARGET
        || query.chars().count() > MAX_QUERY
    {
        return None;
    }
    let raw = query.trim();
    if raw.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            ranges: vec![],
            identity: false,
        });
    }
    let normalize_sep = |s: &str| s.replace('\\', "/");
    let (qp, tp) = (normalize_sep(raw), normalize_sep(path));
    let identity = if cfg!(target_os = "linux") {
        qp == tp
    } else {
        qp.to_lowercase() == tp.to_lowercase()
    };
    if identity {
        return Some(FuzzyMatch {
            score: PATH_IDENTITY_SCORE,
            ranges: std::iter::once(0..path.len()).collect(),
            identity: true,
        });
    }
    let split_at = path.rfind(path_sep).map_or(0, |p| p + 1);
    let basename = &path[split_at..];
    if basename.is_empty() {
        return None;
    }
    let prefer_label = !raw.chars().any(path_sep);
    let pieces: Vec<_> = raw.split_whitespace().collect();
    if pieces.len() > MAX_PIECES {
        return None;
    }
    let mut total = 0;
    let mut ranges = Vec::new();
    for piece in pieces {
        let exact = piece.starts_with('"') && piece.ends_with('"') && piece.len() > 1;
        let mut normalized: String = piece
            .chars()
            .filter(|&c| !matches!(c, '*' | '…' | '"'))
            .collect();
        if normalized.ends_with('#') && normalized.len() > 1 {
            normalized.pop();
        }
        if normalized.is_empty() {
            continue;
        }
        if prefer_label || split_at == 0 {
            if let Some(mut hit) = score_fuzzy(basename, &normalized, !exact) {
                let normalized_start = scalars(&normalized, MAX_QUERY)?;
                let bn = scalars(basename, MAX_TARGET)?;
                let prefix = normalized_start.len() <= bn.len()
                    && normalized_start.iter().zip(&bn).all(|(&a, &b)| same(a, b));
                if prefix {
                    let boost = (normalized_start.len() * 100 + bn.len() / 2) / bn.len();
                    hit.score += LABEL_PREFIX_SCORE_THRESHOLD + boost as u64;
                    hit.ranges = std::iter::once(0..bn[normalized_start.len() - 1].end).collect();
                } else {
                    hit.score += LABEL_SCORE_THRESHOLD;
                }
                total += hit.score;
                ranges.extend(
                    hit.ranges
                        .into_iter()
                        .map(|r| (r.start + split_at)..(r.end + split_at)),
                );
                continue;
            }
        }
        let hit = score_fuzzy(path, &normalized, !exact)?;
        total += hit.score;
        ranges.extend(hit.ranges);
    }
    if total == 0 {
        None
    } else {
        Some(FuzzyMatch {
            score: total,
            ranges: merge_ranges(ranges),
            identity: false,
        })
    }
}

/// Shared ranking comparator for both in-memory and streamed workspace candidates.
pub fn compare_path_matches(
    a: &str,
    ma: &FuzzyMatch,
    b: &str,
    mb: &FuzzyMatch,
) -> std::cmp::Ordering {
    let span = |m: &FuzzyMatch| {
        m.ranges
            .last()
            .zip(m.ranges.first())
            .map_or(usize::MAX, |(end, start)| end.end - start.start)
    };
    let base_len = |path: &str| path.rsplit(path_sep).next().unwrap_or("").len();
    mb.identity
        .cmp(&ma.identity)
        .then_with(|| mb.score.cmp(&ma.score))
        .then_with(|| span(ma).cmp(&span(mb)))
        .then_with(|| base_len(a).cmp(&base_len(b)))
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
}

#[derive(Clone, Debug)]
pub struct Results<T> {
    pub items: Vec<T>,
    /// More candidates or results existed than this bounded pass considered/returned.
    pub truncated: bool,
}
#[derive(Clone, Debug)]
pub struct PathHit {
    pub index: usize,
    pub matched: FuzzyMatch,
}

/// A bounded ordering pass for workspace candidates. Ties prefer compact match
/// spans, shorter labels, then a stable case-insensitive name and input index.
/// This is not a complete port of the upstream quick access provider's history,
/// symbols, editor comparison, or platform-dependent locale/natural sort.
pub fn rank_paths(query: &str, paths: &[&str], limit: usize) -> Results<PathHit> {
    let mut items = Vec::new();
    let mut truncated = paths.len() > MAX_ITEMS;
    let mut work = 0usize;
    for (index, path) in paths.iter().take(MAX_ITEMS).enumerate() {
        if path.len() > MAX_TARGET * 4 || query.len() > MAX_QUERY * 4 {
            truncated = true;
            continue;
        }
        // Path scorer may score basename and full path, hence factor two.
        work = work.saturating_add(
            2usize
                .saturating_mul(query.len().max(1))
                .saturating_mul(path.len().max(1)),
        );
        if work > MAX_BATCH_CELLS {
            truncated = true;
            break;
        }
        if let Some(matched) = score_path(path, query) {
            items.push(PathHit { index, matched });
        }
    }
    if !query.trim().is_empty() {
        items.sort_by(|a, b| {
            compare_path_matches(paths[a.index], &a.matched, paths[b.index], &b.matched)
                .then(a.index.cmp(&b.index))
        });
    }
    let limit = limit.min(MAX_RESULT_COUNT);
    truncated |= items.len() > limit;
    items.truncate(limit);
    Results { items, truncated }
}

#[derive(Clone, Copy, Debug)]
pub struct Command<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub alias: Option<&'a str>,
    /// Larger counter = more recently used. The caller owns persisted history.
    pub recency: Option<u64>,
    pub suggested: bool,
    pub developer: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandHit {
    pub index: usize,
    pub label_ranges: Vec<Range<usize>>,
    pub alias_ranges: Vec<Range<usize>>,
    /// Duplicate visible labels need their command identifier for disambiguation.
    pub show_id: bool,
}

#[derive(Clone, Copy)]
struct Folded {
    code: char,
    start: usize,
    end: usize,
}
fn base_fold(value: &str, limit: usize) -> Option<Vec<Folded>> {
    if value.len() > limit * 4 {
        return None;
    }
    let mut out: Vec<Folded> = Vec::new();
    for (start, c) in value.char_indices() {
        let end = start + c.len_utf8();
        if is_combining_mark(c) {
            // A decomposed accent belongs to its preceding display character.
            if let Some(prev) = out.last_mut() {
                prev.end = end;
            }
            continue;
        }
        for lower in c.to_lowercase() {
            for code in lower.to_string().nfd().filter(|&c| !is_combining_mark(c)) {
                if out.len() >= limit {
                    return None;
                }
                out.push(Folded { code, start, end });
            }
        }
    }
    Some(out)
}
fn word_sep(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '<'
            | '>'
            | '`'
            | '\''
            | '"'
            | '-'
            | '/'
            | ';'
            | ':'
            | ','
            | '.'
            | '?'
            | '!'
    )
}
fn boundary(t: &[Folded], i: usize) -> bool {
    i == 0 || word_sep(t[i].code) || word_sep(t[i - 1].code)
}
pub fn command_match(target: &str, query: &str) -> Option<Vec<Range<usize>>> {
    let q = base_fold(query, MAX_QUERY)?;
    let t = base_fold(target, MAX_TARGET)?;
    let (m, n) = (q.len(), t.len());
    if m == 0 {
        return Some(vec![]);
    }
    if n == 0 || m > n || m.checked_mul(n)? > MAX_CELLS {
        return None;
    }
    // Upstream tries base-normalized contiguous substring first, then words.
    if let Some(i) = t
        .windows(m)
        .position(|w| w.iter().zip(&q).all(|(a, b)| a.code == b.code))
    {
        return Some(std::iter::once(t[i].start..t[i + m - 1].end).collect());
    }
    // Bottom-up memoized word filter. A continuation is either the next
    // character, or the earliest reachable word boundary. Separators may match
    // their equivalence class, but only equal characters are highlighted.
    // Matrix cell = next target scalar index, or sentinel for impossible.
    const FAIL: u16 = u16::MAX;
    let mut next = vec![FAIL; m * n];
    let mut following = vec![FAIL; n + 1];
    for j in (0..m).rev() {
        let last = j == m - 1;
        if !last {
            following[n] = FAIL;
            for i in (0..n).rev() {
                following[i] = if boundary(&t, i) && next[(j + 1) * n + i] != FAIL {
                    i as u16
                } else {
                    following[i + 1]
                };
            }
        }
        for i in 0..n {
            if q[j].code != t[i].code && !(word_sep(q[j].code) && word_sep(t[i].code)) {
                continue;
            }
            next[j * n + i] = if last {
                n as u16
            } else if i + 1 < n && next[(j + 1) * n + i + 1] != FAIL {
                (i + 1) as u16
            } else {
                following[i + 1]
            };
        }
    }
    let mut i = (0..n).find(|&i| boundary(&t, i) && next[i] != FAIL)?;
    let mut ranges = Vec::new();
    for j in 0..m {
        if q[j].code == t[i].code {
            ranges.push(t[i].start..t[i].end);
        }
        i = usize::from(next[j * n + i]);
    }
    Some(merge_ranges(ranges))
}

/// Direct command label/alias matching (or exact command ID), then MRU,
/// suggested commands, non-developer category and name ordering. Intentionally
/// omits upstream TF-IDF suggestions and locale collation in this initial lane.
pub fn filter_commands(query: &str, commands: &[Command<'_>], limit: usize) -> Results<CommandHit> {
    let query = query
        .trim()
        .strip_prefix('>')
        .unwrap_or(query.trim())
        .trim_start();
    let mut items = Vec::new();
    let mut truncated = commands.len() > MAX_ITEMS;
    let mut work = 0usize;
    if query.len() > MAX_QUERY * 4 {
        return Results {
            items,
            truncated: true,
        };
    }
    for (index, c) in commands.iter().take(MAX_ITEMS).enumerate() {
        let alias = c.alias.unwrap_or("");
        if c.label.len() > MAX_TARGET * 4
            || alias.len() > MAX_TARGET * 4
            || c.id.len() > MAX_TARGET * 4
        {
            truncated = true;
            continue;
        }
        work = work.saturating_add(
            query
                .len()
                .max(1)
                .saturating_mul(c.label.len().saturating_add(alias.len()).max(1))
                .saturating_mul(2),
        );
        if work > MAX_BATCH_CELLS {
            truncated = true;
            break;
        }
        let label_ranges = command_match(c.label, query);
        let alias_ranges = c.alias.and_then(|a| {
            if a == c.label {
                label_ranges.clone()
            } else {
                command_match(a, query)
            }
        });
        if label_ranges.is_some() || alias_ranges.is_some() || query == c.id {
            items.push(CommandHit {
                index,
                label_ranges: label_ranges.unwrap_or_default(),
                alias_ranges: alias_ranges.unwrap_or_default(),
                show_id: false,
            });
        }
    }
    let mut labels = std::collections::HashMap::new();
    for hit in &items {
        *labels.entry(commands[hit.index].label).or_insert(0usize) += 1;
    }
    for hit in &mut items {
        hit.show_id = labels[commands[hit.index].label] > 1;
    }
    items.sort_by(|a, b| {
        let (ac, bc) = (&commands[a.index], &commands[b.index]);
        let by_recent = bc.recency.cmp(&ac.recency);
        if !by_recent.is_eq() {
            return by_recent;
        }
        let suggested = bc.suggested.cmp(&ac.suggested);
        if !suggested.is_eq() {
            return suggested;
        }
        if ac.suggested && bc.suggested {
            return a.index.cmp(&b.index);
        }
        ac.developer
            .cmp(&bc.developer)
            .then_with(|| ac.label.to_lowercase().cmp(&bc.label.to_lowercase()))
            .then(a.index.cmp(&b.index))
    });
    let limit = limit.min(MAX_RESULT_COUNT);
    truncated |= items.len() > limit;
    items.truncate(limit);
    Results { items, truncated }
}
