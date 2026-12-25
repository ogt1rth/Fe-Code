use super::*;
use crate::App;
use std::{fs, path::Path};

fn draw(app: &mut App, c: &egui::Context, events: Vec<egui::Event>, focused: bool) -> egui::FullOutput {
    c.run(egui::RawInput {
        focused, events,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 850.))),
        ..Default::default()
    }, |c| app.draw(c))
}

fn text(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None; };
        let rect = s.shape.visual_bounding_rect();
        (t.galley.text() == label && s.clip_rect.contains(rect.center())).then_some(rect.center())
    })
}

fn click(app: &mut App, c: &egui::Context, label: &str) {
    let out = draw(app, c, vec![], true);
    let pos = text(&out, label).unwrap_or_else(|| panic!("missing visible label {label:?}"));
    for pressed in [true, false] {
        draw(app, c, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        }], true);
    }
}

fn file(root: &Path, name: &str, lines: usize) -> std::path::PathBuf {
    let path = root.join(name);
    fs::write(&path, "fn main() {}\n".repeat(lines)).unwrap();
    path
}

#[test]
fn settings_filter_scopes_and_status_checkbox_control_the_real_status_bar_without_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join(".vscode")).unwrap();
    let config = root.join(".vscode/settings.json");
    let raw = r#"{"editor.renderLineHighlight":"gutter"}"#;
    fs::write(&config, raw).unwrap();
    let path = file(&root, "small.rs", 4);
    let c = egui::Context::default();
    let mut app = App::new(&c, Some(root));
    app.open(path);
    for _ in 0..3 { draw(&mut app, &c, vec![], true); }
    assert!(text(&draw(&mut app, &c, vec![], true), "Ln 1, Col 1").is_some());
    app.prefs.open_settings();
    app.prefs.panel.search = "@id:workbench.statusBar.visible".into();
    click(&mut app, &c, "Enabled");
    draw(&mut app, &c, vec![], true);
    assert!(!app.prefs.values.status_bar_visible);
    app.prefs.panel.search = "@modified".into();
    let user = draw(&mut app, &c, vec![], true);
    assert!(text(&user, "Status Bar › visible").is_some());
    assert!(text(&user, "Render Line Highlight").is_none());
    click(&mut app, &c, "Workspace");
    let workspace = draw(&mut app, &c, vec![], true);
    assert!(text(&workspace, "Status Bar › visible").is_none());
    assert!(text(&workspace, "Render Line Highlight").is_some());
    assert!(text(&workspace, "gutter · Workspace").is_some());
    app.prefs.close_settings();
    assert!(text(&draw(&mut app, &c, vec![], true), "Ln 1, Col 1").is_none());
    assert_eq!(fs::read_to_string(config).unwrap(), raw);
    assert!(!app.tabs[0].model.doc.is_dirty());
}

fn active_rects(shapes: &[egui::epaint::ClippedShape], color: egui::Color32) -> Vec<egui::Rect> {
    fn add(shape: &egui::Shape, clip: egui::Rect, color: egui::Color32, into: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(list) => list.iter().for_each(|s| add(s, clip, color, into)),
            egui::Shape::Rect(r) if r.fill == color && (14.0..22.0).contains(&r.rect.height()) => {
                let visible = r.rect.intersect(clip);
                if visible.width() > 15. { into.push(visible); }
            }
            _ => {}
        }
    }
    let mut rects = vec![];
    for s in shapes { add(&s.shape, s.clip_rect, color, &mut rects); }
    rects
}

