//! Relative path predicates for Find in Files; never turn a pattern into a
//! filesystem path to open. Matching is subordinate to the workspace walker.
use super::invalid;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::{io, path::Path};

pub const MAX_FILTER_BYTES: usize = 2048;
const MAX_FILTER_PATTERNS: usize = 32;

/// Uncompiled text passed into an asynchronous text request. A field may hold
/// a comma-separated list; commas in braces and character classes are literal
/// glob syntax. Includes/excludes are relative to the already-selected root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPathFilters {
    pub include: String,
    pub exclude: String,
}

impl SearchPathFilters {
    pub(super) fn check_size(&self) -> io::Result<()> {
        if self.include.len() > MAX_FILTER_BYTES || self.exclude.len() > MAX_FILTER_BYTES {
            Err(invalid("Search path filter exceeds 2,048 bytes."))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
pub(super) struct Filters {
    folder: Option<super::SearchFolder>,
    includes: Option<GlobSet>,
    excludes: Option<GlobSet>,
    exclude_trees: Option<GlobSet>,
}

impl Filters {
    pub(super) fn compile_within(input:&SearchPathFilters,folder:Option<&super::SearchFolder>)->io::Result<Self> {
        input.check_size()?;
        let (includes, _) = compile_field(&input.include, false)?;
        let (excludes, exclude_trees) = compile_field(&input.exclude, true)?;
        Ok(Self { includes, excludes, exclude_trees, folder:folder.cloned() })
    }

    pub(super) fn project<'a,'b>(&'a self,root:&'a super::Workspace,path:&'b Path)->(&'a super::Workspace,&'b Path){
        self.folder.as_ref().and_then(|f|f.project(path)).unwrap_or((root,path))
    }

    pub(super) fn children(&self,ws:&super::Workspace,dir:&Path)->io::Result<Vec<super::Entry>>{
        let Some(folder)=self.folder.as_ref() else{return ws.list_dir(dir);};
        let Some((held,suffix))=folder.project(dir) else{return ws.list_dir(dir);}; // ancestors for ignore rules only
        let mut entries=held.list_dir(suffix)?;
        for entry in &mut entries{entry.path=folder.relative().join(&entry.path);}
        Ok(entries)
    }

    pub(super) fn verify_folder(&self,ws:&super::Workspace)->io::Result<()>{
        if let Some(folder)=&self.folder {
            if !folder.owns(ws){return Err(invalid("The selected search folder belongs to another workspace."));}
            folder.verify()?;
        }
        Ok(())
    }

    pub(super) fn permits(&self, path: &Path, dir: bool) -> bool {
        if self.folder.as_ref().is_some_and(|folder|!folder.allows(path,dir)) {return false;}
        if self.excludes.as_ref().is_some_and(|s| s.is_match(path)) {
            return false;
        }
        if dir {
            return !self.exclude_trees.as_ref().is_some_and(|s| s.is_match(path));
        }
        self.includes.as_ref().is_none_or(|s| s.is_match(path))
    }
}

fn invalid_glob(err: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("Invalid search path glob: {err}"))
}

fn add(set: &mut GlobSetBuilder, pattern: &str) -> io::Result<()> {
    set.add(
        GlobBuilder::new(pattern)
            .literal_separator(true)
            .backslash_escape(false)
            .build()
            .map_err(invalid_glob)?,
    );
    Ok(())
}

fn compile_field(value: &str, exclude: bool) -> io::Result<(Option<GlobSet>, Option<GlobSet>)> {
    let mut set = GlobSetBuilder::new();
    let mut dirs = GlobSetBuilder::new();
    let mut count = 0;
    let mut tree_count = 0;
    let mut class = false;
    let mut braces = 0usize;
    // The outer commas are list separators, not {js,ts} or [a,b] commas.
    let parts = value.split(|c| match c {
        '[' if !class => { class = true; false }
        ']' => { class = false; false }
        '{' if !class => { braces += 1; false }
        '}' if !class => { braces = braces.saturating_sub(1); false }
        ',' => !class && braces == 0,
        _ => false,
    });
    for part in parts.map(str::trim).filter(|s| !s.is_empty()) {
        count += 1;
        if count > MAX_FILTER_PATTERNS {
            return Err(invalid("Search supports at most 32 patterns per filter."));
        }
        let normalized = part.replace('\\', "/");
        if normalized.starts_with(['/', '~', '!'])
            || normalized.as_bytes().get(1) == Some(&b':')
            || normalized.split('/').any(|p| p == "..")
        {
            return Err(invalid("Use relative search filters. Use Files to exclude for exclusions."));
        }
        let (rooted, tail) = match normalized.strip_prefix("./") {
            Some(t) => (true, t),
            None => (false, normalized.as_str()),
        };
        let tail = tail.trim_end_matches('/');
        if tail.is_empty() || tail == "." {
            return Err(invalid("Enter a path glob, or leave the filter blank."));
        }
        let mut tail = tail.to_owned();
        if !rooted && tail.starts_with('.') {
            tail.insert(0, '*'); // Search view shorthand: ".rs" => "*.rs".
        }
        let pattern = if rooted || tail.starts_with("**/") || tail == "**" {
            tail
        } else {
            format!("**/{tail}")
        };
        add(&mut set, &pattern)?;
        if let Some(tree) = pattern.strip_suffix("/**") {
            if exclude {
                // Excluding src/** must not even list src before filtering.
                add(&mut dirs, tree)?;
                tree_count += 1;
            }
        } else if pattern != "**" {
            // As in the upstream Search view, a matching directory includes its subtree.
            add(&mut set, &format!("{pattern}/**"))?;
        }
    }
    Ok((
        (count > 0).then(|| set.build()).transpose().map_err(invalid_glob)?,
        (tree_count > 0).then(|| dirs.build()).transpose().map_err(invalid_glob)?,
    ))
}
