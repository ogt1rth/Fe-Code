//! Bounded directory-local per-file work for large exact-literal searches.
//! The traversal remains single, ordered and anchored. Each worker gets a
//! worst-case byte-budget reservation including the oversized-file sentinel;
//! only the deterministic result prefix is merged. No external processes.
use super::{Entry,SearchResults,TextMatch,MAX_SEARCH_FILE};
use std::{
    io,
    sync::{Arc,Mutex,mpsc,atomic::{AtomicBool,Ordering}},
    thread::{self,Scope,ScopedJoinHandle},
    time::Duration,
};

/// The extra byte is essential: read_counted may read one over the normal
/// per-file cap to reject a file that grows during the read.
pub(super) const READ_RESERVATION:usize=MAX_SEARCH_FILE+1;
const PARALLEL_BYTES:usize=4*1024*1024;
const PARALLEL_FILES:usize=256;
const MAX_WORKERS:usize=4;

pub(super) fn desired_workers()->usize{
    // Leave a logical CPU available for editor/renderer work; tiny machines
    // retain the same serial path, and no massive thread pool is launched.
    thread::available_parallelism().map_or(1,usize::from).saturating_sub(1).clamp(1,MAX_WORKERS)
}
pub(super) fn worthwhile(files:usize,bytes:usize)->bool{
    files>=PARALLEL_FILES||bytes>=PARALLEL_BYTES
}

struct Job{ordinal:usize,entry:Entry,limit:usize}
struct Part{ordinal:usize,bytes:usize,result:SearchResults<TextMatch>}

