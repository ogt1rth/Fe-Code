//! Explicit native shell profile selection. No shell processes, config-file
//! parsing, or startup scripts execute while discovering/reviewing profiles.
use crate::Error;
use fe_workspace::Workspace;
use std::{
    ffi::{OsStr,OsString},
    path::{Path,PathBuf},
    sync::Arc,
};

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ShellKind { Bash, Zsh, Fish }
impl ShellKind {
    pub fn name(self)->&'static str { match self { Self::Bash=>"bash",Self::Zsh=>"zsh",Self::Fish=>"fish" } }
    pub fn title(self)->&'static str { match self { Self::Bash=>"Bash",Self::Zsh=>"Zsh",Self::Fish=>"Fish" } }
    fn from_path(path:&Path)->Option<Self> {
        match path.file_name()?.to_str()? { "bash"=>Some(Self::Bash),"zsh"=>Some(Self::Zsh),"fish"=>Some(Self::Fish),_=>None }
    }
}
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub enum ShellMode {
    /// Normal interactive login shell, explicitly permits startup scripts.
    #[default]
    Login,
    /// Restrict user startup config using the selected shell's native flags.
    Clean,
}
impl ShellMode {
    pub fn label(self)->&'static str { match self {Self::Login=>"Login shell",Self::Clean=>"Clean shell"} }
    pub fn args(self,kind:ShellKind)->&'static [&'static str] {
        match (self,kind) {
            (Self::Login,ShellKind::Bash)=> &["--login","-i"],
            (Self::Login,ShellKind::Zsh)=> &["-l","-i"],
            (Self::Login,ShellKind::Fish)=> &["--login","--interactive"],
            (Self::Clean,ShellKind::Bash)=> &["--noprofile","--norc","-i"],
            (Self::Clean,ShellKind::Zsh)=> &["-f","-i"],
            (Self::Clean,ShellKind::Fish)=> &["--no-config","--interactive"],
        }
    }
}
#[derive(Clone,Debug,Eq,PartialEq)]
struct BinaryIdentity {
    #[cfg(unix)]
    dev:u64,
    #[cfg(unix)]
    ino:u64,
    #[cfg(unix)]
    mode:u32,
    len:u64,
    modified:Option<std::time::SystemTime>,
    #[cfg(unix)]
    ctime:(i64,i64),
}
impl BinaryIdentity {
    #[cfg(any(target_os="macos",target_os="linux"))]
    fn inspect(meta:&std::fs::Metadata)->Self {
        use std::os::unix::fs::MetadataExt;
        Self {dev:meta.dev(),ino:meta.ino(),mode:meta.mode(),len:meta.len(),modified:meta.modified().ok(),
            ctime:(meta.ctime(),meta.ctime_nsec())}
    }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ProfileSource { Environment, AccountLogin, Conventional }
impl ProfileSource {
    pub fn label(self)->&'static str {match self {Self::Environment=>"Local SHELL",Self::AccountLogin=>"OS login shell",Self::Conventional=>"Known native profile"}}
}
#[derive(Clone,Debug)]
pub struct ShellProfile {
    kind:ShellKind,
    source:ProfileSource,
    executable:PathBuf,
    identity:BinaryIdentity,
    conventional_default:bool,
}
impl ShellProfile {
    pub fn kind(&self)->ShellKind {self.kind}
    pub fn source(&self)->ProfileSource{self.source}
    pub fn executable(&self)->&Path {&self.executable}
    /// Exact native binary matched a known platform candidate. Arbitrary
    /// environment/account paths remain eligible only for explicit review.
    pub fn conventional_default(&self)->bool{self.conventional_default}
    fn inspect(path:&Path)->Result<Self,Error> {
        #[cfg(any(target_os="macos",target_os="linux"))]
        {
            if !path.is_absolute() {return Err(Error::InvalidInput);}
            let kind=ShellKind::from_path(path).ok_or(Error::Unsupported)?;
            let executable=path.canonicalize().map_err(system)?;
            if ShellKind::from_path(&executable)!=Some(kind) || !executable.to_str().is_some_and(safe_path) {
                return Err(Error::Unsupported);
            }
            let identity=inspect_binary(&executable)?;
            Ok(Self {kind,source:ProfileSource::Conventional,executable,identity,conventional_default:false})
        }
        #[cfg(not(any(target_os="macos",target_os="linux")))]
        {let _=path;Err(Error::Unsupported)}
    }
    fn recheck(&self)->Result<(),Error> {
        #[cfg(any(target_os="macos",target_os="linux"))]
        {
            if self.executable.canonicalize().map_err(system)?!=self.executable
                || inspect_binary(&self.executable)?!=self.identity {
                return Err(Error::System("Shell executable changed; review the profile again.".into()));
            }
            Ok(())
        }
        #[cfg(not(any(target_os="macos",target_os="linux")))]
        {Err(Error::Unsupported)}
    }
}
fn system(e:impl std::fmt::Display)->Error {Error::System(e.to_string())}
fn safe_path(s:&str)->bool {
    !s.is_empty() && s.len()<=4096 && !s.chars().any(|c| c.is_control()
        || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
#[cfg(any(target_os="macos",target_os="linux"))]
fn inspect_binary(path:&Path)->Result<BinaryIdentity,Error> {
    use std::{fs::{self,OpenOptions}, io::Read,os::unix::fs::OpenOptionsExt};
    let meta=fs::symlink_metadata(path).map_err(system)?;
    let identity=BinaryIdentity::inspect(&meta);
    if !meta.is_file() || identity.mode&0o111==0 {return Err(Error::Unsupported);}
    let mut file=OpenOptions::new().read(true).custom_flags(nix::libc::O_NOFOLLOW|nix::libc::O_NONBLOCK).open(path).map_err(system)?;
    let held=file.metadata().map_err(system)?;
    if !held.is_file()||BinaryIdentity::inspect(&held)!=identity {return Err(Error::Unsupported);}
    let mut magic=[0;4];file.read_exact(&mut magic).map_err(system)?;
    let native=if cfg!(target_os="macos") {
        matches!(magic,[0xcf,0xfa,0xed,0xfe]|[0xce,0xfa,0xed,0xfe]|[0xfe,0xed,0xfa,0xcf]|
            [0xfe,0xed,0xfa,0xce]|[0xca,0xfe,0xba,0xbe]|[0xbe,0xba,0xfe,0xca]|
            [0xca,0xfe,0xba,0xbf]|[0xbf,0xba,0xfe,0xca])
    } else {magic==[0x7f,b'E',b'L',b'F']};
    if !native||BinaryIdentity::inspect(&file.metadata().map_err(system)?)!=identity {return Err(Error::Unsupported);}
    Ok(identity)
}

/// Finder/GUI processes may not carry SHELL/HOME in their launch
/// environment. Query the current OS account record in a bounded buffer;
/// no shell process, user configuration file or external tool is opened.
#[cfg(any(target_os="macos",target_os="linux"))]
fn account_defaults()->(Option<PathBuf>,Option<PathBuf>){
    use std::{ffi::CStr,mem::MaybeUninit,os::unix::ffi::OsStrExt};
    let mut entry=MaybeUninit::<nix::libc::passwd>::uninit();
    let mut buffer=vec![0u8;64*1024];
    let mut found=std::ptr::null_mut();
    // SAFETY: valid separately allocated output entry and bounded writable
    // buffer live through getpwuid_r. A successful result points into these;
    // copy the strings before either is dropped.
    unsafe {
        let rc=nix::libc::getpwuid_r(nix::libc::geteuid(),entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),buffer.len(),&mut found);
        if rc!=0||found.is_null(){return (None,None);}
        let entry=entry.assume_init();
        let copy=|p:*const nix::libc::c_char| {
            if p.is_null(){None}else{
                let value=PathBuf::from(OsStr::from_bytes(CStr::from_ptr(p).to_bytes()));
                value.is_absolute().then_some(value)
            }
        };
        (copy(entry.pw_shell),copy(entry.pw_dir))
    }
}
#[cfg(not(any(target_os="macos",target_os="linux")))]
fn account_defaults()->(Option<PathBuf>,Option<PathBuf>){(None,None)}

/// Known platform aliases may be symlinks into standard Homebrew trees,
/// but a symlink redirected into a workspace/custom tree is not an ordinary
/// default-profile launch. This is path policy, not binary attestation.
fn conventional_target(path:&Path)->bool {
    ["/bin","/usr/bin","/usr/local/bin","/opt/homebrew/bin","/usr/local/Cellar","/opt/homebrew/Cellar","/usr/local/opt","/opt/homebrew/opt"]
        .iter().any(|prefix|path.starts_with(prefix))
}

#[derive(Default,Debug)]
pub struct ShellProfiles {
    profiles:Vec<ShellProfile>,
    default:Option<usize>,
}
impl ShellProfiles {
    /// Only fixed conventional native paths and a supported absolute local
    /// SHELL setting are inspected. No PATH search or running version probes.
    pub fn discover()->Self {
        let user_shell=std::env::var_os("SHELL").map(PathBuf::from);
        let (account_shell,_)=account_defaults();
        let known:&[&str]=if cfg!(target_os="macos") {
            &["/bin/zsh","/bin/bash","/opt/homebrew/bin/fish","/usr/local/bin/fish",
                "/opt/homebrew/bin/zsh","/usr/local/bin/zsh","/opt/homebrew/bin/bash","/usr/local/bin/bash"]
        }else{
            &["/bin/bash","/usr/bin/bash","/bin/zsh","/usr/bin/zsh","/usr/bin/fish","/usr/local/bin/fish","/bin/fish"]
        };
        Self::discover_with(user_shell.as_deref(),account_shell.as_deref(),known.iter().map(Path::new))
    }
    fn discover_with<'a>(user:Option<&Path>,account:Option<&Path>,known:impl Iterator<Item=&'a Path>)->Self {
        let mut result=Self::default();
        for (path,source) in [(user,ProfileSource::Environment),(account,ProfileSource::AccountLogin)] {
            if let Some(mut profile)=path.and_then(|p|ShellProfile::inspect(p).ok()) {
                profile.source=source;
                if !result.profiles.iter().any(|existing|existing.executable==profile.executable) {
                    result.profiles.push(profile);
                }
                result.default=Some(0);
            }
        }
        for path in known {
            if let Ok(mut profile)=ShellProfile::inspect(path) {
                profile.conventional_default=conventional_target(&profile.executable);
                if let Some(existing)=result.profiles.iter_mut().find(|existing|existing.executable==profile.executable) {
                    if existing.identity==profile.identity {existing.conventional_default=profile.conventional_default;}
                }else{result.profiles.push(profile);}
            }
        }
        if result.default.is_none()&&!result.profiles.is_empty(){result.default=Some(0);}
        result
    }
    pub fn all(&self)->&[ShellProfile]{&self.profiles}
    pub fn default_index(&self)->Option<usize>{self.default}
    pub fn direct_default(&self)->Option<&ShellProfile>{self.default.and_then(|index|self.profiles.get(index)).filter(|profile|profile.conventional_default())}
}

#[derive(Clone,Debug)]
struct HomeIdentity {
    path:PathBuf,
    #[cfg(unix)]
    dev:u64,
    #[cfg(unix)]
    ino:u64,
}
impl HomeIdentity {
    fn inspect(path:&Path)->Result<Self,Error> {
        if !path.is_absolute(){return Err(Error::InvalidDirectory);}
        let path=path.canonicalize().map_err(system)?;
        if !path.to_str().is_some_and(safe_path){return Err(Error::InvalidDirectory);}
        let meta=std::fs::symlink_metadata(&path).map_err(system)?;
        if !meta.is_dir(){return Err(Error::InvalidDirectory);}
        #[cfg(unix)]
        {use std::os::unix::fs::MetadataExt;Ok(Self {path,dev:meta.dev(),ino:meta.ino()})}
        #[cfg(not(unix))]
        {Ok(Self {path})}
    }
    fn recheck(&self)->Result<(),Error> {
        let current=Self::inspect(&self.path)?;
        if current.path!=self.path {return Err(Error::InvalidDirectory);}
        #[cfg(unix)]
        if current.dev!=self.dev||current.ino!=self.ino {return Err(Error::InvalidDirectory);}
        Ok(())
    }
}
/// Immutable profile, login/clean flags, exact held selected workspace,
/// HOME and bounded environment captured for explicit launch review.
pub struct ShellLaunch {
    profile:ShellProfile,
    mode:ShellMode,
    root:Arc<Workspace>,
    identity:(u64,u64),
    cwd:Arc<Workspace>,
    cwd_identity:(u64,u64),
    integration:bool,
    args:Vec<&'static str>,
    home:HomeIdentity,
    environment:Vec<(OsString,OsString)>,
}
impl ShellLaunch {
    /// Standard no-workspace terminal's exact canonical account HOME. Only
    /// call in response to an explicit terminal action; no editor workspace
    /// or task/config discovery is implied.
    pub fn account_home_directory()->Result<PathBuf,Error>{
        let home=std::env::var_os("HOME").map(PathBuf::from).or_else(||account_defaults().1).ok_or(Error::InvalidDirectory)?;
        Ok(HomeIdentity::inspect(&home)?.path)
    }
    pub fn review(profile:&ShellProfile,mode:ShellMode,root:Arc<Workspace>)->Result<Self,Error> {
        Self::review_options(profile,mode,root,None,false)
    }
    /// The deliberate built-in New Terminal/Split action authorizes only
    /// this fixed default login-shell plan. Nonconventional binaries and
    /// alternate flags require the separate profile review UI.
    pub fn review_default(profile:&ShellProfile,root:Arc<Workspace>,cwd:Option<&Path>)->Result<Self,Error>{
        if !profile.conventional_default(){return Err(Error::Denied);}
        Self::review_options(profile,ShellMode::Login,root,cwd,false)
    }
    /// Explicitly review a split's exact working folder and fixed optional
    /// Fish shell integration. A reported CWD is never authority: it must
    /// be absolute, inside the approved root, canonical, and rechecked.
    pub fn review_options(profile:&ShellProfile,mode:ShellMode,root:Arc<Workspace>,cwd:Option<&Path>,integration:bool)->Result<Self,Error>{
        let home=std::env::var_os("HOME").map(PathBuf::from).or_else(||account_defaults().1).ok_or(Error::InvalidDirectory)?;
        Self::review_with_home_options(profile,mode,root,cwd,integration,&home,|key|std::env::var_os(key))
    }
    /// Review a separately selected disposable HOME for a clean profile.
    /// This uses the fixed environment rather than user's ambient settings.
    /// Like every launch, the resulting exact plan requires explicit consent.
    pub fn review_disposable_home(profile:&ShellProfile,root:Arc<Workspace>,home:&Path)->Result<Self,Error>{
        Self::review_with_home(profile,ShellMode::Clean,root,home,|_|None)
    }
    fn review_with_home(profile:&ShellProfile,mode:ShellMode,root:Arc<Workspace>,home:&Path,
        env:impl Fn(&str)->Option<OsString>)->Result<Self,Error> {
        Self::review_with_home_options(profile,mode,root,None,false,home,env)
    }
    fn review_with_home_options(profile:&ShellProfile,mode:ShellMode,root:Arc<Workspace>,cwd:Option<&Path>,integration:bool,home:&Path,
        env:impl Fn(&str)->Option<OsString>)->Result<Self,Error> {
        profile.recheck()?;
        if integration&&profile.kind()!=ShellKind::Fish{return Err(Error::Unsupported);}
        if !root.root().to_str().is_some_and(safe_path){return Err(Error::InvalidDirectory);}
        let identity=root.root_identity().map_err(system)?;
        recheck_directory(&root,identity)?;
        let selected=cwd.unwrap_or(root.root());
        let relative=selected.strip_prefix(root.root()).map_err(|_|Error::InvalidDirectory)?;
        if !selected.to_str().is_some_and(safe_path)||!relative.components().all(|component|matches!(component,std::path::Component::Normal(_))){return Err(Error::InvalidDirectory);}
        let cwd=if selected==root.root(){root.clone()}else{
            // Canonical exact path cannot escape through symlinks or dot-dot.
            // This opens only a directory, not files or code from OSC data.
            let opened=Workspace::open(selected).map_err(system)?;
            if opened.root()!=selected||!opened.root().starts_with(root.root()){return Err(Error::InvalidDirectory);}
            Arc::new(opened)
        };
        let cwd_identity=cwd.root_identity().map_err(system)?;
        let mut args=mode.args(profile.kind()).to_vec();
        if integration{args.extend(["--init-command",crate::shell_integration::FISH_HOOKS]);}
        let home=HomeIdentity::inspect(home)?;
        const ALLOW:&[&str]=&["PATH","USER","LOGNAME","LANG","LC_ALL","LC_CTYPE","LC_MESSAGES","LC_COLLATE","LC_NUMERIC","LC_TIME","TZ"];
        let mut vars:Vec<(OsString,OsString)>=ALLOW.iter().filter_map(|key| {
            let value=env(key)?;
            if value.len()>16384||value.to_str().is_none_or(|v|v.chars().any(char::is_control)){return None;}
            Some(((*key).into(),value))
        }).collect();
        if !vars.iter().any(|(k,_)| k==OsStr::new("PATH")) {
            vars.push(("PATH".into(),"/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin".into()));
        }
        if mode==ShellMode::Login {
            for key in ["XDG_CONFIG_HOME","XDG_DATA_HOME","XDG_CACHE_HOME","ZDOTDIR"] {
                if let Some(value)=env(key).filter(|v|Path::new(v).is_absolute()&&v.to_str().is_some_and(safe_path)) {
                    vars.push((key.into(),value));
                }
            }
        } else {
            for (key,value) in [("HISTFILE","/dev/null"),("INPUTRC","/dev/null"),("ENV","/dev/null")] {vars.push((key.into(),value.into()));}
            if profile.kind==ShellKind::Fish { vars.push(("fish_history".into(),"".into())); }
            if profile.kind==ShellKind::Bash { vars.push(("PS1".into(),"fe$ ".into())); }
        }
        vars.extend([
            ("HOME".into(),home.path.as_os_str().to_owned()),
            ("SHELL".into(),profile.executable.as_os_str().to_owned()),
            ("TERM".into(),"xterm-256color".into()),
            ("COLORTERM".into(),"truecolor".into()),
            ("TERM_PROGRAM".into(),"FeCode".into()),
        ]);
        Ok(Self{profile:profile.clone(),mode,root,identity,cwd,cwd_identity,integration,args,home,environment:vars})
    }
    pub fn profile(&self)->&ShellProfile{&self.profile}
    pub fn mode(&self)->ShellMode{self.mode}
    pub fn directory(&self)->&Path{self.cwd.root()}
    pub fn workspace_directory(&self)->&Path{self.root.root()}
    pub(crate) fn workspace_identity(&self)->(u64,u64){self.identity}
    pub fn integration_enabled(&self)->bool{self.integration}
    pub fn home(&self)->&Path{&self.home.path}
    pub fn args(&self)->&[&'static str]{&self.args}
    pub fn environment(&self)->impl Iterator<Item=(&OsStr,&OsStr)>{
        self.environment.iter().map(|(key,value)|(key.as_os_str(),value.as_os_str()))
    }
    pub fn belongs_to(&self,root:&Arc<Workspace>)->bool{Arc::ptr_eq(&self.root,root)}
    pub(crate) fn recheck(&self)->Result<(),Error>{
        recheck_directory(&self.root,self.identity)?;
        recheck_directory(&self.cwd,self.cwd_identity)?;
        self.home.recheck()?;
        self.profile.recheck()
    }
}

/// A Workspace identity is cached from its held descriptor, so reopening the
/// exact canonical pathname is required to detect replacement before spawn.
fn recheck_directory(held:&Workspace,identity:(u64,u64))->Result<(),Error>{
    if held.root_identity().ok()!=Some(identity){return Err(Error::InvalidDirectory);}
    let fresh=Workspace::open(held.root()).map_err(system)?;
    if fresh.root()!=held.root()||fresh.root_identity().ok()!=Some(identity){return Err(Error::InvalidDirectory);}
    Ok(())
}

#[cfg(all(test,any(target_os="macos",target_os="linux")))]
mod tests {
    use super::*;
    use crate::{LaunchConsent,SessionStatus,TerminalSession,TerminalSize,TerminalTabs};
    use std::{fs,io::Read,os::unix::fs::PermissionsExt,thread,time::{Duration,Instant}};
    fn fake_shell(dir:&Path,name:&str)->PathBuf {
        let path=dir.join(name);
        let mut magic=[0;32];
        fs::File::open(std::env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
        fs::write(&path,magic).unwrap();
        fs::set_permissions(&path,fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
    #[test]
    fn catalog_prefers_exact_supported_user_shell_and_deduplicates_paths() {
        let temp=tempfile::tempdir().unwrap();
        let fish=fake_shell(temp.path(),"fish");
        let bash=fake_shell(temp.path(),"bash");
        let zsh=fake_shell(temp.path(),"zsh");
        let profiles=ShellProfiles::discover_with(Some(&fish),Some(&zsh),[bash.as_path(),zsh.as_path(),fish.as_path()].into_iter());
        assert_eq!(profiles.default_index(),Some(0));
        assert_eq!(profiles.all()[0].kind(),ShellKind::Fish);
        assert_eq!(profiles.all().len(),3);
        assert_eq!(profiles.all()[0].source(),ProfileSource::Environment);
        let account=ShellProfiles::discover_with(None,Some(&fish),[bash.as_path(),zsh.as_path()].into_iter());
        assert_eq!(account.all()[0].kind(),ShellKind::Fish);
        assert_eq!(account.all()[0].source(),ProfileSource::AccountLogin);
        // A fake native header named fish outside a conventional installation
        // path may be reviewed, but must never silently start by default.
        assert!(profiles.direct_default().is_none()&&account.direct_default().is_none());
        assert!(conventional_target(Path::new("/usr/local/Cellar/fish/4.0.0/bin/fish")));
        assert!(!conventional_target(&fish));
        assert_eq!(ShellMode::Login.args(ShellKind::Fish),["--login","--interactive"]);
        assert_eq!(ShellMode::Clean.args(ShellKind::Fish),["--no-config","--interactive"]);
        assert_eq!(ShellMode::Login.args(ShellKind::Zsh),["-l","-i"]);
        assert_eq!(ShellMode::Clean.args(ShellKind::Bash),["--noprofile","--norc","-i"]);
    }
    #[test]
    fn deliberate_normal_default_is_conventional_native_login_and_custom_requires_review() {
        let temp=tempfile::tempdir().unwrap();let root=Arc::new(Workspace::open(temp.path()).unwrap());
        let fixed=Path::new("/bin/bash");
        let standard=ShellProfiles::discover_with(Some(fixed),None,[fixed].into_iter());
        let Some(profile)=standard.direct_default()else{return;};
        assert_eq!(profile.kind(),ShellKind::Bash);assert!(profile.conventional_default());
        // Inspect the exact normal login plan, but never execute the real
        // account's profile scripts in this fixture.
        let plan=ShellLaunch::review_default(profile,root.clone(),None).unwrap();
        assert_eq!(plan.mode(),ShellMode::Login);assert_eq!(plan.args(),["--login","-i"]);
        assert_eq!(plan.directory(),root.root());assert!(!plan.integration_enabled());
        let custom=fake_shell(temp.path(),"fish");
        let catalog=ShellProfiles::discover_with(Some(&custom),None,[fixed].into_iter());
        assert!(catalog.direct_default().is_none());
        assert!(matches!(ShellLaunch::review_default(&catalog.all()[0],root,None),Err(Error::Denied)));
    }
    #[test]
    fn profile_review_exact_root_mode_env_and_changed_binary_are_fail_closed() {
        let _scenario = crate::pty_fixture_guard();
        let temp=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let fish=fake_shell(temp.path(),"fish");
        let profile=ShellProfile::inspect(&fish).unwrap();
        let root=Arc::new(Workspace::open(temp.path()).unwrap());
        let env=|key:&str|match key {
            "PATH"=>Some(OsString::from("/usr/bin:/bin")),
            "LANG"=>Some("C".into()),
            "API_TOKEN"=>panic!("ambient secret inspected"),
            "XDG_CONFIG_HOME"=>Some(home.path().join("config").into_os_string()),
            _=>None,
        };
        let login=ShellLaunch::review_with_home(&profile,ShellMode::Login,root.clone(),home.path(),env).unwrap();
        assert_eq!(login.directory(),root.root());
        assert_eq!(login.mode(),ShellMode::Login);
        assert!(login.environment().any(|(key,_)|key=="XDG_CONFIG_HOME"));
        assert!(!login.environment().any(|(key,_)|key=="HISTFILE"||key=="API_TOKEN"));
        let clean=ShellLaunch::review_with_home(&profile,ShellMode::Clean,root,home.path(),env).unwrap();
        assert!(clean.environment().any(|(key,value)|key=="fish_history"&&value.is_empty()));
        assert!(!clean.environment().any(|(key,_)|key=="XDG_CONFIG_HOME"));
        assert!(matches!(TerminalSession::start_profile(&login,TerminalSize::default(),LaunchConsent::Denied),Err(Error::Denied)));
        fs::write(&fish,b"changed").unwrap();
        assert!(TerminalSession::start_profile(&login,TerminalSize::default(),LaunchConsent::Confirmed).is_err());
    }
    fn await_exit(tabs:&mut TerminalTabs) {
        let deadline=Instant::now()+Duration::from_secs(15);
        while !tabs.active().unwrap().session().status().is_finished() {
            tabs.poll();
            assert!(Instant::now()<deadline,"profile fixture timeout: {:?} screen {:?}",tabs.active().unwrap().session().status(),tabs.active().unwrap().session().model().contents());
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn clean_bash_profile_real_pty_skips_disposable_user_startup_files() {
        let _scenario = crate::pty_fixture_guard();
        let temp=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let root=Arc::new(Workspace::open(temp.path()).unwrap());
        fs::write(home.path().join(".bash_profile"),"echo SHOULD_NOT_LOAD > profile-marker\n").unwrap();
        fs::write(home.path().join(".bashrc"),"echo SHOULD_NOT_LOAD > profile-marker\n").unwrap();
        let profile=ShellProfile::inspect(Path::new("/bin/bash")).unwrap();
        let plan=ShellLaunch::review_with_home(&profile,ShellMode::Clean,root.clone(),home.path(),|_|None).unwrap();
        let mut tabs=TerminalTabs::default();
        tabs.start_profile(plan,TerminalSize::new(20,80).unwrap(),LaunchConsent::Confirmed).unwrap();
        // Fixed command only in the disposable private fixture; no user
        // workspace or actual shell configuration is accessed.
        let s=tabs.active_session_mut().unwrap();
        s.send_text("printf 'CLEAN_PROFILE_OK\\n'; exit").unwrap();
        s.send_key(crate::TerminalKey::Enter).unwrap();
        await_exit(&mut tabs);
        let tab=tabs.active().unwrap();
        assert_eq!(tab.profile().unwrap().0,ShellKind::Bash);
        assert_eq!(tab.profile().unwrap().1,ShellMode::Clean);
        assert_eq!(tab.session().status(),&SessionStatus::Exited{code:0,signal:None});
        assert!(tab.session().model().contents().contains("CLEAN_PROFILE_OK"));
        assert!(!root.root().join("profile-marker").exists());
        assert!(!home.path().join("profile-marker").exists());
    }
    #[test]
    fn split_profiles_keep_exact_selected_group_and_independent_ptys() {
        let _scenario=crate::pty_fixture_guard();
        let workspace=tempfile::tempdir().unwrap();
        let other=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let root=Arc::new(Workspace::open(workspace.path()).unwrap());
        let other_root=Arc::new(Workspace::open(other.path()).unwrap());
        let profile=ShellProfile::inspect(Path::new("/bin/bash")).unwrap();
        let review=|root:&Arc<Workspace>|ShellLaunch::review_with_home(&profile,ShellMode::Clean,root.clone(),home.path(),|_|None).unwrap();
        let mut tabs=TerminalTabs::default();
        let first=tabs.start_profile(review(&root),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        let group=tabs.group_of(first).unwrap().id();
        assert_eq!(tabs.split_profile(first,review(&other_root),TerminalSize::default(),LaunchConsent::Confirmed),Err(Error::InvalidDirectory));
        assert_eq!(tabs.visible_ids(),&[first]);
        let second=tabs.split_profile(first,review(&root),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        assert_eq!(tabs.visible_ids(),&[first,second]);
        assert_eq!(tabs.group_of(second).unwrap().id(),group);
        assert_eq!(tabs.active_id(),Some(second));
        // The previous anchor is no longer selected; a stale confirmation cannot split it.
        assert_eq!(tabs.split_profile(first,review(&root),TerminalSize::default(),LaunchConsent::Confirmed),Err(Error::SplitUnavailable));
        tabs.session_mut(second).unwrap().send_text("printf 'SECOND_GROUP_PANE\\n'; exit").unwrap();
        tabs.session_mut(second).unwrap().send_key(crate::TerminalKey::Enter).unwrap();
        await_exit(&mut tabs);
        assert!(tabs.by_id(second).unwrap().session().model().contents().contains("SECOND_GROUP_PANE"));
        assert!(tabs.by_id(first).unwrap().session().status().is_running());
        assert!(!tabs.by_id(first).unwrap().session().model().contents().contains("SECOND_GROUP_PANE"));
        assert!(tabs.dismiss_finished(second));
        assert_eq!(tabs.active_id(),Some(first));
        let third=tabs.split_profile(first,review(&root),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        let independent=tabs.start_profile(review(&root),TerminalSize::default(),LaunchConsent::Confirmed).unwrap();
        assert_eq!(tabs.visible_ids(),&[independent]);
        assert!(tabs.select(first));
        assert_eq!(tabs.visible_ids(),&[first,third]);
        assert!(tabs.stop_selected(first));await_exit(&mut tabs);
        assert!(tabs.dismiss_finished(first));
        assert_eq!(tabs.group_of(third).unwrap().id(),group,"group identity survives original member removal");
        assert_eq!(tabs.active_id(),Some(third));
        assert!(tabs.stop_selected(third));await_exit(&mut tabs);
        assert!(tabs.dismiss_finished(third));
        assert_eq!(tabs.active_id(),Some(independent));
        assert!(tabs.stop_selected(independent));await_exit(&mut tabs);
    }
    #[test]
    fn split_reported_directory_is_only_a_hint_and_exact_identity_is_rechecked() {
        let temp=tempfile::tempdir().unwrap();
        let outside=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let root_path=temp.path().join("workspace");fs::create_dir(&root_path).unwrap();
        let child=root_path.join("child");fs::create_dir(&child).unwrap();
        let root=Arc::new(Workspace::open(&root_path).unwrap());
        let child=root.root().join("child");
        let profile=ShellProfile::inspect(Path::new("/bin/bash")).unwrap();
        let review=|cwd:&Path|ShellLaunch::review_with_home_options(&profile,ShellMode::Clean,root.clone(),Some(cwd),false,home.path(),|_|None);
        assert!(review(outside.path()).is_err());
        assert!(review(&root.root().join("../outside")).is_err());
        std::os::unix::fs::symlink(outside.path(),root.root().join("escape")).unwrap();
        assert!(review(&root.root().join("escape")).is_err());
        let plan=review(&child).unwrap();
        assert_eq!(plan.directory(),child);
        assert_eq!(plan.workspace_directory(),root.root());
        assert!(plan.recheck().is_ok());
        fs::rename(&child,root.root().join("old-child")).unwrap();
        fs::create_dir(&child).unwrap();
        assert!(plan.recheck().is_err(),"replaced nested cwd must not pass cached root checks");
        let plan=review(root.root()).unwrap();
        fs::rename(root.root(),root.root().with_file_name("old-workspace")).unwrap();
        fs::create_dir(root.root()).unwrap();
        assert!(plan.recheck().is_err(),"replaced workspace must not pass cached root checks");
        assert!(review(root.root()).is_err());
    }
    #[test]
    fn opt_in_real_fish_pty_reports_prompt_cwd_exit_and_reviewed_nested_split() {
        let _scenario=crate::pty_fixture_guard();
        let profile=ShellProfiles::discover().all().iter().find(|p|p.kind()==ShellKind::Fish).cloned();
        let Some(profile)=profile else{return;};
        let temp=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let root=Arc::new(Workspace::open(temp.path()).unwrap());
        let nested=root.root().join("child;slash\\dir");fs::create_dir(&nested).unwrap();
        let review=|cwd:Option<&Path>,integration|ShellLaunch::review_with_home_options(&profile,ShellMode::Clean,root.clone(),cwd,integration,home.path(),|_|None).unwrap();
        let first_plan=review(None,true);
        assert_eq!(first_plan.args()[first_plan.args().len()-2],"--init-command");
        assert!(review(None,false).args().iter().all(|a|*a!="--init-command"));
        assert!(matches!(TerminalSession::start_profile(&first_plan,TerminalSize::default(),LaunchConsent::Denied),Err(Error::Denied)));
        let mut tabs=TerminalTabs::default();
        let first=tabs.start_profile(first_plan,TerminalSize::new(30,120).unwrap(),LaunchConsent::Confirmed).unwrap();
        fn wait(tabs:&mut TerminalTabs,id:crate::TerminalId,predicate:impl Fn(&crate::ShellIntegration)->bool) {
            let deadline=Instant::now()+Duration::from_secs(12);
            loop {
                tabs.poll();
                let session=tabs.by_id(id).unwrap().session();
                if session.integration().is_some_and(&predicate){break;}
                assert!(Instant::now()<deadline,"Fish integration timeout: {:?} output {:?}",session.status(),session.model().contents());
                thread::sleep(Duration::from_millis(10));
            }
        }
        wait(&mut tabs,first,|i|i.phase()==crate::CommandPhase::Prompt&&i.reported_cwd()==Some(root.root()));
        assert!(!tabs.by_id(first).unwrap().session().model().contents().contains("Primary Device Attribute query"),"typed DA reply must avoid Fish startup timeout warning");
        let s=tabs.session_mut(first).unwrap();
        s.send_text("cd 'child;slash\\\\dir'").unwrap();s.send_key(crate::TerminalKey::Enter).unwrap();
        wait(&mut tabs,first,|i|i.phase()==crate::CommandPhase::Prompt&&i.reported_cwd()==Some(nested.as_path())&&i.last_exit()==Some(0));
        let s=tabs.session_mut(first).unwrap();s.send_text("false").unwrap();s.send_key(crate::TerminalKey::Enter).unwrap();
        wait(&mut tabs,first,|i|i.phase()==crate::CommandPhase::Prompt&&i.completed_commands()>=2&&i.last_exit()==Some(1));
        let reported=tabs.by_id(first).unwrap().session().integration().unwrap().reported_cwd().unwrap().to_owned();
        assert_eq!(reported,nested);
        let second=tabs.split_profile(first,review(Some(&reported),true),TerminalSize::new(30,120).unwrap(),LaunchConsent::Confirmed).unwrap();
        wait(&mut tabs,second,|i|i.phase()==crate::CommandPhase::Prompt&&i.reported_cwd()==Some(reported.as_path()));
        assert_eq!(tabs.by_id(second).unwrap().directory(),nested);
        assert_eq!(tabs.by_id(second).unwrap().workspace_directory(),root.root());
        assert_eq!(tabs.visible_ids(),&[first,second]);
        tabs.session_mut(second).unwrap().send_text("exit").unwrap();tabs.session_mut(second).unwrap().send_key(crate::TerminalKey::Enter).unwrap();await_exit(&mut tabs);
        assert!(tabs.select(first));
        tabs.session_mut(first).unwrap().send_text("exit").unwrap();tabs.session_mut(first).unwrap().send_key(crate::TerminalKey::Enter).unwrap();await_exit(&mut tabs);
    }
    #[test]
    fn fish_login_profile_only_uses_fixed_disposable_user_config() {
        let _scenario = crate::pty_fixture_guard();
        let profile=ShellProfiles::discover().all().iter().find(|p|p.kind()==ShellKind::Fish).cloned();
        let Some(profile)=profile else {return;}; // Optional native Fish, not installed on every test target.
        let temp=tempfile::tempdir().unwrap();
        let home=tempfile::tempdir().unwrap();
        let config=home.path().join("config");
        let fish_config=config.join("fish");
        fs::create_dir_all(&fish_config).unwrap();
        fs::write(fish_config.join("config.fish"),"echo FISH_LOGIN_FIXTURE_OK\nprintf 'fixed config' > profile-marker\n").unwrap();
        let root=Arc::new(Workspace::open(temp.path()).unwrap());
        let env=|key:&str|if key=="XDG_CONFIG_HOME"{Some(config.as_os_str().to_owned())}else{None};
        let plan=ShellLaunch::review_with_home(&profile,ShellMode::Login,root.clone(),home.path(),env).unwrap();
        let mut tabs=TerminalTabs::default();
        tabs.start_profile(plan,TerminalSize::new(20,80).unwrap(),LaunchConsent::Confirmed).unwrap();
        let deadline=Instant::now()+Duration::from_secs(10);
        while !root.root().join("profile-marker").is_file() {
            tabs.poll();
            assert!(Instant::now()<deadline,"fixed Fish login config was not observed: {:?}",tabs.active().unwrap().session().model().contents());
            thread::sleep(Duration::from_millis(10));
        }
        // Fish intentionally continues into the interactive session after
        // sourcing config, even if a source-level exit was present. Submit
        // an explicit exit to the fixed synthetic terminal.
        let session=tabs.active_session_mut().unwrap();
        session.send_text("exit").unwrap();
        session.send_key(crate::TerminalKey::Enter).unwrap();
        await_exit(&mut tabs);
        let tab=tabs.active().unwrap();
        assert_eq!(tab.profile().unwrap().0,ShellKind::Fish);
        assert_eq!(tab.profile().unwrap().1,ShellMode::Login);
        assert_eq!(fs::read(root.root().join("profile-marker")).unwrap(),b"fixed config");
        assert!(tab.session().model().contents().contains("FISH_LOGIN_FIXTURE_OK"));
    }
}