#[test]
fn rendered_current_line_modes_agree_in_small_and_virtual_editors_even_with_selection() {
    let tmp = tempfile::tempdir().unwrap();
    for (name, lines) in [("small.rs",4), ("large.rs",6500)] {
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(file(tmp.path(), name, lines)));
        for _ in 0..3 { draw(&mut app, &c, vec![], true); }
        let color = app.theme.palette().line_highlight;
        let mut bands = vec![];
        for (mode, expected) in [("none",0), ("gutter",1), ("line",1), ("all",1)] {
            let mut user = (**app.prefs.user_snapshot()).clone();
            user.set("editor.renderLineHighlight", SettingValue::Choice(mode.into())).unwrap();
            app.prefs.set_user(user);
            let rects = active_rects(&draw(&mut app, &c, vec![], true).shapes, color);
            assert_eq!(rects.len(), expected, "{name} {mode}: {rects:?}");
            bands.extend(rects);
        }
        assert!((bands[0].right()-bands[1].left()).abs() <= 1., "{name}: {bands:?}");
        assert_eq!(bands[0].left(), bands[2].left());
        assert_eq!(bands[1].right(), bands[2].right());
        app.select = Some((0, 2));
        draw(&mut app, &c, vec![], true);
        let selected = active_rects(&draw(&mut app, &c, vec![], true).shapes, color);
        assert_eq!(selected, bands[..1], "{name}: selection must retain only the gutter");
        let mut user = (**app.prefs.user_snapshot()).clone();
        user.set("editor.renderLineHighlightOnlyWhenFocus", SettingValue::Bool(true)).unwrap();
        app.prefs.set_user(user);
        let unfocused = draw(&mut app, &c, vec![], false);
        assert!(active_rects(&unfocused.shapes, color).is_empty());
        assert!(!app.tabs[0].model.doc.is_dirty());
    }
}

#[test]
fn files_checkbox_changes_only_the_next_explicit_save_and_a_noop_save_adds_no_undo() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("user.rs");
    fs::write(&path,"original").unwrap();
    let c=egui::Context::default();
    let mut a=App::new(&c,Some(root.clone()));
    a.open(path.clone());
    for _ in 0..3 { draw(&mut a,&c,vec![],true); }
    let end=a.tabs[0].model.doc.len_bytes();
    a.tabs[0].model.doc.replace_bytes(end..end," λ").unwrap();
    a.tabs[0].model.sync_small_mirror();
    a.prefs.open_settings();
    a.prefs.panel.search="@id:files.insertFinalNewline".into();
    let rows=draw(&mut a,&c,vec![],true);
    assert!(text(&rows,"Insert Final Newline").is_some());
    click(&mut a,&c,"Disabled");
    draw(&mut a,&c,vec![],true);
    assert!(a.prefs.values.insert_final_newline);
    assert_eq!(fs::read_to_string(&path).unwrap(),"original");
    assert!(!root.join(".vscode/settings.json").exists());
    a.prefs.close_settings();
    let before=a.tabs[0].model.doc.revision();
    a.act(crate::Action::Save);
    let after=a.tabs[0].model.doc.revision();
    assert_ne!(before,after);
    assert_eq!(fs::read_to_string(&path).unwrap(),"original λ\n");
    a.act(crate::Action::Save);
    assert_eq!(a.tabs[0].model.doc.revision(),after);
    a.act(crate::Action::Undo);
    assert_eq!(a.tabs[0].model.doc.revision(),before);
    assert_eq!(a.tabs[0].model.all(),"original λ");
}

#[test]
fn qualified_wheel_zooms_actual_editor_geometry_only_when_enabled_in_small_and_virtual_views() {
    let tmp=tempfile::tempdir().unwrap();
    let mods=egui::Modifiers::CTRL;
    for (name,lines) in [("small.rs",4),("virtual.rs",6500)] {
        let c=egui::Context::default();
        let mut a=App::new(&c,Some(file(tmp.path(),name,lines)));
        for _ in 0..3 { draw(&mut a,&c,vec![],true); }
        let base_font=a.prefs.values.font_size;
        let base_scale=c.zoom_factor();
        let color=a.theme.palette().line_highlight;
        let shape=|a:&mut App| active_rects(&draw(a,&c,vec![],true).shapes,color)[0];
        let start=shape(&mut a);
        let wheel=|a:&mut App,p,mods,y| draw(a,&c,vec![egui::Event::PointerMoved(p),egui::Event::MouseWheel{
            unit:egui::MouseWheelUnit::Line,delta:egui::vec2(0.,y),modifiers:mods
        }],true);
        wheel(&mut a,start.center(),mods,1.);
        assert_eq!(shape(&mut a).height(),start.height());
        let mut prefs=(**a.prefs.user_snapshot()).clone();
        prefs.set("editor.mouseWheelZoom",SettingValue::Bool(true)).unwrap();
        a.prefs.set_user(prefs);
        draw(&mut a,&c,vec![],true);
        // Title-bar and disabled modifier combinations do not change editor metrics.
        wheel(&mut a,egui::pos2(50.,10.),mods,1.);
        assert_eq!(shape(&mut a).height(),start.height());
        wheel(&mut a,start.center(),mods|egui::Modifiers::SHIFT,1.);
        assert_eq!(shape(&mut a).height(),start.height());
        wheel(&mut a,start.center(),mods,1.);
        let bigger=shape(&mut a);
        assert!(bigger.height()>start.height(),"{name}: {start:?} {bigger:?}");
        assert_eq!(a.prefs.values.font_size,base_font);
        assert_eq!(c.zoom_factor(),base_scale);
        assert!(!a.tabs[0].model.doc.is_dirty());
        wheel(&mut a,bigger.center(),mods,-1.);
        assert_eq!(shape(&mut a).height(),start.height());
    }
}

