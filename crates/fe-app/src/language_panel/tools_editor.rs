//! Native Language Tools editor: explicit local discovery and review, no
//! executable launches or document shares until a separate user action.
//! Code-OSS settings-style sections and language status, not an editor query
//! form or permanent bottom workbench tab.
use super::*;
use crate::{theme_ui::{self,ButtonKind,PaintPalette},workbench_icons};
use egui::{RichText,Vec2};
#[derive(Clone)]struct Candidate{path:PathBuf,name:String}
#[derive(Default)]pub(super) struct ToolsState{
    open:bool,
    language:Option<String>,detect:Option<Receiver<Vec<Candidate>>>,candidates:Option<Vec<Candidate>>,
    #[cfg(test)] fixture_dirs:Option<Vec<PathBuf>>,
}
fn commands(lang:&str)->&'static [&'static str]{
    match lang{
        "rust"=>&["rust-analyzer"],"c"|"cpp"=>&["clangd"],"go"=>&["gopls"],
        "swift"=>&["sourcekit-lsp"],"zig"=>&["zls"],"lua"=>&["lua-language-server"],"ocaml"=>&["ocamllsp"],
        _=>&[],
    }
}
fn discover_at(lang:&str,dirs:impl IntoIterator<Item=PathBuf>)->Vec<Candidate>{
    let mut found=Vec::<Candidate>::new();
    for dir in dirs.into_iter().filter(|p|p.is_absolute()).take(48){
        for name in commands(lang){
            let path=dir.join(name);
            // Validated canonical native header and executable permission;
            // reviewing neither launches nor shares anything.
            if let Ok(review)=ApprovedServer::from_user_selection(&path){
                let path=review.executable().to_owned();
                // A proxy such as rustup changes behavior by argv[0]; the
                // reviewed canonical executable must be the actual server.
                if path.file_name().and_then(|s|s.to_str())!=Some(*name){continue;}
                if !found.iter().any(|r|r.path==path){found.push(Candidate{path,name:(*name).into()});}
                if found.len()>=8{return found;}
            }
        }
    }found
}
fn discover(lang:&str)->Vec<Candidate>{
    let mut dirs=std::env::var_os("PATH").map(|p|std::env::split_paths(&p).take(32).collect::<Vec<_>>()).unwrap_or_default();
    if let Some(home)=std::env::var_os("HOME"){
        for suffix in [".cargo/bin",".local/bin","go/bin"]{dirs.push(PathBuf::from(&home).join(suffix));}
        if lang=="rust"{
            if let Ok(installed)=std::fs::read_dir(PathBuf::from(&home).join(".rustup/toolchains")){
                dirs.extend(installed.flatten().take(8).map(|entry|entry.path().join("bin")));
            }
        }
    }
    dirs.extend(["/opt/homebrew/bin","/usr/local/bin","/usr/bin","/Library/Developer/CommandLineTools/usr/bin","/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin"].map(PathBuf::from));
    discover_at(lang,dirs)
}
fn section(ui:&mut egui::Ui,p:PaintPalette,name:&str,body:impl FnOnce(&mut egui::Ui)){
    ui.add_space(14.);ui.separator();ui.add_space(12.);
    ui.label(RichText::new(name).size(17.).strong().color(p.fg));ui.add_space(4.);body(ui);
}
fn info(ui:&mut egui::Ui,p:PaintPalette,icon:&str,heading:&str,detail:&str){
    ui.horizontal_top(|ui|{
        let(r,_)=ui.allocate_exact_size(Vec2::splat(23.),egui::Sense::hover());workbench_icons::paint(ui,r.center(),icon,17.,p.dim);
        ui.vertical(|ui|{
            ui.label(RichText::new(heading).size(13.).strong().color(p.fg));
            ui.label(RichText::new(detail).size(12.).color(p.dim));
        });
    });
}
fn text(ui:&mut egui::Ui,p:PaintPalette,s:impl Into<String>){ui.add(egui::Label::new(RichText::new(s.into()).size(13.).color(p.dim)).wrap());}
impl LanguagePanel{
    /// Show the single central Language Tools surface. Opening it clears
    /// editor-owned request/selection receipts, never shares a document or
    /// starts a process.
    pub(crate) fn open_tools(&mut self){
        if self.tools.open{return;}
        self.abandon_hover_query();
        self.cancel_view_query();
        self.marker=None;
        self.tools.open=true;
    }
    pub(crate) fn tools_open(&self)->bool{self.tools.open}
    /// Closing drops unfinished detection and executable approval tokens.
    /// An explicitly launched/connected server is not implicitly stopped
    /// or given additional document access.
    pub(crate) fn close_tools(&mut self){
        self.tools.open=false;
        self.tools.detect=None;
        self.tools.candidates=None;
        if self.review.take().is_some()||self.approved.is_some(){
            self.approved=None;
            self.status="Cancelled unconfirmed executable review.".into();
        }
    }
    pub fn tools_status(&self)->&'static str{
        if self.review.is_some(){"Reviewing language server"}
        else if self.launch.is_some(){"Connecting language server"}
        else if self.session.as_ref().is_some_and(|s|s.state()==SessionState::Ready){
            if self.shared.is_some(){"Language server connected; document shared"}else{"Language server connected; no document shared"}
        }else if self.session.is_some(){"Language server starting / stopping"}else{"Language server disconnected"}
    }
    pub fn show_tools(&mut self,ui:&mut egui::Ui,current:Option<(&Path,&Document,usize)>,detected:Option<&str>,p:PaintPalette){
        let file=current.map(|(path,doc,_)|(path,doc));
        let lang=detected.or_else(||file.map(|(path,_)|language_id(path))).unwrap_or("plaintext");
        if self.tools.language.as_deref()!=Some(lang){
            self.tools.language=Some(lang.into());self.tools.detect=None;self.tools.candidates=None;
        }
        if let Some(rx)=self.tools.detect.as_ref(){
            match rx.try_recv(){
                Ok(rows)=>{self.tools.candidates=Some(rows);self.tools.detect=None;}
                Err(TryRecvError::Disconnected)=>{self.tools.candidates=Some(vec![]);self.tools.detect=None;}
                Err(TryRecvError::Empty)=>ui.ctx().request_repaint_after(Duration::from_millis(70)),
            }
        }
        egui::ScrollArea::vertical().id_salt("language-tools-editor-scroll").auto_shrink([false,false]).show(ui,|ui|{
            let width=ui.available_width().min(770.);
            ui.vertical_centered(|ui|{ui.add_space(20.);ui.allocate_ui_with_layout(Vec2::new(width,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                ui.spacing_mut().item_spacing=Vec2::new(8.,8.);ui.label(RichText::new("Language Tools").size(27.).strong().color(p.editor_fg));
                text(ui,p,"Configure an optional local language server for editor intelligence. Nothing runs or shares code automatically.");
                section(ui,p,"Current document",|ui|{
                    let name=file.and_then(|(path,_)|path.file_name().and_then(|n|n.to_str())).unwrap_or("No saved file open");
                    info(ui,p,"file-code",name,&format!("Language: {lang}"));
                    if let Some((path,_))=file{text(ui,p,path.display().to_string());}
                });
                section(ui,p,"Language server",|ui|{
                    let busy=self.review.is_some()||self.launch.is_some()||self.session.is_some();
                    if !busy&&self.approved.is_none(){
                        text(ui,p,if commands(lang).is_empty(){"No built-in native candidate for this language. Choose an installed native stdio server compatible with this language; servers requiring startup arguments are not supported here."}
                            else{"Detect known installed native servers for the active language, or browse for another compatible native executable."});
                        ui.horizontal_wrapped(|ui|{
                            if theme_ui::button_on(ui,p,p.editor,"Detect installed servers",ButtonKind::Primary,self.tools.detect.is_none()&&!commands(lang).is_empty()).clicked(){
                                let language=lang.to_owned();let(tx,rx)=mpsc::channel();
                                #[cfg(test)]let fixture_dirs=self.tools.fixture_dirs.clone();
                                if thread::Builder::new().name("fe-lsp-detect".into()).spawn(move||{
                                    #[cfg(test)]if let Some(dirs)=fixture_dirs{let _=tx.send(discover_at(&language,dirs));return;}
                                    let _=tx.send(discover(&language));
                                }).is_ok(){self.tools.detect=Some(rx);self.tools.candidates=None;ui.ctx().request_repaint();}
                            }
                            if theme_ui::button_on(ui,p,p.editor,"Browse executable…",ButtonKind::Secondary,true).clicked(){
                                if let Some(path)=rfd::FileDialog::new().set_title("Select native language server").pick_file(){self.review_path(path);}
                            }
                        });
                        if self.tools.detect.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label("Checking installed executables…");});}
                        if let Some(rows)=self.tools.candidates.clone(){
                            if rows.is_empty(){text(ui,p,"No compatible native server found in bounded standard locations. You can browse to a trusted installed server.");}
                            for row in rows{
                                ui.add_space(4.);
                                ui.horizontal_top(|ui|{
                                    let(r,_)=ui.allocate_exact_size(Vec2::splat(23.),egui::Sense::hover());workbench_icons::paint(ui,r.center(),"extensions",17.,p.dim);
                                    let details=(ui.available_width()-100.).max(65.);
                                    ui.allocate_ui_with_layout(Vec2::new(details,0.),egui::Layout::top_down(egui::Align::Min),|ui|{
                                        ui.set_max_width(details);ui.label(RichText::new(&row.name).strong().color(p.fg));
                                        let path=row.path.display().to_string();ui.add(egui::Label::new(RichText::new(&path).size(11.).color(p.dim)).wrap());
                                    });
                                    if theme_ui::button_on(ui,p,p.editor,"Review",ButtonKind::Secondary,true).clicked(){self.review_path(row.path);}
                                });
                            }
                        }
                    }
                    if let Some(reviewed)=self.approved.as_ref(){
                        info(ui,p,"shield","Review trusted executable","This program runs with your OS permissions. It may read files or use the network; it is not a sandbox.");
                        ui.add(egui::Label::new(RichText::new(reviewed.executable().display().to_string()).monospace().size(12.)).wrap().selectable(true));
                        text(ui,p,"Connecting sends no workspace or document. Sharing the current revision is another explicit action.");
                        ui.horizontal_wrapped(|ui|{
                            if theme_ui::button_on(ui,p,p.editor,"Connect to server",ButtonKind::Primary,true).clicked(){self.launch_reviewed();}
                            if theme_ui::button_on(ui,p,p.editor,"Cancel review",ButtonKind::Secondary,true).clicked(){self.approved=None;}
                        });
                    }
                    if busy{
                        let state=if self.review.is_some(){"Reviewing"}else if self.launch.is_some(){"Connecting"}else if self.session.as_ref().is_some_and(|s|s.state()==SessionState::Ready){"Connected"}else{"Starting / stopping"};
                        info(ui,p,if state=="Connected"{"pass"}else{"sync"},state,self.running_path.as_ref().and_then(|p|p.to_str()).unwrap_or("No executable launched."));
                        if theme_ui::button_on(ui,p,p.editor,"Disconnect / cancel",ButtonKind::Secondary,true).clicked(){self.stop();}
                    }
                });
                section(ui,p,"Document access",|ui|{
                    if self.session.as_ref().is_some_and(|s|s.state()==SessionState::Ready){
                        if let Some(shared)=&self.shared{
                            info(ui,p,"lock",if shared.matches(file){"Current revision shared"}else{"Document access requires review"},&format!("{} · version {}",shared.path.display(),shared.version));
                            if let Some((path,doc))=file.filter(|(path,_)|*path==shared.path&&!shared.matches(file)){
                                text(ui,p,"The text changed. Old diagnostics are hidden; no updated text has been sent.");
                                if theme_ui::button_on(ui,p,p.editor,"Share latest revision",ButtonKind::Primary,true).clicked(){self.send_revision(path,doc);}
                            }else if !shared.matches(file){text(ui,p,"This is not the shared file. It has not been sent.");}
                            if theme_ui::button_on(ui,p,p.editor,"Revoke document access",ButtonKind::Secondary,true).clicked(){self.close_shared();}
                        }else if let Some((path,doc))=file{
                            text(ui,p,"Share sends this exact saved file URI and current editor text to the connected program. Other files and future revisions require another approval.");
                            let supports=self.session.as_ref().and_then(LocalSession::capabilities).is_some_and(|c|c.open_close&&c.sync!=fe_lsp::SyncKind::None);
                            if theme_ui::button_on(ui,p,p.editor,"Share this document",ButtonKind::Primary,supports&&doc.len_bytes()<=MAX_SHARE_BYTES).clicked(){self.share(path,doc,detected);}
                        }else{text(ui,p,"Open a saved local document to share it.");}
                    }else{text(ui,p,"Not connected. No document text or workspace has been sent.");}
                });
                section(ui,p,"Diagnostics and editor features",|ui|{
                    if let Some(shared)=self.shared.as_ref().filter(|d|d.matches(file)){
                        let n=self.session.as_ref().and_then(|s|s.diagnostics(&shared.uri)).map_or(0,|ds|ds.len());
                        text(ui,p,format!("{n} current versioned diagnostic entries. Check the native Problems view; zero entries does not certify the file is error-free."));
                    }else{text(ui,p,"Diagnostics are shown only for the current, explicitly shared revision.");}
                    text(ui,p,"Use normal editor commands: Go to Definition, Go to References, Suggest, Hover, Rename and Format Document. Available features depend on the connected server.");
                });
                if !self.status.is_empty(){ui.add_space(10.);text(ui,p,&self.status);}
            });});
            ui.add_space(20.);
        });
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]
    fn central_tools_open_cancels_editor_receipts_and_close_rejects_unconfirmed_review(){
        let mut panel=LanguagePanel {
            pending_query:Some(7), inline_suggest:true, ..Default::default()
        };
        panel.open_tools();
        assert!(panel.tools_open());
        assert!(panel.pending_query.is_none()&&!panel.inline_suggest);
        assert!(panel.session.is_none()&&panel.shared.is_none()&&panel.approved.is_none());
        assert!(panel.request_query(QueryKind::Hover,None).is_none());
        assert!(panel.status.contains("Return to the document editor"));
        let (tx,rx)=mpsc::channel();panel.review=Some(rx);
        let (detect_tx,detect_rx)=mpsc::channel();panel.tools.detect=Some(detect_rx);
        panel.close_tools();
        assert!(!panel.tools_open());
        assert!(panel.review.is_none()&&panel.approved.is_none()&&panel.tools.detect.is_none());
        assert!(tx.send(Err("late review result".into())).is_err());
        assert!(detect_tx.send(vec![]).is_err());
        panel.open_tools();
        assert!(panel.tools_open());
        assert!(panel.review.is_none()&&panel.approved.is_none());
        assert_eq!(panel.tools_status(),"Language server disconnected");
    }
    #[cfg(target_os="macos")]
    #[test]
    fn native_menu_guard_blocks_in_flight_reviews_and_editor_query_not_stable_tools(){
        let mut panel=LanguagePanel::default();
        assert!(!panel.menu_blocks_actions());
        panel.open_tools();assert!(!panel.menu_blocks_actions());
        let (_tx,rx)=mpsc::channel();panel.review=Some(rx);
        assert!(panel.menu_blocks_actions());
        panel.close_tools();assert!(!panel.menu_blocks_actions());
        panel.pending_query=Some(9);assert!(panel.menu_blocks_actions());
        panel.pending_query=None;panel.inline_suggest=true;assert!(panel.menu_blocks_actions());
        panel.inline_suggest=false;assert!(!panel.menu_blocks_actions());
        let (_tx,rx)=mpsc::channel();panel.launch=Some(rx);
        assert!(panel.menu_blocks_actions());
    }
    #[test]fn compatible_known_names_are_bounded_and_ignore_non_native_scripts(){
        let tmp=tempfile::tempdir().unwrap();let script=tmp.path().join("rust-analyzer");std::fs::write(&script,"#!/bin/sh\nexit 0").unwrap();
        #[cfg(unix)]{use std::os::unix::fs::PermissionsExt;std::fs::set_permissions(&script,std::fs::Permissions::from_mode(0o755)).unwrap();}
        assert!(discover_at("rust",[tmp.path().to_owned()]).is_empty());assert!(discover_at("python",[tmp.path().to_owned()]).is_empty());
        assert_eq!(commands("cpp"),["clangd"]);assert_eq!(commands("rust"),["rust-analyzer"]);
    }
    #[test]
    #[ignore="opt-in real synthetic native LSP server; no installed language server is launched"]
    fn actual_language_tools_palette_detect_review_connect_and_document_share_without_bottom_panel(){
        use egui::{Event,Key,Modifiers,PointerButton,Pos2,Rect};
        use std::time::Instant;
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic fixture"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let tmp=tempfile::tempdir().unwrap();let exe=tmp.path().join("rust-analyzer");std::fs::copy(fixture,&exe).unwrap();
        let file=tmp.path().join("main.rs");std::fs::write(&file,"a😀b").unwrap();
        let c=egui::Context::default();crate::chrome::font_setup(&c);let mut app=crate::App::new(&c,Some(file.clone()));app.panel=false;app.language.tools.fixture_dirs=Some(vec![tmp.path().to_owned()]);
        let frame=|app:&mut crate::App,events:Vec<Event>|{
            let o=c.run(egui::RawInput{events,screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1380.,1000.))),..Default::default()},|ctx|app.draw(ctx));
            o.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{Some((t.galley.job.text.clone(),t.pos+t.galley.size()/2.))}else{None}).collect::<Vec<_>>()
        };
        let key=|k:Key|[true,false].map(|pressed|Event::Key{key:k,pressed,repeat:false,physical_key:None,modifiers:Modifiers::NONE}).into();
        let click=|app:&mut crate::App,p:Pos2|{
            let event=|pressed|Event::PointerButton{pos:p,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
            frame(app,vec![Event::PointerMoved(p),event(true)]);frame(app,vec![event(false)]);frame(app,vec![])
        };
        let point=|labels:&[(String,Pos2)],name:&str|labels.iter().find(|(s,_)|s==name).unwrap_or_else(||panic!("missing {name}; labels {:?}",labels.iter().map(|(s,_)|s).collect::<Vec<_>>())).1;
        frame(&mut app,vec![]);frame(&mut app,key(Key::F1));assert!(app.palette.is_some());
        frame(&mut app,vec![Event::Text("Language Tools: Configure Language Server".into())]);let labels=frame(&mut app,key(Key::Enter));
        assert!(app.language.tools_open()&&!app.panel&&app.language.session.is_none()&&app.language.shared.is_none());assert!(labels.iter().any(|(s,_)|s=="Language Tools"));
        let labels=click(&mut app,point(&labels,"Detect installed servers"));
        let until=Instant::now()+Duration::from_secs(6);let mut labels=labels;
        while !labels.iter().any(|(s,_)|s=="Review"){labels=frame(&mut app,vec![]);assert!(Instant::now()<until,"{:?}",app.language.status);std::thread::sleep(Duration::from_millis(2));}
        assert!(app.language.approved.is_none()&&app.language.session.is_none()&&app.language.shared.is_none());
        click(&mut app,point(&labels,"Review"));let until=Instant::now()+Duration::from_secs(6);
        let labels=loop{let labels=frame(&mut app,vec![]);if app.language.approved.is_some()&&labels.iter().any(|(s,_)|s=="Connect to server"){break labels;}
            assert!(Instant::now()<until,"{}",app.language.status);std::thread::sleep(Duration::from_millis(2));};
        assert_eq!(app.language.approved.as_ref().unwrap().executable(),std::fs::canonicalize(exe).unwrap());assert!(app.language.session.is_none()&&app.language.shared.is_none());
        click(&mut app,point(&labels,"Connect to server"));let until=Instant::now()+Duration::from_secs(6);
        let labels=loop{let labels=frame(&mut app,vec![]);if app.language.session.as_ref().is_some_and(|s|s.state()==SessionState::Ready)&&labels.iter().any(|(s,_)|s=="Share this document"){break labels;}
            assert!(Instant::now()<until,"{}",app.language.status);std::thread::sleep(Duration::from_millis(2));};
        assert!(app.language.shared.is_none());click(&mut app,point(&labels,"Share this document"));
        let until=Instant::now()+Duration::from_secs(6);while app.language.shared.is_none(){frame(&mut app,vec![]);assert!(Instant::now()<until);}
        assert_eq!(app.language.shared.as_ref().unwrap().path,std::fs::canonicalize(&file).unwrap());assert!(!app.panel);
        assert_eq!(std::fs::read_to_string(file).unwrap(),"a😀b");
        // Closing the central tool returns ownership to the editor without
        // undoing the separately approved active document access.
        app.language.close_tools();
        frame(&mut app,vec![]);
        assert!(!app.language.tools_open()&&!app.panel&&app.language.shared.is_some());
        app.language.stop();
    }

}
