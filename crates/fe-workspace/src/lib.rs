//! Filesystem side of Fe Code. All public paths are relative to an explicitly
//! opened root. Text search budgets 64 MiB of candidate data (ignore files
//! are metadata) and never runs project code.
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[cfg(unix)]
mod backend;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod backend;

pub const MAX_EDIT_BYTES: usize = 16 * 1024 * 1024;
const MAX_DIR: usize = 8192;
const MAX_SEARCH_FILE: usize = 1024 * 1024;
const MAX_SEARCH_BYTES: usize = 64 * 1024 * 1024;
const MAX_VISITS: usize = 100_000;
const MAX_DEPTH: usize = 48;
const MAX_HITS: usize = 2048;
const MAX_PATTERN_BYTES: usize = 4096;

#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
    disk: Arc<backend::Disk>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub is_dir: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMatch {
    /// Exact unsaved working-copy version, or None for disk results.
    pub open: Option<OpenRevision>,
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    /// Number of Unicode scalars matched on this line, including zero-width regex hits.
    pub width: usize,
    pub source_line: SearchLine,
    pub preview: String,
    /// UTF-8 byte range of the visible match inside the bounded preview.
    pub preview_match: std::ops::Range<usize>,
}
#[derive(Debug)]
pub struct SearchResults<T> {
    pub items: Vec<T>,
    pub truncated: bool,
    pub cancelled: bool,
    /// Files outside the text/size policy or entries that couldn't be read.
    pub skipped: usize,
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s)
}
fn data(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn validate(path: &Path) -> io::Result<()> {
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(invalid("Choose a path inside the workspace."));
    }
    Ok(())
}
fn always_hidden(name: &OsStr) -> bool {
    matches!(name.to_str(), Some(".git" | ".hg" | ".svn" | ".DS_Store"))
}
fn bulky_dir(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some("node_modules" | "target" | ".venv" | "__pycache__" | ".next")
    )
}
struct WalkBudget { entries: usize, bytes: usize }
impl Default for WalkBudget {
    fn default() -> Self { Self { entries: MAX_VISITS, bytes: MAX_SEARCH_BYTES } }
}
impl Workspace {
    pub fn open(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = root.as_ref().canonicalize()?;
        let disk = Arc::new(backend::Disk::open(&root)?);
        Ok(Self { root, disk })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// Physical (device,inode) of the already opened directory descriptor,
    /// cached from fstat at open; never resolves the stored pathname again.
    pub fn root_identity(&self) -> io::Result<(u64, u64)> {
        self.disk.root_identity()
    }
    /// Lists children only, directories first. Excludes common generated trees,
    /// version-control metadata, special files and links. Reports oversized dirs.
    pub fn list_dir(&self, relative: impl AsRef<Path>) -> io::Result<Vec<Entry>> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk.list(path)
    }
    pub fn read_text(&self, relative: impl AsRef<Path>) -> io::Result<String> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk.read(path, MAX_EDIT_BYTES)
    }
    /// Explicit bounded text read from the held root and no-follow parent
    /// path. Reject oversized/changed/binary/invalid UTF-8 files, never
    /// follow an absolute pathname after the root was opened.
    pub fn read_text_bounded(
        &self,
        relative: impl AsRef<Path>,
        limit: usize,
    ) -> io::Result<String> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk
            .document_bounded(path, limit.min(MAX_EDIT_BYTES), None)
            .map(|opened| opened.text)
    }
    /// No blind overwrite. The baseline is exact UTF-8 with original line endings.
    pub fn save_text(
        &self,
        relative: impl AsRef<Path>,
        original: &str,
        edited: &str,
    ) -> io::Result<()> {
        self.save_text_from_chunks(relative, std::iter::once(original), edited)
    }
    /// Same conflict guard, accepting a segmented exact saved baseline (e.g. a
    /// persistent rope snapshot) without requiring a retained contiguous copy.
    pub fn save_text_from_chunks<'a>(
        &self,
        relative: impl AsRef<Path>,
        original: impl IntoIterator<Item = &'a str>,
        edited: &str,
    ) -> io::Result<()> {
        self.save_chunks(relative.as_ref(), None, original, edited)
    }
    /// In addition to the exact segmented baseline, require the physical
    /// identity of the user's already-open working copy. The handle inside
    /// the anchored backend is checked before baseline reads or any
    /// replacement preparation; an identically worded substitute is refused.
    pub fn save_text_matching_identity_from_chunks<'a>(
        &self,
        relative: impl AsRef<Path>,
        identity: (u64, u64),
        original: impl IntoIterator<Item = &'a str>,
        edited: &str,
    ) -> io::Result<()> {
        self.save_chunks(relative.as_ref(), Some(identity), original, edited)
    }
    fn save_chunks<'a>(
        &self,
        path: &Path,
        expected_identity: Option<(u64, u64)>,
        original: impl IntoIterator<Item = &'a str>,
        edited: &str,
    ) -> io::Result<()> {
        validate(path)?;
        if edited.len() > MAX_EDIT_BYTES || edited.as_bytes().contains(&0) {
            return Err(invalid("Only bounded UTF-8 text can be saved."));
        }
        self.disk.save(
            path,
            expected_identity,
            |existing| {
                let mut suffix = existing;
                for chunk in original {
                    let Some(rest) = suffix.strip_prefix(chunk) else {
                        return false;
                    };
                    suffix = rest;
                }
                suffix.is_empty()
            },
            edited,
        )
    }
    /// Creates a UTF-8 text file under an existing workspace directory. Never
    /// replaces an existing target, even if one appears during the save.
    pub fn create_text(&self, relative: impl AsRef<Path>, edited: &str) -> io::Result<()> {
        let path = relative.as_ref();
        validate(path)?;
        if edited.len() > MAX_EDIT_BYTES || edited.as_bytes().contains(&0) {
            return Err(invalid("Only bounded UTF-8 text can be saved."));
        }
        self.disk.create(path, edited)
    }
    /// Filename/path substring match, case-insensitive; empty query lists candidates.
    pub fn find_files(
        &self,
        query: &str,
        limit: usize,
        cancel: &AtomicBool,
    ) -> io::Result<SearchResults<PathBuf>> {
        if query.len() > MAX_PATTERN_BYTES {
            return Err(invalid("Search query too long."));
        }
        let q = query.to_lowercase();
        self.walk(limit, cancel, |entry, state, _, _| {
            if q.is_empty() || entry.path.to_string_lossy().to_lowercase().contains(&q) {
                state.items.push(entry.path.clone());
            }
        })
    }
    /// Literal, case-sensitive, non-overlapping occurrences in document order
    /// within each file. Line and Unicode scalar column are one-based.
    pub fn search_text(
        &self,
        query: &str,
        limit: usize,
        cancel: &AtomicBool,
    ) -> io::Result<SearchResults<TextMatch>> {
        self.search_text_with(
            query,
            TextSearchOptions { match_case: true, ..Default::default() },
            limit,
            cancel,
        )
    }

    /// Search one line at a time with caller-selected literal or Rust regex options.
    pub fn search_text_with(
        &self,
        query: &str,
        options: TextSearchOptions,
        limit: usize,
        cancel: &AtomicBool,
    ) -> io::Result<SearchResults<TextMatch>> {
        self.search_text_filtered(query, options, &SearchPathFilters::default(), limit, cancel)
    }

    pub fn search_text_filtered(
        &self,
        query: &str,
        options: TextSearchOptions,
        paths: &SearchPathFilters,
        limit: usize,
        cancel: &AtomicBool,
    ) -> io::Result<SearchResults<TextMatch>> {
        self.search_open_text(query,options,paths,&OpenText::default(),limit,cancel)
    }

    pub fn search_open_text(&self, query:&str, options:TextSearchOptions, paths:&SearchPathFilters,
                            open:&OpenText, limit:usize, cancel:&AtomicBool) -> io::Result<SearchResults<TextMatch>> {
        self.search_within(query,options,paths,open,limit,cancel,None)
    }

    #[allow(clippy::too_many_arguments)]
    fn search_within(&self, query:&str, options:TextSearchOptions, paths:&SearchPathFilters, open:&OpenText,
                     limit:usize,cancel:&AtomicBool,within:Option<&SearchFolder>)->io::Result<SearchResults<TextMatch>> {
        let matcher = text_search::Matcher::new(query, options)?;
        let filters = path_filter::Filters::compile_within(paths,within)?;
        self.search_prepared(&matcher, &filters, &[], open, &mut WalkBudget::default(), limit, cancel)
    }

    #[allow(clippy::too_many_arguments)]
    fn search_prepared(
        &self, matcher: &text_search::Matcher<'_>, filters: &path_filter::Filters,
        pruned: &[PathBuf], open: &OpenText, budget: &mut WalkBudget, limit: usize, cancel: &AtomicBool,
    ) -> io::Result<SearchResults<TextMatch>> {
        filters.verify_folder(self)?;
        let folder=open.folder(self)?;
        let scan = |entry: &Entry, state: &mut SearchResults<TextMatch>, budget: &mut usize, limit: usize| {
            if *budget == 0 {
                state.truncated = true;
                return;
            }
            let cap = MAX_SEARCH_FILE.min(*budget);
            let (base,rel)=filters.project(self,&entry.path);
            let (text,open)=match folder.read(base,&entry.path,rel,budget,cancel) {
                open_text::Source::Disk=>match base.disk.read_counted(rel,cap,budget) {
                    Ok(s)=>(s,None),
                    Err(_)=>{state.skipped+=1;return;}
                },
                open_text::Source::Editor(text,version)=>(text,Some(version)),
                open_text::Source::Skip=>{state.skipped+=1;return;}
                open_text::Source::Cancel=>{state.cancelled=true;return;}
            };

            // The scanner may skip nonmatching literal lines, but the
            // materialized result and per-line identity remain identical.
            let mut last_line = 0;
            let mut previous = 0;
            let mut col = 1;
            let mut source_line = None;
            let finished = matcher.visit_file(&text, cancel, |line_number, line, bytes| {
                if line_number != last_line {
                    last_line = line_number;
                    previous = 0;
                    col = 1;
                    source_line = None;
                }
                let at = bytes.start;
                if cancel.load(Ordering::Relaxed) {
                    state.cancelled = true;
                    return false;
                }
                col += line[previous..at].chars().count();
                previous = at;
                let mut start = at.saturating_sub(64);
                while !line.is_char_boundary(start) {
                    start += 1;
                }
                let preview: String = line[start..].chars().take(180).collect();
                let preview_match = at - start..(bytes.end - start).min(preview.len());
                state.items.push(TextMatch {
                    open,
                    path: entry.path.clone(),
                    line: line_number,
                    column: col,
                    width: line[bytes].chars().count(),
                    source_line: *source_line.get_or_insert_with(|| SearchLine::from_chars(line.chars())),
                    preview,
                    preview_match,
                });
                if state.items.len() >= limit {
                    state.truncated = true;
                    return false;
                }
                true
            });
            // A false callback is either our existing hit cap or the
            // scanner observing the same cancellation token.
            if !finished && !state.truncated {
                state.cancelled = true;
            }
        };
        let worker_count=if matcher.exact_literal(){parallel_search::desired_workers()}else{1};
        let result=if worker_count<2 {
            self.walk_bounded(limit,cancel,filters,pruned,budget,&scan)?
        }else{
            // Tiny searches keep their existing serial latency. Large literal
            // searches create a bounded, scoped pool once, lazily. Directory
            // boundaries drain batches before traversing another subtree.
            std::thread::scope(|scope|->io::Result<SearchResults<TextMatch>>{
                let initial_bytes=budget.bytes;
                let mut files=0usize;
                let mut attempted=false;
                let mut pool:Option<parallel_search::Pool<'_>>=None;
                let mut pending:Vec<Entry>=Vec::with_capacity(worker_count);
                let mut failure:Option<io::Error>=None;
                let result=self.walk_bounded_events(limit,cancel,filters,pruned,budget,|entry,state,bytes,limit|{
                    if failure.is_some(){state.cancelled=true;return;}
                    let Some(entry)=entry else{
                        if let Some(pool)=pool.as_ref(){
                            if let Err(error)=pool.flush(&mut pending,state,bytes,limit,cancel){
                                failure=Some(error);state.cancelled=true;
                            }
                        }
                        return;
                    };
                    if cancel.load(Ordering::Relaxed){
                        pending.clear();state.cancelled=true;return;
                    }
                    if !attempted&&parallel_search::worthwhile(files,initial_bytes.saturating_sub(*bytes)){
                        attempted=true;
                        match parallel_search::Pool::start(scope,&scan,worker_count){
                            Ok(value)=>pool=value,
                            Err(error)=>{failure=Some(error);state.cancelled=true;return;}
                        }
                    }
                    files+=1;
                    let Some(pool)=pool.as_ref()else{scan(entry,state,bytes,limit);return;};
                    // The next candidate cannot oversubscribe the byte budget,
                    // even if each concurrently read file grows past its cap.
                    if *bytes/parallel_search::READ_RESERVATION<=pending.len(){
                        if let Err(error)=pool.flush(&mut pending,state,bytes,limit,cancel){
                            failure=Some(error);state.cancelled=true;return;
                        }
                        if state.truncated||state.cancelled{return;}
                    }
                    if *bytes<parallel_search::READ_RESERVATION{
                        // Preserve the original exact cap/budget behavior near
                        // the limit (including the oversized-file sentinel).
                        scan(entry,state,bytes,limit);
                        return;
                    }
                    pending.push(entry.clone());
                    if pending.len()==pool.width(){
                        if let Err(error)=pool.flush(&mut pending,state,bytes,limit,cancel){
                            failure=Some(error);state.cancelled=true;
                        }
                    }
                });
                if let Some(pool)=pool{pool.finish()?;}
                if let Some(error)=failure{return Err(error);}
                result
            })?
        };
        folder.verify_owner(self)?;
        filters.verify_folder(self)?;
        Ok(result)
    }
    fn walk<T>(
        &self,
        limit: usize,
        cancel: &AtomicBool,
        visit: impl FnMut(&Entry, &mut SearchResults<T>, &mut usize, usize),
    ) -> io::Result<SearchResults<T>> {
        self.walk_bounded(limit, cancel, &path_filter::Filters::default(), &[], &mut WalkBudget::default(), visit)
    }
    fn walk_bounded<T>(
        &self,
        limit: usize,
        cancel: &AtomicBool,
        filters: &path_filter::Filters,
        pruned: &[PathBuf],
        budget: &mut WalkBudget,
        mut visit: impl FnMut(&Entry, &mut SearchResults<T>, &mut usize, usize),
    ) -> io::Result<SearchResults<T>> {
        self.walk_bounded_events(limit,cancel,filters,pruned,budget,|entry,state,bytes,limit|{
            if let Some(entry)=entry{visit(entry,state,bytes,limit);}
        })
    }
    /// A None event ends this directory. Batch consumers drain their bounded
    /// pending file prefix here, before dequeuing any later directory.
    fn walk_bounded_events<T>(
        &self,
        limit:usize,
        cancel:&AtomicBool,
        filters:&path_filter::Filters,
        pruned:&[PathBuf],
        budget:&mut WalkBudget,
        mut visit:impl FnMut(Option<&Entry>,&mut SearchResults<T>,&mut usize,usize),
    )->io::Result<SearchResults<T>>{
        let limit = limit.min(MAX_HITS);
        let mut state = SearchResults {
            items: Vec::new(),
            truncated: limit == 0,
            cancelled: cancel.load(Ordering::Relaxed),
            skipped: 0,
        };
        let mut stack = vec![(PathBuf::new(), Vec::<Arc<Gitignore>>::new(), 0)];
        while let Some((dir, mut ignores, depth)) = stack.pop() {
            if state.truncated || state.cancelled {
                break;
            }
            if cancel.load(Ordering::Relaxed) {
                state.cancelled = true;
                break;
            }
            if budget.entries == 0 {
                state.truncated = true;
                break;
            }
            let children = match filters.children(self,&dir) {
                Ok(c) => c,
                Err(e) if dir.as_os_str().is_empty() => return Err(e),
                Err(_) => {
                    state.skipped += 1;
                    continue;
                }
            };
            if children
                .iter()
                .any(|e| e.path.file_name() == Some(OsStr::new(".gitignore")))
            {
                // Malformed/oversized ignore rules: skip subtree rather than
                // inadvertently include paths the user meant to exclude.
                let rules = self.ignore_rules(&dir,filters);
                match rules {
                    Ok(g) => ignores.push(Arc::new(g)),
                    Err(_) => {
                        state.skipped += 1;
                        continue;
                    }
                }
            }
            let mut dirs = Vec::new();
            for e in children {
                if cancel.load(Ordering::Relaxed) {
                    state.cancelled = true;
                    break;
                }
                if budget.entries == 0 {
                    state.truncated = true;
                    break;
                }
                budget.entries -= 1;
                if e.is_dir && pruned.contains(&e.path) { continue; }
                let full = self.root.join(&e.path);
                let ignored = ignores
                    .iter()
                    .rev()
                    .map(|g| g.matched(&full, e.is_dir))
                    .find(|m| !m.is_none())
                    .is_some_and(|m| m.is_ignore());
                if ignored || !filters.permits(&e.path, e.is_dir) {
                    continue;
                }
                if e.is_dir {
                    if depth < MAX_DEPTH {
                        dirs.push((e.path, ignores.clone(), depth + 1));
                    } else {
                        state.skipped += 1;
                    }
                } else {
                    visit(Some(&e), &mut state, &mut budget.bytes, limit);
                }
                if state.items.len() >= limit {
                    state.truncated = true;
                }
                if state.truncated || state.cancelled {
                    break;
                }
            }
            // Drain admitted file work even if the entry-budget boundary
            // was reached in this directory; a cancelled consumer discards
            // unread pending tasks itself.
            visit(None,&mut state,&mut budget.bytes,limit);
            if state.items.len()>=limit{state.truncated=true;}
            stack.extend(dirs.into_iter().rev());
        }
        Ok(state)
    }
    fn ignore_rules(&self, dir: &Path, filters:&path_filter::Filters) -> io::Result<Gitignore> {
        let path=dir.join(".gitignore");
        let (base,rel)=filters.project(self,&path);
        let text = base.disk.read(rel, 64 * 1024)?;
        let mut g = GitignoreBuilder::new(self.root.join(dir));
        for line in text.lines() {
            g.add_line(None, line)
                .map_err(|_| data("Invalid .gitignore pattern"))?;
        }
        g.build().map_err(|_| data("Invalid .gitignore"))
    }
}