#[test]
fn commonly_used_toc_is_a_real_filtered_page_of_supported_controls_in_pinned_order() {
    let ids=super::common_settings::specs().map(|s|s.key).collect::<Vec<_>>();
    assert_eq!(ids,["editor.fontSize","editor.fontFamily","editor.wordWrap","workbench.colorTheme","editor.tabSize","editor.mouseWheelZoom"]);
    let temp=tempfile::tempdir().unwrap();
    let c=egui::Context::default();
    let mut a=App::new(&c,Some(file(temp.path(),"sample.rs",4)));
    for _ in 0..3 { draw(&mut a,&c,vec![],true); }
    a.prefs.open_settings();
    click(&mut a,&c,"Commonly Used");
    assert_eq!(a.prefs.panel.group,super::COMMON);
    a.prefs.panel.search="@id:editor.mouseWheelZoom".into();
    let out=draw(&mut a,&c,vec![],true);
    assert!(text(&out,"Mouse Wheel Zoom").is_some());
    assert!(text(&out,"Render Line Highlight").is_none());
    click(&mut a,&c,"Disabled");
    draw(&mut a,&c,vec![],true);
    assert!(a.prefs.values.mouse_wheel_zoom);
    click(&mut a,&c,"Text Editor");
    let other=draw(&mut a,&c,vec![],true);
    assert!(text(&other,"Enabled").is_some());
    a.prefs.panel.search="@id:files.autoSave".into();
    assert!(text(&draw(&mut a,&c,vec![],true),"No settings found.").is_some());
}

#[test]
fn real_command_palette_font_steps_and_reset_do_not_require_wheel_zoom_or_change_settings() {
    let tmp=tempfile::tempdir().unwrap();
    let c=egui::Context::default();
    let mut a=App::new(&c,Some(file(tmp.path(),"zoom.rs",4)));
    for _ in 0..3 { draw(&mut a,&c,vec![],true); }
    let before=a.prefs.values.as_json();
    let base=a.prefs.values.font_size;
    let ui_scale=c.zoom_factor();
    let run=|a:&mut App,label:&str| {
        a.act(crate::Action::Commands);
        draw(a,&c,vec![],true);
        draw(a,&c,vec![egui::Event::Text(label.into())],true);
        assert!(a.query.contains(label));
        draw(a,&c,vec![egui::Event::Key{key:egui::Key::Enter,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}],true);
        draw(a,&c,vec![],true);
        crate::virtual_editor::font_zoom::metrics(&c,&a.prefs.values).0
    };
    assert!(!a.prefs.values.mouse_wheel_zoom);
    for (label,scale) in [("Increase Editor Font Size",1.1),("Increase Editor Font Size",1.2),("Decrease Editor Font Size",1.1),("Reset Editor Font Size",1.)] {
        let actual=run(&mut a,label);
        assert!((actual-base*scale).abs()<0.001, "{label}: {actual} at base {base}");
        assert_eq!(a.prefs.values.as_json(),before);
        assert_eq!(c.zoom_factor(),ui_scale);
        assert!(!a.tabs[0].model.doc.is_dirty());
    }
}

