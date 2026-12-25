//! Actual command palette, terminal focus, native clipboard output and a
//! fixed disposable PTY child with retained history. No user shell/config.
use super::*;
use std::{fs,io::{IsTerminal,Write},sync::{Arc,atomic::AtomicBool}};

#[test]
fn fixed_history_child() {
    let cwd=std::env::current_dir().unwrap();
    if !std::io::stdin().is_terminal()
        || std::env::var_os("HOME").as_deref()!=Some(cwd.as_os_str())
        || fs::read(cwd.join(".fe-history-copy-fixture")).ok().as_deref()!=Some(b"fixed history copy")
    {return;}
    // Remove the test harness's startup banner and start a deterministic
    // buffer whose first lines will scroll off the actual terminal pane.
    print!("\x1b[2J\x1b[3J\x1b[H");
    for i in 0..80 {print!("HISTORY-{i:03}\r\n");}
    print!("HISTORY_END");
    std::io::stdout().flush().unwrap();
    let mut line=String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    fs::write(cwd.join("history-received"),line.as_bytes()).unwrap();
}

#[test]
fn actual_terminal_select_all_palette_copies_retained_pty_history_and_ctrl_a_remains_shell_input() {
    let _scenario = pty_fixture_guard();
    use fe_terminal::TaskCatalog;
    let tmp=tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join(".vscode")).unwrap();
    fs::write(tmp.path().join(".fe-history-copy-fixture"),b"fixed history copy").unwrap();
    let exe=std::env::current_exe().unwrap().to_str().unwrap().replace('\\',"\\\\").replace('"',"\\\"");
    let config=format!(r#"{{"version":"2.0.0","tasks":[{{"label":"fixed history copy","type":"process","command":"{exe}","args":["--exact","terminal_panel::history_copy_tests::fixed_history_child","--nocapture"]}}]}}"#);
    fs::write(tmp.path().join(".vscode/tasks.json"),config).unwrap();
    let root=Arc::new(fe_workspace::Workspace::open(tmp.path()).unwrap());
    let catalog=Arc::new(TaskCatalog::load(root.clone()).unwrap());
    let plan=catalog.review(0).unwrap();
    let started=plan.start(TerminalSize::default(),LaunchConsent::Confirmed,&AtomicBool::new(false)).unwrap();
    let ctx=egui::Context::default();
    let mut app=crate::App::new(&ctx,Some(root.root().to_owned()));
    let id=app.terminal.tabs.adopt_task(started).unwrap();
    let start=Instant::now();
    while !app.terminal.tabs.active().unwrap().session().model().contents().contains("HISTORY_END") {
        app.terminal.tabs.poll();
        assert!(start.elapsed()<Duration::from_secs(15),"fixed history output not available");
        std::thread::sleep(Duration::from_millis(8));
    }
    assert!(app.terminal.tabs.active().unwrap().session().model().scrollback_len()>0);
    let frame=|app:&mut crate::App,events:Vec<egui::Event>|ctx.run(egui::RawInput{
        screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),events,
        ..Default::default()
    },|c|app.draw(c));
    let key=|key,modifiers|egui::Event::Key{key,physical_key:Some(key),pressed:true,repeat:false,modifiers};
    app.act(crate::Action::Commands);
    let _=frame(&mut app,vec![]);
    let _=frame(&mut app,vec![egui::Event::Text("Terminal: Select All".into())]);
    assert!(app.query.contains("Select All"));
    let _=frame(&mut app,vec![key(egui::Key::Enter,egui::Modifiers::NONE)]);
    let _=frame(&mut app,vec![]);
    assert!(app.palette.is_none()&&app.panel&&app.panel_mode==crate::PanelMode::Terminal);
    assert_eq!(app.terminal.tabs.active_id(),Some(id));
    assert!(app.terminal.selection.selected());
    assert!(ctx.memory(|m|m.has_focus(input_id(id))));
    assert!(!root.root().join("history-received").exists(),"command palette acceptance must not submit PTY input");
    // The current grid alone cannot include this oldest line. Scroll the
    // active terminal and prove full-history copy never resets its view.
    let session=app.terminal.tabs.active_session_mut().unwrap();
    assert!(!session.model().contents().contains("HISTORY-000"));
    session.set_scrollback(3);
    let before=session.model().viewport();
    let copied=frame(&mut app,vec![egui::Event::Copy]);
    let expected=(0..80).map(|i|format!("HISTORY-{i:03}")).chain(std::iter::once("HISTORY_END".to_owned())).collect::<Vec<_>>().join("\n");
    assert_eq!(copied.platform_output.copied_text.trim_end_matches('\n'),expected);
    assert_eq!(app.terminal.tabs.active().unwrap().session().model().viewport(),before);
    // Ctrl+A is still shell control byte 0x01, NOT a substitute for the
    // Select All action. Only a subsequent fixture Enter submits the line.
    let _=frame(&mut app,vec![key(egui::Key::A,egui::Modifiers::CTRL)]);
    assert!(!root.root().join("history-received").exists());
    let _=frame(&mut app,vec![key(egui::Key::Enter,egui::Modifiers::NONE)]);
    let start=Instant::now();
    while !app.terminal.tabs.active().unwrap().session().status().is_finished(){
        app.terminal.tabs.poll();
        assert!(start.elapsed()<Duration::from_secs(10),"Ctrl+A fixture did not exit");
        std::thread::sleep(Duration::from_millis(8));
    }
    assert_eq!(fs::read(root.root().join("history-received")).unwrap(),b"\x01\n");
}
