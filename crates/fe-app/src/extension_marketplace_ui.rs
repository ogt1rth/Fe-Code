//! Native Open VSX catalog and explicit inert VSIX review/install.
//! Layout adapts the pinned Code OSS extensionsViewlet.css and extension.css
//! (Microsoft MIT, docs/parity/CODE-OSS-LICENSE.txt). Opening Extensions
//! intentionally opens Open VSX; the default Explorer startup has no
//! network request. No activation, impersonation or remote image fetches.
//! Central extension editor and contribution-list geometry also adapt RSCode
//! (Artur Rok), dafea1fcdf7d9282d90fbd74d361bcbfd6827402,
//! native/crates/app/src/workbench/{extension_editor,extension_features}.rs.
//! Apache-2.0 and Code-OSS MIT: docs/parity/rscode-reference/{LICENSE,NOTICE}.txt.
//! Fe changes: native egui layout, bounded literal Markdown, exact reviewed
//! package generations, inert contribution inventory and narrow-width scrolling.
use super::{compact_section_header, menu_row, short, toolbar_icon_at};
use crate::{theme_ui::{self,ButtonKind,PaintPalette},workbench_icons};
use eframe::egui;
use fe_marketplace::{Asset,Cancellation,DecodedIcon,Error,ExtensionId,IconReference,InstalledSource,ManagedEntry,ManagedInventory,ManagedProvenance,
    Release,ReleaseAssets,RemovalReview,Removed,ReviewedVsix,SearchEntry,SearchPage,Store,PAGE_SIZE};
#[path="extension_markdown.rs"]
mod markdown;
use std::{collections::VecDeque,path::PathBuf,sync::{Arc,mpsc::{self,Receiver,TryRecvError}},thread,time::{Duration,Instant}};

const POLL:Duration=Duration::from_millis(50);
// Pinned extensionsViewlet.ts triggerSearch: nonempty 500ms, empty 0ms.
const SEARCH_DEBOUNCE:Duration=Duration::from_millis(500);
const MAX_CACHED_PAGES:usize=8;
const MAX_ICON_CACHE:usize=32;
const MAX_ICON_WORKERS:usize=2;
const MAX_KNOWN_ENTRIES:usize=1024;
const ROW_HEIGHT:f32=62.;

struct Prepared {
    package:ReviewedVsix,
    store:Store,
    source:InstalledSource,
}
struct PreparedRemoval {
    store:Store,
    review:RemovalReview,
}
struct RemovedReceipt {
    id:ExtensionId,
    version:String,
    paths:Removed,
}
#[derive(Clone)]
struct ReleaseDetails {
    id:ExtensionId, version:String, display_name:String, description:String,
    license:Option<String>, verified:bool,
    // Only an actual validated release grants download authority.
    package:Option<Release>,
}
impl From<Release> for ReleaseDetails {
    fn from(release:Release)->Self{
        Self{id:release.id.clone(),version:release.version.clone(),display_name:release.display_name.clone(),
            description:release.description.clone(),license:release.license.clone(),verified:release.verified,package:Some(release)}
    }
}
#[derive(Clone)]
struct LocalDetails { id:ExtensionId, version:String, license:Option<String> }
#[derive(Clone)]
struct InstalledMetadata {
    id:ExtensionId,version:String,display_name:String,description:String,
    engine:String,has_main:bool,contributions:usize,features:Arc<FeatureInventory>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
enum DetailPage{Details,Features,Changelog}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
enum FeatureKind{Keybindings,Languages,Snippets,Themes}
impl FeatureKind{
    const ALL:[Self;4]=[Self::Keybindings,Self::Languages,Self::Snippets,Self::Themes];
    fn label(self)->&'static str{
        match self{Self::Keybindings=>"Declared Keybindings",Self::Languages=>"Programming Languages",Self::Snippets=>"Declared Snippets",Self::Themes=>"Themes"}
    }
}
struct FeatureRow{kind:FeatureKind,name:String,detail:String}
#[derive(Default)]
struct FeatureInventory{rows:Vec<FeatureRow>,truncated:bool}
const FEATURE_ROWS_PER_KIND:usize=32;
fn feature_text(raw:&str)->(String,bool){
    let mut chars=raw.chars();let text:String=chars.by_ref().take(160).map(|c|{
        if c.is_control()||matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){'�'}else{c}
    }).collect();
    let truncated=chars.next().is_some();
    (if truncated{format!("{text}…")}else{text},truncated)
}
impl FeatureInventory{
    fn add(&mut self,kind:FeatureKind,name:&str,detail:&str){
        if self.rows.iter().filter(|row|row.kind==kind).count()>=FEATURE_ROWS_PER_KIND{self.truncated=true;return;}
        let (name,short_name)=feature_text(name);let (detail,short_detail)=feature_text(detail);
        self.truncated|=short_name||short_detail;
        self.rows.push(FeatureRow{kind,name,detail});
    }
    fn has(&self,kind:FeatureKind)->bool{self.rows.iter().any(|row|row.kind==kind)}
    fn from_manifest(manifest:&fe_extensions::Manifest)->Self{
        let mut inventory=Self::default();
        let platform=if cfg!(target_os="macos"){fe_extensions::Platform::Mac}else if cfg!(target_os="windows"){fe_extensions::Platform::Windows}else{fe_extensions::Platform::Linux};
        for binding in &manifest.keybindings{
            inventory.add(FeatureKind::Keybindings,&binding.command,binding.key_for(platform).unwrap_or("No declared key for this platform"));
        }
        for language in &manifest.languages{
            let detail=language.aliases.first().map(String::as_str).or_else(||language.extensions.first().map(String::as_str)).unwrap_or("Language ID declared");
            inventory.add(FeatureKind::Languages,&language.id,detail);
        }
        for snippet in &manifest.snippets{
            inventory.add(FeatureKind::Snippets,snippet.language.as_deref().unwrap_or("All languages"),&snippet.path);
        }
        for theme in &manifest.themes{
            inventory.add(FeatureKind::Themes,theme.label.as_deref().or(theme.id.as_deref()).unwrap_or("Unnamed theme"),&theme.path);
        }
        inventory
    }
}
struct DetailEditor {
    generation:u64, title:String, entry:Option<SearchEntry>,
    local:Option<LocalDetails>, installed:Option<ManagedEntry>,
    installed_metadata:Option<InstalledMetadata>, visible:bool,page:DetailPage,
    feature_kind:Option<FeatureKind>,nav_offset:f32,
}
struct ParsedAssets{
    readme:Asset<markdown::MarkdownDoc>,
    changelog:Asset<markdown::MarkdownDoc>,
    icon:Asset<DecodedIcon>,
}
#[derive(Clone,Debug,PartialEq,Eq)]
struct AssetIdentity {generation:u64,id:ExtensionId,version:String}
struct DetailAssets{
    identity:AssetIdentity,
    readme:Asset<markdown::MarkdownDoc>,
    changelog:Asset<markdown::MarkdownDoc>,
    icon:Asset<()>,
}
#[cfg(test)]
type FixtureAssetsReader = Box<dyn FnOnce(&Cancellation) -> Result<ReleaseAssets, Error> + Send>;
enum AssetSource{
    Registry(Box<Release>),
    #[cfg(test)]
    Fixture(FixtureAssetsReader),
}
struct PendingAssets{identity:AssetIdentity,source:AssetSource}
struct AssetJob{
    identity:AssetIdentity,
    cancel:Cancellation,
    replies:Receiver<Result<ParsedAssets,String>>,
}
struct RowIconJob{
    reference:IconReference,
    cancel:Cancellation,
    replies:Receiver<Option<DecodedIcon>>,
}
struct CachedIcon{
    id:ExtensionId,version:String,texture:Option<egui::TextureHandle>,
}
#[derive(Clone,Copy)]
struct IconVisual{
    texture:egui::TextureId,
    dimensions:egui::Vec2,
}
struct PendingRelease { generation:u64, entry:SearchEntry }
struct PendingInstalled { generation:u64, entry:ManagedEntry }
struct InventorySnapshot {
    location:PathBuf,
    rejected:usize,
}
/// Inert, explicit inspection intent. The parent inventory rejects a
/// different package identity/version even if this pathname was replaced.
pub(super) struct InspectSelection {
    pub path:PathBuf,
    pub id:String,
    pub version:String,
}
enum Reply {
    Search{query:String,page:SearchPage},
    Release{generation:u64,details:Box<ReleaseDetails>},
    InstalledDetail{generation:u64,metadata:InstalledMetadata},
    Review(Prepared),
    Installed(ManagedEntry),
    Inventory{location:PathBuf,inventory:ManagedInventory},
    RemovalReview(PreparedRemoval),
    Removed(RemovedReceipt),
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum JobKind { Search, Release, InstalledDetail, Review, Inventory, Install, RemovalReview, Remove }
struct Job {
    replies:Receiver<Result<Reply,String>>,
    cancel:Option<Cancellation>,
    kind:JobKind,
}
struct PendingSearch {
    query:String,
    offset:u32,
    due:Instant,
    force:bool,
}
type SearchFn=dyn Fn(&str,u32,&Cancellation)->Result<SearchPage,Error>+Send+Sync;
#[derive(Clone)]
struct SearchProvider(Arc<SearchFn>);
impl Default for SearchProvider {
    fn default()->Self{
        #[cfg(not(test))]
        {Self(Arc::new(fe_marketplace::search_with_cancel))}
        #[cfg(test)]
        // Native workbench tests use the exact scheduler/worker with an
        // inert synthetic transport; public metadata has a separate opt-in
        // backend smoke test. Opening Extensions in a test never uses user
        // network or profiles.
        {Self(Arc::new(|_,offset,_|Ok(SearchPage{entries:vec![],total:0,offset})))}
    }
}

type ReleaseFn=dyn Fn(&SearchEntry,&Cancellation)->Result<ReleaseDetails,Error>+Send+Sync;
#[derive(Clone)]
struct ReleaseProvider(Arc<ReleaseFn>);
impl Default for ReleaseProvider{
    fn default()->Self{
        #[cfg(not(test))]
        {Self(Arc::new(|entry,token|fe_marketplace::release_with_cancel(&entry.id,&entry.version,token).map(ReleaseDetails::from)))}
        #[cfg(test)]
        {Self(Arc::new(|entry,_|Ok(ReleaseDetails{id:entry.id.clone(),version:entry.version.clone(),
            display_name:entry.display_name.clone(),description:entry.description.clone(),license:Some("MIT".into()),
            verified:entry.verified,package:None})))}
    }
}
/// A single serialized background request and one exact reviewed package.
/// Opening the view intentionally displays Open VSX public metadata, while
/// installed inventory, downloads, package writes and activation remain
/// separately controlled. No user profile enumeration or remote icons.
#[derive(Default)]
pub(super) struct MarketplacePanel {
    query:String,
    opened:bool,
    capture_only:bool,
    observed_query:String,
    pending_search:Option<PendingSearch>,
    search_provider:SearchProvider,
    cache:VecDeque<(String,SearchPage)>,
    results:Option<(String,SearchPage)>,
    release:Option<ReleaseDetails>,
    release_provider:ReleaseProvider,
    editor:Option<DetailEditor>,
    next_editor_generation:u64,
    pending_release:Option<PendingRelease>,
    pending_installed:Option<PendingInstalled>,
    detail_error:Option<String>,
    detail_assets:Option<DetailAssets>,
    asset_job:Option<AssetJob>,
    pending_assets:Option<PendingAssets>,
    icon_cache:VecDeque<CachedIcon>,
    icon_jobs:Vec<RowIconJob>,
    review:Option<Prepared>,
    removal:Option<PreparedRemoval>,
    last_removed:Option<RemovedReceipt>,
    removal_error:Option<String>,
    job:Option<Job>,
    status:Option<String>,
    installed:Vec<ManagedEntry>,
    inventory:Option<InventorySnapshot>,
    inspect:Option<InspectSelection>,
}
impl Drop for MarketplacePanel {
    fn drop(&mut self){
        if let Some(token)=self.job.as_ref().and_then(|j|j.cancel.as_ref()){token.cancel();}
        if let Some(job)=&self.asset_job{job.cancel.cancel();}
        for job in &self.icon_jobs{job.cancel.cancel();}
        // A confirmed publication is atomic and not canceled halfway through.
    }
}

impl MarketplacePanel {
    fn idle(&self)->bool{!self.capture_only&&self.job.is_none()&&self.review.is_none()&&self.removal.is_none()}
    /// Local inventory and host review may not start while a package's
    /// confirmed move or an exact removal review is outstanding.
    pub(super) fn blocks_manifest_actions(&self)->bool{
        self.removal.is_some()||self.job.as_ref().is_some_and(|job|matches!(job.kind,JobKind::RemovalReview|JobKind::Remove))
    }
    pub(super) fn can_request(&self)->bool{self.idle()}
    #[cfg(target_os="macos")]
    pub(super) fn menu_blocks_actions(&self)->bool {
        self.review.is_some() || self.removal.is_some() || self.job.as_ref().is_some_and(|job|matches!(job.kind,JobKind::RemovalReview|JobKind::Remove))
    }

