// Rust port of ReverseLinesAction, microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d.
// Original MIT license: see reference/LICENSE.txt. This module plans one atomic batch of
// replacements. The caller owns workspace identity, read-only checks, one undo transaction,
// shared document/view synchronization, and source-index to UTF-16 translation.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Position,
    pub active: Position,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    pub first: usize,
    pub last: usize,
    pub text: String,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    // Independently reversed, complete line contents. Existing line terminators outside the
    // replaced ranges are untouched. Apply in descending source order as one edit transaction.
    pub replacements: Vec<Replacement>,
    pub selections: Vec<Selection>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidModel,
    InvalidSelection,
    OverlappingEdits,
    BudgetExceeded,
}

/// A one-based, lazily accessed document. Line text excludes CR and LF terminators.
/// A conforming adapter must return the same immutable revision for this call.
pub trait Lines {
    fn count(&self) -> usize;
    fn content(&self, line: usize) -> Option<Cow<'_, str>>;
    fn eol(&self) -> &str;
}
pub fn reverse_lines(
    doc: &impl Lines,
    selections: &[Selection],
    max_bytes: usize,
) -> Result<Plan, Error> {
    let n = doc.count();
    let eol = doc.eol();
    if n == 0 || !matches!(eol, "\n" | "\r\n") {
        return Err(Error::InvalidModel);
    }
    if selections.is_empty() || selections.len() > 4096 {
        return Err(Error::InvalidSelection);
    }
    fn check(doc: &impl Lines, p: Position, n: usize) -> Result<(), Error> {
        if p.line == 0 || p.line > n || p.column == 0 {
            return Err(Error::InvalidSelection);
        }
        let content = doc.content(p.line).ok_or(Error::InvalidModel)?;
        if p.column - 1 > content.encode_utf16().count() {
            return Err(Error::InvalidSelection);
        }
        Ok(())
    }
    let mut ranges = Vec::with_capacity(selections.len());
    let mut new_selections = Vec::with_capacity(selections.len());
    for &selection in selections {
        let (a, b) = (selection.anchor, selection.active);
        check(doc, a, n)?;
        if b != a {
            check(doc, b, n)?;
        }
        let (lo, hi) = (a.min(b), a.max(b));
        let global = selections.len() == 1 && lo.line == hi.line;
        let first = if global { 1 } else { lo.line };
        let mut last = if global { n } else { hi.line };
        let end_at_col_one = if global {
            doc.content(n).ok_or(Error::InvalidModel)?.is_empty()
        } else {
            hi.column == 1
        };
        if first < last && end_at_col_one {
            last -= 1;
        }
        if first < last && last == n && doc.content(last).ok_or(Error::InvalidModel)?.is_empty() {
            last -= 1;
        }
        let map = |p: Position| Position {
            line: if p.line <= last {
                first + (last - p.line)
            } else {
                p.line
            },
            column: p.column,
        };
        new_selections.push(Selection {
            anchor: map(a),
            active: map(b),
        });
        ranges.push((first, last));
    }
    ranges.sort_unstable_by(|a, b| b.cmp(a));
    if ranges.windows(2).any(|w| w[1].1 >= w[0].0) {
        return Err(Error::OverlappingEdits);
    }
    let mut replacements = Vec::with_capacity(ranges.len());
    let mut remaining = max_bytes;
    for (first, last) in ranges {
        // A one-line span is already reversed. Do not allocate or rewrite its content.
        if first == last {
            continue;
        }
        let mut text = String::new();
        for line in (first..=last).rev() {
            let body = doc.content(line).ok_or(Error::InvalidModel)?;
            let delimiter = if line == last { "" } else { eol };
            let bytes = body
                .len()
                .checked_add(delimiter.len())
                .ok_or(Error::BudgetExceeded)?;
            remaining = remaining.checked_sub(bytes).ok_or(Error::BudgetExceeded)?;
            text.push_str(delimiter);
            text.push_str(&body);
        }
        replacements.push(Replacement { first, last, text });
    }
    Ok(Plan {
        replacements,
        selections: new_selections,
    })
}