pub(super) struct Pool<'scope>{
    work:mpsc::SyncSender<Job>,
    done:mpsc::Receiver<Part>,
    handles:Vec<ScopedJoinHandle<'scope,()>>,
}
impl<'scope> Pool<'scope>{
    /// One bounded scoped pool for a search request, never one OS thread per
    /// file. The same immutable approved-root/working-copy scanner is used by
    /// serial and parallel work; only independent file work is concurrent.
    pub(super) fn start<'env: 'scope,F>(
        scope:&'scope Scope<'scope,'env>,
        scan:&'env F,
        count:usize,
    )->io::Result<Option<Self>>
    where F:Fn(&Entry,&mut SearchResults<TextMatch>,&mut usize,usize)+Sync+'env {
        let count=count.min(MAX_WORKERS);
        if count<2{return Ok(None);}
        let (work,receive)=mpsc::sync_channel::<Job>(count);
        let receive=Arc::new(Mutex::new(receive));
        let (completed,done)=mpsc::channel();
        let mut handles=Vec::with_capacity(count);
        for _ in 0..count{
            let receive=Arc::clone(&receive);
            let completed=completed.clone();
            match thread::Builder::new().name("fe-search-file".into()).spawn_scoped(scope,move||loop{
                let job={
                    // Hold only around taking a job, not disk reads or search.
                    receive.lock().unwrap_or_else(|e|e.into_inner()).recv()
                };
                let Ok(job)=job else{break;};
                let mut result=SearchResults{items:Vec::new(),truncated:false,cancelled:false,skipped:0};
                let mut bytes=READ_RESERVATION;
                scan(&job.entry,&mut result,&mut bytes,job.limit);
                if completed.send(Part{ordinal:job.ordinal,bytes:READ_RESERVATION-bytes,result}).is_err(){break;}
            }){
                Ok(handle)=>handles.push(handle),
                Err(_)=>break, // graceful serial fallback if the system cannot start workers
            }
        }
        drop(completed);
        if handles.len()<2{
            drop(work);
            drop(done);
            join_workers(handles)?;
            return Ok(None);
        }
        Ok(Some(Self{work,done,handles}))
    }
    pub(super) fn width(&self)->usize{self.handles.len()}

    /// Consume a fixed ordered file batch. Call only with at least one
    /// worst-case reservation per pending file. Every byte read, including
    /// speculative later-prefix files or invalid input, counts against the
    /// exact aggregate budget. Never merge hits/skips from after the cap.
    pub(super) fn flush(
        &self,pending:&mut Vec<Entry>,state:&mut SearchResults<TextMatch>,
        budget:&mut usize,limit:usize,cancel:&AtomicBool,
    )->io::Result<()>{
        if pending.is_empty(){return Ok(());}
        if state.cancelled||cancel.load(Ordering::Relaxed){
            pending.clear();state.cancelled=true;return Ok(());
        }
        let remaining=limit.saturating_sub(state.items.len());
        if remaining==0{
            pending.clear();state.truncated=true;return Ok(());
        }
        let count=pending.len();
        let reserved=count.checked_mul(READ_RESERVATION)
            .filter(|n|*n<=*budget&&count<=self.width())
            .ok_or_else(||io::Error::other("Parallel search byte reservation unavailable"))?;
        for (ordinal,entry) in pending.drain(..).enumerate(){
            self.work.send(Job{ordinal,entry,limit:remaining})
                .map_err(|_|io::Error::other("Parallel search worker unavailable"))?;
        }
        let mut ordered:Vec<Option<Part>>=(0..count).map(|_|None).collect();
        let mut used=0usize;
        for _ in 0..count{
            // A panicked worker cannot silently leave the request parked
            // behind other healthy workers that still hold senders.
            let part=loop{
                match self.done.recv_timeout(Duration::from_millis(25)){
                    Ok(part)=>break part,
                    Err(mpsc::RecvTimeoutError::Timeout) if !self.handles.iter().any(ScopedJoinHandle::is_finished)=>{},
                    Err(_)=>return Err(io::Error::other("Parallel search worker interrupted")),
                }
            };
            let ordinal=part.ordinal;
            let slot=ordered.get_mut(ordinal).ok_or_else(||io::Error::other("Invalid parallel search reply"))?;
            if slot.is_some()||part.bytes>READ_RESERVATION{
                return Err(io::Error::other("Invalid parallel search result budget"));
            }
            used=used.checked_add(part.bytes).filter(|n|*n<=reserved)
                .ok_or_else(||io::Error::other("Parallel search aggregate budget exceeded"))?;
            *slot=Some(part);
        }
        *budget-=used;
        for part in ordered.into_iter().flatten(){
            let available=limit.saturating_sub(state.items.len());
            if available==0||state.cancelled{break;}
            // A traversal entry cap may already set state.truncated before
            // the final directory flush. Those previously admitted files
            // still contribute their exact allowed prefix.
            let incoming=part.result;
            state.skipped+=incoming.skipped;
            let available_hits=incoming.items.len();
            state.items.extend(incoming.items.into_iter().take(available));
            if incoming.cancelled{state.cancelled=true;}
            if incoming.truncated||available_hits>=available{state.truncated=true;break;}
            if state.cancelled{break;}
        }
        if cancel.load(Ordering::Relaxed){state.cancelled=true;}
        Ok(())
    }

    /// Explicitly join all owned workers, propagating an unexpected failure
    /// as a search error rather than letting a scope panic reach the app.
    pub(super) fn finish(self)->io::Result<()>{
        let Self{work,done,handles}=self;
        drop(work);drop(done);
        join_workers(handles)
    }
}
fn join_workers(handles:Vec<ScopedJoinHandle<'_,()>>)->io::Result<()>{
    let mut failed=false;
    for handle in handles{failed |= handle.join().is_err();}
    if failed{Err(io::Error::other("Parallel search worker failed"))}else{Ok(())}
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::SearchLine;
    use std::path::PathBuf;
    fn entry(name:&str)->Entry{Entry{path:PathBuf::from(name),is_dir:false}}
    fn hit(path:&Entry,line:usize)->TextMatch{
        TextMatch{open:None,path:path.path.clone(),line,column:1,width:1,
            source_line:SearchLine::from_chars("x".chars()),preview:"x".into(),preview_match:0..1}
    }
    fn state()->SearchResults<TextMatch>{SearchResults{items:Vec::new(),truncated:false,cancelled:false,skipped:0}}

    #[test]
    fn out_of_order_workers_merge_only_exact_traversal_prefix_and_charge_all_reads(){
        let scan=|entry:&Entry,state:&mut SearchResults<TextMatch>,budget:&mut usize,_:usize|{
            let name=entry.path.to_str().unwrap();
            match name{
                "a"=>{thread::sleep(Duration::from_millis(12));state.items.extend([hit(entry,1),hit(entry,2)]);*budget-=17;},
                "b"=>{state.skipped+=1;*budget-=9;},
                "c"=>{state.items.extend([hit(entry,1),hit(entry,2)]);*budget-=31;},
                "d"=>{state.skipped+=3;*budget-=12;},
                _=>panic!("unexpected synthetic task"),
            }
        };
        thread::scope(|scope|{
            let pool=Pool::start(scope,&scan,4).unwrap().expect("test worker pool");
            assert_eq!(pool.width(),4);
            let cancel=AtomicBool::new(false);
            let mut pending=["a","b","c","d"].map(entry).to_vec();
            let mut result=state();
            let initial=READ_RESERVATION*4;
            let mut budget=initial;
            pool.flush(&mut pending,&mut result,&mut budget,3,&cancel).unwrap();
            assert!(pending.is_empty()&&result.truncated&&!result.cancelled);
            assert_eq!(result.skipped,1,"skips after the cap are not exposed");
            assert_eq!(budget,initial-17-9-31-12,"all speculative bytes are charged");
            assert_eq!(result.items.iter().map(|h|(h.path.to_str().unwrap(),h.line)).collect::<Vec<_>>(),[("a",1),("a",2),("c",1)]);
            pool.finish().unwrap();
        });
    }
    #[test]
    fn reservations_include_the_oversize_sentinel_and_pre_cancel_launches_no_reads(){
        let scan=|_:&Entry,_:&mut SearchResults<TextMatch>,_:&mut usize,_:usize|panic!("no reads expected");
        thread::scope(|scope|{
            let pool=Pool::start(scope,&scan,2).unwrap().unwrap();
            let mut pending=vec![entry("a"),entry("b")];
            let mut result=state();
            let mut budget=READ_RESERVATION*2-1;
            assert!(pool.flush(&mut pending,&mut result,&mut budget,100,&AtomicBool::new(false)).is_err());
            assert_eq!(pending.len(),2);
            assert_eq!(budget,READ_RESERVATION*2-1);
            pool.flush(&mut pending,&mut result,&mut budget,100,&AtomicBool::new(true)).unwrap();
            assert!(pending.is_empty()&&result.cancelled&&result.items.is_empty());
            assert_eq!(budget,READ_RESERVATION*2-1);
            pool.finish().unwrap();
        });
    }
    #[test]
    fn directory_end_entry_budget_truncation_still_merges_previously_admitted_files(){
        let scan=|entry:&Entry,state:&mut SearchResults<TextMatch>,budget:&mut usize,_:usize|{
            state.items.push(hit(entry,1));*budget-=1;
        };
        thread::scope(|scope|{
            let pool=Pool::start(scope,&scan,2).unwrap().unwrap();
            let mut pending=vec![entry("a"),entry("b")];
            let mut result=state();result.truncated=true;
            let mut budget=READ_RESERVATION*2;
            pool.flush(&mut pending,&mut result,&mut budget,100,&AtomicBool::new(false)).unwrap();
            assert!(result.truncated);
            assert_eq!(result.items.len(),2);
            assert_eq!(budget,READ_RESERVATION*2-2);
            pool.finish().unwrap();
        });
    }

    #[test]
    fn actual_directory_batches_preserve_sequential_byte_budget_and_entry_boundaries(){
        use super::super::{Workspace,WalkBudget,OpenText,SearchPathFilters,text_search::Matcher,path_filter::Filters,TextSearchOptions};
        let dir=tempfile::tempdir().unwrap();
        let root=dir.path();
        for i in 0..256{std::fs::write(root.join(format!("a-{i:04}")),b"x").unwrap();}
        let mut large=vec![b'x';MAX_SEARCH_FILE-8];
        large[..6].copy_from_slice(b"needle");
        std::fs::write(root.join("b-0"),large).unwrap();
        let mut binary=vec![b'x';MAX_SEARCH_FILE];binary[MAX_SEARCH_FILE-1]=0;
        std::fs::write(root.join("b-1"),binary).unwrap();
        std::fs::write(root.join("b-2"),[b'x';40]).unwrap();
        std::fs::write(root.join("b-3"),b"needle").unwrap();
        std::fs::write(root.join("b-4"),[b'x';26]).unwrap();
        std::fs::write(root.join("b-5"),b"needle").unwrap();
        let workspace=Workspace::open(root).unwrap();
        let options=TextSearchOptions{match_case:true,..Default::default()};
        let literal=Matcher::new("needle",options).unwrap();
        let regex=Matcher::new("needle",TextSearchOptions{regex:true,..options}).unwrap();
        let filters=Filters::compile_within(&SearchPathFilters::default(),None).unwrap();
        let open=OpenText::default();
        let cancel=AtomicBool::new(false);
        // The first 256 tiny files cause the real production threshold.
        // Two large candidates fit worst-case reservations; the next group
        // must flush and use the exact remaining serial byte limit.
        let initial=256+2*MAX_SEARCH_FILE+24;
        let mut fast=WalkBudget{entries:1024,bytes:initial};
        let mut slow=WalkBudget{entries:1024,bytes:initial};
        let a=workspace.search_prepared(&literal,&filters,&[],&open,&mut fast,100,&cancel).unwrap();
        let b=workspace.search_prepared(&regex,&filters,&[],&open,&mut slow,100,&cancel).unwrap();
        assert_eq!(a.items,b.items);
        assert_eq!((a.truncated,a.cancelled,a.skipped),(b.truncated,b.cancelled,b.skipped));
        assert_eq!(a.items.len(),2);
        assert_eq!(a.skipped,2);
        assert!(a.truncated);
        assert_eq!((fast.bytes,fast.entries),(slow.bytes,slow.entries));
        // End-of-directory flush must preserve already admitted tasks when
        // the entry counter reaches zero before a full parallel batch.
        let mut fast=WalkBudget{entries:258,bytes:8*MAX_SEARCH_FILE};
        let mut slow=WalkBudget{entries:258,bytes:8*MAX_SEARCH_FILE};
        let a=workspace.search_prepared(&literal,&filters,&[],&open,&mut fast,100,&cancel).unwrap();
        let b=workspace.search_prepared(&regex,&filters,&[],&open,&mut slow,100,&cancel).unwrap();
        assert_eq!(a.items,b.items);
        assert_eq!((a.truncated,a.cancelled,a.skipped),(b.truncated,b.cancelled,b.skipped));
        assert!(a.truncated&&a.items.len()==1&&a.skipped==1);
        assert_eq!((fast.bytes,fast.entries),(slow.bytes,slow.entries));
    }

    #[test]
    fn in_flight_batch_cancellation_joins_workers_and_keeps_only_completed_prefix(){
        use std::sync::Barrier;
        let cancel=AtomicBool::new(false);
        let started=Barrier::new(2);
        let scan=|entry:&Entry,state:&mut SearchResults<TextMatch>,budget:&mut usize,_:usize|{
            started.wait();
            *budget-=3;
            if entry.path.to_str()==Some("first"){
                state.items.push(hit(entry,1));
                cancel.store(true,Ordering::Relaxed);
            }else{
                while !cancel.load(Ordering::Relaxed){thread::yield_now();}
                state.cancelled=true;
            }
        };
        thread::scope(|scope|{
            let pool=Pool::start(scope,&scan,2).unwrap().unwrap();
            let mut pending=vec![entry("first"),entry("second")];
            let mut result=state();
            let mut budget=READ_RESERVATION*2;
            pool.flush(&mut pending,&mut result,&mut budget,100,&cancel).unwrap();
            assert!(pending.is_empty()&&result.cancelled);
            assert_eq!(budget,READ_RESERVATION*2-6);
            assert_eq!(result.items.len(),1);
            assert_eq!(result.items[0].path,PathBuf::from("first"));
            pool.finish().unwrap();
        });
    }
}