    pub(super) fn refresh(&mut self,ctx:&egui::Context){self.begin_inventory(None,ctx);}
    pub(super) fn choose_vsix(&mut self,ctx:&egui::Context){
        if !self.idle(){return;}
        if let Some(path)=rfd::FileDialog::new().set_title("Review selected VSIX package (not yet installed)")
            .add_filter("VSIX extension",&["vsix"]).pick_file(){
            self.begin_local(path,None,ctx);
        }
    }
    fn spawn(&mut self,ctx:&egui::Context,kind:JobKind,label:&str,cancellable:bool,
        operation:impl FnOnce(&Cancellation)->Result<Reply,Error>+Send+'static)->bool{
        if self.job.is_some(){return false;}
        let (tx,rx)=mpsc::sync_channel(1);
        let token=Cancellation::default();
        let worker_token=token.clone();
        let ctx=ctx.clone();
        match thread::Builder::new().name("fe-open-vsx".into()).spawn(move||{
            let result=operation(&worker_token).map_err(|e|e.to_string());
            let _=tx.send(result);ctx.request_repaint();
        }){
            Ok(_)=>{
                self.job=Some(Job{replies:rx,cancel:cancellable.then_some(token),kind});
                self.status=Some(label.to_owned());
                true
            }
            Err(e)=>{self.status=Some(format!("Could not start marketplace worker: {e}"));false}
        }
    }
    fn asset_matches(&self,identity:&AssetIdentity)->bool{
        self.editor.as_ref().and_then(|editor|editor.entry.as_ref().map(|entry|(editor,entry)))
            .is_some_and(|(editor,entry)|editor.generation==identity.generation&&entry.id==identity.id&&entry.version==identity.version)
    }
    fn selected_assets(&self)->Option<&DetailAssets>{
        self.detail_assets.as_ref().filter(|assets|self.asset_matches(&assets.identity))
    }
    fn selected_assets_loading(&self)->bool{
        self.pending_assets.as_ref().is_some_and(|pending|self.asset_matches(&pending.identity))
            ||self.asset_job.as_ref().is_some_and(|job|!job.cancel.is_cancelled()&&self.asset_matches(&job.identity))
    }
    fn cancel_assets(&mut self){
        // Keep even a canceled worker in its slot until the result is
        // drained. Rapid tab/selection changes cannot fan out more workers.
        if let Some(job)=&self.asset_job{job.cancel.cancel();}
        self.pending_assets=None;
        self.detail_assets=None;
    }
    fn begin_assets(&mut self,generation:u64,release:Release,ctx:&egui::Context){
        let identity=AssetIdentity{generation,id:release.id.clone(),version:release.version.clone()};
        self.queue_assets(PendingAssets{identity,source:AssetSource::Registry(Box::new(release))},ctx);
    }
    fn queue_assets(&mut self,pending:PendingAssets,ctx:&egui::Context){
        if self.capture_only||!self.asset_matches(&pending.identity){return;}
        self.cancel_assets();
        self.pending_assets=Some(pending);
        self.drive_assets(ctx);
    }
    fn drive_assets(&mut self,ctx:&egui::Context){
        if self.asset_job.is_some(){return;}
        let Some(PendingAssets{identity,source})=self.pending_assets.take() else{return;};
        if self.capture_only||!self.asset_matches(&identity){return;}
        let (tx,rx)=mpsc::sync_channel(1);let cancel=Cancellation::default();let token=cancel.clone();let ctx=ctx.clone();
        let started=thread::Builder::new().name("fe-extension-assets".into()).spawn(move||{
            let assets=match source{
                AssetSource::Registry(release)=>{
                    #[cfg(not(test))]
                    {fe_marketplace::release_assets_with_cancel(&release,&token)}
                    #[cfg(test)]
                    {drop(release);Err(Error::Unsupported("Network forbidden in native fixture"))}
                }
                #[cfg(test)]
                AssetSource::Fixture(read)=>read(&token),
            };
            let result=assets.map(|ReleaseAssets{readme,changelog,icon}|{
                fn parsed(asset:Asset<String>)->Asset<markdown::MarkdownDoc>{
                    match asset{Asset::Ready(text)=>Asset::Ready(markdown::parse(&text)),Asset::NotAdvertised=>Asset::NotAdvertised,
                        Asset::Unavailable(error)=>Asset::Unavailable(error)}
                }
                ParsedAssets{readme:parsed(readme),changelog:parsed(changelog),icon}
            }).map_err(|error|error.to_string());
            let _=tx.send(result);ctx.request_repaint();
        });
        if started.is_ok(){self.asset_job=Some(AssetJob{identity,cancel,replies:rx});}
        else{self.detail_assets=Some(DetailAssets{identity,readme:Asset::Unavailable("Could not start asset worker".into()),
            changelog:Asset::NotAdvertised,icon:Asset::NotAdvertised});}
    }
    fn icon_visual(&self,id:&ExtensionId,version:&str)->Option<IconVisual>{
        let texture=self.icon_cache.iter().find(|item|&item.id==id&&item.version==version)?.texture.as_ref()?;
        Some(IconVisual{texture:texture.id(),dimensions:texture.size_vec2()})
    }
    fn cached_icon(&self,id:&ExtensionId,version:&str)->bool{
        self.icon_cache.iter().any(|item|&item.id==id&&item.version==version)
    }
    fn cache_icon(&mut self,id:ExtensionId,version:String,image:Option<DecodedIcon>,ctx:&egui::Context){
        if image.is_none()&&self.icon_visual(&id,&version).is_some(){return;}
        let texture=image.map(|image|ctx.load_texture(format!("fe-extension-icon-{}-{version}",id.display()),
            egui::ColorImage::from_rgba_unmultiplied([image.width as usize,image.height as usize],&image.rgba),
            egui::TextureOptions::LINEAR));
        self.icon_cache.retain(|old|old.id!=id||old.version!=version);
        if self.icon_cache.len()>=MAX_ICON_CACHE{self.icon_cache.pop_front();}
        self.icon_cache.push_back(CachedIcon{id,version,texture});
    }
    fn poll_assets(&mut self,ctx:&egui::Context){
        let Some(job)=self.asset_job.as_ref() else{self.drive_assets(ctx);return;};
        let result=match job.replies.try_recv(){
            Ok(result)=>result,
            Err(TryRecvError::Empty)=>{ctx.request_repaint_after(POLL);return;}
            Err(TryRecvError::Disconnected)=>Err("Selected release asset worker stopped".into()),
        };
        let job=self.asset_job.take().expect("asset receiver was polled");
        let identity=job.identity;
        if !job.cancel.is_cancelled()&&self.asset_matches(&identity){
            self.detail_assets=Some(match result{
                Ok(ParsedAssets{readme,changelog,icon})=>{
                    let icon=match icon{
                        Asset::Ready(image)=>{self.cache_icon(identity.id.clone(),identity.version.clone(),Some(image),ctx);Asset::Ready(())}
                        Asset::NotAdvertised=>Asset::NotAdvertised,
                        Asset::Unavailable(error)=>Asset::Unavailable(error),
                    };
                    DetailAssets{identity,readme,changelog,icon}
                }
                // Failure of the entire request does not establish that a
                // changelog was advertised.
                Err(error)=>DetailAssets{identity,readme:Asset::Unavailable(error.clone()),changelog:Asset::NotAdvertised,icon:Asset::Unavailable(error)},
            });
        }
        self.drive_assets(ctx);
        ctx.request_repaint();
    }
    /// Lazy rows: only exact advertised PNG references for visible search
    /// rows are requested, at most two background workers at a time. A
    /// negative entry is cached too, preventing retry every paint.
    fn request_icons(&mut self,references:Vec<IconReference>,ctx:&egui::Context){
        if self.capture_only{return;}
        for reference in references{
            if self.icon_jobs.len()>=MAX_ICON_WORKERS{break;}
            if self.cached_icon(reference.id(),reference.version())
                ||self.icon_jobs.iter().any(|job|job.reference==reference){continue;}
            let (tx,rx)=mpsc::sync_channel(1);let cancel=Cancellation::default();
            let query=reference.clone();let token=cancel.clone();let ctx=ctx.clone();
            if thread::Builder::new().name("fe-extension-icon".into()).spawn(move||{
                let result=fe_marketplace::icon_with_cancel(&query,&token).ok();
                let _=tx.send(result);ctx.request_repaint();
            }).is_ok(){self.icon_jobs.push(RowIconJob{reference,cancel,replies:rx});}
        }
    }
    fn poll_icons(&mut self,ctx:&egui::Context){
        let mut index=0;
        while index<self.icon_jobs.len(){
            let result=match self.icon_jobs[index].replies.try_recv(){
                Ok(result)=>Some(result),
                Err(TryRecvError::Disconnected)=>Some(None),
                Err(TryRecvError::Empty)=>None,
            };
            if let Some(result)=result{
                let job=self.icon_jobs.swap_remove(index);
                if !job.cancel.is_cancelled(){self.cache_icon(job.reference.id().clone(),job.reference.version().to_owned(),result,ctx);}
                ctx.request_repaint();
            }else{index+=1;}
        }
        if !self.icon_jobs.is_empty(){ctx.request_repaint_after(POLL);}
    }
    fn search_input_enabled(&self)->bool{
        !self.capture_only&&self.review.is_none()&&!self.blocks_manifest_actions()&&!self.job.as_ref().is_some_and(|job|matches!(job.kind,JobKind::Review|JobKind::Install))
    }
    fn cancel_superseded_lookup(&mut self){
        if let Some(job)=self.job.as_ref().filter(|job|job.kind==JobKind::Search){
            if let Some(token)=&job.cancel{token.cancel();}
        }
    }
    fn cache_get(&mut self,query:&str,offset:u32)->Option<SearchPage>{
        let i=self.cache.iter().position(|(key,page)|key==query&&page.offset==offset)?;
        let entry=self.cache.remove(i)?;
        let page=entry.1.clone();self.cache.push_back(entry);Some(page)
    }
    fn cache_put(&mut self,query:String,page:SearchPage){
        self.cache.retain(|(key,old)|key!=&query||old.offset!=page.offset);
        if self.cache.len()>=MAX_CACHED_PAGES{self.cache.pop_front();}
        self.cache.push_back((query,page));
    }
    fn queue_search(&mut self,query:String,offset:u32,due:Instant,force:bool){
        // A new query supersedes old public metadata, never an explicit
        // package review or confirmed publication. The old result cannot
        // be accepted even when its response was already in the channel.
        self.cancel_superseded_lookup();
        for job in &self.icon_jobs{job.cancel.cancel();}
        // Sidebar search never changes the separately selected extension editor.
        if self.results.as_ref().is_some_and(|(key,_)|key!=&query){
            self.results=None;
        }
        self.pending_search=Some(PendingSearch{query,offset,due,force});
        self.status=Some("Searching Open VSX…".into());
    }
    fn observe_query(&mut self,now:Instant,submit_now:bool,ctx:&egui::Context){
        if self.capture_only{return;}
        let query=self.query.trim().to_owned();
        let changed=!self.opened||query!=self.observed_query;
        if changed{
            self.opened=true;self.observed_query=query.clone();
            let delay=if query.is_empty()||submit_now{Duration::ZERO}else{SEARCH_DEBOUNCE};
            self.queue_search(query,0,now+delay,false);
        }else if submit_now&&self.search_input_enabled(){
            let offset=self.results.as_ref().map_or(0,|(_,page)|page.offset);
            self.queue_search(query,offset,now,true);
        }
        self.drive_search(now,ctx);
    }
    /// Called only while the actual Extensions view is visible. A hidden
    /// view may finish an already intentional bounded request and cache it,
    /// but it never starts a deferred query or a new startup lookup.
    fn drive_search(&mut self,now:Instant,ctx:&egui::Context){
        let Some(pending)=self.pending_search.as_ref() else{return;};
        if !self.idle()||self.pending_release.is_some()||self.pending_installed.is_some(){return;}
        if pending.due>now{
            ctx.request_repaint_after(pending.due.saturating_duration_since(now));
            return;
        }
        let Some(PendingSearch{query,offset,force,..})=self.pending_search.take() else{return;};
        if !force{
            if let Some(page)=self.cache_get(&query,offset){
                self.status=Some(format!("{} matching universal extensions · Open VSX",page.total));
                self.results=Some((query,page));return;
            }
        }
        let provider=self.search_provider.clone();
        self.spawn(ctx,JobKind::Search,"Searching Open VSX…",true,move|token|{
            let page=(provider.0)(&query,offset,token)?;
            Ok(Reply::Search{query,page})
        });
    }
    fn request_page(&mut self,query:String,offset:u32,ctx:&egui::Context){
        if !self.idle()||self.pending_search.is_some(){return;}
        let now=Instant::now();self.queue_search(query,offset,now,false);self.drive_search(now,ctx);
    }
    fn can_select_release(&self)->bool{
        !self.capture_only&&self.review.is_none()&&!self.blocks_manifest_actions()&&self.pending_search.is_none()
            &&self.job.as_ref().is_none_or(|job|matches!(job.kind,JobKind::Release|JobKind::InstalledDetail))
    }
    fn new_editor(&mut self,title:String,entry:Option<SearchEntry>)->Option<u64>{
        let generation=self.next_editor_generation.checked_add(1)?;
        self.next_editor_generation=generation;
        self.cancel_assets();
        self.editor=Some(DetailEditor{generation,title,entry,local:None,installed:None,installed_metadata:None,visible:true,page:DetailPage::Details,feature_kind:None,nav_offset:0.});
        self.release=None;self.detail_error=None;self.pending_release=None;self.pending_installed=None;
        Some(generation)
    }
    fn begin_release(&mut self,entry:SearchEntry,ctx:&egui::Context){
        if !self.can_select_release(){return;}
        if self.editor.as_ref().and_then(|editor|editor.entry.as_ref()).is_some_and(|old|old.id==entry.id&&old.version==entry.version)
            &&(self.release.is_some()||self.pending_release.is_some()||self.job.as_ref().is_some_and(|job|job.kind==JobKind::Release)){
            self.focus_editor();return;
        }
        if let Some(token)=self.job.as_ref().filter(|job|matches!(job.kind,JobKind::Release|JobKind::InstalledDetail)).and_then(|job|job.cancel.as_ref()){token.cancel();}
        let Some(generation)=self.new_editor(format!("Extension: {}",entry.display_name),Some(entry.clone())) else{return;};
        self.pending_release=Some(PendingRelease{generation,entry});
        self.status=Some("Reading exact Open VSX release…".into());
        self.drive_release(ctx);
    }
    fn can_select_installed(&self)->bool{
        !self.capture_only&&self.review.is_none()&&!self.blocks_manifest_actions()
            &&self.job.as_ref().is_none_or(|job|matches!(job.kind,JobKind::Search|JobKind::Release|JobKind::InstalledDetail))
    }
    fn editor_matches_installed(&self,entry:&ManagedEntry)->bool{
        self.editor.as_ref().is_some_and(|editor|{
            editor.installed.as_ref().is_some_and(|old|old.id==entry.id&&old.version==entry.version)
                ||editor.entry.as_ref().is_some_and(|old|old.id==entry.id&&old.version==entry.version)
        })
    }
    fn open_installed_editor(&mut self,entry:ManagedEntry)->Option<u64>{
        let generation=self.new_editor(format!("Extension: {}",entry.id.name()),None)?;
        let editor=self.editor.as_mut()?;
        editor.local=Some(LocalDetails{id:entry.id.clone(),version:entry.version.clone(),license:entry.license.clone()});
        editor.installed=Some(entry);
        Some(generation)
    }
    fn begin_installed_detail(&mut self,entry:ManagedEntry,ctx:&egui::Context){
        if !self.can_select_installed(){return;}
        if self.editor.as_ref().and_then(|editor|editor.installed.as_ref()).is_some_and(|old|old.id==entry.id&&old.version==entry.version)
            &&self.editor.as_ref().is_some_and(|editor|editor.installed_metadata.is_some()||self.pending_installed.is_some()
                ||self.job.as_ref().is_some_and(|job|job.kind==JobKind::InstalledDetail)){
            self.focus_editor();return;
        }
        if let Some(token)=self.job.as_ref().filter(|job|matches!(job.kind,JobKind::Release|JobKind::InstalledDetail)).and_then(|job|job.cancel.as_ref()){token.cancel();}
        let Some(generation)=self.open_installed_editor(entry.clone()) else{return;};
        self.pending_installed=Some(PendingInstalled{generation,entry});
        self.drive_release(ctx);
    }
    fn drive_release(&mut self,ctx:&egui::Context){
        if self.job.is_some(){return;}
        if let Some(PendingRelease{generation,entry})=self.pending_release.take(){
            if self.editor.as_ref().is_none_or(|editor|editor.generation!=generation){return;}
            let provider=self.release_provider.clone();
            self.spawn(ctx,JobKind::Release,"Reading exact release metadata…",true,move|token|{
                let details=(provider.0)(&entry,token)?;
                if details.id!=entry.id||details.version!=entry.version{return Err(Error::Invalid("selected release identity changed"));}
                Ok(Reply::Release{generation,details:Box::new(details)})
            });
        }else if let Some(PendingInstalled{generation,entry})=self.pending_installed.take(){
            if self.editor.as_ref().is_none_or(|editor|editor.generation!=generation){return;}
            self.spawn(ctx,JobKind::InstalledDetail,"Reading exact installed manifest metadata…",true,move|token|{
                if token.is_cancelled(){return Err(Error::Cancelled);}
                let registry=fe_extensions::Registry::load(std::slice::from_ref(&entry.installed.manifest))
                    .map_err(|_|Error::Invalid("installed package manifest unavailable"))?;
                let package=registry.get(&entry.id.display()).filter(|package|package.manifest.version==entry.version)
                    .ok_or(Error::Invalid("installed package identity/version changed"))?;
                let manifest=&package.manifest;
                if token.is_cancelled(){return Err(Error::Cancelled);}
                // Copy inert metadata only; no runtime, source, assets, or
                // dependency graph is opened in this detail editor.
                let metadata=InstalledMetadata{
                    id:entry.id,version:entry.version,
                    display_name:manifest.display_name.clone().unwrap_or_else(||manifest.name.clone()),
                    description:manifest.description.clone().unwrap_or_default(),engine:manifest.vscode_engine.clone(),
                    has_main:manifest.has_main,contributions:manifest.themes.len()+manifest.snippets.len()+manifest.languages.len()+manifest.keybindings.len(),
                    features:Arc::new(FeatureInventory::from_manifest(manifest)),
                };
                Ok(Reply::InstalledDetail{generation,metadata})
            });
        }
    }
    pub(super) fn editor_open(&self)->bool{self.editor.is_some()}
    pub(super) fn editor_visible(&self)->bool{self.editor.as_ref().is_some_and(|editor|editor.visible)}
    pub(super) fn focus_editor(&mut self){if let Some(editor)=&mut self.editor{editor.visible=true;}}
    pub(super) fn hide_editor(&mut self){if let Some(editor)=&mut self.editor{editor.visible=false;}}
    pub(super) fn editor_title(&self)->Option<&str>{self.editor.as_ref().map(|editor|editor.title.as_str())}
    pub(super) fn close_editor(&mut self){
        if let Some(token)=self.job.as_ref().filter(|job|matches!(job.kind,JobKind::Release|JobKind::InstalledDetail|JobKind::Review|JobKind::RemovalReview)).and_then(|job|job.cancel.as_ref()){token.cancel();}
        self.cancel_assets();
        self.pending_release=None;self.pending_installed=None;self.editor=None;self.release=None;self.review=None;self.removal=None;self.detail_error=None;
        // A confirmed install completes atomically; closing an unconfirmed
        // review never publishes a package.
    }
    fn begin_download(&mut self,release:Release,ctx:&egui::Context){
        if !self.idle(){return;}
        self.spawn(ctx,JobKind::Review,"Downloading and reviewing exact VSIX (no install)…",true,move|token|{
            let package=fe_marketplace::review_download_with_cancel(&release,token)?;
            let store=Store::default_location()?;
            Ok(Reply::Review(Prepared{package,store,source:InstalledSource::OpenVsx}))
        });
    }
    fn begin_local(&mut self,path:PathBuf,store:Option<Store>,ctx:&egui::Context){
        if !self.idle(){return;}
        let title=format!("Extension: {}",path.file_name().map_or_else(||"Local VSIX".into(),|name|name.to_string_lossy().into_owned()));
        if self.new_editor(title,None).is_none(){return;}
        self.spawn(ctx,JobKind::Review,"Reviewing selected local VSIX (no install)…",true,move|token|{
            let package=fe_marketplace::review_local_with_cancel(&path,token)?;
            let store=match store{Some(store)=>store,None=>Store::default_location()?};
            Ok(Reply::Review(Prepared{package,store,source:InstalledSource::LocalVsix}))
        });
    }
    /// Only this explicit action enumerates FE Code's dedicated storage.
    /// No startup scan, workspace/profile traversal, network or execution.
    fn begin_inventory(&mut self,store:Option<Store>,ctx:&egui::Context){
        if !self.idle(){return;}
        self.spawn(ctx,JobKind::Inventory,"Refreshing FE Code managed extension inventory…",true,move|token|{
            let store=match store{Some(store)=>store,None=>Store::default_location()?};
            let location=store.location().to_owned();
            let inventory=fe_marketplace::list_installed(&store,token)?;
            Ok(Reply::Inventory{location,inventory})
        });
    }
    /// Only the affirmative review button calls this. The exact staged
    /// reviewed package and the captured destination travel together; no
    /// second network lookup or auto-install of dependencies is performed.
    fn confirm_install(&mut self,ctx:&egui::Context){
        if self.job.is_some(){return;}
        let Some(Prepared{package,store,source})=self.review.take() else{return;};
        self.spawn(ctx,JobKind::Install,"Installing reviewed VSIX into FE Code storage…",false,move|_|{
            let summary=package.summary();
            let id=summary.id.clone();
            let version=summary.version.clone();
            let license=summary.license.clone();
            let provenance=Some(ManagedProvenance{source,sha256:summary.sha256.clone(),
                registry_checksum_verified_at_install:summary.registry_checksum_verified});
            let installed=fe_marketplace::install(&store,&package,true)?;
            Ok(Reply::Installed(ManagedEntry{id,version,installed,license,provenance}))
        });
    }
    fn can_review_removal(&self,entry:&ManagedEntry,can_remove:bool)->bool{
        can_remove&&self.idle()&&self.pending_search.is_none()&&entry.provenance.is_some()
    }
    /// Only an explicit installed-row action starts this metadata review.
    /// Neither directory is changed until a separate affirmative decision.
    fn begin_removal(&mut self,entry:ManagedEntry,store:Option<Store>,can_remove:bool,ctx:&egui::Context){
        if !self.can_review_removal(&entry,can_remove){return;}
        if self.editor_matches_installed(&entry){self.focus_editor();}
        else if self.open_installed_editor(entry.clone()).is_none(){return;}
        self.removal_error=None;
        self.spawn(ctx,JobKind::RemovalReview,"Reviewing exact managed extension removal…",true,move|token|{
            let store=match store{Some(store)=>store,None=>Store::default_location()?};
            let review=fe_marketplace::review_removal(&store,&entry,token)?;
            Ok(Reply::RemovalReview(PreparedRemoval{store,review}))
        });
    }
    /// Recheck the workbench's current local-inspection/host guard on the
    /// actual confirmation frame; the backend independently revalidates
    /// the exact identities and uses a same-store, no-overwrite rename.
    fn confirm_removal(&mut self,can_remove:bool,ctx:&egui::Context){
        if !can_remove||self.job.is_some()||self.capture_only{return;}
        let Some(PreparedRemoval{store,review})=self.removal.take() else{return;};
        self.removal_error=None;
        self.spawn(ctx,JobKind::Remove,"Moving reviewed extension to retained recovery backup…",false,move|_|{
            let summary=review.summary();
            let id=summary.id.clone();let version=summary.version.clone();
            let paths=fe_marketplace::remove_reviewed(&store,&review,true)?;
            Ok(Reply::Removed(RemovedReceipt{id,version,paths}))
        });
    }
    fn discard_removal(&mut self){
        if self.job.is_none()&&self.removal.take().is_some(){
            self.status=Some("Removal review discarded. Nothing moved.".into());
        }
    }
    fn cancel(&mut self){
        // A deliberate lookup cancellation drops the queued typed query.
        // Canceling a separate inventory/review operation keeps any pending
        // catalog intent, which may resume only in the visible view.
        if self.job.as_ref().is_some_and(|job|matches!(job.kind,JobKind::Search|JobKind::Release)){
            self.pending_search=None;
        }
        if let Some(token)=self.job.as_ref().and_then(|job|job.cancel.as_ref()){
            token.cancel();
            self.status=Some("Canceling request…".into());
        }
    }
    fn discard_review(&mut self){
        if self.job.is_none()&&self.review.take().is_some(){
            self.status=Some("Review discarded. Nothing installed.".into());
        }
    }
    /// Explicit standalone renderer verification only. No real registry
    /// data is fabricated as live results; the screenshot is labeled and
    /// every network/install action is disabled for this disposable scene.
    pub(super) fn prepare_capture(&mut self,populated:bool){
        self.capture_only=true;self.opened=true;self.query.clear();self.observed_query.clear();
        self.pending_search=None;
        let entries=if populated{
            [("rust-tools","Rust Tools","Language support and development tools",125_000),
             ("color-theme","Graphite Theme","A clean high-contrast color theme",18_300),
             ("snippet-kit","Snippet Kit","Reusable code snippets",7_240)]
                .into_iter().map(|(name,title,description,download_count)|SearchEntry{
                    id:fe_marketplace::ExtensionId::new("capture-fixture",name).expect("static fixture id"),
                    version:"1.0.0".into(),display_name:title.into(),description:description.into(),download_count,verified:false,icon:None,
                }).collect::<Vec<_>>()
        }else{vec![]};
        self.results=Some((String::new(),SearchPage{total:entries.len() as u64,entries,offset:0}));
        self.status=Some("Synthetic visual fixture · no network".into());
    }
    pub(super) fn prepare_capture_detail(&mut self){
        self.prepare_capture(true);
        let Some(entry)=self.results.as_ref().and_then(|(_,page)|page.entries.first()).cloned() else{return;};
        if self.new_editor(format!("Extension: {}",entry.display_name),Some(entry.clone())).is_none(){return;}
        self.release=Some(ReleaseDetails{id:entry.id,version:entry.version,display_name:entry.display_name,
            description:entry.description,license:Some("MIT (synthetic fixture)".into()),verified:false,package:None});
    }
    pub(super) fn take_inspect(&mut self)->Option<InspectSelection>{self.inspect.take()}
    pub(super) fn tick(&mut self,ctx:&egui::Context){
        self.poll_assets(ctx);self.poll_icons(ctx);
        let Some(job)=self.job.as_ref() else{self.drive_release(ctx);return;};
        match job.replies.try_recv(){
            Ok(reply)=>{
                let canceled=job.cancel.as_ref().is_some_and(Cancellation::is_cancelled);
                let kind=job.kind;
                self.job=None;
                if canceled{
                    self.status=Some(if self.pending_search.is_some(){"Searching Open VSX…"}else{"Request canceled. Nothing changed."}.into());
                }
                else{
                    match reply {
                        Ok(Reply::Search{query,page})=>{
                            // Cancellation may race an already queued worker
                            // result; recheck the current typed-query identity.
                            if self.observed_query==query&&self.pending_search.is_none(){
                                self.status=Some(format!("{} matching universal extensions in Open VSX",page.total));
                                self.cache_put(query.clone(),page.clone());
                                self.results=Some((query,page));
                            }
                        }
                        Ok(Reply::Release{generation,details})=>{
                            let selected=self.editor.as_ref().filter(|editor|editor.generation==generation)
                                .and_then(|editor|editor.entry.as_ref());
                            if selected.is_some_and(|entry|entry.id==details.id&&entry.version==details.version){
                                self.status=Some("Exact release metadata · no download or install".into());
                                let package=details.package.clone();
                                self.release=Some(*details);self.detail_error=None;
                                if let Some(package)=package{self.begin_assets(generation,package,ctx);}
                            }
                        }
                        Ok(Reply::InstalledDetail{generation,metadata})=>{
                            if let Some(editor)=self.editor.as_mut().filter(|editor|editor.generation==generation){
                                if editor.installed.as_ref().is_some_and(|entry|entry.id==metadata.id&&entry.version==metadata.version){
                                    editor.title=format!("Extension: {}",metadata.display_name);
                                    editor.installed_metadata=Some(metadata);self.detail_error=None;
                                    self.status=Some("Exact installed manifest metadata · no code loaded".into());
                                }
                            }
                        }
                        Ok(Reply::Review(review))=>{
                            self.status=Some("Review exact package, license and destination before installing.".into());
                            if let Some(editor)=&mut self.editor{
                                if editor.entry.is_none(){
                                    let summary=review.package.summary();
                                    editor.title=format!("Extension: {}",summary.id.display());
                                    editor.local=Some(LocalDetails{id:summary.id.clone(),version:summary.version.clone(),license:summary.license.clone()});
                                }
                                self.review=Some(review);
                            }
                        }
                        Ok(Reply::Installed(receipt))=>{
                            self.status=Some(format!("Installed {} {} · inert until explicit inspection and activation",receipt.id.display(),receipt.version));
                            self.installed.retain(|old|old.id!=receipt.id||old.version!=receipt.version);
                            if self.installed.len()>=MAX_KNOWN_ENTRIES{self.installed.remove(0);}
                            if let Some(editor)=&mut self.editor{
                                if editor.entry.as_ref().is_some_and(|entry|entry.id==receipt.id&&entry.version==receipt.version)
                                    ||editor.local.as_ref().is_some_and(|local|local.id==receipt.id&&local.version==receipt.version){
                                    editor.installed=Some(receipt.clone());
                                }
                            }
                            self.installed.push(receipt);
                        }
                        Ok(Reply::Inventory{location,inventory})=>{
                            self.status=Some(format!("{} managed versions · {} rejected entries · no extension code loaded",inventory.entries.len(),inventory.rejected));
                            self.installed=inventory.entries;
                            self.inventory=Some(InventorySnapshot{location,rejected:inventory.rejected});
                        }
                        Ok(Reply::RemovalReview(review))=>{
                            self.status=Some("Review the exact original and retained backup paths.".into());
                            self.removal=Some(review);
                        }
                        Ok(Reply::Removed(receipt))=>{
                            self.installed.retain(|old|old.id!=receipt.id||old.version!=receipt.version);
                            self.status=Some(format!("Uninstalled {} {} · recovery backup retained",receipt.id.display(),receipt.version));
                            self.last_removed=Some(receipt);
                        }
                        Err(error)=>{
                            if matches!(kind,JobKind::RemovalReview|JobKind::Remove){self.removal_error=Some(error.clone());}
                            if matches!(kind,JobKind::Release|JobKind::InstalledDetail|JobKind::Review|JobKind::Install)&&self.editor.is_some(){self.detail_error=Some(error.clone());}
                            self.status=Some(error);
                        }
                    }
                }
                self.drive_release(ctx);
                ctx.request_repaint();
            }
            Err(TryRecvError::Disconnected)=>{
                let removing=matches!(job.kind,JobKind::RemovalReview|JobKind::Remove);
                self.job=None;
                let problem=if removing{"Removal worker stopped. Check the reviewed original and backup paths before trying again."}
                    else{"Marketplace worker stopped. Check the reported destination before retrying an install."};
                if removing{self.removal_error=Some(problem.into());}
                self.status=Some(problem.into());
                self.drive_release(ctx);
                ctx.request_repaint();
            }
            Err(TryRecvError::Empty)=>ctx.request_repaint_after(POLL),
        }
    }

