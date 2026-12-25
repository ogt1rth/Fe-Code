use super::*;
use crate::transcript::MAX_LINE;
use nix::{fcntl::{fcntl,FcntlArg,OFlag},sys::signal::{killpg,Signal},unistd::Pid};
use std::{io::{ErrorKind,Write},os::{fd::AsRawFd,unix::process::CommandExt},process::{Child,Command,Stdio},thread,time::{Duration,Instant}};
const POLL:Duration=Duration::from_millis(16);
const LIMIT:Duration=Duration::from_secs(15*60);
const MAX_STREAM:usize=8*1024*1024;

/// One reviewed exact native executable, no PATH interpolation, shell,
/// flexible args, resume, attachments, project trust grants or bypass flags.
fn command(r:&ReviewedAsk)->Command{
    let mut c=Command::new(&r.program);
    c.args(["--no-daemon","--ask-for-approval","never","exec","--json","--ephemeral","--ignore-user-config","--ignore-rules","--sandbox",r.mode.sandbox(),"--color","never","-c","web_search=\"disabled\"","--skip-git-repo-check"])
        .args(r.mode.policy_args()).arg("--cd")
        .arg(&r.root).arg("-").current_dir(&r.root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    if r.mode==TaskMode::Agent{
        let expected=r.write_identity();
        // Command::current_dir is applied before the pre-exec hook. Confirm
        // the actual child cwd at the final trusted boundary before exec;
        // only async-signal-safe stat and stack data are used in the hook.
        unsafe{c.pre_exec(move||{
            let mut st:std::mem::MaybeUninit<nix::libc::stat>=std::mem::MaybeUninit::uninit();
            if nix::libc::stat(c".".as_ptr(),st.as_mut_ptr())!=0{return Err(io::Error::last_os_error());}
            let st=st.assume_init();
            // Native stat fields vary by OS (u64 on Linux, smaller/signed
            // fields on Darwin); normalize to the Workspace metadata tuple.
            #[allow(clippy::unnecessary_cast)]
            let actual=(st.st_dev as u64,st.st_ino as u64);
            if actual!=expected{
                return Err(io::Error::from_raw_os_error(nix::libc::ESTALE));
            }
            Ok(())
        });}
    }
    c
}
fn nonblocking(fd:std::os::fd::RawFd)->io::Result<()>{
    let old=fcntl(fd,FcntlArg::F_GETFL)?;
    fcntl(fd,FcntlArg::F_SETFL(OFlag::from_bits_truncate(old)|OFlag::O_NONBLOCK))?;Ok(())
}
struct OwnedChild(Child);
impl OwnedChild{
    fn stop(&mut self){
        // The group was created in spawn; kill before reaping the leader.
        // This cannot accidentally target Fe Code's own group.
        let _=killpg(Pid::from_raw(self.0.id() as i32),Signal::SIGKILL);let _=self.0.kill();let _=self.0.wait();
    }
}
enum Outcome{Done(bool),Cancelled,Failed(&'static str),LostOwnership}
/// Observe child exit without reaping it. Holding the unreaped direct child
/// prevents PID reuse while terminating its own process group, including on
/// normal provider exit. Fe Code does not promise to control processes that
/// deliberately leave the group; the provider's sandbox is a separate layer.
#[cfg(any(target_os="macos",target_os="linux"))]
fn observe_exit(child:&Child)->io::Result<Option<bool>>{
    use nix::libc;
    // waitid WNOWAIT is available on both supported Unix targets, including
    // macOS (where nix's safe waitid wrapper is not exposed in 0.28).
    let mut status:libc::siginfo_t=unsafe{std::mem::zeroed()};
    let rc=unsafe{libc::waitid(libc::P_PID,child.id() as libc::id_t,&mut status,
        libc::WEXITED|libc::WNOHANG|libc::WNOWAIT)};
    if rc!=0{return Err(io::Error::last_os_error());}
    if unsafe{status.si_pid()}==0{return Ok(None);}
    if unsafe{status.si_pid()}!=child.id() as libc::pid_t{
        return Err(io::Error::from_raw_os_error(libc::ECHILD));
    }
    Ok(Some(status.si_code==libc::CLD_EXITED && unsafe{status.si_status()}==0))
}
#[cfg(not(any(target_os="macos",target_os="linux")))]
fn observe_exit(_child:&Child)->io::Result<Option<bool>>{
    Err(io::Error::new(ErrorKind::Unsupported,"Unsupported native provider supervision target."))
}
pub(super) fn worker(r:ReviewedAsk,shared:Arc<Mutex<Snapshot>>,stop:Arc<AtomicBool>){
    let update=|f:&mut dyn FnMut(&mut Snapshot)|{f(&mut shared.lock().unwrap_or_else(|p|p.into_inner()));};
    if stop.load(Ordering::Acquire){update(&mut |s|s.status(Status::Cancelled));return;}
    if r.verify().is_err(){update(&mut |s|{s.push("",Kind::Error,"Reviewed executable or workspace changed; select and review again.");s.status(Status::Failed);});return;}
    if stop.load(Ordering::Acquire){update(&mut |s|s.status(Status::Cancelled));return;}
    let Ok(child)=command(&r).spawn()else{update(&mut |s|{s.push("",Kind::Error,"Unable to start the reviewed executable.");s.status(Status::Failed);});return;};
    let mut child=OwnedChild(child);
    let outcome=process(&r,&mut child.0,&shared,&stop);
    match outcome{
        Outcome::Done(success)=>{
            child.stop(); // group before reap, even after normal leader exit
            update(&mut |s|{
                let complete=success&&s.completed_turn&&!s.provider_error;
                if !complete{ s.push("",Kind::Error,"The provider ended without a successful turn. Check the native CLI setup before retrying.");}
                s.status(if complete{Status::Completed}else{Status::Failed});
            });
        },
        Outcome::Cancelled=>{child.stop();update(&mut |s|s.status(Status::Cancelled));},
        Outcome::Failed(msg)=>{child.stop();update(&mut |s|{s.push("",Kind::Error,msg);s.status(Status::Failed);});}
        Outcome::LostOwnership=>update(&mut |s|{
            // Another reaper would violate the exclusive Child contract.
            // Without an unreaped leader, don't signal a potentially reused
            // process group ID.
            s.push("",Kind::Error,"Provider ownership could not be verified; task stopped monitoring. Check provider processes before retrying.");s.status(Status::Failed);
        }),
    }
}
fn process(r:&ReviewedAsk,child:&mut Child,shared:&Mutex<Snapshot>,stop:&AtomicBool)->Outcome{
    let Some(mut out)=child.stdout.take()else{return Outcome::Failed("Missing provider stdout.");};
    let Some(input)=child.stdin.take()else{return Outcome::Failed("Missing provider stdin.");};
    if nonblocking(out.as_raw_fd()).is_err()||nonblocking(input.as_raw_fd()).is_err(){return Outcome::Failed("Unable to configure bounded provider pipes.");}
    let deadline=Instant::now()+LIMIT;let prompt=r.prompt.as_bytes();let mut input=Some(input);let mut written=0usize;
    let mut line=Vec::new();let mut buf=[0u8;8192];let mut total=0usize;let mut ended=false;let mut skipping=false;
    let mut exited=None;
    let mut failures=0;let mut check_root_at=Instant::now();
    shared.lock().unwrap_or_else(|p|p.into_inner()).status(Status::Running);
    loop{
        if stop.load(Ordering::Acquire){return Outcome::Cancelled;}
        // Poll the exact reviewed workspace identity independently of UI
        // frames. Never recanonicalize a replacement as a new writable root.
        if r.mode==TaskMode::Agent&&Instant::now()>=check_root_at{
            if r.verify_write_root(r.write_identity()).is_err(){
                return Outcome::Failed("Approved workspace directory changed; stopping Agent. Review actual disk changes.");
            }
            check_root_at=Instant::now()+Duration::from_millis(100);
        }
        if Instant::now()>=deadline{return Outcome::Failed("Coding agent exceeded the fifteen-minute task limit.");}
        if let Some(tx)=input.as_mut(){
            match tx.write(&prompt[written..]){
                Ok(n)=>written+=n,Err(e) if matches!(e.kind(),ErrorKind::Interrupted|ErrorKind::WouldBlock)=>{},
                Err(_)=>{return Outcome::Failed("Provider did not accept the reviewed prompt.");}
            }
            if written==prompt.len(){input.take();} // EOF delivers exactly one prompt.
        }
        // Bounded work between cancellation checks, even under continuous IO.
        for _ in 0..16 {
            if ended{break;}
            match out.read(&mut buf){
                Ok(0)=>{ended=true;break;}
                Ok(n)=>{
                    failures=0;total+=n;
                    if total>MAX_STREAM{return Outcome::Failed("Provider exceeded the JSONL stream limit.");}
                    for &b in &buf[..n] {
                        if b==b'\n'{
                            if !skipping&&!line.is_empty()&&!shared.lock().unwrap_or_else(|p|p.into_inner()).event(&line){
                                return Outcome::Failed("Provider task scope contract violated.");
                            }
                            skipping=false;line.clear();
                        }else if !skipping {
                            if line.len()==MAX_LINE{line.clear();skipping=true;shared.lock().unwrap_or_else(|p|p.into_inner()).hidden();}
                            else{line.push(b);}
                        }
                    }
                }
                Err(e) if e.kind()==ErrorKind::WouldBlock=>break,
                Err(e) if e.kind()==ErrorKind::Interrupted=>{},
                Err(_)=>{failures+=1;if failures>=2{return Outcome::Failed("Provider stream could not be read.");}break;}
            }
        }
        if ended&&!line.is_empty()&&!skipping{
            if !shared.lock().unwrap_or_else(|p|p.into_inner()).event(&line){return Outcome::Failed("Provider task scope contract violated.");}line.clear();
        }
        if exited.is_none(){
            match observe_exit(child){
                Ok(Some(success))=>exited=Some((Instant::now(),success&&written==prompt.len())),
                Ok(None)=>{},Err(error) if error.kind()==ErrorKind::Interrupted=>{},
                Err(error) if error.raw_os_error()==Some(nix::libc::ECHILD)=>return Outcome::LostOwnership,
                Err(_)=>return Outcome::Failed("Could not observe the owned provider."),
            }
        }
        // A descendant may hold the pipe open after the leader exits.
        // Bound the drain, then the owner kills the group before reaping.
        if let Some((at,success))=exited{if ended || at.elapsed()>=Duration::from_millis(200){return Outcome::Done(success&&ended);}}
        thread::sleep(POLL);
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn exact_args_never_put_prompt_on_command_line_or_grant_access(){
        let r=ReviewedAsk{mode:TaskMode::Ask,program:"/test/codex".into(),program_id:FileIdentity{len:0,modified:None,device:0,inode:0,mode:0,ctime:(0,0)},root:"/reviewed/project space".into(),root_id:RootIdentity{device:0,inode:0},prompt:"--dangerously-bypass-approvals-and-sandbox".into()};
        let c=command(&r);let args=c.get_args().map(|a|a.to_str().unwrap()).collect::<Vec<_>>();
        assert!(args.windows(2).any(|a|a==["--sandbox","read-only"]));
        assert!(args.windows(2).any(|a|a==["--ask-for-approval","never"]));
        assert!(args.windows(2).any(|a|a==["--cd","/reviewed/project space"]));assert_eq!(args.last(),Some(&"-"));
        assert!(!args.iter().any(|a|a.contains("dangerously")||*a=="--trust"));
    }
}
