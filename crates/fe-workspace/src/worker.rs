//! Single-worker latest-query mailbox. Requests/results are bounded to one each
//! even if the user types faster than disk enumeration can finish.
use super::*;
use std::sync::{mpsc, Condvar, Mutex};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    Files,
    Text,
    TextWith(TextSearchOptions),
}
#[derive(Debug)]
pub enum SearchOutput {
    Files(SearchResults<PathBuf>),
    Text(SearchResults<TextMatch>),
}
#[derive(Debug)]
pub struct SearchReply {
    pub id: u64,
    /// One element, in matching order, per SearchOutput::Files path. Text and errors have none.
    pub file_ranges: Vec<FileMatchRanges>,
    pub result: io::Result<SearchOutput>,
}
/// Exactly one latest-only reply slot for all query kinds. Legacy callers
/// using only one root can keep using take_result().
#[derive(Debug)]
pub enum SearchCompletion {
    Local(SearchReply),
    Scoped {
        id: u64,
        roots: Arc<SearchRoots>,
        result: io::Result<ScopedSearchReply>,
    },
}
impl SearchCompletion {
    pub fn id(&self) -> u64 {
        match self {
            Self::Local(reply) => reply.id,
            Self::Scoped { id, .. } => *id,
        }
    }
}
enum Operation { Search(SearchKind), Folder(SearchFolder,TextSearchOptions), Delay(mpsc::SyncSender<u8>) }