    /// Source layout: fixed 28px search in a 41px header, left 20/right 12.
    /// Opening the actual view loads Open VSX immediately. Nonempty typed
    /// queries use the pinned 500ms debounce; Enter/icon merely accelerate
    /// the lookup. No user profiles or workspace content are sent.
    pub(super) fn show_search(&mut self,ui:&mut egui::Ui,paint:PaintPalette){
        self.show_search_at(ui,paint,Instant::now());
    }
    fn show_search_at(&mut self,ui:&mut egui::Ui,paint:PaintPalette,now:Instant){
        let submit_now=self.search_header(ui,paint);
        self.observe_query(now,submit_now,ui.ctx());
    }
    fn search_header(&mut self,ui:&mut egui::Ui,paint:PaintPalette)->bool{
        let mut submit=false;
        let enabled=self.search_input_enabled();
        egui::Frame::none().inner_margin(egui::Margin{left:20.,right:12.,top:5.,bottom:6.}).show(ui,|ui|{
            ui.horizontal(|ui|{
                ui.spacing_mut().item_spacing.x=3.;
                let width=(ui.available_width()-27.).max(1.);
                let response=theme_ui::field_on(ui,paint,paint.sidebar,egui::vec2(width,28.),
                    egui::TextEdit::singleline(&mut self.query).id(egui::Id::new("fe-marketplace-search"))
                        .hint_text(egui::RichText::new("Search Extensions in Marketplace").color(paint.quick.placeholder))
                        .char_limit(160).interactive(enabled));
                if enabled&&(response.has_focus()||response.lost_focus()){
                    submit=ui.input_mut(|input|input.consume_key(egui::Modifiers::NONE,egui::Key::Enter));
                }
                let (rect,_)=ui.allocate_exact_size(egui::vec2(24.,28.),egui::Sense::hover());
                let tip="Search Open VSX now (automatically searches while typing)";
                submit|=toolbar_icon_at(ui,rect,"fe-marketplace-search-action","search",tip,paint,enabled).clicked()&&enabled;
            });
        });
        // Explicit CSS header height leaves 2px below the 28px field and
        // 5px/6px padding.
        ui.add_space(2.);
        submit&&enabled
    }

