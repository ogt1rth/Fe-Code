//! Explicit public Open VSX marketplace and inert local VSIX installation.
//! Search/review are bounded read-only operations. Installing a reviewed
//! package into dedicated FE Code storage never loads executable code.
mod archive;
mod assets;
mod http;
mod registry;
mod store;
use sha2::{Digest,Sha256};
use std::{fmt,io,path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,Ordering}}};
pub use registry::{Registry,SearchPage,SearchEntry,Release,IconReference,Transport,Response,PAGE_SIZE};
pub use assets::{Asset,DecodedIcon,ReleaseAssets};
pub use store::{Store,Installed,InstalledSource,ManagedProvenance,ManagedEntry,ManagedInventory,RemovalReview,RemovalSummary,Removed};

pub const MAX_ARCHIVE_BYTES:usize=64*1024*1024;
pub const MAX_UNCOMPRESSED_BYTES:usize=128*1024*1024;
pub const MAX_FILES:usize=4096;

#[derive(Debug)]
pub enum Error{
    Invalid(&'static str),
    Unsupported(&'static str),
    Network(&'static str),
    Http(u16),
    Io(io::Error),
    Json(serde_json::Error),
    Cancelled,
    ConfirmationRequired,
    RemovalConfirmationRequired,
    StoreBusy,
    RemovalRecovery{original:PathBuf,backup:PathBuf},
    Exists,
    ChecksumMismatch,
}
impl fmt::Display for Error{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        match self{
            Self::Invalid(s)=>write!(f,"Invalid marketplace data: {s}"),
            Self::Unsupported(s)=>write!(f,"Marketplace operation unavailable: {s}"),
            Self::Network(s)=>write!(f,"Open VSX network request failed: {s}"),
            Self::Http(code)=>write!(f,"Open VSX returned HTTP {code}"),
            Self::Io(e)=>write!(f,"Marketplace file access: {e}"),
            Self::Json(_)=>f.write_str("Malformed marketplace JSON"),
            Self::Cancelled=>f.write_str("Marketplace operation cancelled"),
            Self::ConfirmationRequired=>f.write_str("Confirm installation of the exact reviewed VSIX package."),
            Self::RemovalConfirmationRequired=>f.write_str("Confirm moving the exact reviewed extension to its retained backup."),
            Self::StoreBusy=>f.write_str("FE Code extension storage is busy. Retry after the other storage operation finishes."),
            Self::RemovalRecovery{original,backup}=>write!(f,"Extension storage changed during removal and safe automatic rollback was unavailable. Nothing was deleted. Inspect the original {} and retained backup {} before retrying.",original.display(),backup.display()),
            Self::Exists=>f.write_str("This exact extension version already exists in FE Code storage. It was not overwritten."),
            Self::ChecksumMismatch=>f.write_str("Downloaded package does not match the registry SHA-256."),
        }
    }
}
impl std::error::Error for Error{}
impl From<io::Error> for Error{fn from(e:io::Error)->Self{Self::Io(e)}}
impl From<serde_json::Error> for Error{fn from(e:serde_json::Error)->Self{Self::Json(e)}}

#[derive(Clone,Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation{
    pub fn cancel(&self){self.0.store(true,Ordering::SeqCst);}
    pub fn is_cancelled(&self)->bool{self.0.load(Ordering::SeqCst)}
    pub(crate) fn check(&self)->Result<(),Error>{if self.is_cancelled(){Err(Error::Cancelled)}else{Ok(())}}
}
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub struct ExtensionId{namespace:String,name:String}
impl ExtensionId{
    pub fn new(namespace:&str,name:&str)->Result<Self,Error>{
        fn valid(s:&str)->bool{
            !s.is_empty()&&s.len()<=128&&s.as_bytes()[0].is_ascii_alphanumeric()
                && s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))
        }
        if !valid(namespace)||!valid(name){return Err(Error::Invalid("extension namespace/name"));}
        Ok(Self{namespace:namespace.to_ascii_lowercase(),name:name.to_ascii_lowercase()})
    }
    pub fn namespace(&self)->&str{&self.namespace}
    pub fn name(&self)->&str{&self.name}
    pub fn display(&self)->String{format!("{}.{}",self.namespace,self.name)}
}
pub(crate) fn version(s:&str)->Result<String,Error>{
    let core=s.split(['-','+']).next().unwrap_or("");
    let mut parts=core.split('.');
    if s.is_empty()||s.len()>120||!s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'-'|b'+'))
        || !(0..3).all(|_|parts.next().is_some_and(|n|!n.is_empty()&&n.bytes().all(|c|c.is_ascii_digit())))
        || parts.next().is_some() || !s.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric){
        return Err(Error::Invalid("exact extension version"));
    }
    Ok(s.to_owned())
}
pub(crate) fn bounded_label(s:&str,limit:usize)->Result<String,Error>{
    if s.len()>limit{return Err(Error::Invalid("over-budget display metadata"));}
    Ok(s.chars().map(|c|match c{
        '\n'|'\r'|'\t'=>' ',
        '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'=>'�',
        c if c.is_control()=>'�',c=>c
    }).collect())
}
pub(crate) fn digest(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ReviewSummary{
    pub id:ExtensionId,
    pub version:String,
    pub license:Option<String>,
    pub license_text:Option<String>,
    pub sha256:String,
    pub files:usize,
    pub uncompressed_bytes:u64,
    pub source:String,
    /// Registry-published digest matched; not signature verification.
    pub registry_checksum_verified:bool,
}
pub struct ReviewedVsix{
    summary:ReviewSummary,
    files:Vec<archive::FileData>,
    directories:Vec<PathBuf>,
    from_registry:bool,
}
impl ReviewedVsix{pub fn summary(&self)->&ReviewSummary{&self.summary}}
pub fn search(query:&str,offset:u32)->Result<SearchPage,Error>{search_with_cancel(query,offset,&Cancellation::default())}
pub fn search_with_cancel(query:&str,offset:u32,cancel:&Cancellation)->Result<SearchPage,Error>{
    registry::Registry::new(http::CurlTransport).search(query,offset,cancel)
}
pub fn release(id:&ExtensionId,version:&str)->Result<Release,Error>{release_with_cancel(id,version,&Cancellation::default())}
pub fn release_with_cancel(id:&ExtensionId,version:&str,cancel:&Cancellation)->Result<Release,Error>{
    registry::Registry::new(http::CurlTransport).release(id,version,cancel)
}
/// Only advertised exact-release public presentation assets. No extension
/// archives, arbitrary URLs, execution, or embedded README resource fetches.
pub fn release_assets_with_cancel(release:&Release,cancel:&Cancellation)->Result<ReleaseAssets,Error>{
    registry::Registry::new(http::CurlTransport).release_assets(release,cancel)
}
pub fn icon_with_cancel(icon:&IconReference,cancel:&Cancellation)->Result<DecodedIcon,Error>{
    registry::Registry::new(http::CurlTransport).icon(icon,cancel)
}
pub fn review_download(release:&Release)->Result<ReviewedVsix,Error>{review_download_with_cancel(release,&Cancellation::default())}
pub fn review_download_with_cancel(release:&Release,cancel:&Cancellation)->Result<ReviewedVsix,Error>{
    registry::Registry::new(http::CurlTransport).review_download(release,cancel)
}
pub fn review_local(path:&Path)->Result<ReviewedVsix,Error>{review_local_with_cancel(path,&Cancellation::default())}
pub fn review_local_with_cancel(path:&Path,cancel:&Cancellation)->Result<ReviewedVsix,Error>{
    let bytes=store::read_local(path,cancel)?;
    let source=path.to_str().filter(|s|!s.chars().any(char::is_control))
        .ok_or(Error::Invalid("local VSIX path cannot be reviewed exactly"))?;
    let source=bounded_label(source,8192)?;
    archive::review(bytes,format!("Local VSIX: {source}"),None,cancel)
}
/// Explicit read-only inventory of the dedicated FE Code store. No profile
/// discovery, network traffic, manifest execution or directory creation.
pub fn list_installed(store:&Store,cancel:&Cancellation)->Result<ManagedInventory,Error>{
    store::list_installed(store,cancel)
}
/// Read-only exact selection review for an FE-managed package with a
/// recorded local receipt. The caller must ensure no host is using it.
pub fn review_removal(store:&Store,entry:&ManagedEntry,cancel:&Cancellation)->Result<RemovalReview,Error>{
    store::review_removal(store,entry,cancel)
}
/// Move the reviewed package directory to its exclusive retained backup.
/// No recursive deletion, extension shutdown, activation or restore occurs.
pub fn remove_reviewed(store:&Store,review:&RemovalReview,confirmed:bool)->Result<Removed,Error>{
    if !confirmed{return Err(Error::RemovalConfirmationRequired);}
    store::remove_reviewed(store,review)
}
pub fn install(store:&Store,review:&ReviewedVsix,confirmed:bool)->Result<Installed,Error>{
    if !confirmed{return Err(Error::ConfirmationRequired);}
    store::install(store,review)
}
// Keep path type used by platform adapter public data.
pub(crate) fn installed_paths(root:PathBuf)->Installed{Installed{manifest:root.join("package.json"),root}}