struct Request {
    id: u64,
    operation: Operation,
    query: String,
    limit: usize,
    cancel: Arc<AtomicBool>,
    paths: SearchPathFilters,
    roots: Option<Arc<SearchRoots>>,
    open: OpenText,
}
#[derive(Default)]
struct Mailbox {
    id: u64,
    closed: bool,
    slot: Option<Request>,
    cancel: Option<Arc<AtomicBool>>,
    reply: Option<SearchCompletion>,
}
#[derive(Default)]
struct Shared {
    m: Mutex<Mailbox>,
    cv: Condvar,
}
/// Own one per open workspace. Methods never wait for a search to finish.
pub struct WorkspaceSearch {
    s: Arc<Shared>,
}
impl WorkspaceSearch {
    pub fn new(ws: Workspace) -> io::Result<Self> {
        let s = Arc::<Shared>::default();
        let loop_state = Arc::clone(&s);
        thread::Builder::new()
            .name("fe-workspace-search".into())
            .spawn(move || loop {
                let next = {
                    let m = loop_state.m.lock().unwrap_or_else(|e| e.into_inner());
                    let mut m = loop_state
                        .cv
                        .wait_while(m, |m| !m.closed && m.slot.is_none())
                        .unwrap_or_else(|e| e.into_inner());
                    if m.closed {
                        return;
                    }
                    m.slot.take().expect("wait predicate confirms request")
                };
                let (kind,folder) = match next.operation {
                    Operation::Search(kind) => (kind,None),
                    Operation::Folder(folder,options) => (SearchKind::TextWith(options),Some(folder)),
                    Operation::Delay(reply) => {
                        if !next.cancel.load(Ordering::Relaxed) {
                            let factor = typing_delay::multiplier(&next.query);
                            let mut m = loop_state.m.lock().unwrap_or_else(|e| e.into_inner());
                            if !m.closed && m.id == next.id && !next.cancel.load(Ordering::Relaxed) {
                                let _ = reply.try_send(factor);
                                m.cancel = None;
                            }
                        }
                        continue;
                    }
                };
                let completion = if let (SearchKind::TextWith(options), Some(roots)) =
                    (kind, next.roots)
                {
                    let result = roots.search_within(&next.query, options, &next.paths, &next.open, next.limit, &next.cancel,folder.as_ref());
                    SearchCompletion::Scoped { id: next.id, roots, result }
                } else {
                    let mut file_ranges=Vec::new();
                    let result = match kind {
                        SearchKind::Files => ws
                            .quick_with_ranges(&next.query, next.limit, &next.cancel)
                            .map(|(paths,ranges)| {file_ranges=ranges; SearchOutput::Files(paths)}),
                        SearchKind::Text => ws
                            .search_text(&next.query, next.limit, &next.cancel)
                            .map(SearchOutput::Text),
                        SearchKind::TextWith(options) => ws
                            .search_within(&next.query, options, &next.paths, &next.open, next.limit, &next.cancel,folder.as_ref())
                            .map(SearchOutput::Text),
                    };
                    SearchCompletion::Local(SearchReply { id: next.id, result, file_ranges })
                };
                let mut m = loop_state.m.lock().unwrap_or_else(|e| e.into_inner());
                if !m.closed && m.id == next.id && !next.cancel.load(Ordering::Relaxed) {
                    m.reply = Some(completion);
                    m.cancel = None;
                }
            })?;
        Ok(Self { s })
    }
    pub fn submit(&self, kind: SearchKind, query: String, limit: usize) -> u64 {
        self.submit_inner(Operation::Search(kind), query, SearchPathFilters::default(), None, OpenText::default(), limit)
    }
    pub fn submit_text(
        &self, query: String, options: TextSearchOptions, paths: SearchPathFilters, limit: usize,
    ) -> u64 {
        self.submit_inner(Operation::Search(SearchKind::TextWith(options)), query, paths, None, OpenText::default(), limit)
    }
    pub fn submit_scoped_text(
        &self, roots: Arc<SearchRoots>, query: String, options: TextSearchOptions,
        paths: SearchPathFilters, limit: usize,
    ) -> u64 {
        self.submit_inner(Operation::Search(SearchKind::TextWith(options)), query, paths, Some(roots), OpenText::default(), limit)
    }
    pub fn submit_open_text(&self,roots:Option<Arc<SearchRoots>>,query:String,options:TextSearchOptions,
                            paths:SearchPathFilters,open:OpenText,limit:usize)->u64 {
        self.submit_inner(Operation::Search(SearchKind::TextWith(options)),query,paths,roots,open,limit)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn submit_folder_text(&self,roots:Option<Arc<SearchRoots>>,query:String,options:TextSearchOptions,
                              paths:SearchPathFilters,open:OpenText,limit:usize,folder:SearchFolder)->u64{
        self.submit_inner(Operation::Folder(folder,options),query,paths,roots,open,limit)
    }
    /// No directory enumeration or editor snapshotting. The same one-slot
    /// worker as real searches classifies the fixed sample only after typing
    /// has settled. Dropping/canceling this receiver cannot publish results.
    pub fn classify_typed_regex(&self, query: String) -> mpsc::Receiver<u8> {
        let (send, receive) = mpsc::sync_channel(1);
        if query.len() > MAX_PATTERN_BYTES {
            self.cancel();
            let _ = send.try_send(1);
        } else {
            self.submit_inner(Operation::Delay(send), query, SearchPathFilters::default(),
                None, OpenText::default(), 0);
        }
        receive
    }
    fn submit_inner(
        &self, operation: Operation, query: String, paths: SearchPathFilters,
        roots: Option<Arc<SearchRoots>>, open: OpenText, limit: usize,
    ) -> u64 {
        let mut m = self.s.m.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = m.cancel.take() {
            old.store(true, Ordering::Relaxed);
        }
        m.id = m.id.wrapping_add(1);
        let id = m.id;
        m.reply = None;
        m.slot = None;
        let validation = if query.len() > MAX_PATTERN_BYTES {
            Err(invalid("Search query too long."))
        } else {
            paths.check_size()
        };
        if let Err(err) = validation {
            m.reply = Some(match roots {
                Some(roots) => SearchCompletion::Scoped { id, roots, result: Err(err) },
                None => SearchCompletion::Local(SearchReply { id, result: Err(err), file_ranges:Vec::new() }),
            });
            return id;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        m.slot = Some(Request {
            id,
            operation,
            query,
            paths,
            roots,
            open,
            limit,
            cancel: Arc::clone(&cancel),
        });
        m.cancel = Some(cancel);
        self.s.cv.notify_one();
        id
    }
    /// Invalidate pending and running requests and discard undelivered results.
    pub fn cancel(&self) {
        let mut m = self.s.m.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = m.cancel.take() {
            token.store(true, Ordering::Relaxed);
        }
        m.slot = None;
        m.reply = None;
    }
    pub fn take_completion(&self) -> Option<SearchCompletion> {
        self.s.m.lock().unwrap_or_else(|e| e.into_inner()).reply.take()
    }
    pub fn take_result(&self) -> Option<SearchReply> {
        let mut m = self.s.m.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(m.reply, Some(SearchCompletion::Local(_))) {
            if let Some(SearchCompletion::Local(reply)) = m.reply.take() {
                return Some(reply);
            }
        }
        None
    }
}
impl Drop for WorkspaceSearch {
    fn drop(&mut self) {
        let mut m = self.s.m.lock().unwrap_or_else(|e| e.into_inner());
        m.closed = true;
        if let Some(t) = m.cancel.take() {
            t.store(true, Ordering::Relaxed);
        }
        m.slot = None;
        m.reply = None;
        self.s.cv.notify_one();
    }
}