    pub(super) fn show_body(&mut self,ui:&mut egui::Ui,paint:PaintPalette,can_inspect:bool,can_remove:bool){
        let removal_active=self.blocks_manifest_actions()||self.last_removed.is_some()||self.removal_error.is_some();
        // The actual removal review belongs in the same selected central
        // extension editor, never a marketplace sidebar detail card.
        if removal_active||!(self.results.is_some()||self.release.is_some()||self.review.is_some()){
            self.show_installed(ui,paint,can_inspect,can_remove);
            self.show_marketplace(ui,paint);
        }else{
            self.show_marketplace(ui,paint);
            self.show_installed(ui,paint,can_inspect,can_remove);
        }
    }
    fn show_marketplace(&mut self,ui:&mut egui::Ui,paint:PaintPalette){
        let count=self.results.as_ref().map_or(0,|(_,page)|usize::try_from(page.total).unwrap_or(usize::MAX));
        let (open,_)=compact_section_header(ui,"marketplace","MARKETPLACE · OPEN VSX",count,paint,None,self.job.is_some()||self.review.is_some()||self.pending_search.is_some());
        if !open{return;}
        egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
            if let Some(status)=&self.status{
                if self.job.is_some()||self.review.is_some()||self.release.is_some(){
                    ui.label(egui::RichText::new(status).size(12.).color(paint.dim));
                }else{
                    ui.add(egui::Label::new(egui::RichText::new(status).size(12.).color(paint.dim)).truncate()).on_hover_text(status);
                }
            }else{
                ui.add(egui::Label::new(egui::RichText::new("Open VSX Marketplace").size(12.).color(paint.dim)).truncate())
                    .on_hover_text("Public universal extensions. Search as you type; installation and activation are separate.");
            }
            if let Some(job)=&self.job{
                let can_cancel=job.cancel.as_ref().is_some_and(|token|!token.is_cancelled());
                if job.cancel.is_some()&&theme_ui::button(ui,paint,"Cancel request",ButtonKind::Secondary,can_cancel).clicked(){self.cancel();}
            }
        });
        if let Some((query,page))=&self.results{
            let mut picked=None;let mut paging=None;
            let mut visible_icons=Vec::new();
            let enabled=self.can_select_release();
            let paging_enabled=self.idle()&&self.pending_search.is_none();
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,3.)).show(ui,|ui|{
                ui.label(egui::RichText::new(if query.is_empty(){"Browse universal extensions".into()}else{format!("Results for {query}")}).size(12.).color(paint.dim));
            });
            for entry in &page.entries{
                ui.push_id((entry.id.display(),&entry.version),|ui|{
                    let selected=self.editor.as_ref().and_then(|editor|editor.entry.as_ref()).is_some_and(|old|old.id==entry.id&&old.version==entry.version);
                    let visual=self.icon_visual(&entry.id,&entry.version);
                    let response=result_row(ui,paint,entry,enabled,selected,visual);
                    if response.clicked()&&enabled{picked=Some(entry.clone());}
                    if ui.is_rect_visible(response.rect){
                        if let Some(icon)=entry.icon.as_ref().filter(|icon|icon.id()==&entry.id&&icon.version()==entry.version){
                            visible_icons.push(icon.clone());
                        }
                    }
                });
            }
            if page.entries.is_empty(){ui.weak("No matching universal extensions.");}
            let next=page.offset.saturating_add(page.entries.len() as u32);
            let start=if page.entries.is_empty(){0}else{page.offset.saturating_add(1)};
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
                ui.label(egui::RichText::new(format!("{start}–{next} of {}",page.total)).size(11.).color(paint.dim));
                ui.horizontal_wrapped(|ui|{
                    if theme_ui::button(ui,paint,"Previous",ButtonKind::Secondary,paging_enabled&&page.offset>0).clicked(){paging=Some(page.offset.saturating_sub(PAGE_SIZE));}
                    if theme_ui::button(ui,paint,"Next",ButtonKind::Secondary,paging_enabled&&!page.entries.is_empty()&&u64::from(next)<page.total).clicked(){paging=Some(next);}
                });
            });
            if let Some(entry)=picked{self.begin_release(entry,ui.ctx());}
            else if let Some(offset)=paging{self.request_page(query.clone(),offset,ui.ctx());}
            else{self.request_icons(visible_icons,ui.ctx());}
        }
    }

    fn show_installed(&mut self,ui:&mut egui::Ui,paint:PaintPalette,can_inspect:bool,can_remove:bool){
        let removal_active=self.blocks_manifest_actions()||self.last_removed.is_some()||self.removal_error.is_some();
        let (open,refresh)=compact_section_header(ui,"installed","INSTALLED",self.installed.len(),paint,
            Some(("refresh","Refresh Installed (FE Code storage)",self.idle())),removal_active);
        if refresh{self.begin_inventory(None,ui.ctx());}
        if !open{return;}
        if let Some(job)=&self.job{
            if matches!(job.kind,JobKind::RemovalReview|JobKind::Remove){
                let kind=job.kind;
                let cancellable=job.cancel.as_ref().is_some_and(|token|!token.is_cancelled());
                egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
                    ui.label(if kind==JobKind::Remove{"Moving reviewed extension to recovery backup…"}else{"Reviewing exact managed extension…"});
                    if kind==JobKind::RemovalReview&&theme_ui::button(ui,paint,"Cancel removal review",ButtonKind::Secondary,cancellable).clicked()&&cancellable{self.cancel();}
                });
            }
        }
        let mut dismiss=false;
        if self.last_removed.is_some()||self.removal_error.is_some(){
            egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
                if let Some(error)=&self.removal_error{
                    ui.colored_label(paint.warning,error);
                }
                if let Some(receipt)=&self.last_removed{
                    ui.label(egui::RichText::new(format!("Uninstalled {} · {}",receipt.id.display(),receipt.version)).strong().size(12.).color(paint.fg));
                    ui.label("No files deleted. Retained recovery folder:");
                    let backup=receipt.paths.backup.display().to_string();
                    ui.label(&backup);
                    if theme_ui::button(ui,paint,"Copy recovery path",ButtonKind::Secondary,true).clicked(){ui.ctx().copy_text(backup);}
                }
                dismiss=theme_ui::button(ui,paint,"Dismiss",ButtonKind::Secondary,true).clicked();
            });
            if dismiss{self.last_removed=None;self.removal_error=None;}
        }
        egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,4.)).show(ui,|ui|{
            if let Some(inventory)=&self.inventory{
                if inventory.rejected>0{
                    let warning=format!("{} invalid entries rejected",inventory.rejected);
                    ui.add(egui::Label::new(egui::RichText::new(&warning).size(11.).color(paint.warning)).truncate())
                        .on_hover_text(format!("{warning}. No code loaded. Storage: {}",inventory.location.display()));
                }else if self.installed.is_empty(){
                    ui.add(egui::Label::new(egui::RichText::new("No managed extensions found.").size(12.).color(paint.dim)).truncate())
                        .on_hover_text(inventory.location.display().to_string());
                }
            }else{
                ui.add(egui::Label::new(egui::RichText::new(if self.installed.is_empty(){"Refresh to view installed extensions."}else{"Showing this session's installs."}).size(12.).color(paint.dim)).truncate())
                    .on_hover_text("Refresh lists only FE Code's dedicated managed storage, never another editor's profile.");
            }
        });
        let mut remove_selected=None;
        let mut detail_selected=None;
        let mut inspect_selected=None;
        if !self.installed.is_empty(){
            egui::ScrollArea::vertical().id_salt("fe-managed-extension-inventory").max_height(248.).auto_shrink([false,true])
                .show_rows(ui,ROW_HEIGHT,self.installed.len(),|ui,rows|{
                    for index in rows{
                        let entry=&self.installed[index];
                        let remove_enabled=self.can_review_removal(entry,can_remove);
                        let inspect_enabled=can_inspect&&!self.blocks_manifest_actions();
                        let select_enabled=self.can_select_installed();
                        let selected=self.editor_matches_installed(entry);
                        ui.push_id((entry.id.display(),&entry.version),|ui|{
                            let visual=self.icon_visual(&entry.id,&entry.version);
                            let (row,gear)=managed_row(ui,paint,entry,select_enabled,!self.capture_only,selected,visual);
                            if row.clicked()&&select_enabled{detail_selected=Some(entry.clone());}
                            let mut inspect=false;
                            let popup=ui.make_persistent_id("managed-extension-actions");
                            if gear.clicked()&&!self.capture_only{ui.memory_mut(|memory|memory.toggle_popup(popup));}
                            let mut remove=false;
                            ui.scope(|ui|{
                                ui.visuals_mut().window_fill=paint.menu;
                                ui.visuals_mut().window_stroke=egui::Stroke::new(1.,paint.edge);
                                egui::popup_below_widget(ui,popup,&gear,egui::PopupCloseBehavior::CloseOnClickOutside,|ui|{
                                    ui.set_min_width(218.);
                                    ui.spacing_mut().item_spacing.y=0.;
                                    inspect|=menu_row(ui,paint,"Inspect installed manifest",inspect_enabled).clicked()&&inspect_enabled;
                                    let response=menu_row(ui,paint,"Uninstall (keep recovery copy)…",remove_enabled);
                                    if !remove_enabled{
                                        let reason=if entry.provenance.is_none(){"No FE Code install receipt; safe removal unavailable."}
                                            else if !can_remove{"Stop any host, clear local manifest inspection and finish imports first."}
                                            else{"Finish the current marketplace operation first."};
                                        let _=response.clone().on_hover_text(reason);
                                    }
                                    remove=response.clicked()&&remove_enabled;
                                });
                            });
                            if inspect||remove{ui.memory_mut(|memory|memory.close_popup());}
                            if inspect{
                                inspect_selected=Some(InspectSelection{
                                    path:entry.installed.manifest.clone(),id:entry.id.display(),version:entry.version.clone(),
                                });
                            }else if remove{remove_selected=Some(entry.clone());}
                        });
                    }
                });
        }
        if let Some(receipt)=inspect_selected{self.inspect=Some(receipt);}
        else if let Some(entry)=remove_selected{self.begin_removal(entry,None,can_remove,ui.ctx());}
        else if let Some(entry)=detail_selected{self.begin_installed_detail(entry,ui.ctx());}
    }

    fn show_removal_review(&mut self,ui:&mut egui::Ui,paint:PaintPalette,can_remove:bool){
        let Some(prepared)=self.removal.as_ref() else{return;};
        let summary=prepared.review.summary();
        let mut confirm=false;let mut discard=false;
        egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,5.)).show(ui,|ui|{
            ui.label(egui::RichText::new("Review uninstall").size(15.).strong().color(paint.fg));
            ui.label(format!("{} · {}",summary.id.display(),summary.version));
            ui.weak("Move this exact managed directory");
            ui.label(summary.original.display().to_string());
            ui.weak("Keep its entire contents in recovery backup");
            ui.label(summary.backup.display().to_string());
            ui.weak("Install-time archive SHA-256 (unsigned receipt)");
            ui.label(&summary.sha256);
            ui.colored_label(paint.warning,"No recursive deletion or overwrite. The whole extension folder, including extra files, is moved to the retained backup. No extension code is run or stopped automatically.");
            if !can_remove{ui.colored_label(paint.warning,"Stop any host, clear local manifest inspection and finish imports before continuing.");}
            ui.horizontal_wrapped(|ui|{
                confirm=theme_ui::extension_prominent_button(ui,paint,"Move to recovery backup",can_remove&&self.job.is_none()).clicked();
                discard=theme_ui::button(ui,paint,"Discard review",ButtonKind::Secondary,self.job.is_none()).clicked();
            });
        });
        if confirm{self.confirm_removal(can_remove,ui.ctx());}else if discard{self.discard_removal();}
    }

    // The root connected tab strip owns the actual tab, focus and close. This
    // module only paints the central content for the focused extension.
    /// Pinned extensionEditor.css: independent central page, large identity
    /// header, real version/publisher/download/license, install actions,
    /// RSCode dafea1fc native/crates/app/src/workbench/extension_editor.rs:
    /// page margin16, navbar37 incl. border, dynamic 11px labels + 10px
    /// padding/side. Details README up to 75% with side min175; Changelog
    /// spans body. Modified for safe bounded native Markdown, conditional
    /// parsed contribution inventory and narrow-width tab scrolling. See
    /// docs/parity/rscode-reference/LICENSE.txt + NOTICE.txt (Apache-2.0)
    /// and Code-OSS MIT. Exact panel color roles are approximated by the
    /// existing native palette until separate panel tokens are available.
    pub(super) fn show_editor_body(&mut self,ui:&mut egui::Ui,paint:PaintPalette,can_inspect:bool,can_remove:bool){
        let Some(editor)=self.editor.as_ref().filter(|editor|editor.visible) else{return;};
        let generation=editor.generation;
        let mut page=editor.page;
        let mut nav_offset=editor.nav_offset;
        let mut feature_kind=editor.feature_kind;
        let has_changelog=self.selected_assets().is_some_and(|assets|!matches!(assets.changelog,Asset::NotAdvertised));
        let entry=editor.entry.clone();
        let local=editor.local.clone();
        let installed_metadata=editor.installed_metadata.clone();
        let has_features=installed_metadata.as_ref().is_some_and(|metadata|!metadata.features.rows.is_empty());
        if (page==DetailPage::Changelog&&!has_changelog)||(page==DetailPage::Features&&!has_features){page=DetailPage::Details;}
        let release=self.release.clone();
        let title=release.as_ref().map(|r|r.display_name.clone()).or_else(||entry.as_ref().map(|r|r.display_name.clone()))
            .or_else(||installed_metadata.as_ref().map(|metadata|metadata.display_name.clone()))
            .or_else(||local.as_ref().map(|detail|detail.id.name().to_owned())).unwrap_or_else(||editor.title.trim_start_matches("Extension: ").to_owned());
        let identity=release.as_ref().map(|r|r.id.clone()).or_else(||entry.as_ref().map(|r|r.id.clone()))
            .or_else(||local.as_ref().map(|detail|detail.id.clone()));
        let version=release.as_ref().map(|r|r.version.as_str()).or_else(||entry.as_ref().map(|r|r.version.as_str()))
            .or_else(||local.as_ref().map(|detail|detail.version.as_str())).unwrap_or("");
        let description=release.as_ref().map(|r|r.description.as_str()).or_else(||entry.as_ref().map(|r|r.description.as_str()))
            .or_else(||installed_metadata.as_ref().map(|metadata|metadata.description.as_str())).unwrap_or("");
        let visual=identity.as_ref().and_then(|id|self.icon_visual(id,version));
        let license=release.as_ref().and_then(|r|r.license.as_deref()).or_else(||local.as_ref().and_then(|detail|detail.license.as_deref()));
        let verified=release.as_ref().is_some_and(|r|r.verified);
        let downloads=entry.as_ref().map(|r|r.download_count);
        let managed=identity.as_ref().and_then(|id|self.installed.iter().find(|item|&item.id==id&&item.version==version)).cloned();
        let installed=managed.is_some();
        let in_review=self.review.is_some();
        let removing=self.removal.is_some()&&managed.as_ref().is_some_and(|entry|self.editor_matches_installed(entry));
        let loading=self.job.as_ref().is_some_and(|job|matches!(job.kind,JobKind::Release|JobKind::InstalledDetail|JobKind::Review|JobKind::Install))||self.pending_release.is_some()||self.pending_installed.is_some();
        let mut download=None;
        let mut inspect=false;
        let mut remove=false;
        let mut retry=false;
        let mut cancel=false;
        let page_margin=16_f32.min((ui.available_width()*0.25).max(0.));
        egui::Frame::none().inner_margin(egui::Margin{left:page_margin,right:page_margin,top:0.,bottom:0.}).show(ui,|ui|{
            egui::Frame::none().inner_margin(egui::Margin{left:20.,right:20.,top:20.,bottom:12.}).show(ui,|ui|{
                ui.horizontal_top(|ui|{
                    let icon_size=if ui.available_width()>=430.{128.}else{64.};
                    let (icon,_)=ui.allocate_exact_size(egui::vec2(icon_size,icon_size),egui::Sense::hover());
                    if let Some(visual)=visual{paint_icon(ui,icon,visual);}
                    else{workbench_icons::paint(ui,icon.center(),"extensions",icon_size*0.88,paint.dim);}
                    if let Some(assets)=self.selected_assets(){
                        if let Asset::Unavailable(error)=&assets.icon{ui.interact(icon,ui.make_persistent_id("detail-icon-unavailable"),egui::Sense::hover()).on_hover_text(error);}
                    }
                    ui.add_space(12.);
                    ui.vertical(|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.label(egui::RichText::new(&title).size(26.).strong().color(paint.editor_fg));
                            if !version.is_empty(){ui.label(egui::RichText::new(version).size(13.).color(paint.dim));}
                        });
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui|{
                            if let Some(id)=&identity{ui.label(egui::RichText::new(id.namespace()).size(14.).color(paint.editor_fg));}
                            if verified{ui.label(egui::RichText::new("Verified namespace").size(12.).color(paint.dim))
                                .on_hover_text("Open VSX publisher namespace verification, not package safety or compatibility.");}
                            if let Some(count)=downloads{ui.label(egui::RichText::new(format!("{} downloads",compact_count(count))).size(13.).color(paint.editor_fg));}
                            if let Some(license)=license{ui.label(egui::RichText::new(license).size(13.).color(paint.editor_fg));}
                        });
                        if !description.is_empty(){
                            ui.add_space(10.);ui.add(egui::Label::new(egui::RichText::new(description).size(14.).color(paint.editor_fg)).wrap());
                        }
                        ui.add_space(10.);
                        ui.horizontal_wrapped(|ui|{
                            if let Some(item)=&managed{
                                ui.label(egui::RichText::new("Installed").color(paint.dim));
                                if theme_ui::button_on(ui,paint,paint.editor,"Inspect Contributions",ButtonKind::Secondary,can_inspect&&!self.blocks_manifest_actions()).clicked(){inspect=true;}
                                let (rect,_)=ui.allocate_exact_size(egui::vec2(24.,24.),egui::Sense::hover());
                                let gear=toolbar_icon_at(ui,rect,"installed-detail-manage","gear","Manage Installed Extension",paint,true);
                                let popup=ui.make_persistent_id("installed-detail-manage-menu");
                                if gear.clicked(){ui.memory_mut(|memory|memory.toggle_popup(popup));}
                                egui::popup_below_widget(ui,popup,&gear,egui::PopupCloseBehavior::CloseOnClickOutside,|ui|{
                                    ui.set_min_width(218.);
                                    let enabled=self.can_review_removal(item,can_remove);
                                    if menu_row(ui,paint,"Uninstall (keep recovery copy)…",enabled).clicked()&&enabled{remove=true;}
                                });
                                if remove{ui.memory_mut(|memory|memory.close_popup());}
                            }else if entry.is_some(){
                                let capability=release.as_ref().and_then(|release|release.package.as_ref());
                                if detail_prominent_button(ui,paint,"Install…",capability.is_some()&&self.idle()&&!in_review).on_hover_text("Review exact VSIX package before installing").clicked(){download=capability.cloned();}
                            }
                            if loading{
                                ui.label(egui::RichText::new(if self.job.as_ref().is_some_and(|j|j.kind==JobKind::Install){"Installing…"}else{"Loading…"}).size(12.).color(paint.dim));
                                if self.job.as_ref().is_some_and(|j|j.cancel.as_ref().is_some_and(|token|!token.is_cancelled())){
                                    cancel=theme_ui::button_on(ui,paint,paint.editor,"Cancel",ButtonKind::Secondary,true).clicked();
                                }
                            }else if self.detail_error.is_some()&&entry.is_some()&&release.is_none(){
                                retry=theme_ui::button_on(ui,paint,paint.editor,"Retry metadata",ButtonKind::Secondary,self.can_select_release()).clicked();
                            }
                        });
                    });
                });
            });
            let (navbar,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),37.),egui::Sense::hover());
            ui.painter().hline(navbar.x_range(),navbar.bottom()-0.5,egui::Stroke::new(1.,paint.edge));
            if removing||in_review{
                let label=if removing{"UNINSTALL REVIEW"}else{"PACKAGE REVIEW"};
                let width=detail_tab_width(ui,label);
                let rect=egui::Rect::from_min_size(egui::pos2(navbar.left()+20.,navbar.top()),egui::vec2(width,37.));
                ui.painter_at(navbar).text(rect.center(),egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(11.),paint.editor_fg);
                ui.painter_at(navbar).hline(rect.x_range(),rect.bottom()-1.,egui::Stroke::new(1.,paint.accent));
            }else{
                let tabs=[(DetailPage::Details,"DETAILS",true),(DetailPage::Features,"FEATURES",has_features),
                    (DetailPage::Changelog,"CHANGELOG",has_changelog)];
                detail_navbar(ui,paint,navbar,generation,&tabs,&mut page,&mut nav_offset);
            }
            egui::ScrollArea::vertical().id_salt(("fe-extension-detail-body",generation,page,removing,in_review)).auto_shrink([false,false]).show(ui,|ui|{
                if removing{
                    self.show_removal_review(ui,paint,can_remove);
                    return;
                }
                if in_review{
                    self.show_review(ui,paint);
                    return;
                }
                egui::Frame::none().show(ui,|ui|{
                    if page==DetailPage::Features{
                        if let Some(metadata)=&installed_metadata{
                            show_feature_inventory(ui,paint,generation,&metadata.features,&mut feature_kind);
                        }
                        return;
                    }
                    if let Some(error)=&self.detail_error{ui.colored_label(paint.warning,error);}
                    if loading&&release.is_none(){ui.label(egui::RichText::new("Loading exact release details…").color(paint.dim));}
                    if entry.is_none()&&local.is_none(){
                        ui.label(egui::RichText::new("Select and review a local VSIX before installation.").color(paint.dim));
                        return;
                    }
                    let metadata=|ui:&mut egui::Ui|{
                        ui.label(egui::RichText::new(if installed{"Installed Extension"}else{"Marketplace"}).size(16.).strong().color(paint.editor_fg));
                        ui.add_space(10.);
                        if let Some(id)=&identity{ui.weak("Identifier");ui.label(id.display());}
                        if !version.is_empty(){ui.weak("Version");ui.label(version);}
                        ui.weak("Target");ui.label(if entry.is_some(){"Universal"}else{"Managed local package · target not established"});
                        if let Some(metadata)=&installed_metadata{
                            ui.weak("VS Code engine declaration");ui.label(&metadata.engine);
                            ui.weak("Supported metadata entries");ui.label(metadata.contributions.to_string());
                        }
                        if let Some(item)=&managed{
                            ui.weak("Installation provenance");
                            if let Some(provenance)=&item.provenance{
                                ui.label(match provenance.source{InstalledSource::OpenVsx=>"Open VSX · unsigned local receipt",InstalledSource::LocalVsix=>"Local VSIX · unsigned local receipt"});
                                ui.weak("Install-time SHA-256");ui.label(&provenance.sha256);
                                ui.weak("Not a signature or current integrity check.");
                            }else{ui.label("Managed folder · provenance unknown");}
                        }
                        ui.weak("License");ui.label(license.unwrap_or("Not declared"));
                        if let Some(count)=downloads{ui.weak("Downloads");ui.label(count.to_string());}
                        ui.add_space(10.);
                        ui.label(egui::RichText::new(if entry.is_some(){"Source: Open VSX Registry"}else{"Source: selected local VSIX"}).size(12.).color(paint.dim));
                    };
                    let overview=|ui:&mut egui::Ui|{
                        let selected=self.selected_assets().map(|assets|if page==DetailPage::Details{&assets.readme}else{&assets.changelog});
                        let name=if page==DetailPage::Details{"README"}else{"Changelog"};
                        match selected{
                            Some(Asset::Ready(doc))=>{
                                ui.weak("Exact selected registry release · inert document preview");
                                ui.add_space(8.);
                                markdown::show(ui,paint,doc);
                            }
                            Some(Asset::NotAdvertised)=>{ui.weak(format!("No {name} advertised for this release."));}
                            Some(Asset::Unavailable(error))=>{ui.colored_label(paint.warning,format!("{name} unavailable: {error}"));}
                            None if self.selected_assets_loading()=>{ui.weak(format!("Loading selected release {name}…"));}
                            None if entry.is_some()&&release.is_none()&&loading=>{ui.weak("Waiting for exact release metadata…");}
                            None if entry.is_some()=>{ui.weak(format!("No selected registry {name} preview available."));}
                            None=>{ui.weak("Local package metadata only; no local README or changelog read.");}
                        }
                        if page==DetailPage::Details{
                            if !matches!(selected,Some(Asset::Ready(_)))&&!description.is_empty(){
                                ui.add_space(10.);
                                ui.label(egui::RichText::new("Overview").size(18.).strong().color(paint.editor_fg));
                                ui.add(egui::Label::new(egui::RichText::new(description).size(14.).color(paint.editor_fg)).wrap());
                            }
                            ui.add_space(10.);
                            ui.label(egui::RichText::new("Compatibility").strong().color(paint.editor_fg));
                            if let Some(metadata)=&installed_metadata{
                                ui.label(if metadata.has_main{"Executable entry declared. Inspection is inert; activation requires exact runtime review."}else{"No executable main entry declared."});
                            }
                            ui.label("FE Code supports a limited declarative and reviewed CommonJS runtime subset. Catalog listing or installation does not establish full VS Code API compatibility.");
                            if !has_features{
                                ui.weak("Features inventory unavailable: no selected, validated supported contributions to display.");
                            }
                        }
                    };
                    let overview=|ui:&mut egui::Ui|{
                        egui::Frame::none().inner_margin(egui::Margin{left:20.,right:20.,top:13.,bottom:16.}).show(ui,overview);
                    };
                    let metadata=|ui:&mut egui::Ui|{
                        egui::Frame::none().inner_margin(egui::Margin::same(12.)).show(ui,metadata);
                    };
                    // The reference renders Changelog across the whole body;
                    // only Details displays the independently padded metadata.
                    let width=ui.available_width();
                    if page==DetailPage::Changelog{overview(ui);}
                    else if let Some((main,side))=detail_column_widths(width){
                        ui.horizontal_top(|ui|{
                            ui.spacing_mut().item_spacing.x=0.;
                            ui.allocate_ui_with_layout(egui::vec2(main,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                                ui.set_width(main);overview(ui);
                            });
                            ui.allocate_ui_with_layout(egui::vec2(side,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                                ui.set_width(side);metadata(ui);
                            });
                        });
                    }else{overview(ui);ui.separator();metadata(ui);}
                });
            });
        });
        if !removing&&!in_review{
            if let Some(editor)=self.editor.as_mut().filter(|editor|editor.generation==generation){
                editor.page=page;editor.feature_kind=feature_kind;editor.nav_offset=nav_offset;
            }
        }
        if cancel{self.cancel();}
        else if inspect{if let Some(item)=&managed{self.inspect=Some(InspectSelection{path:item.installed.manifest.clone(),id:item.id.display(),version:item.version.clone()});}}
        else if remove{if let Some(item)=managed{self.begin_removal(item,None,can_remove,ui.ctx());}}
        else if let Some(package)=download{self.begin_download(package,ui.ctx());}
        else if retry{if let Some(entry)=entry{self.begin_release(entry,ui.ctx());}}
    }

    fn show_review(&mut self,ui:&mut egui::Ui,paint:PaintPalette){
        let Some(review)=self.review.as_ref() else{return;};
        let summary=review.package.summary();
        let mut confirm=false;let mut discard=false;
        egui::Frame::none().inner_margin(egui::Margin::symmetric(12.,5.)).show(ui,|ui|{
            ui.label(egui::RichText::new("Review exact package").size(15.).strong().color(paint.fg));
            ui.label(format!("{} · {}",summary.id.display(),summary.version));
            ui.label(format!("License: {}",summary.license.as_deref().unwrap_or("Not declared")));
            if let Some(text)=&summary.license_text{
                ui.collapsing("Review packaged license text",|ui|{
                    egui::ScrollArea::vertical().id_salt("fe-vsix-license").max_height(160.).show(ui,|ui|{
                        ui.label(text);
                    });
                });
            }
            ui.weak("Source");ui.label(&summary.source);
            ui.weak("VSIX SHA-256");ui.label(&summary.sha256);
            ui.label(egui::RichText::new(if summary.registry_checksum_verified{"Registry checksum matched · not a signature"}else{"No registry checksum verified · local archive fingerprint only"}).size(11.).color(paint.dim));
            ui.label(format!("{} files · {} uncompressed bytes",summary.files,summary.uncompressed_bytes));
            ui.weak("Install to exact new directory");
            ui.label(review.store.destination(&review.package).display().to_string());
            ui.colored_label(paint.warning,"Installation does not execute code or install dependencies. Extension trust and compatibility are not established. Any supported runtime activation requires a new explicit review.");
            ui.horizontal_wrapped(|ui|{
                confirm=detail_prominent_button(ui,paint,"Install reviewed VSIX",self.job.is_none()).clicked();
                discard=theme_ui::button(ui,paint,"Discard review",ButtonKind::Secondary,self.job.is_none()).clicked();
            });
        });
        if confirm{self.confirm_install(ui.ctx());}else if discard{self.discard_review();}
    }
}

