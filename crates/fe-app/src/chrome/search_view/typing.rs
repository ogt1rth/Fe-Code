//! The Search form has its own quiet period. A delayed form owns neither the
//! results tree nor Quick Open's search slot. Only a settled query snapshots
//! buffers and walks files; Refresh, Enter and option clicks bypass the timer.
use super::*;
use std::sync::mpsc::{Receiver, TryRecvError};

#[cfg(test)]
const BASE: Duration = Duration::from_millis(fe_settings::DEFAULT_SEARCH_DELAY_MS as u64);
const POLL: Duration = Duration::from_millis(16);

struct Scheduled {
    since: Instant,
    regex: bool,
    factor: Option<u8>,
    probe: Option<Receiver<u8>>,
}

#[derive(Default)]
pub(super) struct Typing(Option<Scheduled>);

enum Next { Idle, Wait(Duration), Probe, Submit }

impl Typing {
    fn arm(&mut self, since: Instant, regex: bool) {
        self.0=Some(Scheduled {since,regex,factor:None,probe:None});
    }
    fn next(&mut self, now: Instant, base: Duration) -> Next {
        let Some(job)=self.0.as_mut() else {return Next::Idle;};
        if base.is_zero() {self.0=None;return Next::Submit;}
        let elapsed=now.saturating_duration_since(job.since);
        if elapsed<base {return Next::Wait(base-elapsed);}
        if job.regex && job.factor.is_none() {
            let Some(probe)=&job.probe else {return Next::Probe;};
            match probe.try_recv(){
                Ok(factor)=>job.factor=Some(factor),
                Err(TryRecvError::Disconnected)=>job.factor=Some(1),
                Err(TryRecvError::Empty)=>return Next::Wait(POLL),
            }
        }
        let duration=(base * u32::from(job.factor.unwrap_or(1)))
            .min(Duration::from_millis(u64::from(fe_settings::MAX_SEARCH_DELAY_MS)));
        if elapsed<duration {return Next::Wait(duration-elapsed);}
        self.0=None;
        Next::Submit
    }
}

impl SearchView {
    pub(in crate) fn cancel_typing(&mut self)->bool {self.typing.0.take().is_some()}
    #[cfg(test)]
    pub(in crate) fn typing_since(&self)->Option<Instant>{self.typing.0.as_ref().map(|j|j.since)}
}

impl App {
    pub(super) fn schedule_typed_search(&mut self,c:&egui::Context,regex:bool){
        // Invalidate any actual search immediately instead of publishing its old
        // result while the new text waits. stop_job also drops any old probe.
        self.stop_job();
        self.search_view.resume=false;
        self.search_view.clear_results();
        if self.search_view.query.is_empty(){return;}
        if !self.prefs.values.search_on_type {
            self.search_view.message="Press Enter to search.".into();
            return;
        }
        let base=Duration::from_millis(u64::from(self.prefs.values.search_delay_ms));
        if base.is_zero(){self.run_search(false);return;}
        self.search_view.typing.arm(Instant::now(),regex);
        c.request_repaint_after(base);
    }

    pub(in crate) fn poll_typed_search(&mut self,c:&egui::Context,now:Instant) {
        if self.palette.is_some() || self.mode!=Mode::Search || !self.side {return;}
        if self.search_view.typing.0.is_none(){return;}
        if !self.prefs.values.search_on_type {
            self.stop_job();
            self.search_view.resume=false;
            self.search_view.message="Press Enter to search.".into();
            return;
        }
        let base=Duration::from_millis(u64::from(self.prefs.values.search_delay_ms));
        match self.search_view.typing.next(now,base) {
            Next::Idle=>(),
            Next::Wait(d)=>c.request_repaint_after(d),
            Next::Submit=>self.run_search(false),
            Next::Probe=>{
                if let Some(worker)=&self.worker {
                    let probe=worker.classify_typed_regex(self.search_view.query.clone());
                    if let Some(job)=self.search_view.typing.0.as_mut(){job.probe=Some(probe);}
                    c.request_repaint_after(POLL);
                } else {
                    // Let the existing no-open-folder path explain the problem.
                    self.run_search(false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn last_tick_owns_delay_and_wide_regex_uses_existing_worker_result_without_busy_poll() {
        let t=Instant::now();
        let mut typed=Typing::default();
        typed.arm(t,false);typed.arm(t+Duration::from_millis(200),false);
        assert!(matches!(typed.next(t+Duration::from_millis(499),BASE),Next::Wait(d) if d==Duration::from_millis(1)));
        assert!(matches!(typed.next(t+Duration::from_millis(500),BASE),Next::Submit));
        assert!(matches!(typed.next(t+Duration::from_secs(1),BASE),Next::Idle));
        typed.arm(t,true);
        assert!(matches!(typed.next(t+BASE,BASE),Next::Probe));
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        typed.0.as_mut().unwrap().probe=Some(rx);
        assert!(matches!(typed.next(t+BASE,BASE),Next::Wait(d) if d==POLL));
        tx.send(5).unwrap();
        assert!(matches!(typed.next(t+Duration::from_millis(1499),BASE),Next::Wait(d) if d==Duration::from_millis(1)));
        assert!(matches!(typed.next(t+Duration::from_millis(1500),BASE),Next::Submit));
    }
}

#[cfg(test)]
mod settings_tests;
