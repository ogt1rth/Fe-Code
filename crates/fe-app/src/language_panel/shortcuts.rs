//! Explicit editor navigation. An F12 request does not approve a server,
//! share/re-share a buffer, trigger editor mutation, or open any external URI.
use super::*;
use crate::{editor_ops, App};

impl App {
    pub(crate) fn language_navigation(&mut self, kind: QueryKind) {
        if matches!(kind,QueryKind::Definition|QueryKind::References|QueryKind::Navigation(_)){self.begin_go_location(kind);return;}
        if kind!=QueryKind::Completion{return;}
        let index=match self.checked_focused_copy(){Ok(i)=>i,Err(e)=>{self.status=e;return;}};
        let head=self.active_input_selection(&self.ui_ctx,false).1;
        let current=index.and_then(|i|self.tabs.get(i)).and_then(|t|editor_ops::language_input_at(t,head));
        if self.language.request_query(kind,current).is_some(){
            self.focus_editor=false;self.language.inline_suggest=true;self.language.suggest_keys.start(&self.ui_ctx);
        }
        self.status.clone_from(&self.language.status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_without_approval_does_not_open_a_panel_or_launch_or_share() {
        let dir=tempfile::tempdir().unwrap();let file=dir.path().join("foo.rs");std::fs::write(&file,"fn foo() {}").unwrap();
        let ctx=egui::Context::default();let mut app=App::new(&ctx,Some(file));app.panel=false;
        for kind in [QueryKind::References,QueryKind::Definition,QueryKind::Navigation(fe_lsp::NavigationProvider::Declaration)]{
            app.language_navigation(kind);assert!(!app.panel&&app.language.peek.is_none());
            assert!(app.language.shared.is_none()&&app.language.session.is_none()&&app.language.pending_query.is_none());
            assert_eq!(app.tabs[0].model.doc.to_string(),"fn foo() {}");
        }
    }

    #[test]
    #[ignore = "opt-in: run against the freshly built Fe Code synthetic LSP fixture"]
    fn actual_ctrl_space_enter_undo_escape_and_focus_ownership() {
        use crate::{commands, Action};
        use std::time::{Duration,Instant};
        let fixture=PathBuf::from(std::env::var_os("FE_CODE_TEST_LSP_FIXTURE").expect("set fixture path"));
        assert_eq!(fixture.file_stem().unwrap(),"fe-lsp-fixture");
        let session=LocalSession::start(ApprovedServer::from_user_selection(fixture).unwrap()).unwrap();
        let dir=tempfile::tempdir().unwrap();
        let file=dir.path().join("suggest.rs");
        std::fs::write(&file,"a😀b").unwrap();
        let ctx=egui::Context::default();
        crate::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let mut app=App::new(&ctx,Some(file.clone()));
        app.language.session=Some(session);
        let mut keys=commands::Keys::default();
        let ctrl=egui::Modifiers {ctrl:true,..Default::default()};
        let mut frame=|app:&mut App,key:Option<(egui::Key,egui::Modifiers)>,editor_focus:bool| {
            let events=key.into_iter().flat_map(|(key,modifiers)|[true,false].map(|pressed|
                egui::Event::Key {key,physical_key:None,pressed,repeat:false,modifiers}
            )).collect();
            let output=ctx.run(egui::RawInput{events,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(900.,600.))),..Default::default()},|c|{
                app.route_language_overlay_typing(c);
                for a in keys.read(c,editor_focus,true,false){app.act(a);}
                if app.language.dismiss_suggestions_on_escape(c){app.focus_editor=true;}
                let i=app.current.unwrap();
                let head=app.active_input_selection(c,false).1;
                let current=editor_ops::language_input_at(&app.tabs[i],head);
                app.language.poll(c,current);
                egui::CentralPanel::default().show(c,|ui|{
                    let widget=app.focused_editor_widget().unwrap();
                    let mut input=crate::group_surface::FrameInput::new(Some(widget));
                    app.editor_surface(ui,c,i,app.theme.palette(),&mut input);
                });
                let active=app.language.inline_suggest;
                if active {
                    let widget=app.focused_editor_widget().unwrap();
                    let head=app.active_input_selection(c,false).1;
                    assert!(crate::virtual_editor::surface_caret::current(c,widget,&app.tabs[i].model.doc,head).is_some(), "missing frame anchor: groups={} head={head} focus={:?} widget={widget:?} editor={}",app.groups.is_some(),c.memory(|m|m.focused()),app.status);
                }
                app.show_language_overlay(c);
            });
            output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.job.text=="second"))
        };
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.session.as_ref().is_none_or(|s|s.state()!=SessionState::Ready) {
            frame(&mut app,None,false); assert!(Instant::now()<until,"{}",app.language.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        let t=&app.tabs[app.current.unwrap()];
        app.language.share(t.path.as_deref().unwrap(), &t.model.doc,Some("rust"));

        // First trigger: moving focus elsewhere prevents Enter from accepting.
        frame(&mut app,Some((egui::Key::Space,ctrl)),true);
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.query_reply.is_none(){
            frame(&mut app,None,false); assert!(Instant::now()<until,"{}",app.language.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(frame(&mut app,None,false), "real editor frame must paint the synthetic server's final suggestion label");
        let other=egui::Id::new("other-native-widget");
        ctx.memory_mut(|m|m.request_focus(other));
        frame(&mut app,Some((egui::Key::Enter,egui::Modifiers::NONE)),false);
        assert_eq!(app.tabs[0].model.doc.to_string(),"a😀b");

        frame(&mut app,Some((egui::Key::Space,ctrl)),true);
        let until=Instant::now()+Duration::from_secs(10);
        while app.language.query_reply.is_none(){
            frame(&mut app,None,false); assert!(Instant::now()<until,"{}",app.language.status);
            std::thread::sleep(Duration::from_millis(2));
        }
        let focus_before=ctx.memory(|m|m.focused());
        let before=format!("{:?}, {:?}, {}",app.language.suggest_keys,focus_before,app.language.status);
        frame(&mut app,Some((egui::Key::ArrowDown,egui::Modifiers::NONE)),false);
        let down=format!("{:?}, {:?}, {}",app.language.suggest_keys,ctx.memory(|m|m.focused()),app.language.status);
        assert_eq!(app.tabs[0].model.doc.to_string(),"a😀b");
        frame(&mut app,Some((egui::Key::Enter,egui::Modifiers::NONE)),false);
        // Four intervening display-only suggestions were skipped.
        assert_eq!(app.tabs[0].model.doc.to_string(),"chosena😀b","before: {before}; down: {down}; enter: {:?} {:?} language={} editor={}",app.language.suggest_keys,ctx.memory(|m|m.focused()),app.language.status,app.status);
        app.act(Action::Undo);
        assert_eq!(app.tabs[0].model.doc.to_string(),"a😀b");
        assert_eq!(std::fs::read_to_string(&file).unwrap(),"a😀b");
        frame(&mut app,None,false); // Undo returns focus and restores the head on the next paint.

        frame(&mut app,Some((egui::Key::Space,ctrl)),true);
        assert!(app.language.inline_suggest, "trigger did not own the popup: {}",app.language.status);
        frame(&mut app,Some((egui::Key::Escape,egui::Modifiers::NONE)),false);
        assert!(app.language.pending_query.is_none() && app.language.query_reply.is_none());
        assert!(app.language.status.contains("dismissed"));
        app.language.stop();
    }

}

#[cfg(test)]
#[path="navigation_provider_tests.rs"]
mod navigation_provider_tests;