// RSCode extension editor geometry, translated to native egui. The compact
// overflow arrows are an Fe adaptation so a narrow split cannot strand a
// real tab; the ordinary width uses exact measured text + 20px padding.
fn detail_tab_width(ui:&egui::Ui,label:&str)->f32{
    (ui.painter().layout_no_wrap(label.to_owned(),egui::FontId::proportional(11.),egui::Color32::WHITE).size().x+20.).ceil()
}
fn detail_navbar(ui:&mut egui::Ui,paint:PaintPalette,navbar:egui::Rect,generation:u64,
    tabs:&[(DetailPage,&str,bool)],page:&mut DetailPage,offset:&mut f32){
    let measured=tabs.iter().filter(|(_,_,visible)|*visible).map(|(_,label,_)|detail_tab_width(ui,label)).sum::<f32>();
    let overflow=measured+20.>navbar.width();
    let arrow=18_f32.min((navbar.width()*0.25).max(0.));
    let viewport=if overflow{navbar.shrink2(egui::vec2(arrow,0.))}else{navbar};
    let padding=if overflow{2.}else{20.};
    let limit=(measured+padding-viewport.width()).max(0.);
    *offset=(*offset).clamp(0.,limit);
    if overflow&&ui.rect_contains_pointer(navbar){
        let dx=ui.input(|i|i.smooth_scroll_delta.x);
        if dx!=0.{*offset=(*offset-dx).clamp(0.,limit);}
    }
    if overflow{
        for (label,forward,rect) in [
            ("‹",false,egui::Rect::from_min_max(navbar.min,egui::pos2(viewport.left(),navbar.bottom()))),
            ("›",true,egui::Rect::from_min_max(egui::pos2(viewport.right(),navbar.top()),navbar.max)),
        ]{
            let allowed=if forward{*offset<limit}else{*offset>0.};
            let hit=ui.interact(rect,ui.make_persistent_id(("extension-nav-overflow",generation,forward)),
                if allowed{egui::Sense::click()}else{egui::Sense::hover()});
            if allowed&&hit.clicked(){
                let step=(viewport.width()*0.7).max(24.);
                *offset=(*offset+if forward{step}else{-step}).clamp(0.,limit);
            }
            ui.painter_at(rect).text(rect.center(),egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(18.),
                if allowed{paint.editor_fg}else{paint.disabled});
            hit.on_hover_text(if forward{"Scroll extension tabs right"}else{"Scroll extension tabs left"});
        }
    }
    let mut x=viewport.left()+padding-*offset;
    // Determine the newly clicked tab before painting any active underline.
    // One pointer-up frame must not leave two tabs drawn as active.
    let mut slots=Vec::new();
    for &(tab,label,visible) in tabs{
        if !visible{continue;}
        let width=detail_tab_width(ui,label);
        let rect=egui::Rect::from_min_size(egui::pos2(x,navbar.top()),egui::vec2(width,37.));
        x+=width;
        let clipped=rect.intersect(viewport);
        if clipped.width()<=0.{continue;}
        let hit=ui.interact(clipped,ui.make_persistent_id(("extension-detail-page",generation,tab)),egui::Sense::click());
        if hit.clicked(){*page=tab;}
        slots.push((tab,label,rect,clipped,hit));
    }
    for (tab,label,rect,clipped,hit) in slots{
        let checked=*page==tab;
        let color=if checked||hit.hovered(){paint.editor_fg}else{paint.dim};
        let painter=ui.painter_at(viewport);
        painter.text(rect.center(),egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(11.),color);
        if checked{painter.hline(clipped.x_range(),rect.bottom()-1.,egui::Stroke::new(1.,paint.accent));}
        if hit.has_focus(){painter.rect_stroke(clipped.shrink(1.),0.,egui::Stroke::new(1.,paint.focus_over(paint.editor)));}
    }
}
fn detail_column_widths(width:f32)->Option<(f32,f32)>{
    // Collapse to a vertical layout when the side's source-minimum and a
    // useful native Markdown column cannot both fit.
    let side=(width*0.25).max(175.);
    let main=width-side;
    (main>=220.).then_some((main,side))
}
fn feature_selector(ui:&mut egui::Ui,paint:PaintPalette,generation:u64,inventory:&FeatureInventory,selected:&mut FeatureKind){
    ui.add_space(8.);
    for kind in FeatureKind::ALL.into_iter().filter(|kind|inventory.has(*kind)){
        let (rect,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),22.),egui::Sense::hover());
        let hit=ui.interact(rect,ui.make_persistent_id(("extension-feature",generation,kind)),egui::Sense::click());
        if hit.clicked(){*selected=kind;}
        if *selected==kind{ui.painter().rect_filled(rect,0.,paint.list_row_over(paint.editor,false));}
        else if hit.hovered(){ui.painter().rect_filled(rect,0.,paint.hover_over(paint.editor));}
        ui.painter_at(rect).text(egui::pos2(rect.left()+20.,rect.center().y),egui::Align2::LEFT_CENTER,
            kind.label(),egui::FontId::proportional(13.),paint.editor_fg);
    }
}
fn feature_rows(ui:&mut egui::Ui,paint:PaintPalette,inventory:&FeatureInventory,selected:FeatureKind){
    egui::Frame::none().inner_margin(egui::Margin::same(12.)).show(ui,|ui|{
        ui.label(egui::RichText::new(selected.label()).size(15.6).color(paint.editor_fg));
        ui.add_space(12.);
        ui.weak("Selected manifest declarations only. Not activated or compatibility-certified.");
        if inventory.truncated{ui.weak("Supported contribution preview truncated at the safe display limit.");}
        ui.separator();
        let width=ui.available_width();
        for (index,row) in inventory.rows.iter().filter(|row|row.kind==selected).enumerate(){
            egui::Frame::none().fill(if index%2==0{paint.widget}else{paint.editor}).inner_margin(egui::Margin::symmetric(4.,2.)).show(ui,|ui|{
                let name=|ui:&mut egui::Ui|{ui.add(egui::Label::new(egui::RichText::new(&row.name).monospace().size(12.)).wrap());};
                let detail=|ui:&mut egui::Ui|{ui.add(egui::Label::new(egui::RichText::new(&row.detail).size(12.)).wrap());};
                if width>=260.{
                    ui.horizontal_top(|ui|{
                        let first=(ui.available_width()*0.45).max(1.);
                        ui.allocate_ui_with_layout(egui::vec2(first,0.),egui::Layout::top_down(egui::Align::Min),name);
                        ui.allocate_ui_with_layout(egui::vec2(ui.available_width().max(1.),0.),egui::Layout::top_down(egui::Align::Min),detail);
                    });
                }else{name(ui);detail(ui);}
            });
        }
    });
}
fn show_feature_inventory(ui:&mut egui::Ui,paint:PaintPalette,generation:u64,inventory:&FeatureInventory,selected:&mut Option<FeatureKind>){
    let Some(mut kind)=(*selected).filter(|kind|inventory.has(*kind)).or_else(||FeatureKind::ALL.into_iter().find(|kind|inventory.has(*kind)))else{
        ui.weak("No supported contributions to display.");return;
    };
    // RSCode extension_features.rs features_list_width: widest label +44,
    // minimum200; row22 and left20. Narrow Fe split stacks instead.
    let widest=FeatureKind::ALL.into_iter().filter(|kind|inventory.has(*kind)).map(|kind|
        ui.painter().layout_no_wrap(kind.label().into(),egui::FontId::proportional(13.),paint.editor_fg).size().x
    ).fold(0_f32,f32::max);
    let list_width=(widest+44.).ceil().max(200.);
    if ui.available_width()>=list_width+180.{
        ui.horizontal_top(|ui|{
            ui.allocate_ui_with_layout(egui::vec2(list_width,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_width(list_width);ui.spacing_mut().item_spacing.y=0.;
                feature_selector(ui,paint,generation,inventory,&mut kind);
            });
            // Frame::show inherits the parent's horizontal layout. Give
            // the content its own measured vertical column, otherwise the
            // title, notice, separator and rows form one off-screen line.
            let content_width=ui.available_width().max(1.);
            ui.allocate_ui_with_layout(egui::vec2(content_width,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.set_width(content_width);
                feature_rows(ui,paint,inventory,kind);
            });
        });
    }else{
        feature_selector(ui,paint,generation,inventory,&mut kind);
        feature_rows(ui,paint,inventory,kind);
    }
    *selected=Some(kind);
}

