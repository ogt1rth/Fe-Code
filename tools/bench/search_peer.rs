//! Frozen production fe-workspace vs actual installed VS Code bundled rg.
//! Synthetic ASCII/LF fixtures only; no UI, Node parser or user profiles.
use fe_workspace::Workspace;
use rustix::process::{kill_process, Pid, Signal};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool,Ordering},mpsc},
    thread,
    time::{Duration,Instant},
};
const LIMIT:usize=2048;
const QUERIES:[&str;3]=["FE_BENCH_RARE_TOKEN","FE_BENCH_DENSE_TOKEN","FE_BENCH_ABSENT_TOKEN"];
const MAX_FILE:&str="1048576";

#[derive(Debug,PartialEq,Eq,PartialOrd,Ord)]
struct Hit{path:String,line:usize,column:usize,width:usize,preview:String}
impl Hit{
    fn from_value(v:&Value)->Self{
        let a=v.as_array().expect("expected hit array");
        assert_eq!(a.len(),5);
        Self{path:a[0].as_str().unwrap().into(),line:a[1].as_u64().unwrap() as usize,
            column:a[2].as_u64().unwrap() as usize,width:a[3].as_u64().unwrap() as usize,preview:a[4].as_str().unwrap().into()}
    }
    fn value(&self)->Value{json!([self.path,self.line,self.column,self.width,self.preview])}
}
fn hash_hits(hits:&[Hit])->String{
    let canonical=hits.iter().map(Hit::value).collect::<Vec<_>>();
    format!("{:x}",Sha256::digest(serde_json::to_vec(&canonical).unwrap()))
}
fn ns(elapsed:Duration)->u64{elapsed.as_nanos().try_into().expect("bounded trial duration")}
fn fe_hits(ws:&Workspace,query:&str)->Vec<Hit>{
    let result=ws.search_text(query,LIMIT,&AtomicBool::new(false)).expect("production FE search");
    assert!(!result.truncated&&!result.cancelled&&result.skipped==0,"incomplete FE search");
    result.items.into_iter().map(|hit|{
        assert!(hit.open.is_none()&&hit.preview.is_ascii());
        assert_eq!(hit.preview_match.start+1,hit.column,"synthetic preview must retain full short line");
        assert_eq!(hit.preview_match.len(),hit.width);
        Hit{path:hit.path.into_os_string().into_string().unwrap(),line:hit.line,column:hit.column,width:hit.width,preview:hit.preview}
    }).collect()
}
struct Peer {rg:PathBuf,root:PathBuf,home:PathBuf,threads:String}
impl Peer{
    fn args(&self,query:&str)->Vec<String>{
        // Pinned ripgrepTextSearchEngine::getRgArgs, case-sensitive exact
        // literal, local ignores only, no symlink follow, UTF-8, CRLF support,
        // no context, no excludes/includes beyond local .gitignore fixtures.
        let mut a=["--hidden","--no-require-git","--case-sensitive","--max-filesize",MAX_FILE,"--no-ignore-parent"].map(str::to_owned).to_vec();
        if self.threads!="auto"{a.extend(["--threads".to_owned(),self.threads.clone()]);}
        a.extend(["--crlf","--fixed-strings","--no-config","--no-ignore-global","--json","--",query,"."].map(str::to_owned));
        a
    }
    fn command(&self,query:&str)->Command{
        let mut cmd=Command::new(&self.rg);
        cmd.current_dir(&self.root).env_clear().env("HOME",&self.home).env("XDG_CONFIG_HOME",&self.home)
            .env("LANG","C").env("LC_ALL","C").args(self.args(query)).stdin(Stdio::null());
        cmd
    }
    fn rg_hits(&self,query:&str)->Vec<Hit>{
        let mut guard=OwnedChild(Some(self.command(query).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("bundled rg spawn")));
        let child=guard.0.as_mut().unwrap();
        let stdout=child.stdout.take().unwrap();
        let mut stderr=child.stderr.take().unwrap();
        // Source rips stdout as JSON events; decode them here in a native
        // harness, not a count-only invocation or an actual Electron parser.
        let err_reader=thread::spawn(move||{
            let mut bytes=Vec::new();
            stderr.by_ref().take(64*1024).read_to_end(&mut bytes).unwrap();
            bytes
        });
        let mut hits=Vec::new();
        let mut summaries=0;
        for line in BufReader::new(stdout).lines(){
            let event:Value=serde_json::from_str(&line.expect("ripgrep JSON line")).expect("valid ripgrep JSON");
            match event["type"].as_str().unwrap(){
                "match"=>{
                    let data=&event["data"];
                    let raw=data["path"]["text"].as_str().expect("synthetic ASCII path");
                    let path=raw.strip_prefix("./").unwrap_or(raw);
                    let preview=data["lines"]["text"].as_str().expect("synthetic UTF-8 line").strip_suffix('\n').expect("synthetic LF line");
                    assert!(preview.is_ascii()&&!Path::new(path).is_absolute()&&!path.split('/').any(|p|p==".."));
                    let line=data["line_number"].as_u64().unwrap() as usize;
                    for sub in data["submatches"].as_array().unwrap(){
                        let start=sub["start"].as_u64().unwrap() as usize;
                        let end=sub["end"].as_u64().unwrap() as usize;
                        assert_eq!(&preview[start..end],query);
                        hits.push(Hit{path:path.into(),line,column:start+1,width:end-start,preview:preview.into()});
                    }
                },
                "summary"=>summaries+=1,
                "begin"|"end"=>{},
                other=>panic!("unexpected rg event {other}"),
            }
        }
        let status=guard.reap();
        let stderr=err_reader.join().unwrap();
        assert!(stderr.is_empty(),"ripgrep stderr: {}",String::from_utf8_lossy(&stderr));
        assert_eq!(status.code(),Some(if hits.is_empty(){1}else{0}));
        assert_eq!(summaries,1);
        hits
    }
    fn cancel(&self,delay:Duration)->Value{
        let begin=Instant::now();
        // Absent query: no match records, only optional final summary;
        // discard stdio while measuring actual child lifecycle.
        let child=self.command(QUERIES[2]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("bundled rg cancellation spawn");
        let spawn_ns=ns(begin.elapsed());
        let mut guard=OwnedChild(Some(child));
        sleep_until(begin,delay);
        let child=guard.0.as_mut().unwrap();
        if let Some(status)=child.try_wait().expect("owned child status"){
            let _=guard.0.take();
            assert_eq!(status.code(),Some(1));
            return json!({"implementation":"vscode-bundled-ripgrep","requested_delay_ns":ns(delay),"spawn_ns":spawn_ns,
                "outcome":"completed_before_signal","completion_observed_ns":ns(begin.elapsed()),"cancel_lag_ns":null});
        }
        let requested=begin.elapsed();
        let result=kill_process(Pid::from_child(child),Signal::TERM);
        let status=guard.reap();
        let completion=begin.elapsed();
        match result{
            Ok(())=>{},
            Err(rustix::io::Errno::SRCH)=>{},
            Err(e)=>panic!("own rg SIGTERM failed: {e}"),
        }
        let cancelled=status.signal()==Some(Signal::TERM.as_raw());
        if !cancelled{assert_eq!(status.code(),Some(1));}
        json!({"implementation":"vscode-bundled-ripgrep","requested_delay_ns":ns(delay),"spawn_ns":spawn_ns,
            "signal_after_ns":ns(requested),"completion_observed_ns":ns(completion),
            "outcome":if cancelled{"cancelled"}else{"completed_during_signal"},
            "cancel_lag_ns":cancelled.then(||ns(completion-requested))})
    }
}
struct OwnedChild(Option<Child>);
impl OwnedChild{
    fn reap(&mut self)->std::process::ExitStatus{
        let status=self.0.as_mut().unwrap().wait().expect("own rg child reaped");
        self.0=None;
        status
    }
}
impl Drop for OwnedChild{
    fn drop(&mut self){
        if let Some(mut child)=self.0.take(){let _=child.kill();let _=child.wait();}
    }
}
fn sleep_until(begin:Instant,delay:Duration){
    if let Some(remaining)=delay.checked_sub(begin.elapsed()){thread::sleep(remaining);}
}
fn cancel_fe(ws:&Workspace,delay:Duration)->Value{
    let begin=Instant::now();
    let token=AtomicBool::new(false);
    thread::scope(|scope|{
        let (tx,rx)=mpsc::sync_channel(1);
        let token=&token;
        scope.spawn(move||{
            let started=begin.elapsed();
            let result=ws.search_text(QUERIES[2],LIMIT,token).expect("production cancellation search");
            let finished=begin.elapsed();
            assert!(result.items.is_empty()&&!result.truncated&&result.skipped==0);
            tx.send((started,finished,result.cancelled)).unwrap();
        });
        sleep_until(begin,delay);
        match rx.try_recv(){
            Ok((started,finished,false))=>json!({"implementation":"fe-production-search","requested_delay_ns":ns(delay),"worker_started_ns":ns(started),
                "outcome":"completed_before_signal","completion_observed_ns":ns(finished),"cancel_lag_ns":null}),
            Ok(_)=>panic!("unexpected spontaneous FE cancellation"),
            Err(mpsc::TryRecvError::Empty)=>{
                let requested=begin.elapsed();
                token.store(true,Ordering::Relaxed);
                let (started,finished,cancelled)=rx.recv().expect("FE worker completion");
                let outcome=if cancelled{"cancelled"}else{"completed_during_signal"};
                json!({"implementation":"fe-production-search","requested_delay_ns":ns(delay),"worker_started_ns":ns(started),
                    "signal_after_ns":ns(requested),"completion_observed_ns":ns(finished),"outcome":outcome,
                    "cancel_lag_ns":if cancelled{Some(ns(finished.saturating_sub(requested)))}else{None}})
            }
            Err(_)=>panic!("FE cancellation result channel closed"),
        }
    })
}
fn measured(ws:&Workspace,peer:&Peer,query:&str,expected:&[Hit],implementation:&str,pair:usize,warmup:bool)->Value{
    let begin=Instant::now();
    let mut hits=if implementation=="fe-production-search"{fe_hits(ws,query)}else{peer.rg_hits(query)};
    let elapsed=ns(begin.elapsed());
    // Correctness sorting, comparison and digest are deliberately outside the
    // time; both engines have already materialized concrete match records.
    hits.sort();
    assert_eq!(hits,expected,"exact normalized match records differ for {implementation} {query}");
    json!({"implementation":implementation,"query":query,"pair":pair,"warmup":warmup,
        "elapsed_ns":elapsed,"matches":hits.len(),"match_sha256":hash_hits(&hits)})
}
fn main(){
    let a=std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(a.len(),7,"root expected rg home threads pairs cancel");
    let peer=Peer{root:PathBuf::from(&a[0]),rg:PathBuf::from(&a[2]),home:PathBuf::from(&a[3]),threads:a[4].clone()};
    assert!(peer.threads=="auto"||peer.threads=="1");
    let pairs=a[5].parse::<usize>().unwrap();
    assert!((1..=9).contains(&pairs));
    let cancellation=a[6]=="yes";
    let expected:Value=serde_json::from_slice(&std::fs::read(&a[1]).unwrap()).unwrap();
    let ws=Workspace::open(&peer.root).expect("actual held FE workspace");
    let mut trials=Vec::new();
    for (q_idx,query) in QUERIES.into_iter().enumerate(){
        let mut hits=expected[query].as_array().unwrap().iter().map(Hit::from_value).collect::<Vec<_>>();
        hits.sort();
        assert!(hits.len()<LIMIT);
        // One warm-up of each engine; alternating pair order thereafter.
        for pair in 0..=pairs{
            let order=if (pair+q_idx)%2==0{["fe-production-search","vscode-bundled-ripgrep"]}else{["vscode-bundled-ripgrep","fe-production-search"]};
            for implementation in order{trials.push(measured(&ws,&peer,query,&hits,implementation,pair,pair==0));}
        }
    }
    let mut cancellations=Vec::new();
    if cancellation{
        // Distinguish jobs that finish before a timed signal. Those trials
        // carry no fabricated cancellation latency.
        for delay_ms in [2,10]{
            let delay=Duration::from_millis(delay_ms);
            for pair in 1..=pairs{
                let order=if pair%2==1{["fe-production-search","vscode-bundled-ripgrep"]}else{["vscode-bundled-ripgrep","fe-production-search"]};
                for implementation in order{
                    let mut result=if implementation=="fe-production-search"{cancel_fe(&ws,delay)}else{peer.cancel(delay)};
                    result["pair"]=json!(pair);
                    cancellations.push(result);
                }
            }
        }
    }
    println!("{}",json!({"threads":peer.threads,"rg_arguments":peer.args(QUERIES[0]),"trials":trials,"cancellations":cancellations}));
}
