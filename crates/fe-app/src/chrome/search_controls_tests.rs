//! Drive the actual Search sidebar with egui pointer and keyboard events.
//! No OS focus, installed bundle, or physical mouse claims.
use super::*;
use std::{fs, thread, time::{Duration, Instant}};

fn frame(app: &mut App, c: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
    c.run(egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 710.))),
        events, ..Default::default()
    }, |c| app.draw(c))
}

fn visible_label(shape: &egui::Shape, clip: Rect, text: &str) -> Option<Pos2> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == text => {
            let rect = shape.visual_bounding_rect();
            clip.contains(rect.center()).then_some(rect.center())
        }
        egui::Shape::Vec(items) => items.iter().find_map(|s| visible_label(s, clip, text)),
        _ => None,
    }
}

fn click_label(app: &mut App, c: &egui::Context, text: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    let pos = loop {
        let output = frame(app, c, vec![]);
        if let Some(p) = output.shapes.iter().find_map(|s| visible_label(&s.shape, s.clip_rect, text)) {
            break p;
        }
        assert!(Instant::now() < until, "No visible {text:?} control; {}", app.status);
        thread::sleep(Duration::from_millis(2));
    };
    let button = |pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    frame(app, c, vec![egui::Event::PointerMoved(pos), button(true)]);
    frame(app, c, vec![button(false)]);
}

fn click_last_ellipsis(app: &mut App, c: &egui::Context) {
    let glyph = workbench_icons::glyph("ellipsis").unwrap().to_string();
    let frame_out = frame(app, c, vec![]);
    let pos = frame_out.shapes.iter().filter_map(|s| visible_label(&s.shape, s.clip_rect, &glyph))
        .filter(|p| p.x < c.screen_rect().center().x).max_by(|a,b| a.y.total_cmp(&b.y)).unwrap();
    let button = |pressed| egui::Event::PointerButton {pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE};
    frame(app,c,vec![egui::Event::PointerMoved(pos),button(true)]);
    frame(app,c,vec![button(false)]);
}
fn results(app: &mut App, c: &egui::Context, expected: usize) {
    let until = Instant::now() + Duration::from_secs(5);
    while app.requested.is_some() || app.search_view.typing_since().is_some() {
        frame(app, c, vec![]);
        assert!(Instant::now() < until, "Search did not complete: {}", app.status);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(app.search_view.hits.len(), expected, "query {:?}; {}", app.search_view.query, app.status);
}

#[test]
fn pointer_toggles_and_typed_path_filters_drive_real_search_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.rs"), "WORD _word word\n").unwrap();
    fs::write(dir.path().join("b.md"), "word\n").unwrap();
    let c = egui::Context::default();
    let mut app = App::new(&c, Some(dir.path().into()));
    app.act(Action::Search);
    frame(&mut app, &c, vec![]);
    frame(&mut app, &c, vec![egui::Event::Text("w.rd".into())]);
    assert_eq!(app.search_view.query, "w.rd");
    results(&mut app, &c, 0); // literal by default
    click_label(&mut app, &c, &workbench_icons::glyph("regex").unwrap().to_string());
    assert!(app.search_options.regex);
    results(&mut app, &c, 4);
    click_label(&mut app, &c, &workbench_icons::glyph("whole-word").unwrap().to_string());
    results(&mut app, &c, 3);
    click_label(&mut app, &c, &workbench_icons::glyph("case-sensitive").unwrap().to_string());
    results(&mut app, &c, 2);
    // Palette overflow uses the same glyph: pick the details affordance by its
    // stable native response, never by screen coordinates.
    click_last_ellipsis(&mut app, &c);
    click_label(&mut app, &c, "e.g. *.ts, src/**/include");
    frame(&mut app, &c, vec![egui::Event::Text("*.rs".into())]);
    assert_eq!(app.search_paths.include, "*.rs");
    results(&mut app, &c, 1);
    click_label(&mut app, &c, "e.g. *.ts, src/**/exclude");
    frame(&mut app, &c, vec![egui::Event::Text("*.md".into())]);
    assert_eq!(app.search_paths.exclude, "*.md");
    results(&mut app, &c, 1);
    click_label(&mut app, &c, "WORD _word word");
    let path = fs::canonicalize(dir.path().join("a.rs")).unwrap();
    assert_eq!(app.tabs[app.current.unwrap()].path.as_deref(), Some(path.as_path()));
}

