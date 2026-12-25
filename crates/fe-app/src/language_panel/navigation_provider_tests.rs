//! The complete workbench, including real command-palette text/Enter, direct
//! keyboard resolver, shared native stdio session and UTF-16 selection target.
use super::*;
use std::time::{Duration,Instant};
fn key(k:egui::Key,mods:egui::Modifiers)->Vec<egui::Event>{
    [true,false].map(|pressed|egui::Event::Key{key:k,physical_key:None,pressed,repeat:false,modifiers:mods}).into()
}
#[test]
#[ignore="opt-in synthetic native stdio and real workbench command palette"]
fn actual_implementation_shortcut_type_definition_and_declaration_palette_keep_external_targets_closed(){
    const TEXT:&str="invoke\nimplementation\nType😃\ndeclaration\n";
    let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("fresh synthetic provider required"));
    assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
    let dir=tempfile::tempdir().unwrap();let file=dir.path().join("nav.rs");std::fs::write(&file,TEXT).unwrap();
    let ctx=egui::Context::default();crate::chrome::font_setup(&ctx);let mut app=App::new(&ctx,Some(file.clone()));
    app.focus_editor=true;app.select=Some((0,0));
    app.language.session=Some(LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap());
    let frame=|app:&mut App,events:Vec<egui::Event>|{
        let out=ctx.run(egui::RawInput{events,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1050.,750.))),..Default::default()},|c|app.draw(c));
        out.shapes.into_iter().filter_map(|s|if let egui::Shape::Text(t)=s.shape{Some(t.galley.job.text.clone())}else{None}).collect::<Vec<_>>()
    };
    let until=Instant::now()+Duration::from_secs(20);
    while app.language.session.as_ref().unwrap().state()!=SessionState::Ready{frame(&mut app,vec![]);assert!(Instant::now()<until);std::thread::sleep(Duration::from_millis(2));}
    let mods=egui::Modifiers::COMMAND;let none=egui::Modifiers::NONE;
    frame(&mut app,key(egui::Key::F12,mods));assert!(app.language.shared.is_none()&&app.language.pending_query.is_none());
    app.panel=false;
    let tab=&app.tabs[0];app.language.share(tab.path.as_deref().unwrap(),&tab.model.doc,Some("rust"));
    let wait_selection=|app:&mut App,range:(usize,usize)|{
        let until=Instant::now()+Duration::from_secs(6);
        loop{
            frame(app,vec![]);if app.active_input_selection(&ctx,false)==range{break;}
            assert!(Instant::now()<until,"wanted {range:?}; got {:?}: {} / {}",app.active_input_selection(&ctx,false),app.status,app.language.status);
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    frame(&mut app,key(egui::Key::F12,mods));wait_selection(&mut app,(7,21));assert!(!app.panel,"a sole local target does not need a picker");
    let palette=|app:&mut App,title:&str|{
        frame(app,key(egui::Key::F1,none));assert!(app.palette.is_some());
        frame(app,vec![egui::Event::Text(title.into())]);assert!(app.query.contains(title));
        frame(app,key(egui::Key::Enter,none));assert!(app.palette.is_none());
    };
    palette(&mut app,"Go to Type Definition");wait_selection(&mut app,(26,27));
    palette(&mut app,"Go to Declaration");let until=Instant::now()+Duration::from_secs(6);
    loop{
        let labels=frame(&mut app,vec![]);
        if labels.iter().any(|s|s.contains("Declaration 1/1")&&s.contains("incomplete")){break;}
        assert!(Instant::now()<until,"no painted native declaration chooser: {}",app.status);std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(app.active_input_selection(&ctx,false),(26,27));assert_eq!(app.tabs.len(),1);assert!(!app.panel&&app.language.peek.is_some());
    frame(&mut app,key(egui::Key::Escape,none));frame(&mut app,vec![]);assert!(app.language.peek.is_none());
    app.select=Some((0,0));app.focus_editor=true;frame(&mut app,vec![]);
    palette(&mut app,"Go to Declaration");wait_selection(&mut app,(28,39));
    assert_eq!(app.tabs[0].model.doc.to_string(),TEXT);assert_eq!(std::fs::read_to_string(file).unwrap(),TEXT);
    app.language.stop();
}
