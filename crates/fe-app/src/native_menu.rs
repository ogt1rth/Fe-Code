//! Workbench menu registry derived from the pinned Code-OSS menubar ordering
//! (menubar.contribution.ts, fileActions.contribution.ts, editor actions,
//! debug.contribution.ts and terminalMenus.ts). Native items dispatch existing
//! workbench commands; unsupported rows are visibly disabled, never stubs.
use crate::{Action, App};
#[cfg(target_os="macos")]
use eframe::egui;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Command { Action(Action), Cut, Copy, Paste, SelectAll, DebugStart, SplitRight, Unavailable }
#[derive(Clone,Copy)]
enum Gate { Any, ActiveTab, Editor, EditorFocus, TextFocus, CutFocus, Workspace, TerminalAllowed, TerminalActive, TerminalSplit, LastTask, Breakpoint, Back, Forward, DebugStart, Unavailable }
#[derive(Clone,Copy)]
struct Item { label:&'static str, command:Command, gate:Gate }
#[derive(Clone,Copy)]
enum Row { Item(Item), Separator }
struct Menu { label:&'static str, rows:&'static [Row] }
const fn action(label:&'static str,action:Action,gate:Gate)->Row {Row::Item(Item{label,command:Command::Action(action),gate})}
const fn unavailable(label:&'static str)->Row {Row::Item(Item{label,command:Command::Unavailable,gate:Gate::Unavailable})}
const fn edit(label:&'static str,command:Command,gate:Gate)->Row {Row::Item(Item{label,command,gate})}
const SEP:Row=Row::Separator;
// Actual menu order/titles are kept separate from the command-palette
// labels. A narrow implemented subset remains honest about missing VS Code
// operations (e.g. New Window, Save All, automatic task/debug execution).
const FILE:&[Row]=&[
    action("New Text File",Action::New,Gate::Any),unavailable("New File…"),unavailable("New Window"),SEP,
    action("Open File…",Action::Open,Gate::Any),action("Open Folder…",Action::Folder,Gate::Any),action("Open Workspace from File…",Action::OpenWorkspace,Gate::Any),unavailable("Open Recent"),SEP,
    action("Save",Action::Save,Gate::Editor),action("Save As…",Action::SaveAs,Gate::Editor),unavailable("Save All"),unavailable("Auto Save"),SEP,
    unavailable("Revert File"),action("Close Editor",Action::Close,Gate::ActiveTab),unavailable("Close Folder"),unavailable("Close Window"),
];
const EDIT:&[Row]=&[
    action("Undo",Action::Undo,Gate::EditorFocus),action("Redo",Action::Redo,Gate::EditorFocus),SEP,
    edit("Cut",Command::Cut,Gate::CutFocus),edit("Copy",Command::Copy,Gate::TextFocus),edit("Paste",Command::Paste,Gate::TextFocus),SEP,
    action("Find",Action::Find,Gate::Editor),action("Replace",Action::Replace,Gate::Editor),SEP,
    action("Find in Files",Action::Search,Gate::Any),action("Replace in Files",Action::ReplaceInFiles,Gate::Any),SEP,
    action("Toggle Line Comment",Action::ToggleComment,Gate::EditorFocus),action("Format Document",Action::FormatDocument,Gate::EditorFocus),
];
const SELECTION:&[Row]=&[
    edit("Select All",Command::SelectAll,Gate::TextFocus),action("Expand Line Selection",Action::ExpandLine,Gate::EditorFocus),unavailable("Shrink Selection"),SEP,
    action("Copy Line Up",Action::CopyLineUp,Gate::EditorFocus),action("Copy Line Down",Action::CopyLineDown,Gate::EditorFocus),action("Move Line Up",Action::MoveLineUp,Gate::EditorFocus),action("Move Line Down",Action::MoveLineDown,Gate::EditorFocus),SEP,
    action("Add Next Occurrence",Action::SelectNext,Gate::EditorFocus),action("Add Previous Occurrence",Action::SelectPrevious,Gate::EditorFocus),action("Select All Occurrences",Action::SelectAllOccurrences,Gate::EditorFocus),
];
const VIEW:&[Row]=&[
    action("Command Palette…",Action::Commands,Gate::Any),unavailable("Open View…"),SEP,
    action("Explorer",Action::Explore,Gate::Any),action("Search",Action::Search,Gate::Any),action("Source Control",Action::SourceControl,Gate::Any),action("Run and Debug",Action::DebugAdapter,Gate::Any),action("Extensions",Action::Extensions,Gate::Any),action("Chat",Action::ChatOpen,Gate::Any),SEP,
    action("Problems",Action::Problems,Gate::Any),action("Terminal",Action::ToggleTerminal,Gate::Any),action("Toggle Primary Side Bar",Action::Side,Gate::Any),action("Toggle Secondary Side Bar",Action::ToggleSecondary,Gate::Any),action("Toggle Panel",Action::Panel,Gate::Any),action("Zen Mode",Action::Zen,Gate::Any),action("Customize Layout…",Action::CustomizeLayout,Gate::Any),SEP,
    edit("Split Editor Right",Command::SplitRight,Gate::Editor),action("Split Editor Down",Action::SplitBelow,Gate::Editor),action("Toggle Word Wrap",Action::ToggleWrap,Gate::Editor),
    action("Increase Editor Font Size",Action::FontZoomIn,Gate::Any),action("Decrease Editor Font Size",Action::FontZoomOut,Gate::Any),action("Reset Editor Font Size",Action::FontZoomReset,Gate::Any),
];
const GO:&[Row]=&[
    action("Back",Action::NavigateBack,Gate::Back),action("Forward",Action::NavigateForward,Gate::Forward),SEP,
    action("Go to File…",Action::QuickOpen,Gate::Any),action("Go to Symbol in Editor…",Action::GoToSymbol,Gate::Editor),action("Go to Line/Column…",Action::GoTo,Gate::Editor),SEP,
    action("Go to Definition",Action::GoToDefinition,Gate::EditorFocus),action("Go to Declaration",Action::GoToDeclaration,Gate::EditorFocus),action("Go to Type Definition",Action::GoToTypeDefinition,Gate::EditorFocus),action("Go to Implementations",Action::GoToImplementation,Gate::EditorFocus),action("Go to References",Action::GoToReferences,Gate::EditorFocus),SEP,
    action("Next Editor",Action::NextTab,Gate::ActiveTab),action("Previous Editor",Action::PrevTab,Gate::ActiveTab),action("Next Problem",Action::NextMarker,Gate::Editor),action("Previous Problem",Action::PrevMarker,Gate::Editor),
];
const RUN:&[Row]=&[
    edit("Start Debugging…",Command::DebugStart,Gate::DebugStart),unavailable("Run Without Debugging"),unavailable("Stop Debugging"),unavailable("Restart Debugging"),
    unavailable("Disconnect Adapter (Keep Target Running)"),SEP,
    action("Open Run and Debug",Action::DebugAdapter,Gate::Any),unavailable("Add Configuration…"),SEP,
    unavailable("Step Over"),
    unavailable("Step Into"),
    unavailable("Step Out"),
    unavailable("Continue"),unavailable("Pause"),SEP,
    action("Toggle Breakpoint",Action::ToggleBreakpoint,Gate::Breakpoint),unavailable("Inline Breakpoint"),unavailable("New Breakpoint"),
];
const TERMINAL:&[Row]=&[
    action("New Terminal",Action::Terminal,Gate::TerminalAllowed),unavailable("New Terminal Window"),action("Split Terminal",Action::SplitTerminal,Gate::TerminalSplit),action("Toggle Terminal",Action::ToggleTerminal,Gate::Any),SEP,
    action("Run Task…",Action::Tasks,Gate::Workspace),unavailable("Run Build Task…"),action("Rerun Last Task…",Action::RerunTask,Gate::LastTask),unavailable("Show Running Tasks…"),unavailable("Terminate Task…"),SEP,
    action("Select All Terminal",Action::SelectAllTerminal,Gate::TerminalActive),
];
const HELP:&[Row]=&[
    unavailable("Welcome"),unavailable("Show Release Notes"),unavailable("Documentation"),SEP,
    action("Show All Commands",Action::Commands,Gate::Any),action("Keyboard Shortcuts",Action::ShowKeys,Gate::Any),
];
const PREFERENCES:&[Row]=&[
    action("Settings",Action::Settings,Gate::Any),action("Keyboard Shortcuts",Action::ShowKeys,Gate::Any),action("Color Theme",Action::Theme,Gate::Any),
];
const MENUS:&[Menu]=&[
    Menu{label:"File",rows:FILE},Menu{label:"Edit",rows:EDIT},Menu{label:"Selection",rows:SELECTION},Menu{label:"View",rows:VIEW},Menu{label:"Go",rows:GO},Menu{label:"Run",rows:RUN},Menu{label:"Terminal",rows:TERMINAL},Menu{label:"Help",rows:HELP},Menu{label:"Preferences",rows:PREFERENCES},
];
#[derive(Clone,Copy,Default,PartialEq,Eq)]
struct Context {
    blocked:bool, active_tab:bool, editor:bool, editor_focus:bool, text_focus:bool, terminal_focus:bool,
    workspace:bool, terminal_allowed:bool, terminal_active:bool,terminal_split:bool, last_task:bool, breakpoint:bool, back:bool, forward:bool,
    debug_start:bool,
}
impl Context {
    fn enables(self,item:Item)->bool {
        if self.blocked{return false;}
        match item.gate {
            Gate::Any=>true, Gate::ActiveTab=>self.active_tab, Gate::Editor=>self.editor, Gate::EditorFocus=>self.editor_focus,
            Gate::TextFocus=>self.text_focus, Gate::CutFocus=>self.text_focus&&!self.terminal_focus, Gate::Workspace=>self.workspace,
            Gate::TerminalAllowed=>self.terminal_allowed,Gate::TerminalActive=>self.terminal_active, Gate::TerminalSplit=>self.terminal_split, Gate::LastTask=>self.last_task,
            Gate::Breakpoint=>self.breakpoint, Gate::Back=>self.back, Gate::Forward=>self.forward,Gate::DebugStart=>self.debug_start,Gate::Unavailable=>false,
        }
    }
}
#[cfg(target_os="macos")]
#[derive(Clone,PartialEq,Eq)]
struct DocumentStamp {
    copy:u64,
    instance:u64,
    epoch:u64,
    path:Option<std::path::PathBuf>,
    file_identity:Option<(u64,u64)>,
}
#[cfg(target_os="macos")]
#[derive(Clone)]
struct Stamp {
    context: Context,
    document: Option<DocumentStamp>,
    view: Option<egui::Id>,
    focus: Option<egui::Id>,
    selection: Option<(usize,usize)>,
    root: Option<std::sync::Arc<fe_workspace::Workspace>>,
    multi_root: bool,
    mode: crate::Mode,
    panel_mode: crate::PanelMode,
    panel: bool,
    side: bool,
    zen: bool,
}
#[cfg(target_os="macos")]
impl Stamp {
    fn matches(&self, other:&Self)->bool {
        self.context==other.context && self.document==other.document
        && self.view==other.view && self.focus==other.focus
        && self.selection==other.selection && self.multi_root==other.multi_root
        && self.mode==other.mode && self.panel_mode==other.panel_mode
        && self.panel==other.panel && self.side==other.side && self.zen==other.zen
        && match (&self.root,&other.root) {
            (Some(a),Some(b))=>std::sync::Arc::ptr_eq(a,b),
            (None,None)=>true,
            _=>false,
        }
    }
}
#[cfg(target_os="macos")]
#[derive(Clone,Copy,PartialEq,Eq)]
enum Clipboard { Cut, Copy, Paste }
#[cfg(target_os="macos")]
impl Clipboard {
    fn accepts(self,e:&egui::Event)->bool {
        matches!((self,e),(Self::Cut,egui::Event::Cut)|(Self::Copy,egui::Event::Copy)|(Self::Paste,egui::Event::Paste(_)))
    }
    fn viewport(self)->egui::ViewportCommand {
        match self {Self::Cut=>egui::ViewportCommand::RequestCut,Self::Copy=>egui::ViewportCommand::RequestCopy,Self::Paste=>egui::ViewportCommand::RequestPaste}
    }
}
#[cfg(target_os="macos")]
struct ClipboardTicket { kind:Clipboard, stamp:Stamp }
/// A queued AppKit click never outranks real input in the workbench frame.
/// Mouse movement by itself needn't cancel; a press, scroll, edit, IME or
/// another actual input does. The matching backend clipboard event is the
/// one exception when examining the immediately following frame.
#[cfg(target_os="macos")]
fn competing_input(c:&egui::Context, clipboard:Option<Clipboard>)->bool {
    c.input(|i|{
        let matching=clipboard.map_or(0,|kind|i.events.iter().filter(|e|kind.accepts(e)).count());
        matching>1||i.events.iter().any(|e|{
            if clipboard.is_some_and(|kind|kind.accepts(e)){return false;}
            matches!(e,egui::Event::PointerButton{..}|egui::Event::MouseWheel{..}|egui::Event::Touch{..}|egui::Event::Zoom(_)|egui::Event::Text(_)|egui::Event::Paste(_)|egui::Event::Copy|egui::Event::Cut|egui::Event::Key{..}|egui::Event::Ime(_)|egui::Event::WindowFocused(false))
        })
    })
}
#[cfg(target_os="macos")]
impl App {
    fn native_menu_stamp(&self,c:&egui::Context,additional_blocked:bool)->Stamp {
        let special=self.scm.editor_open()||self.extensions.editor_visible()||self.prefs.settings_open()||self.language.tools_open()||self.key_sheet;
        let editor=self.current.is_some()&&!special
            && (self.zen||!self.panel||!self.panel_dock.maximized());
        let terminal_focus=!self.zen&&self.panel&&self.panel_mode==crate::PanelMode::Terminal&&self.terminal.focused(c);
        let view=self.focused_editor_widget();
        let focus=c.memory(|m|m.focused());
        let editor_focus=editor&&!terminal_focus&&view.is_some()&&view==focus;
        let workspace=self.root.is_some()&&!self.multi_root.is_active();
        // Only editor and actual focused terminal are recognized text targets.
        // Other widgets still support normal keyboard input; the native menu
        // does not synthesize global input for an unrecognized target.
        let blocked=additional_blocked||self.checked_focused_copy().is_err()||self.pending.is_some()||self.scm.modal_open()
            ||self.fs_prompt.is_some()||self.multi_root.preview_visible()
            ||self.palette.is_some()||self.snippets.is_open()||self.theme.is_open()
            ||self.small_ime.active()||self.active_virtual_composing()
            ||self.keys.pending()||self.pending_session.is_some()||self.session_job.is_some();
        Stamp {
            context:Context{
                blocked,active_tab:self.current.is_some()||special,
                editor,editor_focus,text_focus:terminal_focus||editor_focus,terminal_focus,workspace,
                terminal_allowed:!self.multi_root.is_active(),
                // Terminal instance identity follows its exact focused input
                // widget. Never target an inactive hidden terminal by alias.
                terminal_active:terminal_focus&&self.terminal.has_active_for_menu(),
                terminal_split:terminal_focus&&self.terminal.can_split_for_menu(),
                last_task:self.terminal.can_rerun_for_menu(),
                breakpoint:editor_focus&&self.debug.gutter_source().is_some_and(|source|source.enabled),
                back:self.can_navigate_title(-1),forward:self.can_navigate_title(1),
                // Only launch-review is supported here. Step/Continue/Pause/
                // Disconnect need an exact reviewed DAP session/thread token.
                debug_start:self.debug.menu_start_available(),
            },
            document:self.current.and_then(|i|self.tabs.get(i)).map(|t|DocumentStamp{copy:t.id,instance:t.model.doc.instance_id(),epoch:t.model.doc.change_epoch(),path:t.path.clone(),file_identity:t.file_identity}),
            view,focus,selection:editor_focus.then(||self.select.unwrap_or_else(||self.active_input_selection(c,false))),
            root:self.root.clone(),multi_root:self.multi_root.is_active(),mode:self.mode,panel_mode:self.panel_mode,panel:self.panel,side:self.side,zen:self.zen,
        }
    }
    /// The clipboard backend appends its requested event after the current
    /// eframe paint, so it is delivered in the very next frame, not in this
    /// one. An unforgeable OS clipboard token is unavailable; a conservative
    /// exact target fence rejects that event if focus/content/scope or input
    /// changed. This method must run before the editor/terminal routing,
    /// after asynchronous model updates. Normal keyboard copy/paste is not
    /// intercepted when there is no outstanding native-menu request.
    fn fence_menu_clipboard(&mut self,c:&egui::Context,blocked:bool)->bool {
        let Some(ticket)=self.native_menu.take_clipboard()else{return false;};
        let now=self.native_menu_stamp(c,blocked);
        if now.context.blocked||!ticket.stamp.matches(&now)||self.native_menu.conflicting_input()||competing_input(c,Some(ticket.kind)) {
            c.input_mut(|i|i.events.retain(|e|!ticket.kind.accepts(e)));
            self.status="Menu clipboard request cancelled because its focus changed.".into();
        }
        true
    }
    fn dispatch_menu_item(&mut self,c:&egui::Context,item:Item,stamp:Stamp,additional_blocked:bool){
        let now=self.native_menu_stamp(c,additional_blocked);
        if !now.context.enables(item)||!stamp.matches(&now)||self.native_menu.conflicting_input()||competing_input(c,None){return;}
        match item.command {
            Command::Action(action)=>self.act(action),
            Command::SplitRight=>{
                // Explicit Right belongs to the fixed direction action, not
                // to the preference-dependent generic Split Editor command.
                if let Err(error)=self.split_working_view(fe_editor_groups::Direction::Right){self.status=format!("Split editor: {error}");}
            }
            Command::DebugStart=>{self.act(Action::DebugAdapter);self.debug.menu_start_review();}
            Command::Cut|Command::Copy|Command::Paste=>{
                let kind=match item.command{Command::Cut=>Clipboard::Cut,Command::Copy=>Clipboard::Copy,_=>Clipboard::Paste};
                // Existing app-local eframe clipboard path, initiated only
                // by this explicit click. No direct OS/global clipboard IO.
                self.native_menu.arm_clipboard(ClipboardTicket{kind,stamp});
                c.send_viewport_cmd(kind.viewport());
                c.request_repaint();
            }
            Command::SelectAll if now.context.terminal_focus=>self.act(Action::SelectAllTerminal),
            Command::SelectAll if now.context.editor_focus=>{
                if let Some(tab)=self.current.and_then(|i|self.tabs.get(i)){
                    self.multi.cancel(tab.id);self.select=Some((0,tab.model.doc.len_chars()));self.focus_editor=true;
                }
            }
            Command::SelectAll|Command::Unavailable=>{}
        }
        c.request_repaint();
    }
}

#[cfg(target_os="macos")]
mod mac;
#[cfg(target_os="macos")]
pub(crate) use mac::State;
impl App {
    /// Only the actual eframe creation closure requests AppKit installation;
    /// headless App::new tests and other processes never touch OS menus.
    #[cfg(target_os="macos")]
    pub(crate) fn request_native_menu(&mut self,smoke:bool){
        self.native_menu.request(smoke);
    }
    /// Observe raw input before any IME, group or modal handler consumes it.
    /// This only snapshots the presence of input, never clipboard contents.
    #[cfg(target_os="macos")]
    pub(crate) fn native_menu_begin_frame(&mut self,c:&egui::Context){
        let competing=competing_input(c,self.native_menu.outstanding_clipboard());
        self.native_menu.record_input(competing);
    }
    /// Call once per real draw after background model/target updates and
    /// before any clipboard/editor/terminal input routing or modal early exit.
    #[cfg(target_os="macos")]
    pub(crate) fn native_menu_input(&mut self,c:&egui::Context,additional_blocked:bool){
        let clipboard_frame=self.fence_menu_clipboard(c,additional_blocked);
        match self.native_menu.ensure(c){
            Ok(false)=>return,
            Err(error)=>{
                #[cfg(feature="gui-smoke")]
                if self.native_menu.smoking(){panic!("Native menu fixture install failed: {error}");}
                self.status=format!("Native menu: {error}");
                return;
            }
            Ok(true)=>{}
        }
        // One pending click maximum. Don't combine a newly queued click
        // with a clipboard delivery from the prior frame.
        if let Some((item,stamp))=self.native_menu.take(){
            if !clipboard_frame{self.dispatch_menu_item(c,item,stamp,additional_blocked);}
        }
    }
    /// Refresh after rendering all active UI (also before each early modal
    /// return) so callbacks capture the actual visible context and focus.
    #[cfg(target_os="macos")]
    pub(crate) fn native_menu_refresh(&mut self,c:&egui::Context,additional_blocked:bool){
        let stamp=self.native_menu_stamp(c,additional_blocked);
        self.native_menu.refresh(stamp);
        #[cfg(feature="gui-smoke")]
        if self.native_menu.installed(){self.drive_menu_smoke(c);}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_menu_order_real_actions_and_disabled_unsupported_entries(){
        assert_eq!(MENUS.iter().map(|menu|menu.label).collect::<Vec<_>>(),["File","Edit","Selection","View","Go","Run","Terminal","Help","Preferences"]);
        for menu in MENUS {
            assert!(!menu.rows.is_empty());
            for row in menu.rows {
                if let Row::Item(item)=row {
                    if let Command::Action(action)=item.command {
                        assert!(crate::ACTIONS.iter().any(|(registered,_)|*registered==action));
                    }
                    if item.command==Command::Unavailable {
                        assert!(!Context::default().enables(*item));
                    }
                }
            }
        }
    }
    #[cfg(target_os="macos")]
    #[test]
    fn actual_workbench_menu_dispatch_routes_new_select_all_view_and_unsupported(){
        let folder=tempfile::tempdir().unwrap();let path=folder.path().join("menu-fixture.rs");
        std::fs::write(&path,"one\ntwo\n").unwrap();
        let ctx=egui::Context::default();let mut app=App::new(&ctx,Some(folder.path().to_owned()));
        app.open(path.canonicalize().unwrap());
        let frame=|app:&mut App|{let _=ctx.run(egui::RawInput {screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),..Default::default()},|c|app.draw(c));};
        let item=|menu:&str,label:&str|MENUS.iter().find(|m|m.label==menu).unwrap().rows.iter().find_map(|row|match row{Row::Item(item)if item.label==label=>Some(*item),_=>None}).unwrap();
        let send=|app:&mut App,row:Item|{let stamp=app.native_menu_stamp(&ctx,false);app.dispatch_menu_item(&ctx,row,stamp,false);};
        frame(&mut app);frame(&mut app);
        assert!(app.native_menu_stamp(&ctx,false).context.editor_focus);
        send(&mut app,item("Selection","Select All"));frame(&mut app);
        assert_eq!(app.active_input_selection(&ctx,false),(0,8));
        let count=app.tabs.len();send(&mut app,item("File","Save All"));assert_eq!(app.tabs.len(),count);
        assert!(std::fs::read_to_string(&path).is_ok_and(|text|text=="one\ntwo\n"));
        send(&mut app,item("File","New Text File"));frame(&mut app);assert_eq!(app.tabs.len(),count+1);
        let before=app.side;send(&mut app,item("View","Toggle Primary Side Bar"));assert_ne!(app.side,before);
        send(&mut app,item("Go","Go to File…"));assert!(app.palette==Some(crate::Overlay::Files));
    }

    #[cfg(target_os="macos")]
    #[test]
    fn stale_native_menu_context_and_clipboard_ticket_are_refused() {
        let c=egui::Context::default();
        let mut app=App::new(&c,None);
        let first=app.native_menu_stamp(&c,false);
        let Row::Item(new)=FILE[0]else{panic!()};
        app.act(Action::New);
        assert_eq!(app.tabs.len(),1);
        app.dispatch_menu_item(&c,new,first,false);
        assert_eq!(app.tabs.len(),1,"stale click must not act on changed content");
        let stamp=app.native_menu_stamp(&c,false);
        app.dispatch_menu_item(&c,new,stamp,true);
        assert_eq!(app.tabs.len(),1,"explicit review blocks native menu actions");
        let stamp=app.native_menu_stamp(&c,false);
        app.native_menu.arm_clipboard(ClipboardTicket{kind:Clipboard::Paste,stamp});
        let out=c.run(egui::RawInput{events:vec![egui::Event::Paste("fixture only".into())],..Default::default()},|context|{
            assert!(app.fence_menu_clipboard(context,true));
            assert!(!context.input(|input|input.events.iter().any(|event|matches!(event,egui::Event::Paste(_)))));
        });
        let _=out;
    }
    #[cfg(target_os="macos")]
    #[test]
    fn explicit_right_menu_ignores_user_preferred_down_direction() {
        let c=egui::Context::default();
        let mut app=App::new(&c,None);
        app.act(Action::New);
        app.prefs.values.open_side_by_side_direction=fe_settings::SideBySideDirection::Down;
        let item=VIEW.iter().find_map(|row|match row{Row::Item(item) if item.label=="Split Editor Right"=>Some(*item),_=>None}).unwrap();
        assert_eq!(app.preferred_group_direction(),fe_editor_groups::Direction::Down);
        assert!(matches!(item.command,Command::SplitRight));
        let stamp=app.native_menu_stamp(&c,false);
        app.dispatch_menu_item(&c,item,stamp,false);
        assert!(matches!(app.groups.as_ref().map(|g|g.layout()),Some(fe_editor_groups::Layout::Split{axis:fe_editor_groups::Axis::Horizontal,..})));
    }
    #[test]
    fn menu_context_never_routes_editor_commands_to_focused_terminal_or_modal(){
        let terminal=Context{terminal_focus:true,text_focus:true,terminal_allowed:true,..Context::default()};
        let Row::Item(undo)=EDIT[0]else{panic!("undo")};
        let Row::Item(cut)=EDIT[3]else{panic!("cut")};let Row::Item(copy)=EDIT[4]else{panic!("copy")};
        assert!(!terminal.enables(undo));assert!(!terminal.enables(cut));assert!(terminal.enables(copy));
        let Row::Item(new_terminal)=TERMINAL[0]else{panic!("terminal")};assert!(terminal.enables(new_terminal));
        assert!(!Context{blocked:true,..terminal}.enables(new_terminal));
    }
}
