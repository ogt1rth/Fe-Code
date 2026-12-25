//! Explicit review/confirmation for one CommonJS runtime entry and executable.
//! The exact captured source bytes, not a mutable original file, are sent to
//! Node. Reinspect both identities before launching. This is not a sandbox.
use super::{bounded_text,valid_command_id,HostCommand,HostError,HostCancel,MAX_COMMANDS,MAX_COMMAND_TITLE_BYTES,MAX_ENTRY_BYTES};
use crate::{Registry,read_anchored_asset,parse_manifest,relative_path,MAX_MANIFEST_BYTES};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{collections::BTreeSet,fs::{self,File},io::Read,path::{Path,PathBuf},sync::Arc};

const MAX_RUNTIME_BYTES:u64=512*1024*1024;

#[derive(Clone,Debug,Eq,PartialEq)]
pub struct ReviewSummary {
    pub package:String,
    pub version:String,
    pub manifest_path:PathBuf,
    pub entry_path:PathBuf,
    pub executable:PathBuf,
    pub manifest_sha256:String,
    pub entry_sha256:String,
    pub executable_sha256:String,
    pub commands:Vec<HostCommand>,
}
#[derive(Debug,Eq,PartialEq)]
struct RuntimeStamp {
    len:u64,
    modified:Option<std::time::SystemTime>,
    #[cfg(unix)] device:u64,
    #[cfg(unix)] inode:u64,
    #[cfg(unix)] mode:u32,
    #[cfg(unix)] change:(i64,i64),
}
impl RuntimeStamp {
    fn from(meta:&fs::Metadata)->Self {
        #[cfg(unix)] use std::os::unix::fs::MetadataExt;
        Self{len:meta.len(),modified:meta.modified().ok(),
            #[cfg(unix)] device:meta.dev(),#[cfg(unix)] inode:meta.ino(),
            #[cfg(unix)] mode:meta.mode(),#[cfg(unix)] change:(meta.ctime(),meta.ctime_nsec())}
    }
}
#[derive(Debug)]
struct RuntimeIdentity { path:PathBuf,stamp:RuntimeStamp,digest:String }
fn sha256(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
#[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
fn runtime_open(path:&Path,cancel:&HostCancel)->Result<(PathBuf,File,RuntimeStamp,[u8;4]),HostError>{
    cancel.check()?;
    if !path.is_absolute(){return Err(HostError::NotApproved);}
    let canonical=fs::canonicalize(path)?;
    use rustix::fs::{openat, Mode, OFlags};
    let parent=crate::open_directory(canonical.parent().ok_or(HostError::NotApproved)?)?;
    let name=canonical.file_name().ok_or(HostError::NotApproved)?;
    let mut file=File::from(openat(&parent,name,OFlags::RDONLY|OFlags::NOFOLLOW|OFlags::NONBLOCK|OFlags::CLOEXEC,Mode::empty()).map_err(std::io::Error::from)?);
    let metadata=file.metadata()?;
    if !metadata.is_file() || metadata.len()>MAX_RUNTIME_BYTES || metadata.len()<4 {
        return Err(HostError::Protocol("Expected bounded native runtime executable"));
    }
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode()&0o111==0{return Err(HostError::Protocol("Runtime file is not executable"));}
    }
    let stamp=RuntimeStamp::from(&metadata);
    let mut header=[0u8;4];
    file.read_exact(&mut header)?;
    let native=matches!(header,[0x7f,b'E',b'L',b'F']|[0xfe,0xed,0xfa,0xce]|
        [0xce,0xfa,0xed,0xfe]|[0xfe,0xed,0xfa,0xcf]|[0xcf,0xfa,0xed,0xfe]|
        [0xca,0xfe,0xba,0xbe]|[0xbe,0xba,0xfe,0xca]|[0xca,0xfe,0xba,0xbf]|[0xbf,0xba,0xfe,0xca]);
    if !native{return Err(HostError::Protocol("Select a native Node executable, not a script or shell wrapper"));}
    cancel.check()?;
    Ok((canonical,file,stamp,header))
}

#[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
fn runtime_identity(path:&Path,cancel:&HostCancel)->Result<RuntimeIdentity,HostError>{
    let (canonical,mut file,stamp,header)=runtime_open(path,cancel)?;
    let mut digest=Sha256::new();
    digest.update(header);
    let mut block=[0u8;64*1024];
    let mut total=4u64;
    loop {
        cancel.check()?;
        let len=file.read(&mut block)?;
        if len==0{break;}
        total=total.saturating_add(len as u64);
        if total>MAX_RUNTIME_BYTES{return Err(HostError::Protocol("Runtime byte limit exceeded"));}
        digest.update(&block[..len]);
    }
    if total!=stamp.len || RuntimeStamp::from(&file.metadata()?)!=stamp ||
        fs::canonicalize(path)?!=canonical || RuntimeStamp::from(&fs::metadata(&canonical)?)!=stamp {
        return Err(HostError::NotApproved);
    }
    cancel.check()?;
    Ok(RuntimeIdentity{path:canonical,stamp,digest:format!("{:x}",digest.finalize())})
}

#[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
fn runtime_identity(_path:&Path,_cancel:&HostCancel)->Result<RuntimeIdentity,HostError>{
    Err(HostError::Protocol("Native runtime review unsupported on this platform"))
}

/// Confirm the chosen path/metadata again immediately without redundantly
/// hashing a potentially large Node binary three times. The reviewed SHA is
/// still compared against a fresh streamed SHA immediately before spawn.
#[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
fn reverify_stamp(review:&RuntimeIdentity,cancel:&HostCancel)->Result<(),HostError>{
    let (path,file,stamp,_)=runtime_open(&review.path,cancel)?;
    if path!=review.path || stamp!=review.stamp || RuntimeStamp::from(&file.metadata()?)!=stamp
        || RuntimeStamp::from(&fs::metadata(&path)?)!=stamp
        || fs::canonicalize(&review.path)?!=path {
        return Err(HostError::NotApproved);
    }
    cancel.check()
}
#[cfg(not(any(target_vendor="apple",target_os="linux",target_os="android")))]
fn reverify_stamp(_review:&RuntimeIdentity,cancel:&HostCancel)->Result<(),HostError>{
    cancel.check()?;
    Err(HostError::Protocol("Native runtime review unsupported on this platform"))
}

#[derive(Debug)]
struct Captured {
    root:PathBuf,
    directory:Arc<File>,
    entry:String,
    source:String,
    manifest_digest:String,
    entry_digest:String,
}
impl Captured {
    fn verify(&self)->Result<(),HostError>{
        let manifest=read_anchored_asset(&self.directory,&self.root,"package.json",MAX_MANIFEST_BYTES)?;
        let entry=read_anchored_asset(&self.directory,&self.root,&self.entry,MAX_ENTRY_BYTES)?;
        if sha256(&manifest)!=self.manifest_digest || sha256(&entry)!=self.entry_digest {
            return Err(HostError::NotApproved);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct RuntimeReview {
    summary:ReviewSummary,
    runtime:RuntimeIdentity,
    captured:Captured,
}
#[derive(Debug)]
pub struct ApprovedRuntime {
    pub(super) summary:ReviewSummary,
    runtime:RuntimeIdentity,
    captured:Captured,
}

impl RuntimeReview {
    /// Explicit review only; no process launches. The selected manifest is
    /// re-read through its held directory and the exact entry bytes are
    /// captured. Only self-contained CommonJS commands are currently supported.
    pub fn inspect_selected(registry:&Registry,package:&str,executable:&Path,
        reserved:&BTreeSet<String>)->Result<Self,HostError>{
        Self::inspect_selected_cancelable(registry,package,executable,reserved,&HostCancel::default())
    }
    pub fn inspect_selected_cancelable(registry:&Registry,package:&str,executable:&Path,
        reserved:&BTreeSet<String>,cancel:&HostCancel)->Result<Self,HostError>{
        cancel.check()?;
        let selected=registry.get(package).ok_or(HostError::NotApproved)?;
        let root=selected.manifest_path.parent().ok_or(HostError::NotApproved)?.to_owned();
        let directory=selected.directory.clone();
        let manifest=read_anchored_asset(&directory,&root,"package.json",MAX_MANIFEST_BYTES)?;
        if parse_manifest(&manifest)? != selected.manifest {return Err(HostError::NotApproved);}
        let value:Value=serde_json::from_slice(&manifest).map_err(|_|HostError::Protocol("Invalid reviewed manifest"))?;
        let raw=value.as_object().ok_or(HostError::Protocol("Manifest must be an object"))?;
        if raw.get("type").and_then(Value::as_str).is_some_and(|kind|kind!="commonjs") ||
            raw.get("dependencies").is_some_and(|v|v.as_object().is_none_or(|m|!m.is_empty())) ||
            !selected.manifest.dependencies.is_empty() {
            return Err(HostError::Protocol("Only self-contained CommonJS extensions without runtime dependencies are supported"));
        }
        let main=raw.get("main").and_then(Value::as_str).filter(|s|s.len()<=4096&&!s.chars().any(char::is_control))
            .ok_or(HostError::Protocol("No supported CommonJS main entry"))?;
        let entry=relative_path(main.to_owned()).map_err(HostError::Protocol)?;
        if !matches!(Path::new(&entry).extension().and_then(|s|s.to_str()),Some("js"|"cjs")) {
            return Err(HostError::Protocol("Expected a local CommonJS .js or .cjs entry"));
        }
        let commands_value=raw.get("contributes").and_then(Value::as_object)
            .and_then(|c|c.get("commands")).and_then(Value::as_array)
            .ok_or(HostError::Protocol("Expected declared commands array"))?;
        if commands_value.is_empty() || commands_value.len()>MAX_COMMANDS {
            return Err(HostError::Protocol("Unsupported declared command count"));
        }
        let mut ids=BTreeSet::new();
        let mut commands=Vec::new();
        for item in commands_value {
            let id=item.get("command").and_then(Value::as_str).filter(|id|valid_command_id(id))
                .ok_or(HostError::Protocol("Invalid declared command ID"))?;
            let title=item.get("title").and_then(Value::as_str).filter(|s|!s.trim().is_empty()&&bounded_text(s,MAX_COMMAND_TITLE_BYTES)&&!s.chars().any(char::is_control))
                .ok_or(HostError::Protocol("Invalid declared command title"))?;
            if reserved.contains(id) || !ids.insert(id.to_owned()){
                return Err(HostError::Protocol("Duplicate or native-reserved command"));
            }
            commands.push(HostCommand{id:id.to_owned(),title:title.to_owned()});
        }
        let bytes=read_anchored_asset(&directory,&root,&entry,MAX_ENTRY_BYTES)?;
        let manifest_digest=sha256(&manifest);
        let entry_digest=sha256(&bytes);
        let source=String::from_utf8(bytes).map_err(|_|HostError::Protocol("Entry must be UTF-8 CommonJS"))?;
        // Ensure even escaped JSON bytes fit the protocol request before
        // offering execution review. No child will launch only to discover
        // that its approved entry is too large to send.
        super::protocol::encode(&super::protocol::request(u64::MAX,u32::MAX,super::protocol::Operation::Activate,
            serde_json::json!({"filename":entry,"source":source,"commands":ids})))?;
        let runtime=runtime_identity(executable,cancel)?;
        let summary=ReviewSummary{package:selected.manifest.id.clone(),version:selected.manifest.version.clone(),
            manifest_path:selected.manifest_path.clone(),entry_path:root.join(&entry),executable:runtime.path.clone(),
            manifest_sha256:manifest_digest.clone(),entry_sha256:entry_digest.clone(),executable_sha256:runtime.digest.clone(),commands};
        let captured=Captured{root,directory,entry,source,manifest_digest,entry_digest};
        Ok(Self{summary,runtime,captured})
    }
    pub fn summary(&self)->&ReviewSummary{&self.summary}
    /// The app must show the exact summary and OS-permission warning, then
    /// call only for a separate affirmative user decision.
    pub fn confirm(self,shown:&ReviewSummary,explicitly_approved:bool)->Result<ApprovedRuntime,HostError>{
        self.confirm_cancelable(shown,explicitly_approved,&HostCancel::default())
    }
    pub fn confirm_cancelable(self,shown:&ReviewSummary,explicitly_approved:bool,cancel:&HostCancel)->Result<ApprovedRuntime,HostError>{
        cancel.check()?;
        if !explicitly_approved || shown!=&self.summary {return Err(HostError::NotApproved);}
        self.captured.verify()?;
        reverify_stamp(&self.runtime,cancel)?;
        Ok(ApprovedRuntime{summary:self.summary,runtime:self.runtime,captured:self.captured})
    }
}
impl ApprovedRuntime {
    pub(super) fn executable(&self)->&Path{&self.runtime.path}
    pub(super) fn source(&self)->(&str,&str){(&self.captured.entry,&self.captured.source)}
    pub(super) fn verify(&self,cancel:&HostCancel)->Result<(),HostError>{
        cancel.check()?;
        self.captured.verify()?;
        let now=runtime_identity(&self.runtime.path,cancel)?;
        if now.path!=self.runtime.path || now.stamp!=self.runtime.stamp || now.digest!=self.runtime.digest {
            return Err(HostError::NotApproved);
        }
        Ok(())
    }
}