#[cfg(target_os="macos")]
#[test]
fn system_font_family_and_weight_relayout_actual_small_and_virtual_galleys_not_workbench() {
    use std::time::{Duration,Instant};
    fn find(s:&egui::Shape)->Option<egui::FontFamily>{
        match s{
            egui::Shape::Vec(shapes)=>shapes.iter().find_map(find),
            egui::Shape::Text(t) if t.galley.text().contains("FONT_WINDOW")=>t.galley.job.sections.first().map(|r|r.format.font_id.family.clone()),
            _=>None,
        }
    }
    let tmp=tempfile::tempdir().unwrap();
    for (name,lines) in [("small.rs",4),("virtual.rs",6500)] {
        let p=tmp.path().join(name);
        fs::write(&p,"// FONT_WINDOW 0123\n".repeat(lines)).unwrap();
        let c=egui::Context::default();let mut a=App::new(&c,Some(p));
        for _ in 0..3{draw(&mut a,&c,vec![],true);}
        let shell=c.fonts(|f|f.with_definitions(|defs|defs.families[&egui::FontFamily::Monospace].clone()));
        for (request,wanted,expected,weight) in [("'Not Installed', 'Courier New', Menlo","bold","courier",700),("Menlo, monospace","400","menlo",400),("Unknown Family, Menlo","999","menlo",700)] {
            let mut user=(**a.prefs.user_snapshot()).clone();
            user.set("editor.fontFamily",SettingValue::Text(request.into())).unwrap();
            user.set("editor.fontWeight",SettingValue::Text(wanted.into())).unwrap();a.prefs.set_user(user);
            let end=Instant::now()+Duration::from_secs(6);
            loop{
                let o=draw(&mut a,&c,vec![],true);
                if let Some(family @ egui::FontFamily::Name(_))=o.shapes.iter().find_map(|s|find(&s.shape)){
                    if let egui::FontFamily::Name(alias)=&family {
                        if alias.starts_with(&format!("fe.editor.face.{expected}.")) {
                            let actual=c.fonts(|f|f.with_definitions(|defs|{
                                let d=&defs.font_data[&defs.families[&family][0]];
                                ttf_parser::Face::parse(&d.font,d.index).unwrap().weight().to_number()
                            }));
                            if actual==weight {break}
                        }
                    }
                }
                assert!(Instant::now()<end,"{name}: did not shape {request:?} at actual {weight}");
                std::thread::sleep(Duration::from_millis(4));
            }
            assert_eq!(c.fonts(|f|f.with_definitions(|defs|defs.families[&egui::FontFamily::Monospace].clone())),shell);
            assert!(!a.tabs[0].model.doc.is_dirty());
        }
    }
}