#[test]
fn typing_in_file_picker_never_replaces_pending_or_completed_search() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("one.rs"), "content needle").unwrap();
    fs::write(dir.path().join("two.md"), "unrelated").unwrap();
    let c = egui::Context::default();
    let mut app = App::new(&c, Some(dir.path().into()));
    app.act(Action::Search);
    app.search_view.query = "needle".into();
    app.run_search(false);
    assert!(app.search_view.pending.is_some());
    // Supersede a queued text request before polling even if its worker already finished.
    app.act(Action::QuickOpen);
    assert!(app.search_view.resume);
    frame(&mut app, &c, vec![]);
    frame(&mut app, &c, vec![egui::Event::Text("two".into())]);
    assert_eq!(app.query, "two");
    let end=Instant::now()+Duration::from_secs(5);
    while app.requested.is_some() { frame(&mut app,&c,vec![]); assert!(Instant::now()<end); thread::sleep(Duration::from_millis(2)); }
    assert_eq!(app.hits.len(),1);
    assert_eq!(app.hits[0].path,Path::new("two.md"));
    assert_eq!(app.hits[0].file_ranges.label.as_slice(),std::slice::from_ref(&(0..3)));
    let paint=frame(&mut app,&c,vec![]);
    let color=app.theme.palette().quick.active_highlight;
    assert!(paint.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t)
        if t.galley.text()=="two.md" && t.galley.job.sections.iter().any(|x|x.byte_range==(0..3) && x.format.color==color))),
        "Quick Open must actually paint the three UTF-8 bytes marked by the worker");
    assert!(app.search_view.hits.is_empty());
    let esc=|| egui::Event::Key { key:Key::Escape, physical_key:None, pressed:true,repeat:false,modifiers:egui::Modifiers::NONE };
    frame(&mut app,&c,vec![esc()]);
    frame(&mut app,&c,vec![]); // text search resumes only when picker is gone
    results(&mut app,&c,1);
    assert_eq!(app.search_view.query,"needle");
    assert_eq!(app.search_view.hits[0].path,Path::new("one.rs"));
    assert!(!app.search_view.resume);
    app.act(Action::QuickOpen);
    assert_eq!(app.search_view.hits.len(),1); // completed hits survive without rerunning
    assert_eq!(app.search_view.query,"needle");
    assert!(app.search_view.pending.is_none());
}

#[test]
fn native_title_actions_and_group_keyboard_use_live_results_and_preserve_filters() {
    let dir=tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.rs"),"needle\nneedle\n").unwrap();
    fs::write(dir.path().join("beta.md"),"needle\n").unwrap();
    let ctx=egui::Context::default();
    let mut app=App::new(&ctx,Some(dir.path().into()));
    app.act(Action::Search);
    app.search_view.query="needle".into();
    app.search_paths.include="*.rs".into();
    app.run_search(false);
    results(&mut app,&ctx,2);
    let glyph=|name| workbench_icons::glyph(name).unwrap().to_string();
    click_label(&mut app,&ctx,&glyph("collapse-all"));
    assert_eq!(app.search_view.collapsed.len(),1);
    click_label(&mut app,&ctx,&glyph("expand-all"));
    assert!(app.search_view.collapsed.is_empty());
    click_label(&mut app,&ctx,"alpha.rs"); // gives focus to the group and collapses it
    assert!(app.search_view.collapsed.contains(&0));
    let list=egui::Id::new("fe.search.results.tree");
    assert!(ctx.memory(|m|m.has_focus(list)),"tree did not acquire focus after clicking group");
    let key=|key| egui::Event::Key{key,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE};
    for k in [Key::ArrowRight,Key::ArrowRight,Key::ArrowDown,Key::Enter] {
        assert!(ctx.memory(|m|m.has_focus(list)), "tree lost focus before {k:?}");
        frame(&mut app,&ctx,vec![key(k)]);
        if k==Key::ArrowRight {assert!(!app.search_view.collapsed.contains(&0),"Right failed to expand group");}
    }
    assert_eq!(app.search_view.selection,Some(1));
    assert_eq!(app.tabs[app.current.unwrap()].path,Some(fs::canonicalize(dir.path().join("alpha.rs")).unwrap()));
    fs::write(dir.path().join("gamma.rs"),"needle\n").unwrap();
    click_label(&mut app,&ctx,&glyph("refresh"));
    results(&mut app,&ctx,3);
    click_label(&mut app,&ctx,&glyph("clear-all"));
    assert!(app.search_view.hits.is_empty());
    assert!(app.search_view.query.is_empty());
    assert_eq!(app.search_paths.include,"*.rs");
    click_label(&mut app,&ctx,&glyph("clear-all"));
    assert!(app.search_paths.include.is_empty());
    assert!(!app.search_view.resume);
}

