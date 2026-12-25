//! Read-only workbench tree ordering, adapted from Code-OSS FileSorter and
//! comparers.ts. Copyright (c) Microsoft Corporation. All rights reserved.
//! MIT: see LICENSE-CODE-OSS.txt.
//!
//! Numeric/default ordering is a deterministic locale-independent
//! approximation (not the JavaScript Intl.Collator). Unicode mode compares
//! UTF-16 code units exactly like JavaScript lexical order.
use std::{borrow::Cow, cmp::Ordering, ffi::OsStr, time::SystemTime};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Default,
    FilesFirst,
    FoldersNestsFiles,
    Mixed,
    Type,
    Modified,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NameOrder {
    #[default]
    Default,
    Upper,
    Lower,
    Unicode,
}
#[derive(Debug, Clone, Copy)]
pub struct ExplorerEntry<'a> {
    pub name: &'a OsStr,
    pub is_dir: bool,
    /// Optional nesting state from the caller's already-computed tree.
    pub has_nests: bool,
    pub modified: Option<SystemTime>,
}
impl<'a> ExplorerEntry<'a> {
    pub fn new(name: &'a OsStr, is_dir: bool) -> Self {
        Self {
            name,
            is_dir,
            has_nests: false,
            modified: None,
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExplorerSort {
    pub order: SortOrder,
    pub names: NameOrder,
    pub reverse: bool,
}
impl ExplorerSort {
    /// Compare siblings only, no metadata or filesystem reads. Preserve
    /// workspace root order in the caller instead of sorting root entries.
    pub fn compare<'a>(self, mut a: ExplorerEntry<'a>, mut b: ExplorerEntry<'a>) -> Ordering {
        if self.reverse {
            std::mem::swap(&mut a, &mut b);
        }
        let group = match self.order {
            SortOrder::Mixed => Ordering::Equal,
            SortOrder::FilesFirst => a.is_dir.cmp(&b.is_dir),
            _ => b.is_dir.cmp(&a.is_dir),
        };
        if group != Ordering::Equal {
            return group;
        }
        if self.order == SortOrder::FoldersNestsFiles {
            let nests = b.has_nests.cmp(&a.has_nests);
            if nests != Ordering::Equal {
                return nests;
            }
        }
        if self.order == SortOrder::Type && !a.is_dir && !b.is_dir {
            return compare_file_extensions(a.name, b.name, self.names);
        }
        if self.order == SortOrder::Modified {
            // Recent first. Missing timestamps sort last, not by filesystem
            // probing; ties fall back to the name comparator.
            let times = b.modified.cmp(&a.modified);
            if times != Ordering::Equal {
                return times;
            }
        }
        compare_file_names(a.name, b.name, self.names)
    }
}
fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
fn folded(s: &str) -> Cow<'_, str> {
    if s.is_ascii() {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.to_lowercase())
    }
}
fn digit_run(s: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < s.len() && s[end].is_ascii_digit() {
        end += 1;
    }
    end
}
fn numeric_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let a = &a[a.iter().position(|c| *c != b'0').unwrap_or(a.len())..];
    let b = &b[b.iter().position(|c| *c != b'0').unwrap_or(b.len())..];
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}
fn primary_weight(c: char) -> (u8, u32) {
    let c = c.to_ascii_lowercase();
    // Approximate the familiar punctuation-before-letters ordering with
    // an underscore before dot (as exercised by the upstream examples).
    match c {
        '_' => (0, 0),
        '-' => (0, 1),
        '.' => (0, 2),
        c if c.is_ascii_punctuation() => (0, 3 + c as u32),
        c => (1, c as u32),
    }
}
fn natural_primary(a: &str, b: &str) -> Ordering {
    let (a, b) = (folded(a), folded(b));
    let (a, b) = (a.as_ref(), b.as_ref());
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        let (x, y) = (a.as_bytes()[i], b.as_bytes()[j]);
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (m, n) = (digit_run(a.as_bytes(), i), digit_run(b.as_bytes(), j));
            let cmp = numeric_cmp(&a.as_bytes()[i..m], &b.as_bytes()[j..n]);
            if cmp != Ordering::Equal {
                return cmp;
            }
            i = m;
            j = n;
            continue;
        }
        let (x, y) = (
            a[i..].chars().next().unwrap(),
            b[j..].chars().next().unwrap(),
        );
        let cmp = primary_weight(x).cmp(&primary_weight(y));
        if cmp != Ordering::Equal {
            return cmp;
        }
        i += x.len_utf8();
        j += y.len_utf8();
    }
    (a.len() - i).cmp(&(b.len() - j))
}
fn leading_case(s: &str, order: NameOrder) -> u8 {
    match (s.chars().next(), order) {
        (Some(c), NameOrder::Upper) if c.is_uppercase() => 1,
        (Some(c), NameOrder::Upper) if c.is_lowercase() => 2,
        (Some(c), NameOrder::Lower) if c.is_lowercase() => 1,
        (Some(c), NameOrder::Lower) if c.is_uppercase() => 2,
        _ => 0,
    }
}
fn natural_name(a: &str, b: &str, order: NameOrder) -> Ordering {
    if order == NameOrder::Unicode {
        return utf16_cmp(a, b);
    }
    leading_case(a, order)
        .cmp(&leading_case(b, order))
        .then_with(|| natural_primary(a, b))
        // Equivalent numeric runs with leading zeroes are shorter-first.
        .then_with(|| a.encode_utf16().count().cmp(&b.encode_utf16().count()))
        // Stable case-sequence tie independent of either comparator operand:
        // this is a strict total order even when digit runs differ in length.
        .then_with(|| {
            a.chars()
                .map(char::is_uppercase)
                .cmp(b.chars().map(char::is_uppercase))
        })
        .then_with(|| utf16_cmp(a, b))
}
/// Sort names naturally; no filesystem inspection or integer parsing
/// (arbitrarily long digit runs compare by trimmed length and bytes).
pub fn compare_file_names(a: &OsStr, b: &OsStr, order: NameOrder) -> Ordering {
    match (a.to_str(), b.to_str()) {
        (Some(a), Some(b)) => natural_name(a, b, order),
        // Distinct invalid UTF-8 filenames still have a strict total order.
        (None, None) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
    }
}
fn extension(name: &str) -> &str {
    if name.starts_with('.') {
        return "";
    }
    name.rsplit_once('.').map_or("", |(_, ext)| ext)
}
/// Sort regular files by extension, then full name. Dotfiles (including
/// multiple-dot dotfiles) are treated as names rather than extension groups.
pub fn compare_file_extensions(a: &OsStr, b: &OsStr, order: NameOrder) -> Ordering {
    let (Some(left), Some(right)) = (a.to_str(), b.to_str()) else {
        return compare_file_names(a, b, order);
    };
    let (x, y) = (extension(left), extension(right));
    let cmp = if order == NameOrder::Unicode {
        utf16_cmp(&x.to_lowercase(), &y.to_lowercase())
    } else {
        natural_primary(x, y).then_with(|| x.encode_utf16().count().cmp(&y.encode_utf16().count()))
    };
    cmp.then_with(|| natural_name(left, right, order))
}