fn detail_prominent_button(ui:&mut egui::Ui,paint:PaintPalette,label:&str,enabled:bool)->egui::Response{
    let b=paint.extension_buttons;
    let fill=theme_ui::css_over(b.prominent,paint.editor);
    let hover=theme_ui::css_over(b.prominent_hover,paint.editor);
    let border=theme_ui::css_over(b.border,fill);
    ui.scope(|ui|{
        ui.spacing_mut().button_padding=egui::vec2(7.,1.);
        ui.spacing_mut().interact_size.y=24.;
        let v=ui.visuals_mut();v.override_text_color=Some(b.prominent_fg);
        let apply=|widget:&mut egui::style::WidgetVisuals,background|{
            widget.bg_fill=background;widget.weak_bg_fill=background;
            widget.bg_stroke=egui::Stroke::new(1.,border);widget.fg_stroke=egui::Stroke::new(1.,b.prominent_fg);
            widget.rounding=4.0.into();widget.expansion=0.;
        };
        apply(&mut v.widgets.inactive,fill);apply(&mut v.widgets.noninteractive,fill);
        apply(&mut v.widgets.hovered,hover);apply(&mut v.widgets.active,hover);apply(&mut v.widgets.open,fill);
        let response=ui.add_enabled(enabled,egui::Button::new(egui::RichText::new(label).size(12.).color(b.prominent_fg))
            .rounding(4.).min_size(egui::vec2(0.,24.)));
        if response.has_focus()&&enabled{ui.painter().rect_stroke(response.rect.expand(1.),4.,egui::Stroke::new(1.,paint.focus_over(paint.editor)));}
        response
    }).inner
}

fn paint_icon(ui:&egui::Ui,rect:egui::Rect,icon:IconVisual){
    let scale=(rect.width()/icon.dimensions.x.max(1.)).min(rect.height()/icon.dimensions.y.max(1.));
    let target=egui::Rect::from_center_size(rect.center(),icon.dimensions*scale);
    ui.painter().image(icon.texture,target,egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.,1.)),egui::Color32::WHITE);
}
fn compact_count(n:u64)->String{
    if n>=1_000_000{format!("{:.1}M",n as f64/1_000_000.)}
    else if n>=1_000{format!("{:.1}K",n as f64/1_000.)}
    else{n.to_string()}
}