#[test]
fn clearing_an_outstanding_search_never_republishes_the_queued_reply() {
    let dir=tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.rs"),"needle").unwrap();
    let c=egui::Context::default();
    let mut app=App::new(&c,Some(dir.path().into()));
    app.act(Action::Search);
    app.search_view.query="needle".into();
    app.run_search(false);
    assert!(app.search_view.pending.is_some());
    // Drive only the real title actions, without consuming any worker reply.
    let glyph=workbench_icons::glyph("clear-all").unwrap().to_string();
    let render=|app:&mut App,events:Vec<egui::Event>| c.run(egui::RawInput{events,..Default::default()},|c|{
        egui::CentralPanel::default().show(c,|ui|{
            let hdr=Rect::from_min_size(pos2(12.,12.),vec2(240.,32.));
            app.search_header_actions(ui,hdr);
        });
    });
    let output=render(&mut app,vec![]);
    let pos=output.shapes.iter().find_map(|s|visible_label(&s.shape,s.clip_rect,&glyph)).unwrap();
    for pressed in [true,false] {
        render(&mut app,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
    }
    assert!(app.requested.is_none());
    assert!(app.search_view.pending.is_none());
    assert!(!app.search_view.resume);
    for _ in 0..3 { frame(&mut app,&c,vec![]); }
    assert!(app.search_view.hits.is_empty());
    assert!(app.search_view.query.is_empty());
}


#[test]
fn end_and_home_minimally_reveal_real_matches_without_painting_the_whole_tree() {
    let dir=tempfile::tempdir().unwrap();
    fs::write(dir.path().join("large.rs"),(0..100).map(|i|format!("needle row {i:02}\n")).collect::<String>()).unwrap();
    let c=egui::Context::default();
    let mut app=App::new(&c,Some(dir.path().into()));
    app.act(Action::Search);
    app.search_view.query="needle".into();
    app.run_search(false);
    results(&mut app,&c,100);
    let key=|key|egui::Event::Key{key,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE};
    let painted=|out:&egui::FullOutput,label:&str|out.shapes.iter().any(|s|visible_label(&s.shape,s.clip_rect,label).is_some());
    let top=frame(&mut app,&c,vec![]);
    assert!(painted(&top,"large.rs") && painted(&top,"needle row 00") && !painted(&top,"needle row 99"));
    let top_rows=app.search_view.painted_rows;
    assert!((2..34).contains(&top_rows),"painted {top_rows}");
    click_label(&mut app,&c,"large.rs");
    frame(&mut app,&c,vec![key(Key::ArrowRight)]);
    let end=frame(&mut app,&c,vec![key(Key::End)]);
    assert!(painted(&end,"needle row 99") && !painted(&end,"large.rs"),"End must show the last native match without shaping offscreen rows");
    let end_rows=app.search_view.painted_rows;
    assert!((2..34).contains(&end_rows));
    eprintln!("Search viewport: 101 logical rows; {top_rows} rendered at Home, {end_rows} at End (1080×710 native frame)");
    let home=frame(&mut app,&c,vec![key(Key::Home)]);
    assert!(painted(&home,"large.rs") && !painted(&home,"needle row 99"),"Home must restore the first group");
    frame(&mut app,&c,vec![key(Key::End)]);
    frame(&mut app,&c,vec![key(Key::Enter)]);
    assert_eq!(app.search_view.selection,Some(99));
    assert_eq!(app.tabs[app.current.unwrap()].path,Some(fs::canonicalize(dir.path().join("large.rs")).unwrap()));
}

#[test]
fn only_a_slow_current_search_offers_stop_and_cancelled_work_cannot_reappear() {
    let dir=tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.rs"),"needle").unwrap();
    let c=egui::Context::default();
    let mut app=App::new(&c,Some(dir.path().into()));
    app.act(Action::Search);
    app.search_view.query="needle".into();
    app.search_paths.include="*.rs".into();
    app.search_options.match_case=true;
    app.run_search(false);
    let id=app.search_view.pending.unwrap();
    let base=Instant::now();
    app.search_view.started_at(id,base);
    assert!(!app.search_view.slow_at(base+Duration::from_millis(1999)));
    assert!(app.search_view.slow_at(base+Duration::from_secs(2)));
    app.search_view.pending=Some(id.wrapping_add(1));
    assert!(!app.search_view.slow_at(base+Duration::from_secs(4)),"an old timer cannot grant Stop to a new request");
    app.search_view.started_at(id,base);
    let render=|app:&mut App,events:Vec<egui::Event>|c.run(egui::RawInput{events,..Default::default()},|c|{
        egui::CentralPanel::default().show(c,|ui|app.search_header_actions(ui,Rect::from_min_size(pos2(12.,12.),vec2(240.,32.))));
    });
    let locate=|out:&egui::FullOutput,name|out.shapes.iter().find_map(|s|visible_label(&s.shape,s.clip_rect,&workbench_icons::glyph(name).unwrap().to_string()));
    let fast=render(&mut app,vec![]);
    assert!(locate(&fast,"refresh").is_some() && locate(&fast,"search-stop").is_none());
    app.search_view.started_at(id,base-Duration::from_secs(3));
    let slow=render(&mut app,vec![]);
    let stop=locate(&slow,"search-stop").unwrap();
    assert!(locate(&slow,"refresh").is_none());
    for pressed in [true,false] {
        render(&mut app,vec![egui::Event::PointerMoved(stop),egui::Event::PointerButton{pos:stop,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]);
    }
    assert!(app.requested.is_none() && app.search_view.pending.is_none() && !app.search_view.resume);
    for _ in 0..3 {frame(&mut app,&c,vec![]);}
    assert!(app.search_view.hits.is_empty());
    assert_eq!(app.search_view.query,"needle");
    assert_eq!(app.search_paths.include,"*.rs");
    assert!(app.search_options.match_case);
    assert!(locate(&render(&mut app,vec![]),"refresh").is_some());
    app.run_search(false);
    results(&mut app,&c,1);
}

#[test]
fn typed_input_waits_for_300ms_of_quiet_before_the_first_actual_workspace_request() {
    let dir=tempfile::tempdir().unwrap();fs::write(dir.path().join("a.rs"),"needle here").unwrap();
    let c=egui::Context::default();let mut app=App::new(&c,Some(dir.path().to_path_buf()));
    app.act(Action::Search);frame(&mut app,&c,vec![]);
    for s in ["ne","ed","le"] {
        frame(&mut app,&c,vec![egui::Event::Text(s.into())]);
        assert!(app.requested.is_none(),"typing must not submit a traversal");
    }
    assert_eq!(app.search_view.query,"needle");
    let t=app.search_view.typing_since().unwrap();
    app.poll_typed_search(&c,t+Duration::from_millis(299));
    assert!(app.requested.is_none());
    app.poll_typed_search(&c,t+Duration::from_millis(300));
    assert_eq!(app.requested.as_ref().map(|r|r.0),Some(1),"only the final input used a worker request");
    results(&mut app,&c,1);
    assert_eq!(app.search_view.hits[0].preview,"needle here");
}

#[test]
fn real_enter_refresh_and_picker_ownership_do_not_wait_for_the_typing_timer() {
    let dir=tempfile::tempdir().unwrap();fs::write(dir.path().join("one.rs"),"needle here").unwrap();
    let c=egui::Context::default();let mut app=App::new(&c,Some(dir.path().to_path_buf()));
    app.act(Action::Search);frame(&mut app,&c,vec![]);
    frame(&mut app,&c,vec![egui::Event::Text("nee".into())]);
    assert!(app.search_view.typing_since().is_some());
    let key=|key|egui::Event::Key{key,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE};
    frame(&mut app,&c,vec![key(Key::Enter)]);
    assert!(app.search_view.typing_since().is_none() && app.requested.is_some(),"Enter submits immediately");
    results(&mut app,&c,1);
    c.memory_mut(|m|m.request_focus(egui::Id::new("fe.search.pattern")));
    frame(&mut app,&c,vec![egui::Event::Text("d".into())]);
    assert!(app.search_view.typing_since().is_some());
    click_label(&mut app,&c,&workbench_icons::glyph("refresh").unwrap().to_string());
    assert!(app.search_view.typing_since().is_none() && app.requested.is_some(),"Refresh submits immediately");
    results(&mut app,&c,1);
    c.memory_mut(|m|m.request_focus(egui::Id::new("fe.search.pattern")));
    frame(&mut app,&c,vec![egui::Event::Text("le".into())]);
    assert_eq!(app.search_view.query,"needle");
    let old=app.search_view.typing_since().unwrap();
    app.act(Action::QuickOpen);assert!(app.search_view.resume);
    assert!(app.search_view.typing_since().is_none());
    app.poll_typed_search(&c,old+Duration::from_secs(5));
    assert!(app.search_view.pending.is_none(),"a delayed form cannot replace the file picker");
    frame(&mut app,&c,vec![]);frame(&mut app,&c,vec![key(Key::Escape)]);
    frame(&mut app,&c,vec![]);results(&mut app,&c,1);
    assert_eq!(app.search_view.query,"needle");
}
