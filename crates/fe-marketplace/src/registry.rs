//! Typed public Open VSX discovery, exact universal releases and files.
//! Official API: https://github.com/eclipse-openvsx/openvsx/wiki/Registry-API
//! and https://open-vsx.org/swagger-ui/index.html.
use super::*;
use serde::Deserialize;
use std::collections::HashSet;
use url::Url;

pub const PAGE_SIZE:u32=20;
const MAX_JSON:usize=4*1024*1024;
const MAX_REDIRECTS:usize=3;
const REGISTRY:&str="open-vsx.org";
const CDN:&str="openvsx.eclipsecontent.org";

pub struct Response{
    pub status:u16,
    pub location:Option<String>,
    pub body:Vec<u8>,
}
/// Bounded transport interface for deterministic protocol/fixture tests.
/// High-level requests validate every destination even with a mock.
pub trait Transport{
    fn get(&self,url:&Url,limit:usize,cancel:&Cancellation)->Result<Response,Error>;
}
pub struct Registry<T>{transport:T}
impl<T:Transport> Registry<T>{pub fn new(transport:T)->Self{Self{transport}}}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct SearchEntry{
    pub id:ExtensionId,pub version:String,pub display_name:String,pub description:String,
    pub download_count:u64,pub verified:bool,
    /// Advertised, exact-release PNG capability only; arbitrary and unsafe
    /// icon URLs are never passed to the transport.
    pub icon:Option<IconReference>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct SearchPage{pub entries:Vec<SearchEntry>,pub total:u64,pub offset:u32}
#[derive(Debug,Clone)]
pub struct Release{
    pub id:ExtensionId,pub version:String,pub display_name:String,pub description:String,
    pub license:Option<String>,pub verified:bool,
    // URLs are private and validated against this exact release again at use.
    download:Url, checksum:Option<Url>, reviewed_license:Option<String>,
    readme:AssetSlot,changelog:AssetSlot,icon:AssetSlot,
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct RawEntry{
    namespace:String,name:String,version:String,
    #[serde(default)] display_name:Option<String>,
    #[serde(default)] description:Option<String>,
    #[serde(default)] download_count:u64,
    #[serde(default)] verified:bool,
}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct RawSearch{extensions:Vec<RawSearchEntry>,offset:u64,total_size:u64}
#[derive(Deserialize)]
struct RawSearchEntry{
    #[serde(flatten)] entry:RawEntry,
    #[serde(default)] files:Option<RawSearchFiles>,
}
#[derive(Deserialize)]
struct RawSearchFiles{#[serde(default)] icon:Option<String>}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct RawRelease{
    #[serde(flatten)] entry:RawEntry,
    target_platform:String,
    license:Option<String>,
    files:RawFiles,
}
#[derive(Deserialize)]
struct RawFiles{download:String,sha256:Option<String>,readme:Option<String>,changelog:Option<String>,icon:Option<String>}

#[derive(Debug,Clone,PartialEq,Eq)]
struct OfficialFile{
    id:ExtensionId,version:String,relative:Vec<String>,url:Url,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct IconReference(OfficialFile);
impl IconReference{
    pub fn id(&self)->&ExtensionId{&self.0.id}
    pub fn version(&self)->&str{&self.0.version}
}
#[derive(Debug,Clone)]
enum AssetSlot{Missing,Rejected,Allowed(OfficialFile)}
#[derive(Clone,Copy)]
enum FileKind{Text,Icon}

fn api(parts:&[&str])->Url{
    let mut u=Url::parse("https://open-vsx.org/").expect("fixed Open VSX origin");
    u.path_segments_mut().expect("known hierarchical URL").pop_if_empty().extend(parts);
    u
}
fn https_origin(url:&Url,host:&str)->bool{
    url.scheme()=="https"&&url.host_str()==Some(host)&&url.port().is_none()
        &&url.username().is_empty()&&url.password().is_none()&&url.fragment().is_none()
}
fn checked_artifact(url:&Url,id:&ExtensionId,version:&str,suffix:&str)->bool{
    if url.query().is_some()||!(https_origin(url,REGISTRY)||https_origin(url,CDN)){return false;}
    let Some(path)=url.path().strip_prefix('/')else{return false;};
    let parts:Vec<&str>=path.split('/').collect();
    let exact_name=|file:&str|{
        let Some(prefix)=file.strip_suffix(&format!("-{version}.{suffix}"))else{return false;};
        prefix.eq_ignore_ascii_case(&id.display())
    };
    let expected=|ns:&str,name:&str,v:&str,file:&str|{
        ns.eq_ignore_ascii_case(id.namespace()) && name.eq_ignore_ascii_case(id.name()) && v==version && exact_name(file)
    };
    match (url.host_str(),parts.as_slice()){
        (Some(REGISTRY),["api",ns,name,v,"file",file])=>expected(ns,name,v,file),
        (Some(REGISTRY),["api",ns,name,"universal",v,"file",file])=>expected(ns,name,v,file),
        (Some(CDN),[ns,name,v,file])=>expected(ns,name,v,file),
        _=>false,
    }
}
fn artifact(raw:&str,id:&ExtensionId,version:&str,suffix:&str)->Result<Url,Error>{
    let url=Url::parse(raw).map_err(|_|Error::Invalid("artifact URL"))?;
    if !checked_artifact(&url,id,version,suffix)||!https_origin(&url,REGISTRY){
        return Err(Error::Invalid("artifact URL does not name exact Open VSX release"));
    }
    Ok(url)
}
/// Validate an exact official registry/CDN file, including the selected
/// namespace/name/version and complete portable relative path. Never
/// interpret URL escapes, arbitrary query/fragment or a remote embed.
fn official_relative(url:&Url,id:&ExtensionId,version:&str)->Option<Vec<String>>{
    if url.query().is_some()||!(https_origin(url,REGISTRY)||https_origin(url,CDN)){return None;}
    let parts:Vec<&str>=url.path().strip_prefix('/')?.split('/').collect();
    let (ns,name,v,tail)=match (url.host_str(),parts.as_slice()){
        (Some(REGISTRY),["api",ns,name,"universal",v,"file",tail @ ..])=>(*ns,*name,*v,tail),
        (Some(REGISTRY),["api",ns,name,v,"file",tail @ ..])=>(*ns,*name,*v,tail),
        (Some(CDN),[ns,name,v,tail @ ..])=>(*ns,*name,*v,tail),
        _=>return None,
    };
    if !ns.eq_ignore_ascii_case(id.namespace())||!name.eq_ignore_ascii_case(id.name())||v!=version
        ||tail.is_empty()||tail.len()>8||tail.iter().map(|segment|segment.len()).sum::<usize>()>512{return None;}
    if tail.iter().any(|segment|segment.is_empty()||*segment=="."||*segment==".."
        ||segment.len()>128||segment.starts_with('.')||segment.ends_with('.')
        ||!segment.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))){return None;}
    Some(tail.iter().map(|segment|(*segment).to_owned()).collect())
}
fn optional_asset(raw:Option<&str>,id:&ExtensionId,version:&str,kind:FileKind)->AssetSlot{
    let Some(raw)=raw else{return AssetSlot::Missing;};
    let Some(url)=Url::parse(raw).ok() else{return AssetSlot::Rejected;};
    let Some(relative)=official_relative(&url,id,version) else{return AssetSlot::Rejected;};
    let file=relative.last().expect("nonempty checked relative path").to_ascii_lowercase();
    let allowed=match kind{
        FileKind::Icon=>file.ends_with(".png"),
        FileKind::Text=>file.ends_with(".md")||file.ends_with(".markdown")||file.ends_with(".txt")||matches!(file.as_str(),"readme"|"changelog"),
    };
    if !allowed{return AssetSlot::Rejected;}
    AssetSlot::Allowed(OfficialFile{id:id.clone(),version:version.to_owned(),relative,url})
}
fn slot_belongs(slot:&AssetSlot,id:&ExtensionId,version:&str)->bool{
    match slot{AssetSlot::Allowed(file)=>&file.id==id&&file.version==version,_=>true}
}

impl RawEntry{
    fn checked(self)->Result<SearchEntry,Error>{
        let id=ExtensionId::new(&self.namespace,&self.name)?;
        Ok(SearchEntry{version:version(&self.version)?,
            display_name:bounded_label(self.display_name.as_deref().unwrap_or(id.name()),512)?,
            description:bounded_label(self.description.as_deref().unwrap_or(""),4096)?,
            download_count:self.download_count,verified:self.verified,id,icon:None})
    }
}
impl<T:Transport> Registry<T>{
    fn get_checked(&self,mut url:Url,limit:usize,cancel:&Cancellation,
        allowed:impl Fn(&Url)->bool)->Result<Vec<u8>,Error>{
        for _ in 0..=MAX_REDIRECTS{
            cancel.check()?;
            if !allowed(&url){return Err(Error::Invalid("unapproved registry URL or redirect"));}
            let response=self.transport.get(&url,limit,cancel)?;
            cancel.check()?;
            if response.body.len()>limit{return Err(Error::Invalid("response byte limit"));}
            match response.status{
                200=>return Ok(response.body),
                301|302|303|307|308=>{
                    let loc=response.location.ok_or(Error::Invalid("redirect is missing Location"))?;
                    if loc.len()>4096||loc.chars().any(char::is_control){return Err(Error::Invalid("redirect location"));}
                    url=url.join(&loc).map_err(|_|Error::Invalid("redirect URL"))?;
                }
                code=>return Err(Error::Http(code)),
            }
        }
        Err(Error::Invalid("registry redirect limit"))
    }
    fn json(&self,url:Url,cancel:&Cancellation)->Result<Vec<u8>,Error>{
        let exact=url.clone();
        self.get_checked(url,MAX_JSON,cancel,|u|https_origin(u,REGISTRY)&&u==&exact)
    }
    pub fn search(&self,query:&str,offset:u32,cancel:&Cancellation)->Result<SearchPage,Error>{
        let query=query.trim();
        if query.len()>256||query.chars().any(char::is_control)||offset>10_000{return Err(Error::Invalid("search limits"));}
        let mut url=api(&["api","-","search"]);
        url.query_pairs_mut().append_pair("query",query).append_pair("targetPlatform","universal")
            .append_pair("size",&PAGE_SIZE.to_string()).append_pair("offset",&offset.to_string());
        let raw:RawSearch=serde_json::from_slice(&self.json(url,cancel)?)?;
        if raw.extensions.len()>PAGE_SIZE as usize||raw.offset!=u64::from(offset)
            || raw.total_size<raw.offset+raw.extensions.len() as u64{
            return Err(Error::Invalid("search pagination response"));
        }
        let mut ids=HashSet::new();
        let mut entries=Vec::new();
        for raw_entry in raw.extensions{
            let mut entry=raw_entry.entry.checked()?;
            if !ids.insert(entry.id.clone()){return Err(Error::Invalid("duplicate registry search identity"));}
            if let AssetSlot::Allowed(file)=optional_asset(raw_entry.files.as_ref().and_then(|files|files.icon.as_deref()),
                &entry.id,&entry.version,FileKind::Icon){entry.icon=Some(IconReference(file));}
            entries.push(entry);
        }
        Ok(SearchPage{entries,total:raw.total_size,offset})
    }
    pub fn release(&self,id:&ExtensionId,exact:&str,cancel:&Cancellation)->Result<Release,Error>{
        let exact=version(exact)?;
        let url=api(&["api",id.namespace(),id.name(),"universal",&exact]);
        let raw:RawRelease=serde_json::from_slice(&self.json(url,cancel)?)?;
        let entry=raw.entry.checked()?;
        if &entry.id!=id||entry.version!=exact||raw.target_platform!="universal"{
            return Err(Error::Invalid("registry release identity/platform mismatch"));
        }
        let license=raw.license.map(|s|bounded_label(&s,1024)).transpose()?;
        let download=artifact(&raw.files.download,id,&exact,"vsix")?;
        let checksum=raw.files.sha256.as_deref().map(|s|artifact(s,id,&exact,"sha256")).transpose()?;
        let readme=optional_asset(raw.files.readme.as_deref(),id,&exact,FileKind::Text);
        let changelog=optional_asset(raw.files.changelog.as_deref(),id,&exact,FileKind::Text);
        let icon=optional_asset(raw.files.icon.as_deref(),id,&exact,FileKind::Icon);
        Ok(Release{id:entry.id,version:exact,display_name:entry.display_name,description:entry.description,
            reviewed_license:license.clone(),license,verified:entry.verified,download,checksum,readme,changelog,icon})
    }
    fn exact_file(&self,file:&OfficialFile,limit:usize,cancel:&Cancellation)->Result<Vec<u8>,Error>{
        self.get_checked(file.url.clone(),limit,cancel,|url|
            official_relative(url,&file.id,&file.version).is_some_and(|relative|relative==file.relative))
    }
    fn optional_file<U>(&self,slot:&AssetSlot,limit:usize,decode:impl FnOnce(Vec<u8>)->Result<U,Error>,
        cancel:&Cancellation)->Result<Asset<U>,Error>{
        cancel.check()?;
        match slot{
            AssetSlot::Missing=>Ok(Asset::NotAdvertised),
            AssetSlot::Rejected=>Ok(Asset::Unavailable("Unsupported or unsafe advertised asset path/type".into())),
            AssetSlot::Allowed(file)=>{
                let result=self.exact_file(file,limit,cancel).and_then(decode);
                cancel.check()?;
                match result{
                    Ok(value)=>Ok(Asset::Ready(value)),
                    Err(Error::Cancelled)=>Err(Error::Cancelled),
                    Err(error)=>Ok(Asset::Unavailable(error.to_string())),
                }
            }
        }
    }
    /// All files were advertised by this exact selected release. None of
    /// the contents can trigger another request or execute in this crate.
    pub fn release_assets(&self,release:&Release,cancel:&Cancellation)->Result<ReleaseAssets,Error>{
        if ![&release.readme,&release.changelog,&release.icon].into_iter().all(|slot|slot_belongs(slot,&release.id,&release.version)){
            return Err(Error::Invalid("selected asset release identity changed"));
        }
        let readme=self.optional_file(&release.readme,assets::MAX_TEXT_BYTES,assets::text,cancel)?;
        let changelog=self.optional_file(&release.changelog,assets::MAX_TEXT_BYTES,assets::text,cancel)?;
        let icon=self.optional_file(&release.icon,assets::MAX_ICON_BYTES,assets::icon,cancel)?;
        Ok(ReleaseAssets{readme,changelog,icon})
    }
    /// A typed PNG reference created only from exact registry metadata.
    pub fn icon(&self,icon:&IconReference,cancel:&Cancellation)->Result<DecodedIcon,Error>{
        let bytes=self.exact_file(&icon.0,assets::MAX_ICON_BYTES,cancel)?;
        let decoded=assets::icon(bytes)?;
        cancel.check()?;Ok(decoded)
    }
    pub fn review_download(&self,release:&Release,cancel:&Cancellation)->Result<ReviewedVsix,Error>{
        if release.license!=release.reviewed_license{return Err(Error::Invalid("reviewed registry license changed"));}
        let checksum=if let Some(url)=&release.checksum{
            let body=self.get_checked(url.clone(),512,cancel,|u|checked_artifact(u,&release.id,&release.version,"sha256"))?;
            let text=std::str::from_utf8(&body).map_err(|_|Error::Invalid("registry digest"))?;
            let mut words=text.split_ascii_whitespace();
            let digest=words.next().filter(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit()))
                .ok_or(Error::Invalid("registry digest"))?;
            if let Some(name)=words.next(){
                if !name.trim_start_matches('*').strip_suffix(&format!("-{}.vsix",release.version))
                    .is_some_and(|prefix|prefix.eq_ignore_ascii_case(&release.id.display()))||words.next().is_some(){
                    return Err(Error::Invalid("registry digest filename"));
                }
            }
            Some(digest.to_ascii_lowercase())
        }else{None};
        let bytes=self.get_checked(release.download.clone(),MAX_ARCHIVE_BYTES,cancel,
            |u|checked_artifact(u,&release.id,&release.version,"vsix"))?;
        if checksum.as_ref().is_some_and(|expected|&digest(&bytes)!=expected){return Err(Error::ChecksumMismatch);}
        let source=format!("Open VSX: {} {}",release.id.display(),release.version);
        archive::review(bytes,source,Some((release,checksum.is_some())),cancel)
    }
}
