//! Bounded text search across already-open editor workspace folders. Scope
//! indices refer only to this immutable set; they are not path permissions.
use super::*;
use std::collections::HashSet;

const MAX_SCOPE_ROOTS: usize = 64;
#[derive(Clone, Debug)]
pub struct ScopedTextMatch {
    pub root: usize,
    pub hit: TextMatch,
}

#[derive(Debug)]
pub struct ScopedSearchReply {
    pub hits: SearchResults<ScopedTextMatch>,
    /// Approved indices whose original directory could not be verified/listed.
    pub unavailable_roots: Vec<usize>,
}

#[derive(Debug)]
pub struct SearchRoots {
    roots: Vec<Arc<Workspace>>,
    descendants: Vec<Vec<PathBuf>>,
}
impl SearchRoots {
    /// Assemblage only; no path from a manifest or filter is opened here.
    pub fn new(roots: Vec<Arc<Workspace>>) -> io::Result<Self> {
        if roots.is_empty() || roots.len() > MAX_SCOPE_ROOTS {
            return Err(invalid("Choose between one and 64 approved workspace folders."));
        }
        let mut identities = HashSet::new();
        let mut paths = HashSet::new();
        for root in &roots {
            if !identities.insert(root.root_identity()?) || !paths.insert(root.root()) {
                return Err(invalid("Workspace search roots are not distinct."));
            }
        }
        let descendants = roots.iter().map(|parent| {
            roots.iter().filter_map(|child| {
                let rel = child.root().strip_prefix(parent.root()).ok()?;
                (!rel.as_os_str().is_empty()).then(|| rel.to_owned())
            }).collect()
        }).collect();
        Ok(Self { roots, descendants })
    }

    pub fn roots(&self) -> &[Arc<Workspace>] { &self.roots }

    pub fn search(
        &self, query: &str, options: TextSearchOptions, paths: &SearchPathFilters,
        limit: usize, cancel: &AtomicBool,
    ) -> io::Result<ScopedSearchReply> {
        self.search_open(query,options,paths,&OpenText::default(),limit,cancel)
    }

    pub fn search_open(&self, query:&str, options:TextSearchOptions, paths:&SearchPathFilters,
                       open:&OpenText, limit:usize, cancel:&AtomicBool)->io::Result<ScopedSearchReply>{
        self.search_within(query,options,paths,open,limit,cancel,None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn search_within(&self,query:&str,options:TextSearchOptions,paths:&SearchPathFilters,
        open:&OpenText,limit:usize,cancel:&AtomicBool,folder:Option<&SearchFolder>)->io::Result<ScopedSearchReply>{
        if let Some(f)=folder {
            if !self.roots.iter().any(|r|f.owns(r)){return Err(invalid("The selected search folder is no longer approved."));}
            f.verify()?;
        }
        self.run(query,options,paths,limit,cancel,&mut WalkBudget::default(),open,folder)
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self, query: &str, options: TextSearchOptions, paths: &SearchPathFilters,
        limit: usize, cancel: &AtomicBool, budget: &mut WalkBudget, open:&OpenText, folder:Option<&SearchFolder>,
    ) -> io::Result<ScopedSearchReply> {
        let matcher = text_search::Matcher::new(query, options)?;
        let filters = path_filter::Filters::compile_within(paths,folder)?;
        let limit = limit.min(MAX_HITS);
        let mut hits = SearchResults { items: Vec::new(), truncated: limit == 0, cancelled: false, skipped: 0 };
        let mut unavailable_roots = Vec::new();
        for (index, root) in self.roots.iter().enumerate() {
            if folder.is_some_and(|f|!f.owns(root)){continue;}
            if cancel.load(Ordering::Relaxed) {
                hits.cancelled = true;
                break;
            }
            if hits.truncated || hits.cancelled || budget.entries == 0 || budget.bytes == 0 {
                hits.truncated |= budget.entries == 0 || budget.bytes == 0;
                break;
            }
            if root.disk.verify_display_name(root.root()).is_err() {
                unavailable_roots.push(index);
                continue;
            }
            let result = root.search_prepared(&matcher, &filters, &self.descendants[index], open, budget,
                limit - hits.items.len(), cancel);
            match result {
                Ok(part) if root.disk.verify_display_name(root.root()).is_ok() => {
                    hits.skipped += part.skipped;
                    hits.truncated |= part.truncated;
                    hits.cancelled |= part.cancelled;
                    hits.items.extend(part.items.into_iter().map(|hit| ScopedTextMatch { root: index, hit }));
                }
                _ => unavailable_roots.push(index),
            }
        }
        // Earlier roots may have moved while later roots were scanned. Gate
        // the accumulated result at publication too. Clicks still need a fresh
        // approval generation/identity check in the workbench.
        let published: HashSet<_> = hits.items.iter().map(|h| h.root).collect();
        let lost: HashSet<_> = published.into_iter().filter(|&i| {
            let root = &self.roots[i];
            root.disk.verify_display_name(root.root()).is_err()
        }).collect();
        if !lost.is_empty() {
            hits.items.retain(|h| !lost.contains(&h.root));
            unavailable_roots.extend(lost);
            unavailable_roots.sort_unstable();
        }
        if let Some(f)=folder {f.verify()?;}
        Ok(ScopedSearchReply { hits, unavailable_roots })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn aggregate_budget_is_not_restarted_for_each_root() {
        let tmp = tempdir().unwrap();
        let mut owners = Vec::new();
        for n in 0..3 {
            let d = tmp.path().join(n.to_string());
            fs::create_dir(&d).unwrap();
            fs::write(d.join("file"), "hit").unwrap();
            owners.push(Arc::new(Workspace::open(d).unwrap()));
        }
        let set = SearchRoots::new(owners).unwrap();
        for (entries, bytes) in [(2, 65536), (1000, 6)] {
            let mut budget = WalkBudget { entries, bytes };
            let reply = set.run("hit", Default::default(), &Default::default(), 100,
                &AtomicBool::new(false), &mut budget,&OpenText::default(),None).unwrap();
            assert_eq!(reply.hits.items.iter().map(|h| h.root).collect::<Vec<_>>(), [0, 1]);
            assert!(reply.hits.truncated && reply.unavailable_roots.is_empty());
        }
    }
}
