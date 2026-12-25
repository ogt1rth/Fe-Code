//! Explicitly reviewed native Codex Ask and Agent tasks. The provider gets
//! the chosen directory and prompt, not editor buffers or hidden attachments.
//! This is not a sandbox for the selected executable itself: the trusted
//! provider enforces the selected read-only or workspace-write command sandbox.
use std::{fs, io::{self,Read},path::{Path,PathBuf}, sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}}, time::SystemTime};
mod transcript;
mod workspace_mode;
pub use workspace_mode::TaskMode;
pub use transcript::{Entry,Kind,Snapshot,Status};
#[cfg(unix)]mod native;

pub const MAX_PROMPT_BYTES:usize=8192;
#[derive(Debug,Clone,PartialEq,Eq)]
struct FileIdentity{
    len:u64,modified:Option<SystemTime>,
    #[cfg(unix)]device:u64,#[cfg(unix)]inode:u64,#[cfg(unix)]mode:u32,#[cfg(unix)]ctime:(i64,i64),
}
impl FileIdentity{
    fn of(m:&fs::Metadata)->Self{
        #[cfg(unix)]use std::os::unix::fs::MetadataExt;
        Self{len:m.len(),modified:m.modified().ok(),
            #[cfg(unix)]device:m.dev(),#[cfg(unix)]inode:m.ino(),#[cfg(unix)]mode:m.mode(),#[cfg(unix)]ctime:(m.ctime(),m.ctime_nsec())}
    }
}
#[derive(Debug,Clone,PartialEq,Eq)]struct RootIdentity{
    #[cfg(unix)]device:u64,#[cfg(unix)]inode:u64,
}
impl RootIdentity{
    fn of(m:&fs::Metadata)->Self{
        #[cfg(unix)]use std::os::unix::fs::MetadataExt;
        Self{#[cfg(unix)]device:m.dev(),#[cfg(unix)]inode:m.ino()}
    }
}
fn bad(s:impl Into<String>)->io::Error{io::Error::new(io::ErrorKind::InvalidInput,s.into())}
fn executable(path:&Path)->io::Result<FileIdentity>{
    let mut f=fs::File::open(path)?;let m=f.metadata()?;
    if !m.is_file(){return Err(bad("Select a regular native Codex executable."));}
    #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;if m.permissions().mode()&0o111==0{return Err(bad("Executable permission required."));}}
    let mut h=[0;4];f.read_exact(&mut h)?;
    let native=if cfg!(target_os="macos"){matches!(h,[0xcf,0xfa,0xed,0xfe]|[0xce,0xfa,0xed,0xfe]|[0xfe,0xed,0xfa,0xcf]|[0xfe,0xed,0xfa,0xce]|[0xca,0xfe,0xba,0xbe]|[0xbe,0xba,0xfe,0xca]|[0xca,0xfe,0xba,0xbf]|[0xbf,0xba,0xfe,0xca])}
        else if cfg!(target_os="linux"){h==[0x7f,b'E',b'L',b'F']}
        else{false};
    if !native{return Err(bad("Choose the native Codex binary, not a shell, npm JavaScript launcher or interpreter."));}Ok(FileIdentity::of(&m))
}
fn directory(root:&Path)->io::Result<RootIdentity>{
    let metadata=fs::metadata(root)?;if !metadata.is_dir(){return Err(bad("Select a local workspace directory."));}Ok(RootIdentity::of(&metadata))
}
/// Validate the *already approved* directory identity via each non-symlink
/// pathname component, not a newly canonicalized selection. A replacement
/// directory at an identical path does not inherit write authorization.
#[cfg(unix)]
pub fn verify_workspace(root:&Path,expected:(u64,u64))->io::Result<()>{
    use nix::{fcntl::{open,openat,OFlag},sys::stat::Mode};
    use std::{os::fd::{AsRawFd,FromRawFd},os::unix::fs::MetadataExt,path::Component};
    let flags=OFlag::O_RDONLY|OFlag::O_DIRECTORY|OFlag::O_NOFOLLOW|OFlag::O_CLOEXEC;
    let mut components=root.components();
    if components.next()!=Some(Component::RootDir){return Err(bad("Expected an approved absolute workspace directory."));}
    // The raw descriptors returned by nix are newly owned and CLOEXEC; each
    // conversion takes ownership exactly once.
    let mut dir=unsafe{fs::File::from_raw_fd(open(Path::new("/"),flags,Mode::empty())?)};
    for component in components{
        let Component::Normal(name)=component else{return Err(bad("Invalid approved workspace pathname."));};
        let fd=openat(Some(dir.as_raw_fd()),name,flags,Mode::empty())?;
        dir=unsafe{fs::File::from_raw_fd(fd)};
    }
    let metadata=dir.metadata()?;
    if !metadata.is_dir()||(metadata.dev(),metadata.ino())!=expected{
        return Err(bad("Approved workspace directory identity changed; select it again."));
    }
    Ok(())
}
#[cfg(not(unix))]
pub fn verify_workspace(_root:&Path,_expected:(u64,u64))->io::Result<()>{
    Err(io::Error::new(io::ErrorKind::Unsupported,"Secure workspace identity verification is unavailable on this platform."))
}
/// Consumed only by the explicit Send action. No arbitrary arguments,
/// environment values, attachments or credential reads by Fe Code. Agent
/// mode separately authorizes provider-side workspace writes.
#[derive(Debug)]
pub struct ReviewedAsk{mode:TaskMode,program:PathBuf,program_id:FileIdentity,root:PathBuf,root_id:RootIdentity,prompt:String}
impl ReviewedAsk{
    pub fn review(program:&Path,root:&Path,prompt:String)->io::Result<Self>{
        Self::review_mode(program,root,prompt,TaskMode::Ask,None)
    }
    /// Explicit Agent review requires the held identity of the already open,
    /// ordinary workspace; a pathname by itself cannot grant write access.
    pub fn review_agent(program:&Path,root:&Path,prompt:String,expected:(u64,u64))->io::Result<Self>{
        Self::review_mode(program,root,prompt,TaskMode::Agent,Some(expected))
    }
    fn review_mode(program:&Path,root:&Path,prompt:String,mode:TaskMode,expected:Option<(u64,u64)>)->io::Result<Self>{
        if !program.is_absolute()||!root.is_absolute(){return Err(bad("Choose absolute executable and workspace paths."));}
        if prompt.trim().is_empty()||prompt.len()>MAX_PROMPT_BYTES||prompt.contains('\0'){return Err(bad("Enter a nonempty prompt of at most 8 KiB."));}
        let program=fs::canonicalize(program)?;if program.file_name().and_then(|s|s.to_str())!=Some("codex"){return Err(bad("Choose the native executable named codex."));}
        let program_id=executable(&program)?;
        let root=if mode==TaskMode::Agent{
            verify_workspace(root,expected.ok_or_else(||bad("Agent requires an approved workspace identity."))?)?;
            root.to_owned()
        }else{fs::canonicalize(root)?};
        let root_id=directory(&root)?;
        let reviewed=Self{mode,program,program_id,root,root_id,prompt};
        if let Some(expected)=expected{reviewed.verify_write_root(expected)?;}
        Ok(reviewed)
    }
    pub fn mode(&self)->TaskMode{self.mode}
    pub fn executable(&self)->&Path{&self.program}
    pub fn root(&self)->&Path{&self.root}
    pub fn prompt(&self)->&str{&self.prompt}
    #[cfg(unix)]
    fn write_identity(&self)->(u64,u64){(self.root_id.device,self.root_id.inode)}
    #[cfg(not(unix))]
    fn write_identity(&self)->(u64,u64){(0,0)}
    fn verify_write_root(&self,expected:(u64,u64))->io::Result<()>{
        if self.mode!=TaskMode::Agent||self.write_identity()!=expected{return Err(bad("Reviewed workspace differs from the approved directory."));}
        verify_workspace(&self.root,expected)
    }
    pub fn verify(&self)->io::Result<()> {
        if fs::canonicalize(&self.program)?!=self.program||executable(&self.program)?!=self.program_id{
            return Err(bad("Executable identity changed. Review again."));
        }
        if self.mode==TaskMode::Agent {
            self.verify_write_root(self.write_identity())?;
        }else if fs::canonicalize(&self.root)?!=self.root||directory(&self.root)?!=self.root_id{
            return Err(bad("Workspace identity changed. Review again."));
        }
        Ok(())
    }
}
/// No process is started by constructing or reviewing a draft.
pub struct Run{shared:Arc<Mutex<Snapshot>>,cancel:Arc<AtomicBool>,#[cfg(unix)]worker:Option<std::thread::JoinHandle<()>>}
impl Run{
    #[cfg(unix)]
    pub fn start(review:ReviewedAsk)->io::Result<Self>{
        if review.mode()==TaskMode::Agent { review.verify()?; }
        let shared=Arc::new(Mutex::new(Snapshot::for_task(review.mode(),review.root())));let cancel=Arc::new(AtomicBool::new(false));
        let (state,stop)=(shared.clone(),cancel.clone());
        let worker=std::thread::Builder::new().name("fe-agent-task".into()).spawn(move ||native::worker(review,state,stop))?;
        Ok(Self{shared,cancel,worker:Some(worker)})
    }
    #[cfg(not(unix))]
    pub fn start(_review:ReviewedAsk)->io::Result<Self>{Err(io::Error::new(io::ErrorKind::Unsupported,"Native coding agents are not yet available on this platform."))}
    pub fn cancel(&self){self.cancel.store(true,Ordering::Release);}
    pub fn snapshot(&self)->Snapshot{self.shared.lock().unwrap_or_else(|e|e.into_inner()).clone()}
}
impl Drop for Run{fn drop(&mut self){
    self.cancel();
    // Explicit application shutdown must reap our child, not leave a provider
    // running after the owning process has gone. IO is nonblocking.
    #[cfg(unix)]if let Some(worker)=self.worker.take(){let _=worker.join();}
}}