// Additional Code-OSS line actions. `None` for the final cursor state means the *editor*
// maps selections through this edit; it must not be replaced by a synthetic caret.
#[derive(Debug, PartialEq, Eq)]
pub struct ActionPlan {
    pub replacements: Vec<Replacement>,
    pub selections: Option<Vec<Selection>>,
}

fn endpoints(s: Selection) -> (Position, Position) {
    (s.anchor.min(s.active), s.anchor.max(s.active))
}
fn selected_lines(doc: &impl Lines, selections: &[Selection]) -> Result<(), Error> {
    if doc.count() == 0 || !matches!(doc.eol(), "\n" | "\r\n") {
        return Err(Error::InvalidModel);
    }
    if selections.is_empty() || selections.len() > 4096 {
        return Err(Error::InvalidSelection);
    }
    for s in selections {
        for p in [s.anchor, s.active] {
            if p.line == 0 || p.column == 0 || p.line > doc.count() {
                return Err(Error::InvalidSelection);
            }
            if p.column - 1
                > doc
                    .content(p.line)
                    .ok_or(Error::InvalidModel)?
                    .encode_utf16()
                    .count()
            {
                return Err(Error::InvalidSelection);
            }
        }
    }
    Ok(())
}
fn budget_push(dst: &mut String, s: &str, remaining: usize) -> Result<(), Error> {
    if s.len() > remaining.saturating_sub(dst.len()) {
        return Err(Error::BudgetExceeded);
    }
    dst.push_str(s);
    Ok(())
}
fn checked_order(replacements: &mut [Replacement]) -> Result<(), Error> {
    replacements.sort_unstable_by(|a, b| b.first.cmp(&a.first).then_with(|| b.last.cmp(&a.last)));
    if replacements.windows(2).any(|w| w[1].last >= w[0].first) {
        return Err(Error::OverlappingEdits);
    }
    Ok(())
}
pub fn delete_duplicate_lines(
    doc: &impl Lines,
    selections: &[Selection],
    max_bytes: usize,
) -> Result<ActionPlan, Error> {
    use std::collections::HashSet;
    selected_lines(doc, selections)?;
    let n = doc.count();
    let eol = doc.eol();
    if n == 1 && doc.content(1).ok_or(Error::InvalidModel)?.is_empty() {
        return Ok(ActionPlan {
            replacements: vec![],
            selections: Some(selections.to_vec()),
        });
    }
    let apply_all = selections.len() == 1 && selections[0].anchor.line == selections[0].active.line;
    let mut out = Vec::with_capacity(selections.len());
    let mut end = Vec::with_capacity(selections.len());
    let mut deleted = 0usize;
    let mut budget = max_bytes;
    for selection in selections {
        let (lo, hi) = endpoints(*selection);
        let (first, last) = if apply_all {
            (1, n)
        } else {
            (lo.line, hi.line)
        };
        // Upstream iterates selections in editor order. Refuse a resulting invalid cursor
        // position rather than fabricating one when a caller supplies unnormalised ranges.
        let start = first
            .checked_sub(deleted)
            .filter(|v| *v > 0)
            .ok_or(Error::InvalidSelection)?;
        let mut unique = HashSet::new();
        let mut text = String::new();
        let mut last_utf16 = 0;
        for i in first..=last {
            let line = doc.content(i).ok_or(Error::InvalidModel)?;
            if unique.contains(&line) {
                continue;
            }
            if !unique.is_empty() {
                budget_push(&mut text, eol, budget)?;
            }
            budget_push(&mut text, &line, budget)?;
            last_utf16 = line.encode_utf16().count();
            unique.insert(line);
        }
        let cnt = unique.len();
        budget -= text.len();
        out.push(Replacement { first, last, text });
        end.push(Selection {
            anchor: Position {
                line: start,
                column: 1,
            },
            active: Position {
                line: start + cnt - 1,
                column: last_utf16 + 1,
            },
        });
        deleted += last - first + 1 - cnt;
    }
    checked_order(&mut out)?;
    Ok(ActionPlan {
        replacements: out,
        selections: if apply_all { None } else { Some(end) },
    })
}
fn js_space(c: char) -> bool {
    matches!(c,'\u{0009}'..='\u{000d}'|'\u{0020}'|'\u{00a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
pub fn join_lines(
    doc: &impl Lines,
    selections: &[Selection],
    max_bytes: usize,
) -> Result<ActionPlan, Error> {
    selected_lines(doc, selections)?;
    let n = doc.count();
    let mut sorted = selections.to_vec();
    let mut primary = sorted[0];
    sorted.sort_by_key(|s| endpoints(*s));
    let mut reduced = Vec::new();
    let mut prev = sorted[0];
    for cur in sorted.into_iter().skip(1) {
        let (a, b) = endpoints(prev);
        let (c, d) = endpoints(cur);
        if a == b && b.line == c.line {
            if primary == prev {
                primary = cur
            }
            prev = cur;
            continue;
        }
        if c.line > b.line + usize::from(a == b) {
            reduced.push(prev);
            prev = cur;
        } else {
            prev = Selection {
                anchor: a,
                active: d,
            };
        }
    }
    reduced.push(prev);
    let mut offset = 0usize;
    let mut edits = vec![];
    let mut states = vec![];
    let mut final_primary = primary;
    let mut budget = max_bytes;
    for sel in reduced {
        let (a, b) = endpoints(sel);
        let first = a.line;
        let last = if a.line == b.line && a.line < n {
            a.line + 1
        } else {
            b.line
        };
        let before_end_len = doc
            .content(b.line)
            .ok_or(Error::InvalidModel)?
            .encode_utf16()
            .count();
        let last_len = doc
            .content(last)
            .ok_or(Error::InvalidModel)?
            .encode_utf16()
            .count();
        let mut text = String::new();
        budget_push(
            &mut text,
            &doc.content(first).ok_or(Error::InvalidModel)?,
            budget,
        )?;
        let mut delta = 0;
        for line_no in first + 1..=last {
            let line = doc.content(line_no).ok_or(Error::InvalidModel)?;
            let part = line.trim_start_matches([' ', '\t']);
            if part.is_empty() {
                delta = 0;
                continue;
            }
            let mut insert = !text.is_empty();
            if insert && (text.ends_with(' ') || text.ends_with('\t')) {
                insert = false;
                let len = text.trim_end_matches(js_space).len();
                text.truncate(len);
                budget_push(&mut text, " ", budget)?;
            }
            if insert {
                budget_push(&mut text, " ", budget)?
            }
            budget_push(&mut text, part, budget)?;
            delta = part.encode_utf16().count() + usize::from(insert);
        }
        let start = first
            .checked_sub(offset)
            .filter(|v| *v > 0)
            .ok_or(Error::InvalidSelection)?;
        if first != last || last_len != 0 {
            let len = text.encode_utf16().count();
            let (p, q) = if a == b {
                let col = len - delta + 1;
                (col, col)
            } else if a.line == b.line {
                (a.column, b.column)
            } else {
                // VS Code validates returned cursors against actual text. Clamp this computed
                // column to the valid one-based UTF-16 range of the replacement line.
                (
                    a.column.min(len + 1),
                    (len + b.column)
                        .saturating_sub(before_end_len)
                        .clamp(1, len + 1),
                )
            };
            let state = Selection {
                anchor: Position {
                    line: start,
                    column: p,
                },
                active: Position {
                    line: start,
                    column: q,
                },
            };
            let (x, y) = endpoints(primary);
            if x <= (Position {
                line: last,
                column: last_len + 1,
            }) && y
                >= (Position {
                    line: first,
                    column: 1,
                })
            {
                final_primary = state
            } else {
                states.push(state)
            }
            budget -= text.len();
            edits.push(Replacement { first, last, text });
        }
        offset += last - first;
    }
    states.insert(0, final_primary);
    checked_order(&mut edits)?;
    Ok(ActionPlan {
        replacements: edits,
        selections: Some(states),
    })
}