mod search_folder;
pub use search_folder::SearchFolder;
mod open_text;
pub use open_text::{OpenRevision, OpenText};
mod scope_search;
pub use scope_search::{ScopedSearchReply, ScopedTextMatch, SearchRoots};
mod path_filter;
pub use path_filter::{SearchPathFilters, MAX_FILTER_BYTES};
pub mod replace_preview;
mod quick_search;
pub use quick_search::FileMatchRanges;
mod text_search;
mod parallel_search;
pub use text_search::{SearchLine, TextSearchOptions};
mod typing_delay;
mod worker;
pub use worker::{SearchCompletion, SearchKind, SearchOutput, SearchReply, WorkspaceSearch};

/// Opaque identity/version from the opened file handle, not a path-only cache.
/// A stamp belongs to the exact workspace/path that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    ctime: (i64, i64),
    mtime: (i64, i64),
}
impl FileStamp {
    /// Physical file identity from its opened descriptor. Distinct paths
    /// can alias the same file; callers must still keep root ownership scoped.
    pub fn file_identity(&self) -> (u64, u64) {
        (self.dev, self.ino)
    }
    /// Exact observed byte length, for pre-read work budgets.
    pub fn len_bytes(&self) -> u64 {
        self.len
    }
}
#[derive(Debug, Clone)]
pub struct OpenedText {
    pub text: String,
    pub stamp: FileStamp,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalChange {
    Unchanged(FileStamp),
    Changed(FileStamp),
    Removed,
}
impl Workspace {
    pub fn read_document(&self, relative: impl AsRef<Path>) -> io::Result<OpenedText> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk.document(path)
    }
    /// Descriptor-derived metadata only, no content read. Relative paths
    /// must be valid regular files below the already opened root.
    pub fn file_stamp(&self, relative: impl AsRef<Path>) -> io::Result<FileStamp> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk.stamp(path)
    }
    /// Read the already-probed exact version. Verify full identity, length
    /// and timestamps from the opened handle before reading any bytes and
    /// recheck after reading. No-follow traversal and edit-size bound apply.
    pub fn read_document_matching(
        &self,
        relative: impl AsRef<Path>,
        expected: &FileStamp,
    ) -> io::Result<OpenedText> {
        let path = relative.as_ref();
        validate(path)?;
        self.disk
            .document_bounded(path, MAX_EDIT_BYTES, Some(expected))
    }
    /// Poll at focus gain, or on a filesystem notification, using the last
    /// SAVED text (not the user's dirty buffer). Metadata-only changes and
    /// replacement by byte-identical content refresh the stamp without conflict.
    /// An unreadable/binary/link substitution returns an error, not Unchanged.
    pub fn check_external(
        &self,
        relative: impl AsRef<Path>,
        known: &FileStamp,
        saved_text: &str,
    ) -> io::Result<ExternalChange> {
        let path = relative.as_ref();
        validate(path)?;
        let result = (|| -> io::Result<ExternalChange> {
            let stamp = self.disk.stamp(path)?;
            if &stamp == known {
                return Ok(ExternalChange::Unchanged(stamp));
            }
            let current = self
                .disk
                .document_bounded(path, MAX_EDIT_BYTES, Some(&stamp))?;
            if current.text == saved_text {
                Ok(ExternalChange::Unchanged(current.stamp))
            } else {
                Ok(ExternalChange::Changed(current.stamp))
            }
        })();
        match result {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ExternalChange::Removed),
            other => other,
        }
    }
}