/// Source-derived flat 62px extension identity row. Remote images and rich
/// HTML are never fetched or rendered; metadata is plain, bounded text.
struct IdentityRow<'a>{
    title:&'a str,
    description:&'a str,
    footer:&'a str,
    downloads:Option<u64>,
    selected:bool,
    icon:Option<IconVisual>,
    tip:String,
}
fn result_row(ui:&mut egui::Ui,paint:PaintPalette,entry:&SearchEntry,enabled:bool,selected:bool,icon:Option<IconVisual>)->egui::Response{
    let footer=format!("{} · {}",entry.id.namespace(),entry.version);
    identity_row(ui,paint,IdentityRow{title:&entry.display_name,description:&entry.description,footer:&footer,
        downloads:Some(entry.download_count),selected,icon,tip:format!("{} · {}\n{} downloads\n{}",entry.id.display(),entry.version,entry.download_count,entry.description)},enabled,false).0
}
fn managed_row(ui:&mut egui::Ui,paint:PaintPalette,entry:&ManagedEntry,enabled:bool,manage_enabled:bool,selected:bool,icon:Option<IconVisual>)->(egui::Response,egui::Response){
    let footer=format!("{} · {}",entry.id.namespace(),entry.version);
    let (description,provenance)=match &entry.provenance{
        Some(receipt)=>{
            let source=match receipt.source{InstalledSource::LocalVsix=>"Local VSIX",InstalledSource::OpenVsx=>"Open VSX"};
            let desc=format!("{source} · unsigned receipt");
            let checksum=if receipt.registry_checksum_verified_at_install{"Registry checksum matched at install."}else{"No registry checksum verified at install."};
            let detail=format!("{desc}.\nInstall-time archive SHA-256: {}\n{checksum}\nNot a signature or current integrity/trust guarantee.",receipt.sha256);
            (desc,detail)
        }
        None=>("Managed folder · provenance unknown".into(),"No local install receipt; provenance unknown.".into()),
    };
    let tip=format!("Inspect installed manifest: {} · {}\n{provenance}\nLicense: {}\n{}",entry.id.display(),entry.version,entry.license.as_deref().unwrap_or("Not declared"),entry.installed.root.display());
    let (response,row)=identity_row(ui,paint,IdentityRow{title:entry.id.name(),description:&description,footer:&footer,downloads:None,selected,icon,tip},enabled,true);
    let rect=egui::Rect::from_center_size(egui::pos2(row.right()-16.,row.top()+49.),egui::vec2(24.,20.));
    let gear=toolbar_icon_at(ui,rect,"managed-extension-gear","gear","Manage installed extension",paint,manage_enabled);
    (response,gear)
}
fn identity_row(ui:&mut egui::Ui,paint:PaintPalette,data:IdentityRow<'_>,enabled:bool,managed:bool)->(egui::Response,egui::Rect){
    let (row,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),ROW_HEIGHT),egui::Sense::hover());
    let hit=if managed{egui::Rect::from_min_max(row.min,egui::pos2((row.right()-30.).max(row.left()),row.bottom()))}else{row};
    let response=ui.interact(hit,ui.make_persistent_id("extension-identity-row"),if enabled{egui::Sense::click()}else{egui::Sense::hover()});
    response.widget_info(||egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel,enabled,data.selected,data.title));
    if data.selected{ui.painter().rect_filled(row,0.,paint.list_row_over(paint.sidebar,response.has_focus()));}
    else if enabled&&response.hovered(){ui.painter().rect_filled(row,0.,paint.hover_over(paint.sidebar));}
    if response.has_focus(){ui.painter().rect_stroke(row,0.,egui::Stroke::new(1.,paint.focus_over(paint.sidebar)));}
    let icon_size=if row.width()<155.{0.}else if row.width()<225.{24.}else{48.};
    if icon_size>0.{
        let center=egui::pos2(row.left()+16.+icon_size/2.,if icon_size<30.{row.top()+22.}else{row.center().y});
        if let Some(icon)=data.icon{paint_icon(ui,egui::Rect::from_center_size(center,egui::vec2(icon_size,icon_size)),icon);}
        else{workbench_icons::paint(ui,center,"extensions",icon_size*0.85,paint.dim);}
    }
    let x=row.left()+16.+if icon_size>0.{icon_size+8.}else{0.};
    let clip=egui::Rect::from_min_max(egui::pos2(x,row.top()),egui::pos2((row.right()-if managed{30.}else{8.}).max(x),row.bottom()));
    let painter=ui.painter().with_clip_rect(clip);
    let count=data.downloads.filter(|_|row.width()>=250.);
    let title_width=if count.is_some(){(clip.width()-47.).max(0.)}else{clip.width()};
    let line=|y:f32,text:String,size:f32,color:egui::Color32,width:f32|{
        let mut job=egui::text::LayoutJob::simple(text,egui::FontId::proportional(size),color,width.max(1.));
        job.wrap.max_rows=1;job.wrap.break_anywhere=true;
        let galley=painter.layout_job(job);
        painter.galley(egui::pos2(x,y-galley.size().y/2.),galley,color);
    };
    line(row.top()+13.,short(data.title),14.,if data.selected{paint.list_inactive_fg}else{paint.fg},title_width);
    if let Some(downloads)=count{
        painter.text(egui::pos2(row.right()-9.,row.top()+13.),egui::Align2::RIGHT_CENTER,compact_count(downloads),egui::FontId::proportional(11.),paint.dim);
    }
    line(row.top()+31.,short(data.description),12.,paint.dim,clip.width());
    line(row.top()+49.,short(data.footer),11.,paint.dim,clip.width());
    (response.on_hover_text(data.tip),row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_marketplace::ExtensionId;

    fn wait(panel:&mut MarketplacePanel,ctx:&egui::Context){
        let deadline=std::time::Instant::now()+Duration::from_secs(5);
        while panel.job.is_some(){
            panel.tick(ctx);assert!(std::time::Instant::now()<deadline,"{:?}",panel.status);thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn marketplace_header_and_rows_use_source_geometry(){
        let ctx=egui::Context::default();
        workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let paint=crate::chrome::paint_palette(&ctx);
        let mut panel=MarketplacePanel::default();panel.query="rust fixture".into();
        let entry=SearchEntry{id:ExtensionId::new("fixture","catalog").unwrap(),version:"1.2.3".into(),display_name:"Fixture".into(),description:"Synthetic".into(),download_count:1234,verified:true,icon:None};
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                ui.spacing_mut().item_spacing.y=0.;
                let before=ui.cursor().top();
                assert!(!panel.search_header(ui,paint));
                assert!((ui.cursor().top()-before-41.).abs()<=2.);
                panel.show_body(ui,paint,true,true);
                assert_eq!(result_row(ui,paint,&entry,true,false,None).rect.height(),62.);
            });
        });
        assert!(panel.job.is_none()&&panel.results.is_none()&&panel.review.is_none()&&panel.installed.is_empty());
        assert_eq!(compact_count(1234),"1.2K");
    }
    #[test]
    fn native_marketplace_field_reports_typing_and_optional_immediate_enter(){
        let ctx=egui::Context::default();workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let paint=crate::chrome::paint_palette(&ctx);
        let mut panel=MarketplacePanel::default();
        let frame=|panel:&mut MarketplacePanel,events:Vec<egui::Event>|{
            let mut submitted=false;
            let _=ctx.run(egui::RawInput{events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{submitted=panel.search_header(ui,paint);});
            });
            submitted
        };
        assert!(!frame(&mut panel,vec![]));
        ctx.memory_mut(|memory|memory.request_focus(egui::Id::new("fe-marketplace-search")));
        assert!(!frame(&mut panel,vec![egui::Event::Text("fixture query".into())]));
        assert_eq!(panel.query,"fixture query");
        let events=[true,false].into_iter().map(|pressed|egui::Event::Key{
            key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed,repeat:false,modifiers:egui::Modifiers::NONE,
        }).collect();
        assert!(frame(&mut panel,events),"explicit native Enter should submit");
        // Only the header widget is tested here; automatic scheduling is
        // covered by the synthetic worker tests below.
        assert!(panel.job.is_none()&&panel.results.is_none());
    }

    fn synthetic_page(query:&str,offset:u32)->SearchPage{
        SearchPage{entries:vec![SearchEntry{
            id:ExtensionId::new("fixture","catalog").unwrap(),version:"1.0.0".into(),
            display_name:if query.is_empty(){"Popular fixture".into()}else{format!("Result for {query}")},
            description:"Synthetic public metadata".into(),download_count:42,verified:false,icon:None,
        }],total:u64::from(offset)+1,offset}
    }
    #[test]
    fn actual_extensions_open_auto_browses_and_typing_debounces_to_latest_cached_query(){
        use std::sync::Mutex;
        let calls=Arc::new(Mutex::new(Vec::new()));
        let observed=calls.clone();
        let mut panel=MarketplacePanel::default();
        panel.search_provider=SearchProvider(Arc::new(move|query,offset,_|{
            observed.lock().unwrap().push((query.to_owned(),offset));
            Ok(synthetic_page(query,offset))
        }));
        let ctx=egui::Context::default();workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let paint=crate::chrome::paint_palette(&ctx);
        let start=Instant::now();
        let frame=|panel:&mut MarketplacePanel,now:Instant,events:Vec<egui::Event>|{
            let _=ctx.run(egui::RawInput{events,..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|panel.show_search_at(ui,paint,now));
            });
        };
        // Constructing the default workbench and hidden ticks send nothing.
        panel.tick(&ctx);assert!(calls.lock().unwrap().is_empty());
        assert!(!panel.opened&&panel.job.is_none());
        frame(&mut panel,start,vec![]);wait(&mut panel,&ctx);
        assert_eq!(&*calls.lock().unwrap(),&[(String::new(),0)]);
        assert_eq!(panel.results.as_ref().unwrap().1.entries[0].display_name,"Popular fixture");
        // Reopening uses the same session catalog result.
        frame(&mut panel,start+Duration::from_secs(1),vec![]);
        assert!(panel.job.is_none());assert_eq!(calls.lock().unwrap().len(),1);

        // Real widget input, no Enter; two edits inside the source 500ms
        // debounce become one bounded public query after the last edit.
        ctx.memory_mut(|m|m.request_focus(egui::Id::new("fe-marketplace-search")));
        frame(&mut panel,start+Duration::from_secs(2),vec![egui::Event::Text("r".into())]);
        assert_eq!(panel.query,"r");assert!(panel.job.is_none());
        frame(&mut panel,start+Duration::from_millis(2100),vec![egui::Event::Text("ust".into())]);
        assert_eq!(panel.query,"rust");assert!(panel.job.is_none());
        frame(&mut panel,start+Duration::from_millis(2599),vec![]);
        assert!(panel.job.is_none());assert_eq!(calls.lock().unwrap().len(),1);
        frame(&mut panel,start+Duration::from_millis(2600),vec![]);
        wait(&mut panel,&ctx);
        assert_eq!(&*calls.lock().unwrap(),&[(String::new(),0),("rust".into(),0)]);
        assert_eq!(panel.results.as_ref().unwrap().0,"rust");

        // Clearing input returns cached default results immediately; no
        // duplicate HTTP or hidden background query on ordinary reopen.
        panel.query.clear();frame(&mut panel,start+Duration::from_secs(3),vec![]);
        assert!(panel.job.is_none()&&panel.pending_search.is_none());
        assert_eq!(panel.results.as_ref().unwrap().0,"");
        assert_eq!(calls.lock().unwrap().len(),2);
        for n in 0..16{let key=format!("q{n}");panel.cache_put(key.clone(),synthetic_page(&key,0));}
        assert_eq!(panel.cache.len(),MAX_CACHED_PAGES);
    }

    #[test]
    fn populated_renderer_capture_does_not_launch_the_real_catalog_lifecycle(){
        let mut panel=MarketplacePanel::default();
        panel.search_provider=SearchProvider(Arc::new(|_,_,_|panic!("capture must not request public metadata")));
        panel.prepare_capture(true);
        let ctx=egui::Context::default();workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let paint=crate::chrome::paint_palette(&ctx);
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                panel.show_search(ui,paint);panel.show_body(ui,paint,true,true);
            });
        });
        assert!(panel.job.is_none()&&panel.pending_search.is_none()&&!panel.can_request());
        assert_eq!(panel.results.as_ref().unwrap().1.entries.len(),3);
        assert!(panel.status.as_ref().unwrap().contains("Synthetic"));
    }

    #[test]
    fn superseded_inflight_query_cannot_publish_even_if_transport_returns_after_cancel(){
        use std::sync::{Mutex,atomic::{AtomicBool,Ordering}};
        let calls=Arc::new(Mutex::new(Vec::new()));
        let started=Arc::new(AtomicBool::new(false));
        let called=calls.clone();let entered=started.clone();
        let mut panel=MarketplacePanel::default();
        panel.search_provider=SearchProvider(Arc::new(move|query,offset,token|{
            called.lock().unwrap().push(query.to_owned());
            if query=="slow"{
                entered.store(true,Ordering::Release);
                let deadline=Instant::now()+Duration::from_secs(2);
                while !token.is_cancelled()&&Instant::now()<deadline{thread::sleep(Duration::from_millis(2));}
            }
            // Intentionally returns a reply even after cancellation, like
            // an already queued HTTP result.
            Ok(synthetic_page(query,offset))
        }));
        let ctx=egui::Context::default();let start=Instant::now();
        panel.query="slow".into();panel.observe_query(start,false,&ctx);
        panel.drive_search(start+SEARCH_DEBOUNCE,&ctx);
        let deadline=Instant::now()+Duration::from_secs(2);
        while !started.load(Ordering::Acquire){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(2));}
        panel.query="latest".into();
        panel.observe_query(start+Duration::from_millis(600),false,&ctx);
        wait(&mut panel,&ctx);
        assert!(panel.results.is_none(),"canceled stale reply must never publish");
        assert_eq!(panel.pending_search.as_ref().unwrap().query,"latest");
        // Hidden tick cannot start the deferred request.
        panel.tick(&ctx);assert!(panel.job.is_none());
        panel.drive_search(start+Duration::from_millis(1100),&ctx);
        wait(&mut panel,&ctx);
        assert_eq!(panel.results.as_ref().unwrap().0,"latest");
        assert_eq!(&*calls.lock().unwrap(),&["slow".to_owned(),"latest".to_owned()]);
    }

    #[test]
    fn exact_release_switch_close_and_hide_do_not_replace_selected_editor_from_stale_reply(){
        use std::sync::atomic::{AtomicBool,Ordering};
        let ctx=egui::Context::default();
        let mut panel=MarketplacePanel::default();
        let started=Arc::new(AtomicBool::new(false));let signal=started.clone();
        panel.release_provider=ReleaseProvider(Arc::new(move|entry,token|{
            if entry.id.name()=="slow"{
                signal.store(true,Ordering::Release);
                let deadline=Instant::now()+Duration::from_secs(2);
                while !token.is_cancelled()&&Instant::now()<deadline{thread::sleep(Duration::from_millis(2));}
            }
            // Deliberately return stale data even if cancellation races it.
            Ok(ReleaseDetails{id:entry.id.clone(),version:entry.version.clone(),display_name:entry.display_name.clone(),
                description:entry.description.clone(),license:Some("MIT".into()),verified:false,package:None})
        }));
        let entry=|name:&str|SearchEntry{id:ExtensionId::new("fixture",name).unwrap(),version:"1.0.0".into(),
            display_name:name.into(),description:"Exact selected release".into(),download_count:17,verified:false,icon:None};
        panel.begin_release(entry("slow"),&ctx);
        let deadline=Instant::now()+Duration::from_secs(2);
        while !started.load(Ordering::Acquire){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(2));}
        panel.begin_release(entry("latest"),&ctx);
        wait(&mut panel,&ctx);
        assert!(panel.editor_visible());
        assert_eq!(panel.release.as_ref().unwrap().id.name(),"latest");
        assert_eq!(panel.editor_title(),Some("Extension: latest"));
        let generation=panel.editor.as_ref().unwrap().generation;
        panel.hide_editor();assert!(panel.editor_open()&&!panel.editor_visible());
        panel.focus_editor();assert!(panel.editor_visible());
        assert_eq!(panel.editor.as_ref().unwrap().generation,generation);
        // Sidebar typing affects only its own result list, not the open tab.
        panel.opened=true;panel.query="other query".into();
        panel.observe_query(Instant::now(),false,&ctx);
        assert_eq!(panel.release.as_ref().unwrap().id.name(),"latest");
        panel.pending_search=None;
        panel.begin_release(entry("slow"),&ctx);
        panel.close_editor();wait(&mut panel,&ctx);
        assert!(!panel.editor_open()&&panel.release.is_none()&&panel.review.is_none());
    }

    #[test]
    fn actual_sidebar_click_opens_central_extension_editor_without_replacing_file_or_results(){
        let tmp=tempfile::tempdir().unwrap();
        let path=tmp.path().join("prior.rs");std::fs::write(&path,"fn prior() {}").unwrap();
        let ctx=egui::Context::default();let mut app=crate::App::new(&ctx,None);
        app.open(path);
        let prior=app.current.expect("actual prior file");let prior_id=app.tabs[prior].id;
        let prior_text=app.tabs[prior].model.doc.to_string();
        let entry=SearchEntry{id:ExtensionId::new("fixture","composer").unwrap(),version:"1.2.3".into(),
            display_name:"Fixture Composer".into(),description:"Fixture extension metadata".into(),download_count:42_000,verified:false,icon:None};
        app.extensions.marketplace.opened=true;
        app.extensions.marketplace.results=Some((String::new(),SearchPage{entries:vec![entry.clone()],total:1,offset:0}));
        app.act(crate::Action::Extensions);
        let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),events,..Default::default()
        },|ctx|app.draw(ctx));
        fn find(shape:&egui::Shape,label:&str)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==label=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().find_map(|shape|find(shape,label)),
                _=>None,
            }
        }
        let before=frame(&mut app,vec![]);
        let pos=before.shapes.iter().find_map(|shape|find(&shape.shape,"Fixture Composer")).expect("rendered search result");
        for pressed in [true,false]{
            frame(&mut app,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        assert!(app.extensions.editor_visible());
        wait(&mut app.extensions.marketplace,&ctx);
        let out=frame(&mut app,vec![]);
        let tab=out.shapes.iter().find_map(|shape|find(&shape.shape,"Extension: Fixture Composer")).expect("real connected extension tab");
        let details=out.shapes.iter().find_map(|shape|find(&shape.shape,"DETAILS")).expect("central Details navbar");
        assert!(details.x>pos.x&&details.y>tab.y);
        assert_eq!(app.extensions.marketplace.results.as_ref().unwrap().1.entries[0],entry);
        assert_eq!(app.extensions.marketplace.release.as_ref().unwrap().version,"1.2.3");
        assert_eq!(app.current.map(|i|app.tabs[i].id),Some(prior_id));
        frame(&mut app,vec![egui::Event::Text("must not edit the prior file".into())]);
        assert_eq!(app.tabs[prior].model.doc.to_string(),prior_text);
        // Actual file tab click hides but keeps the extension tab/selection.
        let file_tab=out.shapes.iter().find_map(|shape|find(&shape.shape,"prior.rs")).expect("prior file tab remains visible");
        for pressed in [true,false]{
            frame(&mut app,vec![egui::Event::PointerMoved(file_tab),egui::Event::PointerButton{
                pos:file_tab,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        assert!(app.extensions.editor_open()&&!app.extensions.editor_visible());
        let out=frame(&mut app,vec![]);
        let tab=out.shapes.iter().find_map(|shape|find(&shape.shape,"Extension: Fixture Composer")).expect("retained inactive extension tab");
        for pressed in [true,false]{
            frame(&mut app,vec![egui::Event::PointerMoved(tab),egui::Event::PointerButton{
                pos:tab,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        assert!(app.extensions.editor_visible());
        assert_eq!(app.extensions.marketplace.release.as_ref().unwrap().version,"1.2.3");
        let active=frame(&mut app,vec![]);
        let title_pos=active.shapes.iter().find_map(|shape|find(&shape.shape,"Extension: Fixture Composer")).unwrap();
        fn collect(shape:&egui::Shape,label:&str,positions:&mut Vec<egui::Pos2>){
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==label=>positions.push(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().for_each(|shape|collect(shape,label,positions)),
                _=>{}
            }
        }
        // The RSCode-derived Fit strip paints close-small (U+ECEE),
        // not the previous large close Codicon. Still locate and click the
        // real rendered affordance; do not substitute a guessed rectangle.
        let glyph='\u{ecee}'.to_string();
        let mut positions=Vec::new();
        for shape in &active.shapes{collect(&shape.shape,&glyph,&mut positions);}
        let close=positions.into_iter().filter(|p|p.x>title_pos.x&&(p.y-title_pos.y).abs()<8.)
            .min_by(|a,b|a.x.total_cmp(&b.x)).expect("actual connected extension tab close glyph");
        for pressed in [true,false]{
            frame(&mut app,vec![egui::Event::PointerMoved(close),egui::Event::PointerButton{
                pos:close,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        assert!(!app.extensions.editor_open());
        assert_eq!(app.current.map(|i|app.tabs[i].id),Some(prior_id));
        assert_eq!(app.tabs[prior].model.doc.to_string(),prior_text);
    }

    #[test]
    fn canceled_search_cannot_publish_a_reply_already_queued(){
        let ctx=egui::Context::default();
        let mut panel=MarketplacePanel::default();
        let (tx,rx)=mpsc::sync_channel(1);let token=Cancellation::default();
        panel.job=Some(Job{replies:rx,cancel:Some(token),kind:JobKind::Search});
        tx.send(Ok(Reply::Search{query:"fixture".into(),page:SearchPage{entries:vec![],total:0,offset:0}})).ok().unwrap();
        panel.cancel();panel.tick(&ctx);
        assert!(panel.job.is_none()&&panel.results.is_none());
        assert!(panel.status.as_deref().unwrap().contains("canceled"));
    }

    // Independently authored minimal stored ZIP32; no real user extension,
    // network request, native runtime or user's actual extension store.
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    fn fixture_vsix()->Vec<u8>{
        fn u16(b:&mut Vec<u8>,n:u16){b.extend(n.to_le_bytes());}
        fn u32(b:&mut Vec<u8>,n:u32){b.extend(n.to_le_bytes());}
        fn crc32(bytes:&[u8])->u32{
            let mut crc=0xffff_ffffu32;
            for &byte in bytes{crc^=u32::from(byte);for _ in 0..8{crc=(crc>>1)^(0xedb8_8320u32&0u32.wrapping_sub(crc&1));}}
            !crc
        }
        let files:[(&str,&[u8]);2]=[
            ("extension/package.json",br#"{"publisher":"fixture","name":"catalog-ui","version":"1.0.0","license":"MIT","engines":{"vscode":"*"},"main":"entry.cjs"}"#),
            ("extension/entry.cjs",b"throw new Error('fixture must never execute on install');")
        ];
        let mut body=Vec::new();let mut central=Vec::new();
        for (name,data) in files{
            let offset=body.len() as u32;let crc=crc32(data);let len=data.len() as u32;
            u32(&mut body,0x04034b50);u16(&mut body,20);u16(&mut body,0);u16(&mut body,0);u16(&mut body,0);u16(&mut body,0);
            u32(&mut body,crc);u32(&mut body,len);u32(&mut body,len);u16(&mut body,name.len() as u16);u16(&mut body,0);
            body.extend(name.as_bytes());body.extend(data);
            u32(&mut central,0x02014b50);u16(&mut central,20);u16(&mut central,20);u16(&mut central,0);u16(&mut central,0);u16(&mut central,0);u16(&mut central,0);
            u32(&mut central,crc);u32(&mut central,len);u32(&mut central,len);u16(&mut central,name.len() as u16);u16(&mut central,0);u16(&mut central,0);u16(&mut central,0);u16(&mut central,0);
            u32(&mut central,0);u32(&mut central,offset);central.extend(name.as_bytes());
        }
        let start=body.len() as u32;let size=central.len() as u32;body.extend(central);
        u32(&mut body,0x06054b50);u16(&mut body,0);u16(&mut body,0);u16(&mut body,2);u16(&mut body,2);
        u32(&mut body,size);u32(&mut body,start);u16(&mut body,0);body
    }
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    #[test]
    fn local_vsix_review_is_inert_then_explicit_worker_installs_into_temporary_store(){
        let dir=tempfile::tempdir().unwrap();let root=dir.path().canonicalize().unwrap();
        let archive=root.join("fixture.vsix");std::fs::write(&archive,fixture_vsix()).unwrap();
        let dest=root.join("managed");std::fs::create_dir(&dest).unwrap();
        let ctx=egui::Context::default();workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let mut panel=MarketplacePanel::default();
        panel.confirm_install(&ctx);assert!(panel.job.is_none());
        panel.begin_local(archive,Some(Store::at_existing_directory(&dest).unwrap()),&ctx);
        wait(&mut panel,&ctx);
        let review=panel.review.as_ref().expect("review before installing");
        assert_eq!(review.package.summary().id.display(),"fixture.catalog-ui");
        assert_eq!(review.package.summary().license.as_deref(),Some("MIT"));
        let final_path=review.store.destination(&review.package);
        assert!(!final_path.exists());
        let paint=crate::chrome::paint_palette(&ctx);
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|panel.show_editor_body(ui,paint,true,true));
        });
        assert!(!final_path.exists()&&panel.installed.is_empty(),"painting review must not install");
        panel.confirm_install(&ctx);wait(&mut panel,&ctx);
        assert_eq!(panel.installed.len(),1,"{:?}",panel.status);
        let manifest=&panel.installed[0].installed.manifest;
        assert_eq!(manifest,&final_path.join("package.json"));
        assert!(manifest.is_file()&&final_path.join("entry.cjs").is_file());
        let reg=fe_extensions::Registry::load(std::slice::from_ref(manifest)).unwrap();
        assert!(reg.get("fixture.catalog-ui").unwrap().manifest.has_main);
        assert!(panel.take_inspect().is_none(),"installation does not inspect or activate automatically");
        let install_hash=panel.installed[0].provenance.as_ref().unwrap().sha256.clone();
        assert_eq!(panel.installed[0].provenance.as_ref().unwrap().source,InstalledSource::LocalVsix);
        drop(panel);

        // A previous launch's real managed install is visible on explicit
        // refresh without loading assets or starting a runtime. Legacy
        // matching folders without a receipt are identified as unknown.
        let legacy=dest.join("fixture.legacy-2.0.0");std::fs::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join("package.json"),br#"{"publisher":"fixture","name":"legacy","version":"2.0.0","license":"MIT"}"#).unwrap();
        let invalid=dest.join("replacement");std::fs::create_dir(&invalid).unwrap();
        std::fs::write(invalid.join("package.json"),br#"{"publisher":"fixture","name":"wrong","version":"1.0.0"}"#).unwrap();
        let mut restarted=MarketplacePanel::default();
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|restarted.show_body(ui,paint,true,true));
        });
        assert!(restarted.job.is_none()&&restarted.installed.is_empty()&&restarted.inventory.is_none());
        restarted.begin_inventory(Some(Store::at_existing_directory(&dest).unwrap()),&ctx);
        wait(&mut restarted,&ctx);
        assert_eq!(restarted.installed.len(),2,"{:?}",restarted.status);
        let listed=restarted.installed.iter().find(|entry|entry.id.display()=="fixture.catalog-ui").unwrap();
        let provenance=listed.provenance.as_ref().unwrap();
        assert_eq!(provenance.source,InstalledSource::LocalVsix);
        assert_eq!(provenance.sha256,install_hash);
        assert!(!provenance.registry_checksum_verified_at_install);
        assert!(restarted.installed.iter().find(|entry|entry.id.display()=="fixture.legacy").unwrap().provenance.is_none());
        let inventory=restarted.inventory.as_ref().unwrap();
        assert_eq!(inventory.location,dest);assert_eq!(inventory.rejected,1);
        assert!(restarted.take_inspect().is_none());
    }

    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    #[test]
    fn actual_managed_removal_requires_review_and_current_guard_then_retains_whole_package(){
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
        let dest=root.join("managed");std::fs::create_dir(&dest).unwrap();
        let archive=root.join("fixture.vsix");std::fs::write(&archive,fixture_vsix()).unwrap();
        let ctx=egui::Context::default();workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let paint=crate::chrome::paint_palette(&ctx);
        let mut panel=MarketplacePanel::default();
        panel.begin_local(archive,Some(Store::at_existing_directory(&dest).unwrap()),&ctx);
        wait(&mut panel,&ctx);
        panel.confirm_install(&ctx);wait(&mut panel,&ctx);
        let entry=panel.installed.first().unwrap().clone();
        let original=entry.installed.root.clone();
        let extra=original.join("local-extra.txt");std::fs::write(&extra,b"preserve unknown bytes").unwrap();
        // The source-like installed row separates Manage from the inspect
        // hit rectangle. A real gear click must not open the manifest.
        let mut gear_rect=None;
        let _=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                let (inspect,gear)=managed_row(ui,paint,&entry,true,true,false,None);
                assert!(!inspect.rect.intersects(gear.rect));
                gear_rect=Some(gear.rect);
            });
        });
        let gear_pos=gear_rect.unwrap().center();
        let mut gear_clicked=false;let mut inspect_clicked=false;
        for pressed in [true,false]{
            let _=ctx.run(egui::RawInput{events:vec![egui::Event::PointerMoved(gear_pos),egui::Event::PointerButton{
                pos:gear_pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }],..Default::default()},|ctx|{
                egui::CentralPanel::default().show(ctx,|ui|{
                    let (inspect,gear)=managed_row(ui,paint,&entry,true,true,false,None);
                    gear_clicked|=gear.clicked();inspect_clicked|=inspect.clicked();
                });
            });
        }
        assert!(gear_clicked&&!inspect_clicked);

        let mut legacy=entry.clone();legacy.provenance=None;
        panel.begin_removal(legacy,Some(Store::at_existing_directory(&dest).unwrap()),true,&ctx);
        assert!(panel.job.is_none());
        panel.begin_removal(entry.clone(),Some(Store::at_existing_directory(&dest).unwrap()),false,&ctx);
        assert!(panel.job.is_none());
        panel.begin_removal(entry.clone(),Some(Store::at_existing_directory(&dest).unwrap()),true,&ctx);
        wait(&mut panel,&ctx);
        let backup=panel.removal.as_ref().unwrap().review.summary().backup.clone();
        assert!(original.exists()&&!backup.exists());
        assert!(panel.blocks_manifest_actions());
        panel.discard_removal();
        assert!(original.exists()&&!backup.exists()&&!panel.blocks_manifest_actions());
        panel.begin_removal(entry,Some(Store::at_existing_directory(&dest).unwrap()),true,&ctx);
        wait(&mut panel,&ctx);
        let backup=panel.removal.as_ref().unwrap().review.summary().backup.clone();
        panel.confirm_removal(false,&ctx);
        assert!(panel.removal.is_some()&&panel.job.is_none()&&original.exists()&&!backup.exists());
        // Rendering the actual confirmation card is inert. An affirmative
        // click on the rendered native action, after rechecking the current
        // workbench guard, is the only publication of the reversible move.
        let frame=|panel:&mut MarketplacePanel,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,900.))),events,..Default::default()
        },|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|panel.show_editor_body(ui,paint,false,true));
        });
        let output=frame(&mut panel,vec![]);
        fn action_pos(shape:&egui::Shape)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text=="Move to recovery backup"=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(v)=>v.iter().find_map(action_pos),
                _=>None,
            }
        }
        let pos=output.shapes.iter().find_map(|shape|action_pos(&shape.shape)).expect("native explicit confirmation action");
        assert!(original.exists()&&!backup.exists());
        for pressed in [true,false]{
            frame(&mut panel,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);
        }
        wait(&mut panel,&ctx);
        assert!(!original.exists()&&backup.join("package.json").is_file());
        assert_eq!(std::fs::read(backup.join("local-extra.txt")).unwrap(),b"preserve unknown bytes");
        assert_eq!(panel.last_removed.as_ref().unwrap().paths.backup,backup);
        assert!(panel.installed.is_empty()&&!panel.blocks_manifest_actions());
        panel.begin_inventory(Some(Store::at_existing_directory(&dest).unwrap()),&ctx);
        wait(&mut panel,&ctx);
        assert!(panel.installed.is_empty(),"retained backup is not an installed package");
        assert!(backup.exists(),"refresh must not delete recovery data");
    }
    fn asset_entry(name:&str,version:&str)->SearchEntry{
        SearchEntry{id:ExtensionId::new("fixture",name).unwrap(),version:version.into(),display_name:name.into(),
            description:"Synthetic registry metadata".into(),download_count:1,verified:false,icon:None}
    }
    fn select_fixture_assets(panel:&mut MarketplacePanel,ctx:&egui::Context,entry:SearchEntry,
        read:impl FnOnce(&Cancellation)->Result<ReleaseAssets,Error>+Send+'static)->AssetIdentity{
        let generation=panel.new_editor(format!("Extension: {}",entry.display_name),Some(entry.clone())).unwrap();
        let identity=AssetIdentity{generation,id:entry.id,version:entry.version};
        panel.queue_assets(PendingAssets{identity:identity.clone(),source:AssetSource::Fixture(Box::new(read))},ctx);
        identity
    }
    fn wait_assets(panel:&mut MarketplacePanel,ctx:&egui::Context){
        let deadline=Instant::now()+Duration::from_secs(5);
        while panel.asset_job.is_some()||panel.pending_assets.is_some(){
            panel.poll_assets(ctx);assert!(Instant::now()<deadline,"asset worker timeout");
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn asset_selection_serializes_one_worker_and_discards_canceled_generations(){
        use std::sync::atomic::{AtomicBool,AtomicUsize,Ordering};
        let ctx=egui::Context::default();let mut panel=MarketplacePanel::default();
        let entered=Arc::new(AtomicBool::new(false));let finish=Arc::new(AtomicBool::new(false));
        let count=Arc::new(AtomicUsize::new(0));
        let a=entered.clone();let b=finish.clone();let n=count.clone();
        let slow=select_fixture_assets(&mut panel,&ctx,asset_entry("same","1.0.0"),move|_token|{
            n.fetch_add(1,Ordering::SeqCst);a.store(true,Ordering::Release);
            let deadline=Instant::now()+Duration::from_secs(3);
            while !b.load(Ordering::Acquire)&&Instant::now()<deadline{thread::sleep(Duration::from_millis(2));}
            // A result may race cancellation even after the network layer
            // finished; the owner must not publish this stale document.
            Ok(ReleaseAssets{readme:Asset::Ready("# stale".into()),changelog:Asset::NotAdvertised,icon:Asset::NotAdvertised})
        });
        let deadline=Instant::now()+Duration::from_secs(2);
        while !entered.load(Ordering::Acquire){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(2));}
        let n=count.clone();
        let _middle=select_fixture_assets(&mut panel,&ctx,asset_entry("same","2.0.0"),move|_|{
            n.fetch_add(100,Ordering::SeqCst);Err(Error::Invalid("superseded generation must not start"))
        });
        let n=count.clone();
        let latest=select_fixture_assets(&mut panel,&ctx,asset_entry("same","3.0.0"),move|_|{
            n.fetch_add(1,Ordering::SeqCst);Ok(ReleaseAssets{readme:Asset::Ready("# latest".into()),
                changelog:Asset::Unavailable("fixture unavailable".into()),icon:Asset::NotAdvertised})
        });
        assert_eq!(panel.asset_job.as_ref().unwrap().identity,slow);
        assert!(panel.asset_job.as_ref().unwrap().cancel.is_cancelled());
        assert_eq!(panel.pending_assets.as_ref().unwrap().identity,latest);
        assert!(panel.selected_assets().is_none()&&panel.selected_assets_loading());
        assert_eq!(count.load(Ordering::SeqCst),1);
        finish.store(true,Ordering::Release);
        wait_assets(&mut panel,&ctx);
        let assets=panel.selected_assets().expect("latest exact release assets");
        assert_eq!(assets.identity,latest);
        assert_eq!(assets.readme,Asset::Ready(markdown::parse("# latest")));
        assert!(matches!(assets.changelog,Asset::Unavailable(_)));
        assert_eq!(count.load(Ordering::SeqCst),2);

        // A cached result cannot leak into a reopened same-version editor.
        panel.close_editor();let generation=panel.new_editor("Extension: same".into(),Some(asset_entry("same","3.0.0"))).unwrap();
        assert_ne!(generation,latest.generation);
        assert!(panel.selected_assets().is_none());
        assert!(panel.pending_assets.is_none());
    }
    #[test]
    fn actual_extension_editor_details_changelog_switch_and_inert_link_click(){
        let ctx=egui::Context::default();let mut app=crate::App::new(&ctx,None);
        let tmp=tempfile::tempdir().unwrap();let path=tmp.path().join("untouched.rs");
        std::fs::write(&path,"fn untouched() {}").unwrap();app.open(path);
        let prior=app.current.expect("synthetic prior tab");
        let original=app.tabs[prior].model.doc.to_string();
        app.extensions.marketplace.opened=true;
        app.act(crate::Action::Extensions);
        let identity=select_fixture_assets(&mut app.extensions.marketplace,&ctx,asset_entry("fixture-details","1.2.3"),|_|{
            Ok(ReleaseAssets{readme:Asset::Ready("# Exact README heading\n\n[Fixture link](https://forbidden.invalid/x)\n\n![Badge](https://forbidden.invalid/asset.png)\n\n<script>literal</script>".into()),
                changelog:Asset::Ready("# Exact changelog heading\n\n- Actual release note".into()),icon:Asset::NotAdvertised})
        });
        wait_assets(&mut app.extensions.marketplace,&ctx);
        let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,900.))),events,..Default::default()
        },|ctx|app.draw(ctx));
        fn locate(shape:&egui::Shape,text:&str)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==text=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(children)=>children.iter().find_map(|child|locate(child,text)),
                _=>None,
            }
        }
        let find=|out:&egui::FullOutput,text:&str|out.shapes.iter().find_map(|shape|{
            locate(&shape.shape,text).filter(|pos|shape.clip_rect.contains(*pos))
        });
        let click=|app:&mut crate::App,pos:egui::Pos2|{
            for pressed in [true,false]{
                let out=frame(app,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                    pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
                }]);
                assert!(out.platform_output.open_url.is_none(),"inert extension presentation cannot open URL");
            }
        };
        let out=frame(&mut app,vec![]);
        assert!(find(&out,"Exact README heading").is_some());
        assert!(find(&out,"Exact changelog heading").is_none());
        let details=find(&out,"DETAILS").unwrap();let changelog=find(&out,"CHANGELOG").unwrap();
        let widths=ctx.fonts(|fonts|["DETAILS","CHANGELOG"].map(|label|
            (fonts.layout_no_wrap(label.to_owned(),egui::FontId::proportional(11.),egui::Color32::WHITE).size().x+20.).ceil()));
        assert!((changelog.x-details.x-(widths[0]+widths[1])*0.5).abs()<1.5);
        assert!((details.y-changelog.y).abs()<1.);
        // Actual navbar border is exactly half the 37px source-height below its label center.
        fn has_nav_border(shape:&egui::Shape,center:egui::Pos2)->bool{
            match shape{
                egui::Shape::LineSegment{points,..}=>{
                    (points[0].y-center.y-18.).abs()<1.5&&(points[1].y-points[0].y).abs()<1.
                        &&points[0].x<=center.x-20.&&points[1].x>center.x+80.
                }
                egui::Shape::Vec(children)=>children.iter().any(|shape|has_nav_border(shape,center)),
                _=>false,
            }
        }
        assert!(out.shapes.iter().any(|shape|has_nav_border(&shape.shape,details)),"37px source navbar");
        let readme=find(&out,"Exact README heading").unwrap();
        assert!(find(&out,"Identifier").unwrap().x>readme.x+50.);
        assert!(find(&out,"FEATURES").is_none(),"no unsupported gallery features tab");
        assert!(find(&out,"[Image: Badge]").is_some());
        assert!(find(&out,"<script>literal</script>").is_some());
        click(&mut app,find(&out,"Fixture link").expect("inert link label"));
        assert_eq!(app.extensions.marketplace.editor.as_ref().unwrap().page,DetailPage::Details);
        click(&mut app,find(&out,"CHANGELOG").expect("real changelog tab"));
        let change=frame(&mut app,vec![]);
        assert!(find(&change,"Exact changelog heading").is_some());
        assert!(find(&change,"Actual release note").is_some());
        assert!(find(&change,"Exact README heading").is_none());
        assert!(find(&change,"Identifier").is_none(),"Changelog is full width without side metadata");
        assert_eq!(app.extensions.marketplace.editor.as_ref().unwrap().page,DetailPage::Changelog);
        click(&mut app,find(&change,"DETAILS").expect("real details tab"));
        let out=frame(&mut app,vec![]);
        assert!(find(&out,"Exact README heading").is_some());
        assert_eq!(app.extensions.marketplace.selected_assets().unwrap().identity,identity);
        assert!(app.extensions.marketplace.asset_job.is_none()&&app.extensions.marketplace.pending_assets.is_none());
        assert!(app.extensions.marketplace.review.is_none()&&app.extensions.marketplace.removal.is_none());
        assert_eq!(app.tabs[prior].model.doc.to_string(),original);
    }

    #[test]
    fn detail_layout_retains_source_column_minimum_and_real_overflow_click(){
        assert_eq!(detail_column_widths(800.),Some((600.,200.)));
        assert_eq!(detail_column_widths(560.),Some((385.,175.)));
        assert_eq!(detail_column_widths(390.),None);
        let ctx=egui::Context::default();
        let paint=crate::chrome::paint_palette(&ctx);
        let mut page=DetailPage::Details;let mut offset=0.;
        let tabs=[(DetailPage::Details,"DETAILS",true),(DetailPage::Features,"FEATURES",true),(DetailPage::Changelog,"CHANGELOG",true)];
        let frame=|page:&mut DetailPage,offset:&mut f32,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(150.,200.))),events,..Default::default()
        },|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                let (nav,_)=ui.allocate_exact_size(egui::vec2(ui.available_width(),37.),egui::Sense::hover());
                detail_navbar(ui,paint,nav,7,&tabs,page,offset);
            });
        });
        fn locate(shape:&egui::Shape,text:&str)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==text=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(children)=>children.iter().find_map(|shape|locate(shape,text)),
                _=>None,
            }
        }
        let find=|out:&egui::FullOutput,text:&str|out.shapes.iter().find_map(|shape|{
            locate(&shape.shape,text).filter(|pos|shape.clip_rect.contains(*pos))
        });
        let click=|page:&mut DetailPage,offset:&mut f32,pos:egui::Pos2|{
            for pressed in [true,false]{frame(page,offset,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
            }]);}
        };
        let first=frame(&mut page,&mut offset,vec![]);
        let right=find(&first,"›").expect("narrow tab strip scroll control");
        assert!(find(&first,"CHANGELOG").is_none());
        click(&mut page,&mut offset,right);
        assert!(offset>0.);
        assert_eq!(page,DetailPage::Details,"scrolling cannot activate a clipped tab");
        for _ in 0..5{
            let out=frame(&mut page,&mut offset,vec![]);
            if let Some(pos)=find(&out,"CHANGELOG"){
                click(&mut page,&mut offset,pos);break;
            }
            click(&mut page,&mut offset,right);
        }
        assert_eq!(page,DetailPage::Changelog,"narrow native Changelog is still reachable");
    }
    #[test]
    fn contribution_preview_has_bounded_literal_rows_from_validated_manifest(){
        let keys=(0..50).map(|index|format!(r#"{{"command":"fixture.k{index}","key":"ctrl+k"}}"#)).collect::<Vec<_>>().join(",");
        let manifest=fe_extensions::parse_manifest(format!(r#"{{"publisher":"fixture","name":"bounded","version":"1.0.0","engines":{{"vscode":"*"}},"contributes":{{"keybindings":[{keys}],"languages":[{{"id":"fixture-lang"}}]}}}}"#).as_bytes()).unwrap();
        let inventory=FeatureInventory::from_manifest(&manifest);
        assert_eq!(inventory.rows.iter().filter(|row|row.kind==FeatureKind::Keybindings).count(),FEATURE_ROWS_PER_KIND);
        assert!(inventory.truncated&&inventory.has(FeatureKind::Languages));
        let (text,truncated)=feature_text(&"💡".repeat(300));
        assert!(truncated&&text.chars().count()==161);
        assert_eq!(feature_text("name\u{202e}\n").0,"name��");
    }
    #[cfg(any(target_vendor="apple",target_os="linux",target_os="android"))]
    #[test]
    fn actual_installed_manifest_features_tab_uses_real_validated_rows_without_activation(){
        let ctx=egui::Context::default();let mut app=crate::App::new(&ctx,None);
        let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
        let dest=root.join("managed");std::fs::create_dir(&dest).unwrap();
        let package=dest.join("fixture.inventory-1.0.0");std::fs::create_dir(&package).unwrap();
        std::fs::write(package.join("package.json"),br#"{"publisher":"fixture","name":"inventory","version":"1.0.0","engines":{"vscode":"*"},"main":"entry.cjs","contributes":{"keybindings":[{"command":"fixture.command","key":"ctrl+alt+p"}],"languages":[{"id":"fixture-lang","aliases":["Fixture Language"],"extensions":[".fixture"]}],"themes":[{"label":"Fixture Theme","uiTheme":"vs-dark","path":"theme.json"}]}}"#).unwrap();
        std::fs::write(package.join("entry.cjs"),b"throw new Error('must never execute during inventory');").unwrap();
        app.extensions.marketplace.opened=true;app.act(crate::Action::Extensions);
        app.extensions.marketplace.begin_inventory(Some(Store::at_existing_directory(&dest).unwrap()),&ctx);
        wait(&mut app.extensions.marketplace,&ctx);
        let managed=app.extensions.marketplace.installed.iter().find(|item|item.id.display()=="fixture.inventory").unwrap().clone();
        app.extensions.marketplace.begin_installed_detail(managed,&ctx);
        wait(&mut app.extensions.marketplace,&ctx);
        let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput{
            screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,900.))),events,..Default::default()
        },|ctx|app.draw(ctx));
        fn locate(shape:&egui::Shape,text:&str)->Option<egui::Pos2>{
            match shape{
                egui::Shape::Text(t) if t.galley.job.text==text=>Some(t.pos+t.galley.size()*0.5),
                egui::Shape::Vec(children)=>children.iter().find_map(|shape|locate(shape,text)),
                _=>None,
            }
        }
        let find=|out:&egui::FullOutput,text:&str|out.shapes.iter().find_map(|shape|{
            locate(&shape.shape,text).filter(|pos|shape.clip_rect.contains(*pos))
        });
        let click=|app:&mut crate::App,pos:egui::Pos2|{
            for pressed in [true,false]{
                let out=frame(app,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{
                    pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE,
                }]);
                assert!(out.platform_output.open_url.is_none());
            }
        };
        let out=frame(&mut app,vec![]);
        assert!(find(&out,"FEATURES").is_some()&&find(&out,"CHANGELOG").is_none());
        click(&mut app,find(&out,"FEATURES").unwrap());
        let out=frame(&mut app,vec![]);
        let selected=app.extensions.marketplace.editor.as_ref().unwrap();
        assert_eq!(selected.page,DetailPage::Features);
        assert_eq!(selected.feature_kind,Some(FeatureKind::Keybindings));
        let command=find(&out,"fixture.command").expect("visible command row in the real vertical contribution column");
        assert!(find(&out,"ctrl+alt+p").is_some());
        let category=find(&out,"Programming Languages").expect("actual contributed language category");
        assert!(command.x>category.x,"contribution rows must be in the right content column");
        click(&mut app,category);
        let out=frame(&mut app,vec![]);
        assert!(find(&out,"fixture-lang").is_some()&&find(&out,"Fixture Language").is_some());
        assert!(find(&out,"fixture.command").is_none());
        assert_eq!(app.extensions.marketplace.editor.as_ref().unwrap().feature_kind,Some(FeatureKind::Languages));
        assert!(app.extensions.marketplace.job.is_none()&&app.extensions.marketplace.asset_job.is_none());
        assert!(app.extensions.marketplace.review.is_none()&&app.extensions.marketplace.removal.is_none());

        // Another exact selected public release has no validated local
        // manifest or changelog. Leaving Features must not retain stale rows.
        app.extensions.marketplace.close_editor();
        select_fixture_assets(&mut app.extensions.marketplace,&ctx,asset_entry("no-contributions","1.0.0"),|_|Ok(ReleaseAssets{
            readme:Asset::NotAdvertised,changelog:Asset::NotAdvertised,icon:Asset::NotAdvertised,
        }));
        wait_assets(&mut app.extensions.marketplace,&ctx);
        let out=frame(&mut app,vec![]);
        assert!(find(&out,"FEATURES").is_none()&&find(&out,"CHANGELOG").is_none());
        assert!(find(&out,"fixture.command").is_none()&&find(&out,"fixture-lang").is_none());
        assert_eq!(app.extensions.marketplace.editor.as_ref().unwrap().page,DetailPage::Details);
    }

}