#[cfg(target_os="macos")]
#[test]
fn real_font_settings_text_input_reports_physical_face_and_refuses_path_input() {
    let tmp=tempfile::tempdir().unwrap();let c=egui::Context::default();
    let mut a=App::new(&c,Some(file(tmp.path(),"input.rs",4)));
    for _ in 0..3{draw(&mut a,&c,vec![],true);}
    a.prefs.open_settings();a.prefs.panel.search="@id:editor.fontFamily".into();
    fn replace(a:&mut App,c:&egui::Context,old:&str,new:&str){
        click(a,c,old);
        draw(a,c,vec![egui::Event::Key{key:egui::Key::A,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::MAC_CMD|egui::Modifiers::COMMAND},egui::Event::Text(new.into())],true);
        draw(a,c,vec![],true);
    }
    replace(&mut a,&c,fe_settings::DEFAULT_FONT_FAMILY,"'Missing Family', 'Courier New', Menlo");
    assert_eq!(a.prefs.values.font_family.names(),["missing family","courier new","menlo"]);
    a.prefs.panel.search="@id:editor.fontWeight".into();replace(&mut a,&c,"normal","bold");
    assert_eq!(a.prefs.values.font_weight,fe_settings::FontWeight::Bold);
    let end=std::time::Instant::now()+std::time::Duration::from_secs(6);
    loop{
        let out=draw(&mut a,&c,vec![],true);
        if text(&out,"Active editor face: Courier New · 700").is_some(){break}
        assert!(std::time::Instant::now()<end,"Missing actual selected font metadata");
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    a.prefs.panel.search="@id:editor.fontFamily".into();
    let before=a.prefs.values.font_family.clone();
    replace(&mut a,&c,before.raw(),"/tmp/not-an-editor-font.ttf");
    assert_eq!(a.prefs.values.font_family,before);
    assert!(!a.tabs[0].model.doc.is_dirty());
}

#[cfg(unix)]
#[test]
fn explicit_chosen_font_stays_in_review_until_clicked_then_shapes_both_editors_only_in_that_window() {
    use std::time::{Duration,Instant};
    let tmp=tempfile::tempdir().unwrap();let root=tmp.path().canonicalize().unwrap();
    let bytes=egui::FontDefinitions::default().font_data["Hack"].font.to_vec();
    let path=root.join("Selected.TTF");fs::write(&path,&bytes).unwrap();
    let small=root.join("small.rs");let large=root.join("large.rs");
    for (p,n) in [(&small,3),(&large,6500)]{fs::write(p,"// REVIEW_FONT 1234\n".repeat(n)).unwrap();}
    let c=egui::Context::default();let mut a=App::new(&c,Some(root.clone()));a.open(small.clone());
    for _ in 0..3{draw(&mut a,&c,vec![],true);}
    let mono=c.fonts(|f|f.with_definitions(|d|d.families[&egui::FontFamily::Monospace].clone()));
    a.prefs.open_settings();a.prefs.panel.search="@id:editor.fontFamily".into();
    let start=|a:&mut App|{
        let mut f=std::mem::take(&mut a.prefs.panel.font_transfer);
        f.start(path.clone(),&a.prefs,&c);a.prefs.panel.font_transfer=f;
    };
    let review=|a:&mut App|{
        let until=Instant::now()+Duration::from_secs(4);
        loop{let out=draw(a,&c,vec![],true);if text(&out,"Add and Use for This Session").is_some(){break}
            assert!(Instant::now()<until,"review never appeared");std::thread::sleep(Duration::from_millis(2));}
    };
    let baseline=a.prefs.user_snapshot().json().to_owned();
    start(&mut a);review(&mut a);assert_eq!(a.prefs.user_snapshot().json(),baseline);
    click(&mut a,&c,"Cancel font review");assert_eq!(a.prefs.user_snapshot().json(),baseline);
    start(&mut a);review(&mut a);let mut other=(**a.prefs.user_snapshot()).clone();
    other.set("editor.tabSize",SettingValue::Integer(3)).unwrap();a.prefs.set_user(other);
    let out=draw(&mut a,&c,vec![],true);assert!(text(&out,"Add and Use for This Session").is_none());
    assert!(text(&out,"Settings or workspace changed. Choose the font again.").is_some());
    start(&mut a);review(&mut a);
    // Review owns immutable chosen bytes: no re-read/replacement from a path
    // after review. Only fixture removes its own preselected temp file.
    fs::remove_file(&path).unwrap();
    click(&mut a,&c,"Add and Use for This Session");let out=draw(&mut a,&c,vec![],true);
    assert!(text(&out,"Active editor face: Hack · 400").is_some());
    assert_eq!(a.prefs.values.font_family.names()[0],"hack");
    a.prefs.close_settings();
    fn family(s:&egui::Shape)->Option<&egui::FontFamily>{match s{
        egui::Shape::Vec(v)=>v.iter().find_map(family),
        egui::Shape::Text(t) if t.galley.text().contains("REVIEW_FONT")=>t.galley.job.sections.first().map(|section|&section.format.font_id.family),
        _=>None
    }}
    for p in [&small,&large]{
        a.open(p.clone());for _ in 0..2{draw(&mut a,&c,vec![],true);}
        let out=draw(&mut a,&c,vec![],true);
        assert!(out.shapes.iter().filter_map(|s|family(&s.shape)).any(|f|matches!(f,egui::FontFamily::Name(alias) if alias.starts_with("fe.editor.reviewed."))));
        assert!(a.tabs.iter().all(|tab|!tab.model.doc.is_dirty()));
    }
    assert_eq!(c.fonts(|f|f.with_definitions(|d|d.families[&egui::FontFamily::Monospace].clone())),mono);
    let c2=egui::Context::default();let mut another=App::new(&c2,Some(small));
    draw(&mut another,&c2,vec![],true);
    assert!(c2.fonts(|f|f.with_definitions(|d|!d.font_data.keys().any(|k|k.starts_with("fe.editor.reviewed.")))));
    assert!(!root.join(".vscode/settings.json").exists());assert!(!path.exists());
}
