//! Fe Code workbench and native regression fixtures. Selected titlebar geometry
//! expectations are adapted from RSCode dafea1fcdf7d9282d90fbd74d361bcbfd6827402
//! (native/crates/app/src/workbench.rs, Artur Rok, Apache-2.0); translated
//! to actual Fe egui click/selection tests. See docs/parity/rscode-reference/
//! LICENSE.txt and NOTICE.txt; original Code-OSS MIT notice retained.
mod chrome;
mod commands;
mod cursor_columns;
mod disk_changes;
mod edit_commands;
mod editor_ops;
mod editor_surface;
mod explorer_keys;
mod extensions_panel;
mod file_actions;
mod file_location;
mod find_panel;
mod goto;
mod grammar_paint;
mod indent;
mod language_panel;
mod line_select;
mod minimap;
mod model;
// Native editor surfaces share the working-copy store after an explicit split.
mod group_surface;
// The coordinator governs every lifecycle operation once a shared group has
// been adopted. Incomplete UI commands are not exposed without a renderer.
mod group_grid;
mod group_host;
mod group_input;
mod group_move;
mod group_present;
#[allow(dead_code)]
mod group_workspace;
mod line_projection;
mod multicursor;
#[cfg(target_os = "macos")]
mod native_menu;
mod multiroot_disk;
mod multiroot_guard;
mod multiroot_mutation;
mod multiroot_ui;
mod navigation_ui;
mod outline_ui;
mod prefs;
mod settings_ui;
mod quick_input;
mod problems_panel;
mod resource_id;
mod row_decor;
mod scm_panel;
mod search_open;
mod session_ui;
mod small_ime;
mod small_input;
#[cfg(feature = "gui-smoke")]
mod smoke;
mod snippets_panel;
mod symbol_quick;
mod symbol_route;
mod syntax_view;
mod tab_geometry;
mod terminal_panel;
mod panel_tabs;
mod panel_dock;
mod title_state;
mod debug_panel;
mod agent_panel;
mod breakpoint_gutter;
mod textmate_ui;
mod theme_ui;
mod tree_loader;
mod tree_ui;
mod virtual_editor;
mod virtual_syntax;
mod watch_ui;
mod welcome;
mod widget_edit;
mod workbench_icons;
use eframe::egui::{self, Color32 as C, Key, Modifiers as M, RichText, Stroke};
use fe_workspace::{Entry, SearchKind, SearchOutput, Workspace, WorkspaceSearch};
use model::Tab;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Extensions,
    Explorer,
    Search,
    Scm,
    Debug,
}
#[derive(Clone, Copy, PartialEq)]
enum Overlay {
    Symbols,
    GoTo,
    Commands,
    Files,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    DeleteLines,
    ReverseLines,
    RemoveDuplicateLines,
    JoinLines,
    TrimTrailingWhitespace,
    MoveLineUp,
    MoveLineDown,
    CopyLineUp,
    CopyLineDown,
    ExpandLine,
    OpenWorkspace,
    ToggleWrap,
    FocusOutline,
    GoToSymbol,
    GoToDefinition,
    PeekDefinition,
    PeekReferences,
    GoToReferences,
    GoToImplementation,
    GoToTypeDefinition,
    GoToDeclaration,
    TriggerSuggest,
    ShowHover,
    TriggerParameterHints,
    NextMarker,
    PrevMarker,
    RenameSymbol,
    QuickFix,
    FormatDocument,
    InsertSnippet,
    SelectNext,
    SelectPrevious,
    SelectAllOccurrences,
    Problems,
    Theme,
    ToggleComment,
    MatchBracket,
    Indent,
    Outdent,
    Replace,
    Extensions,
    Terminal,
    SplitTerminal,
    SelectAllTerminal,
    Tasks,
    RerunTask,
    DebugAdapter,
    ToggleBreakpoint,
    Settings,
    GoTo,
    SaveSession,
    RestoreSession,
    LanguageServices,
    New,
    Open,
    Folder,
    Save,
    SaveAs,
    Close,
    Explore,
    SourceControl,
    Search,
    ReplaceInFiles,
    Find,
    Undo,
    Redo,
    Refresh,
    SplitEditor,
    CloseGroup,
    MoveToNextGroup,
    MoveToPreviousGroup,
    SplitBelow,
    FocusFirst,
    FocusSecond,
    NextTab,
    PrevTab,
    NavigateBack,
    NavigateForward,
    ToggleSecondary,
    ChatOpen,
    CustomizeLayout,
    FontZoomIn,
    FontZoomOut,
    FontZoomReset,
    PanelTop,
    PanelBottom,
    PanelLeft,
    PanelRight,
    MaximizePanel,
    AlignPanelLeft,
    AlignPanelRight,
    AlignPanelCenter,
    AlignPanelJustify,
    ToggleTerminal,
    QuickOpen,
    Commands,
    Side,
    Panel,
    ShowKeys,
    Zen,
}
impl Action {
    /// IDs shared with the pinned Code-OSS command registry; native handlers are
    /// dispatched below. Unimplemented upstream commands are deliberately absent.
    fn id(self) -> &'static str {
        match self {
            Self::ToggleWrap => "editor.action.toggleWordWrap",
            Self::FocusOutline => "outline.focus",
            Self::GoToSymbol => "workbench.action.gotoSymbol",
            Self::GoToDefinition => "editor.action.revealDefinition",
            Self::PeekDefinition => "editor.action.peekDefinition",
            Self::PeekReferences => "editor.action.referenceSearch.trigger",
            Self::GoToReferences => "editor.action.goToReferences",
            Self::GoToImplementation => "editor.action.goToImplementation",
            Self::GoToTypeDefinition => "editor.action.goToTypeDefinition",
            Self::GoToDeclaration => "editor.action.revealDeclaration",
            Self::TriggerSuggest => "editor.action.triggerSuggest",
            Self::ShowHover => "editor.action.showHover",
            Self::TriggerParameterHints => "editor.action.triggerParameterHints",
            Self::NextMarker => "editor.action.marker.next",
            Self::PrevMarker => "editor.action.marker.prev",
            Self::RenameSymbol => "editor.action.rename",
            Self::QuickFix => "editor.action.quickFix",
            Self::FormatDocument => "editor.action.formatDocument",
            Self::InsertSnippet => "editor.action.insertSnippet",
            Self::SelectNext => "editor.action.addSelectionToNextFindMatch",
            Self::SelectPrevious => "editor.action.addSelectionToPreviousFindMatch",
            Self::SelectAllOccurrences => "editor.action.selectHighlights",
            Self::Terminal => "workbench.action.terminal.new",
            Self::SplitTerminal => "workbench.action.terminal.split",
            Self::SelectAllTerminal => "workbench.action.terminal.selectAll",
            Self::Tasks => "feCode.tasks.review",
            Self::RerunTask => "workbench.action.tasks.reRunTask",
            Self::DebugAdapter => "feCode.debugAdapter",
            Self::ToggleBreakpoint => "editor.debug.action.toggleBreakpoint",
            Self::Settings => "workbench.action.openSettings",
            Self::Extensions => "workbench.view.extensions",
            Self::ToggleComment => "editor.action.commentLine",
            Self::MatchBracket => "editor.action.jumpToBracket",
            Self::Indent => "editor.action.indentLines",
            Self::Outdent => "editor.action.outdentLines",
            Self::Theme => "workbench.action.selectTheme",
            Self::Problems => "workbench.actions.view.problems",
            Self::GoTo => "workbench.action.gotoLine",
            Self::SaveSession => "feCode.saveWorkspaceState",
            Self::RestoreSession => "feCode.restoreWorkspaceState",
            Self::LanguageServices => "feCode.languageServices",
            Self::New => "workbench.action.files.newUntitledFile",
            Self::Open => "workbench.action.files.openFile",
            Self::MoveLineUp => "editor.action.moveLinesUpAction",
            Self::MoveLineDown => "editor.action.moveLinesDownAction",
            Self::CopyLineUp => "editor.action.copyLinesUpAction",
            Self::CopyLineDown => "editor.action.copyLinesDownAction",
            Self::DeleteLines => "editor.action.deleteLines",
            Self::ReverseLines => "editor.action.reverseLines",
            Self::RemoveDuplicateLines => "editor.action.removeDuplicateLines",
            Self::JoinLines => "editor.action.joinLines",
            Self::TrimTrailingWhitespace => "editor.action.trimTrailingWhitespace",
            Self::ExpandLine => "expandLineSelection",
            Self::OpenWorkspace => "workbench.action.openWorkspace",
            Self::Folder => "workbench.action.files.openFolder",
            Self::Save => "workbench.action.files.save",
            Self::SaveAs => "workbench.action.files.saveAs",
            Self::Close => "workbench.action.closeActiveEditor",
            Self::Explore => "workbench.view.explorer",
            Self::SourceControl => "workbench.view.scm",
            Self::Search => "workbench.view.search",
            Self::ReplaceInFiles => "workbench.action.replaceInFiles",
            Self::Replace => "editor.action.startFindReplaceAction",
            Self::Find => "actions.find",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::MoveToNextGroup => "workbench.action.moveEditorToNextGroup",
            Self::MoveToPreviousGroup => "workbench.action.moveEditorToPreviousGroup",
            Self::CloseGroup => "workbench.action.closeGroup",
            Self::SplitEditor => "workbench.action.splitEditor",
            Self::SplitBelow => "workbench.action.splitEditorDown",
            Self::FocusFirst => "workbench.action.focusFirstEditorGroup",
            Self::FocusSecond => "workbench.action.focusSecondEditorGroup",
            Self::NextTab => "workbench.action.nextEditor",
            Self::PrevTab => "workbench.action.previousEditor",
            Self::NavigateBack => "workbench.action.navigateBack",
            Self::NavigateForward => "workbench.action.navigateForward",
            Self::ToggleSecondary => "workbench.action.toggleAuxiliaryBar",
            Self::ChatOpen => "workbench.action.chat.open",
            Self::CustomizeLayout => "workbench.action.customizeLayout",
            Self::FontZoomIn => "editor.action.fontZoomIn",
            Self::FontZoomOut => "editor.action.fontZoomOut",
            Self::FontZoomReset => "editor.action.fontZoomReset",
            Self::PanelTop => "workbench.action.positionPanelTop",
            Self::PanelBottom => "workbench.action.positionPanelBottom",
            Self::PanelLeft => "workbench.action.positionPanelLeft",
            Self::PanelRight => "workbench.action.positionPanelRight",
            Self::MaximizePanel => "workbench.action.toggleMaximizedPanel",
            Self::AlignPanelLeft => "workbench.action.alignPanelLeft",
            Self::AlignPanelRight => "workbench.action.alignPanelRight",
            Self::AlignPanelCenter => "workbench.action.alignPanelCenter",
            Self::AlignPanelJustify => "workbench.action.alignPanelJustify",
            Self::ToggleTerminal => "workbench.action.terminal.toggleTerminal",
            Self::QuickOpen => "workbench.action.quickOpen",
            Self::Commands => "workbench.action.showCommands",
            Self::Side => "workbench.action.toggleSidebarVisibility",
            Self::Panel => "workbench.action.togglePanel",
            Self::Zen => "workbench.action.toggleZenMode",
            Self::ShowKeys => "workbench.action.openGlobalKeybindings",
            Self::Refresh => "workbench.files.action.refreshFilesExplorer",
        }
    }
}
const ACTIONS: &[(Action, &str)] = &[
    (Action::ToggleWrap, "View: Toggle Word Wrap"),
    (Action::FocusOutline, "View: Focus on Outline View"),
    (Action::GoToSymbol, "Go to Symbol in Editor…"),
    (Action::GoToDefinition, "Go to Definition"),
    (Action::PeekDefinition, "Peek Definition"),
    (Action::PeekReferences, "Peek References"),
    (Action::GoToReferences, "Go to References"),
    (Action::GoToImplementation, "Go to Implementations"),
    (Action::GoToTypeDefinition, "Go to Type Definition"),
    (Action::GoToDeclaration, "Go to Declaration"),
    (Action::TriggerSuggest, "Trigger Suggest"),
    (Action::ShowHover, "Show or Focus Hover"),
    (Action::TriggerParameterHints, "Trigger Parameter Hints"),
    (Action::NextMarker, "Go to Next Problem (Error, Warning, Info)"),
    (Action::PrevMarker, "Go to Previous Problem (Error, Warning, Info)"),
    (Action::RenameSymbol, "Rename Symbol"),
    (Action::QuickFix, "Quick Fix..."),
    (Action::FormatDocument, "Format Document"),
    (Action::InsertSnippet, "Snippets: Insert Snippet…"),
    (Action::SelectNext, "Add Selection to Next Find Match"),
    (
        Action::SelectPrevious,
        "Add Selection to Previous Find Match",
    ),
    (
        Action::SelectAllOccurrences,
        "Select All Occurrences of Find Match",
    ),
    (Action::Problems, "View: Show Problems"),
    (Action::Theme, "Preferences: Color Theme"),
    (Action::ToggleComment, "Toggle Line Comment"),
    (Action::MatchBracket, "Go to Bracket"),
    (Action::Indent, "Indent Line"),
    (Action::Outdent, "Outdent Line"),
    (Action::Extensions, "Extensions: Focus on Extensions View"),
    (Action::Terminal, "Terminal: Create New Terminal"),
    (Action::SplitTerminal, "Terminal: Split Terminal"),
    (Action::SelectAllTerminal, "Terminal: Select All"),
    (Action::Tasks, "Tasks: Review Workspace Tasks…"),
    (Action::RerunTask, "Tasks: Rerun Last Task…"),
    (Action::DebugAdapter, "Run and Debug: Open Adapter Panel"),
    (Action::ToggleBreakpoint, "Debug: Toggle Breakpoint"),
    (Action::Settings, "Preferences: Open Settings (UI)"),
    (Action::GoTo, "Go to Line/Column…"),
    (Action::SaveSession, "Workspace: Save Session State"),
    (Action::RestoreSession, "Workspace: Restore Saved Session"),
    (Action::LanguageServices, "Language Tools: Configure Language Server"),
    (Action::New, "New Text File"),
    (Action::Open, "Open File…"),
    (Action::Folder, "Open Folder…"),
    (Action::MoveLineUp, "Move Line Up"),
    (Action::MoveLineDown, "Move Line Down"),
    (Action::CopyLineUp, "Copy Line Up"),
    (Action::CopyLineDown, "Copy Line Down"),
    (Action::DeleteLines, "Delete Line"),
    (Action::ReverseLines, "Reverse Lines"),
    (Action::RemoveDuplicateLines, "Delete Duplicate Lines"),
    (Action::JoinLines, "Join Lines"),
    (Action::TrimTrailingWhitespace, "Trim Trailing Whitespace"),
    (Action::ExpandLine, "Expand Line Selection"),
    (Action::OpenWorkspace, "Open Workspace from File…"),
    (Action::Save, "Save"),
    (Action::SaveAs, "Save As…"),
    (Action::Close, "Close Editor"),
    (Action::Explore, "Show Explorer"),
    (Action::SourceControl, "View: Show Source Control"),
    (Action::Search, "Search in Files"),
    (Action::ReplaceInFiles, "Replace in Files"),
    (Action::Find, "Find in Editor"),
    (Action::Replace, "Replace in Editor"),
    (Action::Undo, "Undo"),
    (Action::Redo, "Redo"),
    (Action::Refresh, "Refresh Explorer"),
    (Action::QuickOpen, "Go to File…"),
    (Action::Commands, "Show All Commands"),
    (Action::Side, "Toggle Primary Side Bar"),
    (Action::Panel, "Toggle Panel"),
    (Action::NavigateBack, "Go Back"),
    (Action::NavigateForward, "Go Forward"),
    (Action::ToggleSecondary, "Toggle Secondary Side Bar"),
    (Action::ChatOpen, "Chat: Open Chat"),
    (Action::CustomizeLayout, "Customize Layout..."),
    (Action::FontZoomIn, "Increase Editor Font Size"),
    (Action::FontZoomOut, "Decrease Editor Font Size"),
    (Action::FontZoomReset, "Reset Editor Font Size"),
    (Action::PanelTop, "Move Panel To Top"),
    (Action::PanelBottom, "Move Panel To Bottom"),
    (Action::PanelLeft, "Move Panel Left"),
    (Action::PanelRight, "Move Panel Right"),
    (Action::MaximizePanel, "Toggle Maximized Panel"),
    (Action::AlignPanelLeft, "Set Panel Alignment to Left"),
    (Action::AlignPanelRight, "Set Panel Alignment to Right"),
    (Action::AlignPanelCenter, "Set Panel Alignment to Center"),
    (Action::AlignPanelJustify, "Set Panel Alignment to Justify"),
    (Action::ToggleTerminal, "Terminal: Toggle Terminal"),
    (Action::CloseGroup, "Close Editor Group"),
    (Action::MoveToNextGroup, "Move Editor into Next Group"),
    (
        Action::MoveToPreviousGroup,
        "Move Editor into Previous Group",
    ),
    (Action::SplitEditor, "Split Editor"),
    (Action::SplitBelow, "Split Editor Down"),
    (Action::FocusFirst, "Focus First Editor Group"),
    (Action::FocusSecond, "Focus Second Editor Group"),
    (Action::NextTab, "Open Next Editor"),
    (Action::PrevTab, "Open Previous Editor"),
    (Action::ShowKeys, "Keyboard Shortcuts"),
    (Action::Zen, "Toggle Zen Mode"),
];
#[derive(Clone)]
struct Hit {
    scope: Arc<Workspace>,
    origin: Option<(Arc<fe_workspace::SearchRoots>, usize)>,
    folder: Option<fe_workspace::SearchFolder>,
    open: Option<fe_workspace::OpenRevision>,
    source_line: Option<fe_workspace::SearchLine>,
    highlight: std::ops::Range<usize>,
    file_ranges: fe_workspace::FileMatchRanges,
    path: PathBuf,
    preview: String,
    position: Option<(usize, usize, usize)>,
}
type Hits = Vec<Hit>;
#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelMode {
    Problems,
    Terminal,
    Output,
    Debug,
}
/// A discard click applies only to the exact dirty content displayed when
/// the question was opened. Tabs may be removed/reordered by other actions.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
struct DirtyVersion {
    copy: u64,
    instance: u64,
    epoch: u64,
}
impl DirtyVersion {
    fn capture(tab: &Tab) -> Option<Self> {
        let d = &tab.model.doc;
        d.is_dirty().then(|| Self {
            copy: tab.id,
            instance: d.instance_id(),
            epoch: d.change_epoch(),
        })
    }
}
enum DiscardIntent {
    Tab(DirtyVersion),
    Window(Vec<DirtyVersion>),
    GroupView((fe_editor_groups::GroupId, group_workspace::ViewCloseToken)),
}
struct App {
    #[cfg(feature = "gui-smoke")]
    smoke: Option<smoke::Smoke>,
    focus_editor: bool,
    ui_ctx: egui::Context,
    edits: edit_commands::EditDriver,
    root: Option<Arc<Workspace>>,
    selected_root_binding: Option<scm_panel::ScopeBinding>,
    multi_root: multiroot_ui::MultiRootUi,
    multi_disk: multiroot_disk::MultiRootDisk,
    multi_disk_next: usize,
    multi_generation: Option<fe_multiroot::RootId>,
    watch_root: Option<disk_changes::WatchScope>,
    watched_dirty: bool,
    watch: watch_ui::WorkspaceWatch,
    disk_checks: disk_changes::DiskChecks,
    recent_folders: Vec<PathBuf>,
    tree: BTreeMap<PathBuf, Vec<Entry>>,
    tree_rows: Vec<explorer_keys::ExplorerRow>,
    explorer_keys: explorer_keys::ExplorerKeys,
    focus_explorer: bool,
    tree_changed: bool,
    tree_loader: tree_loader::TreeLoader,
    tree_scope_lost: bool,
    last_sort: Option<fe_files::ExplorerSort>,
    #[cfg(test)]
    painted_rows: usize,
    tabs: Vec<Tab>,
    groups: Option<group_workspace::GroupWorkspace>,
    group_present: group_present::GroupPresentState,
    group_focus: Option<fe_editor_groups::TabId>,
    parked_drivers: BTreeMap<
        fe_editor_groups::TabId,
        (edit_commands::EditDriver, multicursor::MultiCursorDriver),
    >,
    current: Option<usize>,
    layout: syntax_view::LayoutCache,
    big_syntax: virtual_syntax::VirtualSyntax,
    textmate: textmate_ui::TextMateUi,
    fs_prompt: Option<file_actions::FilePrompt>,
    mru: std::collections::HashMap<&'static str, u64>,
    prefs: settings_ui::AppPreferences,
    theme: theme_ui::ThemePicker,
    outline: outline_ui::OutlinePanel,
    quick_symbols: symbol_quick::SymbolQuick,
    outline_open: bool,
    multi: multicursor::MultiCursorDriver,
    snippets: snippets_panel::SnippetsPanel,
    wrap_override: Option<bool>,
    status_column: cursor_columns::StatusCache,
    gutter_drag: Option<(u64, usize)>,
    ime_view_owner: Option<group_input::VirtualImeOwner>,
    small_ime: small_ime::SmallIme,
    #[cfg(test)]
    observed_visual_rows: usize,
    #[cfg(test)]
    observed_text_scroll: Option<(egui::Id, f32)>,
    mini: minimap::Minimap,
    #[cfg(test)]
    observed_first_row: usize,
    #[cfg(test)]
    active_tab_visible: bool,
    scm: scm_panel::Scm,
    extensions: extensions_panel::ExtensionsPanel,
    panel: bool,
    panel_dock: panel_dock::PanelDock,
    title_state: title_state::TitleState,
    panel_mode: PanelMode,
    terminal: terminal_panel::TerminalPanel,
    debug: debug_panel::DebugPanel,
    agent: agent_panel::AgentPanel,
    #[cfg(target_os = "macos")]
    native_menu: native_menu::State,
    language: language_panel::LanguagePanel,
    pending_session: Option<bool>,
    session_job: Option<session_ui::SessionJob>,
    tree_open: bool,
    capture: Option<(PathBuf, u8)>,
    selection_row: usize,
    runtime_palette_rows: Vec<extensions_panel::RuntimeCommandRow>,
    keys: commands::Keys,
    key_sheet: bool,
    zen: bool,
    last_tab: Option<u64>,
    seq: u64,
    mode: Mode,
    side: bool,
    palette: Option<Overlay>,
    focus: bool,
    query: String,
    hits: Hits,
    worker: Option<WorkspaceSearch>,
    search_view: chrome::SearchView,
    search_options: fe_workspace::TextSearchOptions,
    search_paths: fe_workspace::SearchPathFilters,
    requested: Option<(u64, Arc<Workspace>)>,
    status: String,
    pending: Option<DiscardIntent>,
    allow_exit: bool,
    find: find_panel::FindPanel,
    zero_offset: bool,
    select: Option<(usize, usize)>,
    line: usize,
    col: usize,
}
impl App {
    fn new(ctx: &egui::Context, start: Option<PathBuf>) -> Self {
        chrome::font_setup(ctx);
        let mut a = Self {
            #[cfg(feature = "gui-smoke")]
            smoke: None,
            focus_editor: true,
            ui_ctx: ctx.clone(),
            edits: Default::default(),
            root: None,
            selected_root_binding: None,
            multi_disk: Default::default(),
            multi_disk_next: 0,
            multi_generation: None,
            multi_root: Default::default(),
            watch_root: None,
            watched_dirty: true,
            watch: Default::default(),
            disk_checks: Default::default(),
            recent_folders: Vec::new(),
            tree: BTreeMap::new(),
            tree_rows: Vec::new(),
            explorer_keys: Default::default(),
            focus_explorer: false,
            tree_changed: true,
            tree_loader: Default::default(),
            tree_scope_lost: false,
            last_sort: None,
            #[cfg(test)]
            painted_rows: 0,
            tabs: vec![],
            groups: None,
            group_present: Default::default(),
            group_focus: None,
            parked_drivers: BTreeMap::new(),
            current: None,
            layout: Default::default(),
            big_syntax: Default::default(),
            textmate: Default::default(),
            fs_prompt: None,
            mru: Default::default(),
            prefs: Default::default(),
            theme: Default::default(),
            outline: Default::default(),
            quick_symbols: Default::default(),
            outline_open: false,
            multi: Default::default(),
            snippets: Default::default(),
            wrap_override: None,
            status_column: Default::default(),
            gutter_drag: None,
            ime_view_owner: None,
            small_ime: Default::default(),
            #[cfg(test)]
            observed_visual_rows: 0,
            #[cfg(test)]
            observed_text_scroll: None,
            mini: Default::default(),
            #[cfg(test)]
            observed_first_row: 0,
            #[cfg(test)]
            active_tab_visible: false,
            scm: Default::default(),
            extensions: Default::default(),
            panel: false,
            panel_dock: Default::default(),
            title_state: Default::default(),
            panel_mode: PanelMode::Output,
            terminal: Default::default(),
            debug: Default::default(),
            agent: Default::default(),
            #[cfg(target_os = "macos")]
            native_menu: Default::default(),
            language: Default::default(),
            pending_session: None,
            session_job: None,
            tree_open: true,
            capture: None,
            selection_row: 0,
            runtime_palette_rows: Vec::new(),
            keys: Default::default(),
            key_sheet: false,
            zen: false,
            last_tab: None,
            seq: 1,
            mode: Mode::Explorer,
            side: true,
            palette: None,
            focus: false,
            query: String::new(),
            search_view: Default::default(),
            search_options: Default::default(),
            search_paths: Default::default(),
            hits: vec![],
            worker: None,
            requested: None,
            status: "Ready".into(),
            pending: None,
            allow_exit: false,
            find: Default::default(),
            zero_offset: false,
            select: None,
            line: 1,
            col: 1,
        };
        a.theme.apply(ctx);
        chrome::store_palette(ctx, a.theme.palette());
        if let Some(p) = start {
            if p.is_dir() {
                a.folder(p)
            } else {
                a.open(p)
            }
        }
        a
    }
    fn ordinary_binding(ws: &Workspace) -> Option<scm_panel::ScopeBinding> {
        let (device, inode) = ws.root_identity().ok()?;
        Some(scm_panel::ScopeBinding {
            root_id: None,
            identity: fe_scm_write::RootIdentity { device, inode },
        })
    }
    fn stop_job(&mut self) {
        if let Some(w) = &self.worker {
            w.cancel()
        }
        let was_typing=self.search_view.cancel_typing();
        if self.search_view.pending.take().is_some() || was_typing {
            self.search_view.resume = !self.search_view.query.is_empty();
        }
        self.requested = None;
    }
    fn folder(&mut self, p: PathBuf) {
        match Workspace::open(&p) {
            Ok(w) => {
                self.multi_generation = None;
                self.multi_disk.cancel();
                self.multi_root.clear();
                self.terminal.cancel_pending_start();
                self.stop_job();
                self.hits.clear();
                self.search_view.reset(&mut self.search_paths);
                self.query.clear();
                self.worker = match WorkspaceSearch::new(w.clone()) {
                    Ok(worker) => Some(worker),
                    Err(e) => {
                        self.status = format!("Could not start search: {e}");
                        None
                    }
                };
                self.fs_prompt = None;
                self.scm = Default::default();
                self.tree_open = true;
                let opened = w.root().to_owned();
                self.recent_folders.retain(|path| path != &opened);
                self.recent_folders.insert(0, opened);
                self.recent_folders.truncate(10);
                self.selected_root_binding = Self::ordinary_binding(&w);
                self.root = Some(Arc::new(w));
                self.refresh();
                self.mode = Mode::Explorer;
                self.side = true
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn apply_workspace_event(&mut self, e: multiroot_ui::Event) {
        let generation = self.multi_root.approval_generation();
        if self.multi_generation != generation {
            self.multi_disk.cancel();
            self.watch.select_workspace(None);
            self.disk_checks = Default::default();
            self.multi_generation = generation;
        }
        let (target, opened) = match e {
            multiroot_ui::Event::ActiveRoot(r) => (r, None),
            multiroot_ui::Event::OpenFile {
                root,
                path,
                text,
                identity,
            } => (root, Some((path, text, identity))),
        };
        if self
            .root
            .as_ref()
            .is_none_or(|w| !Arc::ptr_eq(w, &target.workspace))
        {
            self.stop_job();
            self.hits.clear();
                self.search_view.reset(&mut self.search_paths);
            self.query.clear();
            self.fs_prompt = None;
            self.scm = Default::default();
            self.watch_root = None;
            self.terminal.cancel_pending_start();
            self.watched_dirty = true;
            self.reset_tree(false);
            self.tree_open = true;
            self.prefs.invalidate();
            self.outline.clear();
            self.language.set_workspace(Some(target.workspace.root()));
            self.worker = match WorkspaceSearch::new((*target.workspace).clone()) {
                Ok(w) => Some(w),
                Err(e) => {
                    self.status = format!("Workspace search unavailable: {e}");
                    None
                }
            };
            self.selected_root_binding = self.multi_root.scope_binding();
            self.root = Some(target.workspace.clone());
            self.mode = Mode::Explorer;
            self.side = true;
        }
        if let Some((path, text, identity)) = opened {
            if let Err(e) = self.open_copy(Some(&path), Some(identity), |id| {
                let mut tab = Tab::from_opened(id, path.clone(), text)?;
                tab.file_identity = Some(identity);
                Ok(tab)
            }) {
                self.status = format!("Open: {e}");
                return;
            }
        }
        self.status = format!(
            "{} approved folders · Active folder: {}",
            target.root_count, target.name
        );
    }
    /// The working copy owns its path even when another program deletes the file.
    /// Do the ownership check before creating anything at a Save As target.
    fn save_tab_to(&mut self, i: usize, p: &Path) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.iter().enumerate().any(|(n, other)| {
            n != i
                && other
                    .path
                    .as_ref()
                    .is_some_and(|candidate| resource_id::same_or_ambiguous_path(candidate, p))
        }) {
            self.status = "Save refused: that path belongs to another open editor.".into();
            return;
        }
        let selected = match self.multi_root.workspace_for_path(p) {
            Ok(ws) => ws,
            Err(e) => {
                self.status = format!("Save refused: {e}");
                return;
            }
        };
        if let Some(ws) = selected
            .as_ref()
            .or(self.root.as_ref())
            .filter(|ws| p.starts_with(ws.root()))
        {
            if let Err(e) = self.verify_resource_root(ws) {
                self.status = format!("Save refused: {e}");
                return;
            }
        }
        if let Some(groups) = &self.groups {
            if let Err(e) = groups.can_rebind(&self.tabs, self.tabs[i].id, p, None) {
                self.status = format!("Save refused: {e}");
                return;
            }
        }
        let id = self.tabs[i].id;
        let destination = selected.or_else(|| self.root.clone());
        let result = self.save_tab_with_preferences(i, p, destination.as_deref())
            .and_then(|_| {
                if let Some(groups) = &mut self.groups {
                    groups
                        .rebind_after_save(&self.tabs, id)
                        .map_err(std::io::Error::other)?;
                }
                Ok(())
            });
        let tab = &self.tabs[i];
        self.watched_dirty = true;
        self.status = result
            .map(|_| format!("Saved {}", tab.name()))
            .unwrap_or_else(|e| format!("Save: {e}"));
    }
    fn refresh(&mut self) {
        self.prefs.invalidate();
        if self.multi_root.is_active() {
            self.multi_root.refresh();
            return;
        }
        self.reset_tree(true);
    }
    /// One activation path clears deferred cursor effects on view change so
    /// a jump for file A cannot select bytes in file B. The document,
    /// per-copy history and native widget scroll state remain intact.
    fn focus_copy(&mut self, index: usize) {
        if let Err(e) = self.focus_copy_checked(index) {
            self.status = e.to_string();
        }
    }
    fn focus_copy_checked(&mut self, index: usize) -> std::io::Result<()> {
        if index >= self.tabs.len() {
            return Err(std::io::Error::other(
                "The selected editor is no longer open.",
            ));
        }
        self.extensions.hide_editor();
        if self.groups.is_some() {
            return self.activate_copy_in_group(index);
        }
        if self.current != Some(index) {
            self.clear_view_effects();
        }
        self.current = Some(index);
        self.focus_editor = true;
        Ok(())
    }
    fn copy_at(
        &self,
        path: Option<&Path>,
        identity: Option<(u64, u64)>,
    ) -> std::io::Result<Option<usize>> {
        let mut found = None;
        for (i, t) in self.tabs.iter().enumerate() {
            if path.is_some_and(|p| t.path.as_deref() == Some(p))
                || identity.is_some_and(|id| t.file_identity == Some(id))
            {
                if found.is_some() {
                    return Err(std::io::Error::other("Path and file identity refer to different open editors; neither copy was replaced."));
                }
                found = Some(i);
            }
        }
        Ok(found)
    }
    /// Called from all three open routes: File/Open, grouped Explorer, New.
    /// A lazily staged Tab is consumed only for a new resource; the saved
    /// snapshot, unsaved edits and undo state of an existing copy win.
    fn open_copy(
        &mut self,
        path: Option<&Path>,
        identity: Option<(u64, u64)>,
        stage: impl FnOnce(u64) -> std::io::Result<Tab>,
    ) -> std::io::Result<bool> {
        if let Some(index) = self.copy_at(path, identity)? {
            self.focus_copy_checked(index)?;
            self.prefs.close_settings();
            self.language.close_tools();
            self.key_sheet = false;
            self.scm.close_editor();
            return Ok(false);
        }
        let next = self
            .seq
            .checked_add(1)
            .ok_or_else(|| std::io::Error::other("Editor identifier limit reached"))?;
        let tab = stage(self.seq)?;
        if tab.path.as_deref() != path || (identity.is_some() && tab.file_identity != identity) {
            return Err(std::io::Error::other(
                "Open result no longer matches the requested resource.",
            ));
        }
        if let Some(index) = self.copy_at(tab.path.as_deref(), tab.file_identity)? {
            self.focus_copy_checked(index)?;
            self.prefs.close_settings();
            self.language.close_tools();
            self.key_sheet = false;
            self.scm.close_editor();
            return Ok(false);
        }
        if let Some(store) = self.groups.as_mut() {
            let group = store.active_group();
            store
                .add_copy(&mut self.tabs, group, tab, Default::default())
                .map_err(|e| std::io::Error::other(e.error))?;
            self.sync_group_focus()?;
        } else {
            self.tabs.push(tab);
            self.focus_copy(self.tabs.len() - 1);
        }
        self.seq = next;
        self.line = 1;
        self.col = 1;
        self.select = Some((0, 0));
        self.watched_dirty = true;
        self.prefs.close_settings();
        self.language.close_tools();
        self.key_sheet = false;
        self.scm.close_editor();
        Ok(true)
    }
    fn open(&mut self, p: PathBuf) {
        self.watched_dirty = true;
        let authorized = match self.multi_root.workspace_for_path(&p) {
            Ok(root) => root,
            Err(e) => {
                self.status = format!("Open refused: {e}");
                return;
            }
        };
        let scoped = authorized.as_ref().or(self.root.as_ref()).and_then(|ws| {
            p.strip_prefix(ws.root())
                .ok()
                .map(|rel| (ws.clone(), rel.to_owned()))
        });
        let p = if scoped.is_some() {
            p
        } else {
            p.canonicalize().unwrap_or(p)
        };
        let open = if let Some((ws, rel)) = scoped {
            // When the path already identifies an open copy, do not read a
            // replacement file over dirty text. Otherwise probe inode first
            // so a hardlink alias never allocates a duplicate text buffer.
            if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref() == Some(&p)) {
                self.focus_copy(i);
                return;
            }
            if let Err(e) = self.verify_resource_root(&ws) {
                self.status = format!("Open refused: {e}");
                return;
            }
            ws.file_stamp(&rel).and_then(|stamp| {
                self.open_copy(Some(&p), Some(stamp.file_identity()), |id| {
                    let opened = ws.read_document_matching(&rel, &stamp)?;
                    tree_loader::verify_held_root(&ws).map_err(std::io::Error::other)?;
                    Tab::from_stamped(id, p.clone(), opened)
                })
            })
        } else {
            self.open_copy(Some(&p), None, |id| Tab::open(id, p.clone()))
        };
        match open {
            Ok(true) => self.status = "File opened".into(),
            Ok(false) => {}
            Err(e) => self.status = format!("Open: {e}"),
        }
    }
    fn request_close_tab(&mut self, i: usize) {
        if self.groups.is_some() {
            match self.group_view_for_copy(i) {
                Ok(view) => self.request_group_view_close(view),
                Err(err) => self.status = err.to_string(),
            }
            return;
        }
        let Some(tab) = self.tabs.get(i) else { return };
        if let Some(version) = DirtyVersion::capture(tab) {
            self.pending = Some(DiscardIntent::Tab(version))
        } else {
            self.close(i)
        }
    }
    fn dirty_versions(&self) -> Vec<DirtyVersion> {
        let mut versions: Vec<_> = self.tabs.iter().filter_map(DirtyVersion::capture).collect();
        versions.sort_unstable();
        versions
    }
    /// True requests OS window close; a closed tab never closes the app.
    fn confirm_discard(&mut self, intent: DiscardIntent) -> bool {
        match intent {
            DiscardIntent::Tab(version) => {
                if let Some(i) = self
                    .tabs
                    .iter()
                    .position(|t| DirtyVersion::capture(t) == Some(version))
                {
                    self.close(i);
                    return false;
                }
            }
            DiscardIntent::GroupView((closing_group, token)) => {
                let Some(store) = &mut self.groups else {
                    self.status = "The editor group changed; nothing was discarded.".into();
                    return false;
                };
                match store.confirm_close(&mut self.tabs, token, true) {
                    Ok(receipt) => self.finish_group_close(receipt, closing_group),
                    Err(err) => self.status = err.to_string(),
                }
                return false;
            }
            DiscardIntent::Window(expected) => {
                if self.dirty_versions() == expected {
                    self.allow_exit = true;
                    return true;
                }
            }
        }
        self.status = "Unsaved content changed since confirmation. Nothing was discarded.".into();
        false
    }
    fn clear_view_effects(&mut self) {
        self.language.cancel_view_query();
        self.small_ime.cancel();
        self.select = None;
        self.gutter_drag = None;
        self.snippets.close();
        self.snippets.cancel_session();
        self.find.close();
        self.outline.clear();
    }
    /// Called only on last release or actual document-instance replacement,
    /// never just because another tab gained focus.
    fn retire_document(&mut self, i: usize) {
        let tab = &self.tabs[i];
        self.big_syntax.forget(tab.id);
        self.textmate.forget(tab.id);
        self.multi.forget(tab.id);
        self.edits.forget(tab.id);
        for (edits, multi) in self.parked_drivers.values_mut() {
            edits.forget(tab.id);
            multi.forget(tab.id);
        }
        if let Some(path) = tab.path.as_deref() {
            self.language.editor_closed(path);
        }
        if self.ime_view_owner == Some(group_input::VirtualImeOwner::Legacy(tab.id))
            || matches!((self.ime_view_owner, self.groups.as_ref()),
                (Some(group_input::VirtualImeOwner::Group(view)),Some(store))
                    if store.handle(&self.tabs,view).is_ok_and(|h| h.document_id==tab.id))
        {
            self.ime_view_owner = Some(group_input::VirtualImeOwner::Fenced);
        }
        if self.current == Some(i) {
            self.clear_view_effects();
        }
    }
    fn close(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let active = self.current;
        self.retire_document(i);
        self.tabs.remove(i);
        self.watched_dirty = true;
        self.current = match active {
            None => None,
            Some(_) if self.tabs.is_empty() => None,
            Some(old) if old > i => Some(old - 1),
            Some(old) => Some(old.min(self.tabs.len() - 1)),
        };
        if active == Some(i) {
            self.focus_editor = self.current.is_some();
            self.line = 1;
            self.col = 1;
        }
    }
    fn act(&mut self, a: Action) {
        if self.scm.modal_open() {
            if a == Action::Close { self.scm.dismiss_modal(); }
            return;
        }
        if (self.scm.editor_open() || self.extensions.editor_visible() || self.language.tools_open()) && !self.prefs.settings_open() && !self.key_sheet
            && !matches!(a, Action::Close | Action::Open | Action::Folder | Action::OpenWorkspace
                | Action::New | Action::QuickOpen | Action::Commands | Action::Search | Action::ReplaceInFiles | Action::Explore
                | Action::Refresh | Action::Extensions | Action::SourceControl | Action::DebugAdapter | Action::Terminal
                | Action::SplitTerminal | Action::SelectAllTerminal | Action::Tasks | Action::RerunTask | Action::Problems | Action::LanguageServices | Action::Settings
                | Action::ShowKeys | Action::Theme | Action::Side | Action::Panel | Action::Zen | Action::NavigateBack | Action::NavigateForward | Action::ToggleSecondary | Action::ChatOpen | Action::CustomizeLayout | Action::PanelTop | Action::PanelBottom | Action::PanelLeft | Action::PanelRight | Action::MaximizePanel | Action::AlignPanelLeft | Action::AlignPanelRight | Action::AlignPanelCenter | Action::AlignPanelJustify | Action::ToggleTerminal)
        {
            self.status = "Diff editor is read-only. Open the source file to edit it.".into();
            return;
        }
        let active_selection = self.active_input_selection(&self.ui_ctx, false);
        let next = self.mru.values().copied().max().unwrap_or(0) + 1;
        self.mru.insert(a.id(), next);
        if !matches!(
            a,
            Action::SelectNext
                | Action::ExpandLine
                | Action::DeleteLines
                | Action::ReverseLines
                | Action::RemoveDuplicateLines
                | Action::JoinLines
                | Action::TrimTrailingWhitespace
                | Action::MoveLineUp
                | Action::MoveLineDown
                | Action::CopyLineUp
                | Action::CopyLineDown
                | Action::SelectPrevious
                | Action::SelectAllOccurrences
                | Action::Undo
                | Action::Redo
                | Action::Save
        ) {
            if let Some(t) = self.current.and_then(|i| self.tabs.get(i)) {
                self.multi.cancel(t.id);
            }
        }
        match a {
            Action::ToggleWrap => {
                if self
                    .current
                    .is_some_and(|i| self.tabs[i].viewport.is_none())
                {
                    self.wrap_override = Some(
                        !self
                            .wrap_override
                            .unwrap_or(self.prefs.values.word_wrap != fe_settings::WordWrap::Off),
                    );
                    self.status = if self.wrap_override == Some(true) {
                        "Word wrap: on"
                    } else {
                        "Word wrap: off"
                    }
                    .into();
                } else {
                    self.status="Word wrap is available in the small-file editor; the large-file viewport uses fixed rows.".into();
                }
            }
            Action::FocusOutline => {
                self.side = true;
                self.zen = false;
                self.mode = Mode::Explorer;
                self.outline_open = true;
            }
            Action::InsertSnippet => {
                self.open_active_snippet(self.select.unwrap_or(active_selection));
            }
            Action::SelectNext | Action::SelectPrevious | Action::SelectAllOccurrences => {
                self.snippets.cancel_session();
                if let Some(t) = self.current.and_then(|i| self.tabs.get(i)) {
                    let sel = self.select.unwrap_or(active_selection);
                    let cmd = match a {
                        Action::SelectNext => multicursor::MultiCommand::Next,
                        Action::SelectPrevious => multicursor::MultiCommand::Previous,
                        _ => multicursor::MultiCommand::All,
                    };
                    match self.multi.dispatch(t, sel, cmd, Default::default()) {
                        Ok(primary) => {
                            self.select = Some(primary);
                            self.focus_editor = true;
                        }
                        Err(e) => self.status = e,
                    }
                }
            }
            Action::ToggleTerminal => {
                if self.panel && self.panel_mode==PanelMode::Terminal && !self.zen {
                    self.panel=false; self.terminal.blur(&self.ui_ctx); self.focus_editor=self.current.is_some();
                } else {
                    self.panel=true; self.zen=false; self.panel_mode=PanelMode::Terminal; self.focus_editor=false;
                    self.terminal.sync_task_scope(self.root.as_ref().filter(|_|!self.multi_root.is_active()));
                    if !self.multi_root.is_active(){self.terminal.ensure_default_started(self.root.as_ref().map(|w|w.root()));}
                }
            }
            Action::Terminal => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Terminal;
                self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
                if self.multi_root.is_active() {
                    self.status="New terminals are currently available in a single opened workspace folder only.".into();
                } else {
                    self.terminal
                        .request_start(self.root.as_ref().map(|w| w.root()));
                }
            }
            Action::SplitTerminal => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Terminal;
                self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
                if self.multi_root.is_active() {
                    self.status = "Open a single approved workspace folder before splitting a terminal.".into();
                } else {
                    self.terminal.request_split(self.root.as_ref().map(|w| w.root()));
                }
            }
            Action::SelectAllTerminal => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Terminal;
                self.terminal.request_select_all();
            }
            Action::Tasks => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Terminal;
                self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
                self.terminal.request_tasks();
            }
            Action::RerunTask => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Terminal;
                self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
                self.terminal.request_rerun_task();
            }
            Action::GoToDefinition => self.language_navigation(fe_lsp::QueryKind::Definition),
            Action::PeekDefinition => self.begin_editor_peek_definition(),
            Action::PeekReferences => self.begin_editor_references(true),
            Action::GoToReferences => self.language_navigation(fe_lsp::QueryKind::References),
            Action::GoToImplementation => self.language_navigation(fe_lsp::QueryKind::Navigation(fe_lsp::NavigationProvider::Implementation)),
            Action::GoToTypeDefinition => self.language_navigation(fe_lsp::QueryKind::Navigation(fe_lsp::NavigationProvider::TypeDefinition)),
            Action::GoToDeclaration => self.language_navigation(fe_lsp::QueryKind::Navigation(fe_lsp::NavigationProvider::Declaration)),
            Action::TriggerSuggest => self.language_navigation(fe_lsp::QueryKind::Completion),
            Action::ShowHover => self.show_or_focus_language_hover(),
            Action::TriggerParameterHints => self.trigger_signature_help(),
            Action::NextMarker => self.navigate_current_marker(true),
            Action::PrevMarker => self.navigate_current_marker(false),
            Action::RenameSymbol => self.begin_editor_rename(),
            Action::QuickFix => self.begin_editor_quick_fix(),
            Action::FormatDocument => self.begin_editor_format(),
            Action::Settings => {
                self.language.close_tools();
                self.key_sheet = false;
                self.palette = None;
                self.snippets.close();
                self.theme.close();
                self.prefs.open_settings();
                self.focus_editor = false;
            }
            Action::ToggleBreakpoint => {
                let selection=self.active_input_selection(&self.ui_ctx,false);
                let tab=self.current.and_then(|i|self.tabs.get(i));
                let line=tab.and_then(|t|t.model.doc.line_of_char(selection.1)).map(|n|n+1);
                if let Some(line)=line {
                    match self.debug.toggle_local_breakpoint(tab,self.root.as_ref().filter(|_|!self.multi_root.is_active()),line){
                        Ok(true)=>self.status=format!("Local breakpoint at line {line}"), Ok(false)=>self.status=format!("Removed local breakpoint at line {line}"), Err(e)=>self.status=e,
                    }
                }else{self.status="Open an approved saved source file first.".into();}
            },
            Action::DebugAdapter => {
                self.side = true;
                self.zen = false;
                self.mode = Mode::Debug;
            }
            Action::SaveSession => self.pending_session = Some(false),
            Action::RestoreSession => self.pending_session = Some(true),
            Action::Problems => {
                self.panel = true;
                self.zen = false;
                self.panel_mode = PanelMode::Problems;
            }
            Action::LanguageServices => {
                self.prefs.close_settings();
                self.key_sheet = false;
                self.scm.close_editor();
                self.extensions.close_editor();
                self.palette = None;
                self.snippets.close();
                self.theme.close();
                self.language.open_tools();
                self.focus_editor = false;
            }
            Action::New => {
                if let Err(e) = self.open_copy(None, None, |id| Ok(Tab::new(id))) {
                    self.status = e.to_string();
                }
            }
            Action::Open => {
                if let Some(p) = rfd::FileDialog::new().pick_file() {
                    self.open(p)
                }
            }
            Action::OpenWorkspace => self.multi_root.pick_workspace(),
            Action::Folder => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.folder(p)
                }
            }
            Action::Save | Action::SaveAs => {
                if let Some(i) = self.current {
                    let tab = &self.tabs[i];
                    let p = if matches!(a, Action::Save) {
                        tab.path.clone()
                    } else {
                        None
                    }
                    .or_else(|| rfd::FileDialog::new().set_file_name(tab.name()).save_file());
                    if let Some(p) = p {
                        self.save_tab_to(i, &p);
                    }
                }
            }
            Action::Close => {
                if self.prefs.settings_open() {
                    self.prefs.close_settings();
                } else if self.key_sheet {
                    self.key_sheet = false;
                } else if self.language.tools_open() {
                    self.language.close_tools();
                    self.focus_editor = self.current.is_some();
                } else if self.extensions.editor_visible() {
                    self.extensions.close_editor();self.focus_editor=self.current.is_some();
                } else if self.scm.editor_open() {
                    self.scm.close_editor();
                    self.focus_editor = true;
                } else if let Some(i) = self.current {
                    self.request_close_tab(i);
                }
            }
            Action::ExpandLine
            | Action::DeleteLines
            | Action::ReverseLines
            | Action::RemoveDuplicateLines
            | Action::JoinLines
            | Action::TrimTrailingWhitespace
            | Action::MoveLineUp
            | Action::MoveLineDown
            | Action::CopyLineUp
            | Action::CopyLineDown => {
                let read_only = self.edit_options().read_only;
                if !matches!(a, Action::ExpandLine) && read_only {
                    self.status = "Editor is read-only.".into();
                    return;
                }
                if let Some(t) = self.current.and_then(|i| self.tabs.get_mut(i)) {
                    let selected = self.select.unwrap_or(active_selection);
                    let rev = t.model.doc.revision();
                    use fe_editing::LineDirection::{Down, Up};
                    use multicursor::LineOperation::{Copy, Delete, Move};
                    let result = match a {
                        Action::DeleteLines => self.multi.line_edit(t, selected, Delete),
                        Action::ReverseLines => self.multi.line_edit(t, selected, multicursor::LineOperation::Reverse),
                        Action::RemoveDuplicateLines => self.multi.line_edit(t, selected, multicursor::LineOperation::RemoveDuplicates),
                        Action::JoinLines => self.multi.line_edit(t, selected, multicursor::LineOperation::Join),
                        Action::TrimTrailingWhitespace => self.multi.line_edit(
                            t,
                            selected,
                            multicursor::LineOperation::TrimTrailingWhitespace,
                        ),
                        Action::MoveLineUp => self.multi.line_edit(t, selected, Move(Up)),
                        Action::MoveLineDown => self.multi.line_edit(t, selected, Move(Down)),
                        Action::CopyLineUp => self.multi.line_edit(t, selected, Copy(Up)),
                        Action::CopyLineDown => self.multi.line_edit(t, selected, Copy(Down)),
                        _ => self.multi.expand_lines(t, selected),
                    };
                    match result {
                        Ok(next) => {
                            self.edits.note_external(
                                t.id,
                                rev,
                                t.model.doc.revision(),
                                selected,
                                next,
                            );
                            self.select = Some(next);
                            self.focus_editor = true;
                        }
                        Err(e) => {
                            self.status = e;
                        }
                    }
                }
            }
            Action::GoTo => self.palette(Overlay::GoTo),
            Action::GoToSymbol => self.palette(Overlay::Symbols),
            Action::QuickOpen => self.palette(Overlay::Files),
            Action::Commands => self.palette(Overlay::Commands),
            Action::FontZoomIn => {virtual_editor::font_zoom::step(&self.ui_ctx,1);},
            Action::FontZoomOut => {virtual_editor::font_zoom::step(&self.ui_ctx,-1);},
            Action::FontZoomReset => {virtual_editor::font_zoom::step(&self.ui_ctx,0);},
            Action::NavigateBack => self.navigate_title(-1),
            Action::NavigateForward => self.navigate_title(1),
            Action::ToggleSecondary => { self.title_state.secondary = !self.title_state.secondary; self.zen = false; },
            Action::ChatOpen => {self.agent.focus();self.title_state.secondary=true;self.zen=false;self.focus_editor=false;},
            Action::CustomizeLayout => { self.title_state.customize = !self.title_state.customize; self.zen = false; },
            Action::PanelTop | Action::PanelBottom | Action::PanelLeft | Action::PanelRight => {
                use panel_dock::PanelPosition::*;
                self.panel_dock.set_position(match a { Action::PanelTop=>Top, Action::PanelBottom=>Bottom, Action::PanelLeft=>Left, _=>Right });
                self.panel = true; self.zen = false;
            }
            Action::MaximizePanel => {
                if !self.panel_dock.can_maximize(){self.status="Center-align a horizontal Panel to maximize it.".into();}
                else {if self.panel { self.panel_dock.toggle_maximized(); } else { self.panel_dock.set_maximized(true); } self.panel = true; self.zen = false;}
            },
            Action::AlignPanelLeft | Action::AlignPanelRight | Action::AlignPanelCenter | Action::AlignPanelJustify => {
                use panel_dock::PanelAlignment::*;
                self.panel_dock.set_alignment(match a{Action::AlignPanelLeft=>Left,Action::AlignPanelRight=>Right,Action::AlignPanelJustify=>Justify,_=>Center});
                self.panel=true; self.zen=false;
            },
            Action::Side => self.side = !self.side,
            Action::Panel => self.panel = !self.panel,
            Action::Zen => self.zen = !self.zen,
            Action::Theme => {
                self.status = format!("Color theme: {}", self.theme.effective_label());
                self.theme.open();
            }
            Action::ShowKeys => {
                self.palette = None;
                self.snippets.close();
                self.theme.close();
                self.prefs.close_settings();
                self.key_sheet = true;
                self.keys.focus_keyboard_editor(&self.ui_ctx);
                self.focus_editor = false;
            }
            Action::CloseGroup => self.collapse_focused_group(),
            Action::MoveToNextGroup | Action::MoveToPreviousGroup => {
                if let Err(error) = self.move_focused_view(a == Action::MoveToNextGroup) {
                    self.status = format!("Move editor: {error}");
                }
            }
            Action::SplitEditor | Action::SplitBelow => {
                let direction = if a == Action::SplitBelow {
                    fe_editor_groups::Direction::Down
                } else {
                    self.preferred_group_direction()
                };
                if let Err(e) = self.split_working_view(direction) {
                    self.status = format!("Split editor: {e}");
                }
            }
            Action::FocusFirst => self.focus_group_at(0),
            Action::FocusSecond => self.focus_group_at(1),
            Action::NextTab | Action::PrevTab => {
                if let Some(index) =
                    self.neighbor_copy(if a == Action::NextTab { 1 } else { -1 }, true)
                {
                    self.focus_copy(index);
                }
            }
            Action::Refresh => self.refresh(),
            Action::Explore => {
                self.mode = Mode::Explorer;
                self.side = true;
                self.tree_open = true;
                self.zen = false;
                self.focus_editor = false;
                self.focus_explorer = true;
            }
            Action::SourceControl => {self.mode=Mode::Scm;self.side=true;self.zen=false;self.focus_editor=false;},
            Action::Extensions => {
                self.mode = Mode::Extensions;
                self.side = true;
                self.zen = false;
            }
            Action::ReplaceInFiles => self.open_replace_in_files(),
            Action::Search => {
                if self.palette.take().is_some() { self.stop_job(); }
                self.mode = Mode::Search;
                self.side = true;
                self.focus = true
            }
            Action::Find | Action::Replace => {
                if self.current.is_some() {
                    self.find.open(matches!(a, Action::Replace));
                    self.focus_editor = false;
                } else {
                    self.status = "Open a text editor first.".into();
                }
            }
            Action::Undo
            | Action::Redo
            | Action::ToggleComment
            | Action::MatchBracket
            | Action::Indent
            | Action::Outdent => {
                let cmd = match a {
                    Action::Undo => edit_commands::EditCommand::Undo,
                    Action::Redo => edit_commands::EditCommand::Redo,
                    Action::ToggleComment => edit_commands::EditCommand::ToggleComment,
                    Action::MatchBracket => edit_commands::EditCommand::MatchBracket,
                    Action::Indent => edit_commands::EditCommand::Indent,
                    _ => edit_commands::EditCommand::Outdent,
                };
                let options = self.edit_options();
                if let Some(t) = self.current.and_then(|i| self.tabs.get_mut(i)) {
                    let range = self.select.unwrap_or(active_selection);
                    let before = t.model.doc.revision();
                    match self.edits.dispatch(t, range, cmd, options) {
                        Ok(range) => {
                            let restored = if matches!(a, Action::Undo | Action::Redo) {
                                self.multi.restore_after_history(
                                    t,
                                    before,
                                    matches!(a, Action::Redo),
                                )
                            } else {
                                None
                            };
                            self.select = Some(restored.unwrap_or(range));
                            self.focus_editor = true;
                        }
                        Err(reason) => self.status = reason,
                    }
                }
            }
        }
    }
    fn edit_options(&self) -> edit_commands::EditOptions {
        let n = self.prefs.values.tab_size.clamp(1, 32) as usize;
        edit_commands::EditOptions {
            indent: fe_editing::IndentOptions {
                tab_size: n,
                indent_size: n,
                insert_spaces: self.prefs.values.insert_spaces,
                use_tab_stops: true,
            },
            comment: fe_editing::CommentOptions {
                indent_size: n,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    fn palette(&mut self, p: Overlay) {
        self.stop_job();
        self.query.clear();
        self.hits.clear();
        match p {
            Overlay::GoTo => self.query.push(':'),
            Overlay::Symbols => self.query.push('@'),
            Overlay::Commands => self.query.push('>'),
            Overlay::Files => {}
        }
        // Code-OSS quick access switches providers inside one focused input.
        // Reset the widget cursor and undo state only on a newly opened picker.
        let mut state = egui::text_edit::TextEditState::default();
        let end = egui::text::CCursor::new(self.query.chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(end)));
        egui::TextEdit::store_state(&self.ui_ctx, egui::Id::new("quick-input-field"), state);
        self.palette = Some(p);
        self.runtime_palette_rows = if p == Overlay::Commands {
            self.extensions.runtime_command_rows()
        } else { Vec::new() };
        self.selection_row = 0;
        self.focus = true;
        if p == Overlay::Files {
            self.run_search(true)
        }
    }
    fn run_search(&mut self, files: bool) {
        if !files {
            self.search_view.clear_results();
            if self.palette.is_some() {
                self.search_view.resume = !self.search_view.query.is_empty();
                return;
            }
        } else {
            self.hits.clear();
        }
        self.stop_job();
        if !files {
            self.search_view.resume = false;
            if self.search_view.query.is_empty() { return; }
        }
        let text_roots = if files { None } else { self.multi_root.search_roots().cloned() };
        if text_roots.is_none() {
            if let Some(w) = &self.root {
                if let Err(err) = self.verify_resource_root(w) {
                    self.status = err;
                    if !files { self.search_view.message.clone_from(&self.status); }
                    return;
                }
            }
        }
        let (paths,folder)=if files {(Default::default(),None)}else{
            match self.search_input_scope(){Ok(scope)=>scope,Err(e)=>{self.status=e;self.search_view.message.clone_from(&self.status);return;}}
        };
        let Some(worker) = &self.worker else {
            self.status = "Open a folder before searching".into();
            if !files { self.search_view.message.clone_from(&self.status); }
            return;
        };
        let id = if files {
            worker.submit(SearchKind::Files, file_location::split(&self.query).0.to_owned(), 100)
        } else {
            let open=match self.search_open_inputs(text_roots.as_deref(),folder.as_ref()) {
                Ok(open)=>open,
                Err(err)=>{self.status=err.to_string();self.search_view.message.clone_from(&self.status);return;}
            };
            if let Some(folder)=folder {
                worker.submit_folder_text(text_roots,self.search_view.query.clone(),self.search_options,paths,open,100,folder)
            }else{
                worker.submit_open_text(text_roots,self.search_view.query.clone(),self.search_options,paths,open,100)
            }
        };
        let Some(scope) = self.root.clone() else { return; };
        self.requested = Some((id, scope));
        self.status = "Searching…".into();
        if !files {
            self.search_view.started(id);
            self.search_view.message.clone_from(&self.status);
        }
    }
    fn poll(&mut self, c: &egui::Context) {
        self.poll_replace_review(c);
        self.poll_typed_search(c,std::time::Instant::now());
        if self.palette.is_none() && self.mode == Mode::Search && self.side && self.search_view.resume {
            self.run_search(false);
        }
        let Some((id, scope)) = self.requested.as_ref() else {
            return;
        };
        let Some(completion) = self.worker.as_ref().and_then(|w| w.take_completion()) else {
            c.request_repaint_after(std::time::Duration::from_millis(40));
            return;
        };
        if *id != completion.id() {
            return;
        }
        let text = self.search_view.pending == Some(*id);
        if text { self.search_view.pending = None; }
        let scope = scope.clone();
        self.requested = None;
        let reply = match completion {
            fe_workspace::SearchCompletion::Local(reply) => reply,
            fe_workspace::SearchCompletion::Scoped { roots, result, .. } => {
                if self.multi_root.search_roots().is_none_or(|current| !Arc::ptr_eq(current, &roots)) {
                    self.search_view.clear_results();
                    return;
                }
                match result {
                    Ok(batch) => {
                        let skipped = batch.hits.skipped;
                        let limited = batch.hits.truncated;
                        let folder=self.published_search_folder();
                        let stale=self.publish_search_hits(batch.hits.items.into_iter().filter_map(|item| {
                            let owner = roots.roots().get(item.root)?.clone();
                            let h = item.hit;
                            Some(Hit {
                                scope: owner,
                                origin: Some((roots.clone(), item.root)),
                                folder: folder.clone(),
                                open: h.open,
                                source_line: Some(h.source_line),
                                highlight: h.preview_match,
                                file_ranges: Default::default(),
                                path: h.path,
                                position: Some((h.line, h.column, h.width)),
                                preview: h.preview,
                            })
                        }).collect());
                        self.status = format!(
                            "{} results · {} approved folders{}",
                            self.search_view.hits.len(), roots.roots().len(),
                            if limited { " (limited)" } else { "" }
                        );
                        if let Some(label)=self.selected_search_folder_label(){
                            self.status=format!("{} results in {label}{}",self.search_view.hits.len(),if limited{" (limited)"}else{""});
                        }
                        if skipped != 0 {
                            self.status.push_str(&format!(" · {skipped} skipped"));
                        }
                        if stale!=0 {self.status.push_str(&format!(" · {stale} changed; refresh Search"));}
                        if !batch.unavailable_roots.is_empty() {
                            let labels = batch.unavailable_roots.iter().filter_map(|&idx| {
                                self.multi_root.search_root_label(idx).map(|name| format!("{}: {}", idx + 1, name))
                            }).collect::<Vec<_>>();
                            self.status.push_str(&format!(" · unavailable folders: {}", labels.join(", ")));
                        }
                    }
                    Err(err) => {
                        self.search_view.clear_results();
                        self.status = err.to_string();
                    }
                }
                self.search_view.message.clone_from(&self.status);
                return;
            }
        };
        if self.root.as_ref().is_none_or(|w| !Arc::ptr_eq(w, &scope)) {
            if text { self.search_view.clear_results(); } else { self.hits.clear(); }
            return;
        }
        if let Some(ws) = &self.root {
            if let Err(e) = self.verify_resource_root(ws) {
                if text { self.search_view.clear_results(); } else { self.hits.clear(); }
                self.status = e;
                if text { self.search_view.message.clone_from(&self.status); }
                return;
            }
        }
        let folder=if text{self.published_search_folder()}else{None};
        let mut file_ranges=reply.file_ranges.into_iter();
        let result = reply.result.map(|r| match r {
            SearchOutput::Files(r) => (
                r.items
                    .into_iter()
                    .map(|path| Hit {
                        scope: scope.clone(),
                        origin: None,
                        folder: None,
                        open: None,
                        source_line: None,
                        highlight: 0..0,
                        file_ranges: file_ranges.next().unwrap_or_default(),
                        path,
                        preview: String::new(),
                        position: None,
                    })
                    .collect(),
                r.truncated,
                r.skipped,
            ),
            SearchOutput::Text(r) => (
                r.items
                    .into_iter()
                    .map(|h| Hit {
                        scope: scope.clone(),
                        origin: None,
                        folder: folder.clone(),
                        open: h.open,
                        source_line: Some(h.source_line),
                        highlight: h.preview_match,
                        file_ranges: Default::default(),
                        path: h.path,
                        position: Some((h.line, h.column, h.width)),
                        preview: h.preview,
                    })
                    .collect(),
                r.truncated,
                r.skipped,
            ),
        });
        match result {
            Ok((hits, tr, skipped)) => {
                let hits: Hits = hits;
                let total = hits.len();
                let stale = if text {self.publish_search_hits(hits)} else {self.hits=hits;0};
                let count=total-stale;
                self.status = format!(
                    "{} results{}{}",
                    count,
                    if tr { " (limited)" } else { "" },
                    if skipped != 0 {
                        format!(" · {skipped} skipped")
                    } else {
                        String::new()
                    }
                );
                if stale!=0 {self.status.push_str(&format!(" · {stale} changed; refresh Search"));}
            }
            Err(e) => self.status = e.to_string(),
        }
        if text { self.search_view.message.clone_from(&self.status); }
    }
    fn draw_tree(&mut self, ui: &mut egui::Ui) {
        use explorer_keys::ExplorerAction;
        let c = ui.ctx().clone();
        self.explorer_keys.bind_root(&c, self.root.as_ref());
        self.explorer_keys.register(ui);
        self.apply_tree_sort();
        if self.tree_rows.is_empty()
            && self.tree.is_empty()
            && self.tree_loader.is_pending(Path::new(""))
        {
            ui.weak("Loading folder…");
            return;
        }
        if self.tree_changed {
            self.tree_rows.clear();
            fn flatten(
                tree: &BTreeMap<PathBuf, Vec<Entry>>,
                path: &Path,
                depth: usize,
                rows: &mut Vec<(PathBuf, bool, usize)>,
            ) {
                if depth > 32 {
                    return;
                }
                if let Some(entries) = tree.get(path) {
                    for e in entries {
                        rows.push((e.path.clone(), e.is_dir, depth));
                        if e.is_dir {
                            flatten(tree, &e.path, depth + 1, rows)
                        }
                    }
                }
            }
            flatten(&self.tree, Path::new(""), 0, &mut self.tree_rows);
            self.explorer_keys.reconcile(&self.tree_rows);
            self.tree_changed = false;
        }
        let num = self.tree_rows.len();
        let active = self
            .current
            .and_then(|i| self.tabs[i].path.as_ref())
            .and_then(|p| {
                self.root
                    .as_ref()
                    .and_then(|w| p.strip_prefix(w.root()).ok())
            })
            .map(Path::to_owned);
        let can_navigate = self.palette.is_none()
            && self.pending.is_none()
            && self.fs_prompt.is_none()
            && !self.multi_root.preview_visible()
            && !self.snippets.is_open()
            && !self.prefs.settings_open()
            && !self.language.tools_open()
            && !self.theme.is_open()
            && !self.key_sheet
            && !self.small_ime.active()
            && !self.active_virtual_composing()
            && !c.memory(|m| m.any_popup_open());
        if std::mem::take(&mut self.focus_explorer) && can_navigate {
            self.explorer_keys
                .request_focus(&c, &self.tree_rows, active.as_deref());
        }
        if !can_navigate {
            self.explorer_keys.blur(&c);
        } else if let Some(action) = self
            .explorer_keys
            .route(&c, &self.tree_rows, |p| self.tree_loader.is_expanded(p))
        {
            self.explorer_action(&c, action);
        }
        let focused = can_navigate && self.explorer_keys.focused(&c);
        let selection = self.explorer_keys.selected_index(&self.tree_rows);
        let mut area = egui::ScrollArea::vertical()
            .id_salt("tree")
            .max_height(ui.available_height().max(1.));
        if let Some(y) = self.explorer_keys.take_reveal_offset(ui, &self.tree_rows) {
            area = area.vertical_scroll_offset(y);
        }
        area.show_rows(ui, explorer_keys::ROW_HEIGHT, num, |ui, range| {
            #[cfg(test)]
            {
                self.painted_rows = range.len();
            }
            for n in range {
                let (path, dir, depth) = self.tree_rows[n].clone();
                let visible = self.tree_loader.is_expanded(&path);
                let decoration = if focused && selection == Some(n) {
                    chrome::TreeSelection::Focused
                } else if !focused
                    && (active.as_deref() == Some(path.as_path())
                        || (active.is_none()
                            && self.explorer_keys.selected_path(&self.tree_rows)
                                == Some(path.as_path())))
                {
                    chrome::TreeSelection::Active
                } else {
                    chrome::TreeSelection::None
                };
                if self.tree_row(ui, &path, depth, dir, visible, decoration)
                    && can_navigate
                    && self.explorer_keys.pointer_select(&c, &self.tree_rows, n)
                {
                    let action = if !dir {
                        ExplorerAction::Open(path)
                    } else if visible {
                        ExplorerAction::Collapse(path)
                    } else {
                        ExplorerAction::Expand(path)
                    };
                    self.explorer_action(&c, action);
                }
            }
        });
    }
    fn explorer_action(&mut self, c: &egui::Context, action: explorer_keys::ExplorerAction) {
        use explorer_keys::ExplorerAction;
        match action {
            ExplorerAction::Collapse(path) => {
                self.collapse_tree(&path);
            }
            ExplorerAction::Expand(path) => self.expand(path),
            ExplorerAction::Open(path) => {
                if let Some(ws) = &self.root {
                    let file = ws.root().join(path);
                    explorer_keys::fence_editor_handoff(c);
                    self.explorer_keys.blur(c);
                    self.open(file);
                }
            }
        }
        c.request_repaint();
    }
    fn jump(&mut self, hit: Hit) {
        let path = hit.scope.root().join(&hit.path);
        let current=self.search_hit_owner_current(&hit);
        if !current {
            if hit.position.is_some() { self.search_view.clear_results(); } else { self.hits.clear(); }
            self.status = "That search result belongs to an earlier workspace.".into();
            return;
        }
        if let Err(e) = self.verify_resource_root(&hit.scope) {
            if hit.position.is_some() { self.search_view.clear_results(); } else { self.hits.clear(); }
            self.status = e;
            return;
        }
        if hit.folder.as_ref().is_some_and(|f|!Arc::ptr_eq(f.owner(),&hit.scope) || !hit.path.starts_with(f.relative()) || f.verify().is_err()){
            self.select=None;self.search_view.selection=None;
            self.status="The selected search folder changed. Choose Find in Folder again.".into();return;
        }
        if hit.position.is_some() && !self.search_hit_source_current(&hit,&path) {
            self.select=None;
            self.search_view.selection=None;
            self.status="The file or working copy changed since the search. Refresh Search to select a current match.".into();
            return;
        }
        if let Some(folder)=&hit.folder {
            if let Err(e)=self.open_folder_match(folder,&path,&hit.path){
                self.select=None;self.search_view.selection=None;self.status=e;return;
            }
        }else{
            self.open(path.clone());
        }
        if hit.position.is_none() && self.palette == Some(Overlay::Files) {
            if let (Some(loc), Some(i)) = (file_location::split(&self.query).1, self.current) {
                let tab = &self.tabs[i];
                if tab.path.as_deref() == Some(path.as_path()) {
                    let caret = tab.model.doc.caret_at_line_utf16(loc.line, loc.column);
                    self.select = Some((caret, caret));
                    self.focus_editor = true;
                }
            }
        }
        if let (Some((line, col, width)), Some(i)) = (hit.position, self.current) {
            let t = &self.tabs[i];
            if t.path.as_deref() == Some(path.as_path()) {
                let row = line.saturating_sub(1);
                if let Some(anchor) = hit.source_line {
                    let current = t.model.doc.line_chars(row) == Some(anchor.scalar_len())
                        && t.model.doc.line_prefix_chars(row, anchor.scalar_len())
                            .is_some_and(|chars| anchor.matches(chars));
                    if !current {
                        self.select = None;
                        self.status = "This line changed since the search. Refresh Search to select a current match.".into();
                        self.palette = None;
                        return;
                    }
                }
                if let Some(start) = t
                    .model
                    .doc
                    .line_start_byte(line.saturating_sub(1))
                    .and_then(|b| t.model.doc.byte_to_char(b).ok())
                {
                    let pos = start + col.saturating_sub(1);
                    if pos + width <= t.model.doc.len_chars() {
                        self.select = Some((pos, pos + width));
                    }
                }
            }
        }
        self.palette = None
    }
    fn hitlist(&mut self, ui: &mut egui::Ui, keyboard_move: bool) {
        let mut pick = None;
        let paint = self.theme.palette();
        let q = paint.quick;
        quick_input::list(ui, "file-results", |ui| {
            if self.hits.is_empty() {
                quick_input::empty(ui, if self.requested.is_some() { "Searching…" } else { "No matching results" }, q);
            }
            for (n, h) in self.hits.iter().enumerate() {
                let name = h.path.file_name().map(|name| name.to_string_lossy()).unwrap_or_else(|| h.path.to_string_lossy());
                let parent = h.path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
                let detail = if let Some((_, idx)) = h.origin.as_ref() {
                    let folder = self.multi_root.search_root_label(*idx).unwrap_or("Folder");
                    if parent.is_empty() { folder.to_owned() } else { format!("{folder}/{parent}") }
                } else {
                    parent.into_owned()
                };
                let selected = self.selection_row == n;
                let response = quick_input::row_with_detail_matches(ui, quick_input::Row {
                    label: &name, detail: &detail, icon: None, icon_color: None, file: Some((&name, paint)), shortcut: "", matches: &h.file_ranges.label,
                }, q, selected, if h.origin.is_none() {&h.file_ranges.parent} else {&[]}).on_hover_text(h.scope.root().join(&h.path).display().to_string());
                if selected && keyboard_move {
                    response.scroll_to_me(None);
                }
                if response.clicked() {
                    pick = Some(h.clone());
                }
            }
        });
        if let Some(h) = pick {
            self.jump(h)
        }
    }
}
impl eframe::App for App {
    #[cfg(feature = "gui-smoke")]
    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        if let Some(s) = &mut self.smoke {
            s.input(input)
        }
    }
    fn update(&mut self, c: &egui::Context, _f: &mut eframe::Frame) {
        self.draw(c)
    }
}
impl App {
    #[cfg(target_os = "macos")]
    fn native_menu_additional_block(&self) -> bool {
        self.terminal.menu_blocks_actions() || self.debug.menu_blocks_actions() ||
            self.extensions.menu_blocks_actions() || self.agent.menu_blocks_actions() ||
            self.language.menu_blocks_actions()
    }
    fn draw(&mut self, c: &egui::Context) {
        #[cfg(target_os = "macos")]
        self.native_menu_begin_frame(c);
        if let Some(event) = self.multi_root.poll(c) {
            self.apply_workspace_event(event);
        }
        self.multi_root.show_dialog(c);

        if !self.side
            || self.zen
            || !self.tree_open
            || self.mode != Mode::Explorer
            || self.multi_root.is_active()
            || self.root.is_none()
        {
            self.explorer_keys.blur(c);
            self.focus_explorer = false;
        }
        let small_ime_owns = if self.prefs.settings_open() || self.language.tools_open() || self.key_sheet || self.scm.editor_open() || self.extensions.editor_visible() || self.scm.modal_open() || (!self.zen && self.panel && self.panel_dock.maximized()) {
            if let Some(id) = self.focused_editor_widget() {
                c.memory_mut(|m| m.surrender_focus(id));
            }
            false
        } else {
            self.group_pointer_handoff(c);
            self.route_editor_ime(c)
        };
        session_ui::poll(self, c);
        if let Some(restore) = self.pending_session.take() {
            self.watched_dirty = true;
            session_ui::begin(self, c, restore);
        }
        let current = self.current.and_then(|i| self.tabs.get(i)).and_then(|t| {
            editor_ops::language_input_at(t, self.active_input_selection(c, false).1)
        });
        self.language
            .set_workspace(self.root.as_ref().map(|w| w.root()));
        self.language.poll(c, current);
        self.extensions.tick(c);
        let agent_editor_dirty=self.tabs.iter().any(|t|t.model.doc.is_dirty()) || self.small_ime.active() || self.active_virtual_composing();
        let agent_root=self.root.as_ref().filter(|_|!self.multi_root.is_active()&&!self.tree_scope_lost);
        self.agent.poll(c,agent_root,agent_editor_dirty);
        if let Some(notice) = self.extensions.take_runtime_notice() {
            self.status = notice;
        }
        if let Some(snapshot) = self.extensions.take_theme() {
            self.theme.register_imported(snapshot);
        }
        if self.palette != Some(Overlay::Symbols) {
            self.quick_symbols.clear();
            if self.zen || (!self.title_state.secondary && (!self.side || self.mode != Mode::Explorer || !self.outline_open)) {
                self.outline.clear();
            }
        }
        // Handle any observed root loss before accepting a listing in the
        // same frame. First listing acceptance schedules watcher enrollment.
        self.poll_disk_changes(c);
        self.poll_tree(c);
        self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
        self.terminal.tick(c);
        self.debug.sync_source(
            self.current.and_then(|i| self.tabs.get(i)),
            self.root.as_ref().filter(|_| !self.multi_root.is_active()),
        );
        self.publish_breakpoint_gutter(c);
        self.debug.poll(c);
        if !self.panel
            || self.zen
            || self.panel_mode != PanelMode::Terminal
            || self.prefs.settings_open()
            || self.language.tools_open()
            || self.scm.modal_open()
            || self.key_sheet
            || self.palette.is_some()
            || self.fs_prompt.is_some()
            || self.pending.is_some()
        {
            self.terminal.blur(c);
        }
        if let Some((out, count)) = self.capture.as_mut() {
            use std::io::Write;
            *count = count.saturating_add(1);
            c.request_repaint_after(std::time::Duration::from_millis(70));
            if *count == 7 {
                c.send_viewport_cmd(egui::ViewportCommand::Screenshot)
            }
            if let Some(img) = c.input(|i| {
                i.events.iter().find_map(|e| {
                    if let egui::Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            }) {
                if let Ok(file) = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(out)
                {
                    let mut wr = std::io::BufWriter::new(file);
                    write!(wr, "P6\n{} {}\n255\n", img.width(), img.height())
                        .expect("capture header");
                    for p in &img.pixels {
                        wr.write_all(&p.to_array()[..3]).expect("capture pixels")
                    }
                    wr.flush().expect("capture file");
                }
                self.allow_exit = true;
                c.send_viewport_cmd(egui::ViewportCommand::Close)
            } else if *count > 70 {
                eprintln!("Fe Code: no renderer screenshot received");
                self.allow_exit = true;
                c.send_viewport_cmd(egui::ViewportCommand::Close)
            }
        }
        let file = self.current.and_then(|i| self.tabs[i].path.as_deref());
        let language = self
            .current
            .and_then(|i| self.tabs.get(i))
            .and_then(|t| {
                self.textmate.for_revision(
                    t.id,
                    t.model.doc.instance_id(),
                    t.model.doc.change_epoch(),
                    file?,
                    self.theme.theme_key(),
                )
            })
            .map(|h| h.language.as_str());
        let owner = if self.multi_root.is_active() {
            if let Some(file) = file {
                self.multi_root.lexical_owner(file)
            } else {
                self.root.clone()
            }
        } else {
            self.root
                .clone()
                .filter(|w| file.is_none_or(|f| f.starts_with(w.root())))
        };
        let file_identity = self
            .current
            .and_then(|i| self.tabs.get(i))
            .and_then(|t| t.file_identity);
        self.prefs
            .sync_owned(owner.as_ref(), file, file_identity, language);
        let requested = theme_ui::Builtin::from_id(self.prefs.values.color_theme)
            .unwrap_or(theme_ui::Builtin::Dark2026);
        let workspace_theme = self.prefs.origin("workbench.colorTheme") == fe_settings::Layer::Workspace;
        match self.theme.sync_configured(requested, workspace_theme, self.prefs.user_theme_generation(), c) {
            Ok(true) => {
                chrome::store_palette(c, self.theme.palette());
                self.textmate.activate_theme(self.theme.theme_key());
                self.layout = Default::default();
                self.mini = Default::default();
                c.request_repaint();
            }
            Ok(false) => {}
            Err(e) => self.status = format!("Color theme: {e}"),
        }
        self.poll(c);
        #[cfg(feature = "gui-smoke")]
        if let Some(s) = &self.smoke {
            c.request_repaint_after(std::time::Duration::from_millis(80));
            if s.finished() {
                self.allow_exit = true;
                c.send_viewport_cmd(egui::ViewportCommand::Close)
            }
        }
        if c.input(|i| i.viewport().close_requested())
            && !self.allow_exit
            && self.tabs.iter().any(|t| t.model.doc.is_dirty())
        {
            c.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pending.is_none() {
                self.pending = Some(DiscardIntent::Window(self.dirty_versions()));
            }
        }
        #[cfg(target_os = "macos")]
        self.native_menu_input(c, self.native_menu_additional_block());
        if self.snippets.is_open() {
            if let Some(r) = self.show_active_snippet(c) {
                self.select = Some(r);
                self.focus_editor = true;
            }
            if let Some(msg) = self.snippets.take_notice() {
                self.status = msg;
            }
            // Render the workbench behind this modeless picker. Text/key input
            // belongs to the picker for this frame, including its closing key.
            if self.snippets.is_open() {
                self.focus_editor = false;
            }
            // The picker, not the editor, owns the confirmation keystroke.
            c.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Cut
                            | egui::Event::Copy
                            | egui::Event::Ime(_)
                            | egui::Event::Key { .. }
                    )
                })
            });
        }
        if self.prefs.settings_open() || self.language.tools_open() || self.key_sheet || self.scm.modal_open() {
            self.focus_editor = false;
        }
        if self.scm.modal_open() && c.input_mut(|i|
            i.consume_key(M::NONE, Key::Escape) || i.consume_key(M::COMMAND, Key::W)
        ) {
            self.scm.dismiss_modal();
            c.input_mut(|i| i.events.retain(|e| !matches!(e,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut |
                egui::Event::Copy | egui::Event::Ime(_) | egui::Event::Key { .. }
            )));
        }
        if self.fs_prompt.is_some() {
            self.file_dialog(c);
            #[cfg(target_os = "macos")]
            self.native_menu_refresh(c, true);
            return;
        }
        if let Some(what) = self.pending.take() {
            let caption = match &what {
                DiscardIntent::Tab(version) => self
                    .tabs
                    .iter()
                    .find(|t| t.id == version.copy)
                    .map(|t| {
                        format!(
                            "Discard unsaved changes to {}?",
                            t.path
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| t.name())
                        )
                    })
                    .unwrap_or_else(|| "That editor is no longer open.".into()),
                DiscardIntent::GroupView((_, token)) => {
                    let label = token
                        .dirty_documents()
                        .first()
                        .and_then(|d| d.path.as_ref())
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "the unnamed document".into());
                    format!("Discard unsaved changes to {label} and close its final view?")
                }
                DiscardIntent::Window(versions) => format!(
                    "Discard unsaved changes in {} editor(s) and close Fe Code?",
                    versions.len()
                ),
            };
            let mut choice = None;
            egui::Window::new("Discard unsaved changes?")
                .anchor(egui::Align2::CENTER_CENTER, [0., 0.])
                .collapsible(false)
                .resizable(false)
                .show(c, |ui| {
                    ui.label(caption);
                    ui.horizontal(|ui| {
                        if ui.button("Keep editing").clicked() {
                            choice = Some(false);
                        }
                        if ui.button("Discard").clicked() {
                            choice = Some(true);
                        }
                    });
                });
            match choice {
                Some(true) => {
                    if self.confirm_discard(what) {
                        c.send_viewport_cmd(egui::ViewportCommand::Close)
                    }
                }
                Some(false) => {}
                None => self.pending = Some(what),
            }
            #[cfg(target_os = "macos")]
            self.native_menu_refresh(c, true);
            return;
        }
        if self.pending.is_none() && (self.scm.editor_open() || self.extensions.editor_visible() || self.language.tools_open()) && !self.scm.modal_open()
            && !self.prefs.settings_open() && !self.key_sheet && !self.terminal.focused(c)
        {
            for action in self.keys.read(c, false, false, self.palette.is_some()) {
                self.act(action);
            }
        } else if self.pending.is_none() && !self.prefs.settings_open() && !self.key_sheet && !self.scm.editor_open() && !self.extensions.editor_visible() && !self.language.tools_open() && !self.scm.modal_open() {
            self.route_language_overlay_typing(c);
            let ed = self
                .focused_editor_widget()
                .is_some_and(|id| c.memory(|m| m.has_focus(id)));
            let frame_selection = self.active_input_selection(c, false);
            let frame_raw_selection = self.active_input_selection(c, true);
            let composing = small_ime_owns
                || ed
                    && (self.active_virtual_composing()
                        || c.input(|input| {
                            input
                                .events
                                .iter()
                                .any(|e| matches!(e, egui::Event::Ime(_)))
                        }));
            if ed && !composing && self.palette.is_none() {
                let shift = c.input_mut(|i| {
                    if i.consume_key(M::SHIFT, Key::Tab) {
                        Some(true)
                    } else if i.consume_key(M::NONE, Key::Tab) {
                        Some(false)
                    } else {
                        None
                    }
                });
                if let (Some(unindent), Some(i)) = (shift, self.current) {
                    let snip = self.navigate_active_snippet(unindent);
                    let tab = &mut self.tabs[i];
                    let selection = frame_selection;
                    if let Some(r) = snip {
                        self.select = Some(r);
                        self.focus_editor = true;
                    } else if let Some((a, b)) = indent::apply(
                        &mut tab.model.doc,
                        selection.0,
                        selection.1,
                        self.prefs.values.tab_size as usize,
                        self.prefs.values.insert_spaces,
                        unindent,
                    ) {
                        tab.model.sync_small_mirror();
                        self.select = Some((a, b));
                    }
                }
            }
            if ed
                && !composing
                && self.palette.is_none()
                && self.select.is_none()
                && !self.find.is_open()
            {
                let options = self.edit_options();
                if let Some(t) = self.current.and_then(|i| self.tabs.get_mut(i)) {
                    let selection = frame_selection;
                    let raw = frame_raw_selection;
                    let old_revision = t.model.doc.revision();
                    if let Some(result) = self.multi.intercept(c, t, selection, true, false) {
                        match result {
                            Ok(r) => self.select = Some(r),
                            Err(e) => self.status = e,
                        }
                    } else if let Some(result) =
                        small_input::intercept(c, t, raw, true, options.read_only).or_else(|| {
                            navigation_ui::intercept(c, t, selection, true, options.read_only)
                        })
                    {
                        match result {
                            Ok(r) => {
                                self.edits.note_external(
                                    t.id,
                                    old_revision,
                                    t.model.doc.revision(),
                                    selection,
                                    r,
                                );
                                self.select = Some(r);
                            }
                            Err(e) => self.status = e,
                        }
                    } else if let Some(result) =
                        self.edits.intercept(c, t, selection, true, options)
                    {
                        self.select = Some(result);
                    }
                }
            }
            let actions = if self.terminal.focused(c) || composing {
                Vec::new()
            } else {
                self.keys
                    .read(c, ed, self.current.is_some(), self.palette.is_some())
            };
            for action in actions {
                self.act(action)
            }
            if self.keys.pending() {
                c.request_repaint_after(std::time::Duration::from_secs(5));
                self.status = "Waiting for the second key of chord…".into()
            }
            if self.language.dismiss_suggestions_on_escape(c) {
                self.focus_editor = true;
            }
            if !composing
                && !self.terminal.focused(c)
                && c.input_mut(|i| i.consume_key(M::NONE, Key::Escape))
            {
                self.palette = None;
                self.snippets.cancel_session();
                if let Some(t) = self.current.and_then(|i| self.tabs.get(i)) {
                    if self.multi.active(t) {
                        self.multi.cancel(t.id);
                    }
                }
                if self.find.is_open() {
                    self.find.close();
                    self.focus_editor = true;
                }
                self.key_sheet = false;
                self.theme.close();
            }
        }
        if let Some(choice) = self.theme.show(c, self.prefs.user_theme_generation(),
            self.prefs.origin("workbench.colorTheme") == fe_settings::Layer::Workspace) {
            if let theme_ui::ThemeChoice::Builtin(builtin) = choice {
                self.prefs.set_session_theme(builtin.id());
            }
            chrome::store_palette(c, self.theme.palette());
            self.textmate.activate_theme(self.theme.theme_key());
            self.layout = Default::default();
            self.mini = Default::default();
            c.request_repaint();
        }
        let paint = self.theme.palette();
        self.observe_title_history();
        if !self.zen { self.title_ui(c); }
        let primary_right=self.prefs.values.side_bar_location==fe_settings::SideBarLocation::Right;
        let primary_after=!self.zen&&self.panel&&self.panel_dock.spans_side(primary_right);
        let secondary_after=!self.zen&&self.panel&&self.panel_dock.spans_side(!primary_right);
        if !self.zen {
            if self.prefs.values.status_bar_visible { self.status_ui(c); }
            if self.title_state.activity { self.rail_ui(c); }
            if !primary_after{self.side_ui(c);}
            if !secondary_after{self.secondary_ui(c);}
        }
        if !self.zen && self.panel {
            let mut dock=std::mem::take(&mut self.panel_dock);
            dock.show(c,paint,|ui,dock| {
                    let activation=panel_tabs::show_with_dock(ui,&mut self.panel_mode,&mut self.panel,paint,dock);
                    self.terminal.sync_task_scope(self.root.as_ref().filter(|_| !self.multi_root.is_active()));
                    if activation==Some(PanelMode::Terminal) && !self.multi_root.is_active() {
                        self.terminal.ensure_default_started(self.root.as_ref().map(|w|w.root()));
                    }
                    match self.panel_mode {
                        PanelMode::Debug => self.debug.show(ui),
                        PanelMode::Output => {
                            ui.monospace(format!("[Workbench] {}", self.status));
                        }
                        PanelMode::Terminal => self.terminal.show(
                            ui,
                            self.root.as_ref().map(|w| w.root()),
                            !self.multi_root.is_active(),
                            |p| {
                                if self.multi_root.is_active() {
                                    Err("Open a single folder before starting a new terminal"
                                        .into())
                                } else {
                                    multiroot_guard::verify_terminal(self.root.as_deref(), p)
                                }
                            },
                        ),
                        PanelMode::Problems => {
                            let current =
                                self.current.and_then(|i| self.tabs.get(i)).and_then(|t| {
                                    editor_ops::language_input_at(
                                        t,
                                        self.active_input_selection(c, false).1,
                                    )
                                });
                            if let Some(action) = self.language.problems_ui(ui, current) {
                                self.apply_language(c, action);
                            }
                        }

                    }
                });
            self.panel_dock=dock;
        }
        if primary_after {self.side_ui(c);}
        if secondary_after {self.secondary_ui(c);}
        if self.terminal.take_toggle_request(){self.act(Action::ToggleTerminal);}
        let scm_modal = self.scm.modal_open();
        self.scm.show_patch(
            c,
            self.root.as_ref().filter(|_| self.selected_root_binding.is_some()).map(|x| x.root()),
            self.selected_root_binding,
        );
        self.scm.sync_merge_buffer(&self.tabs);
        if self.scm.apply_approved_merge(&mut self.tabs).is_some() {
            self.select = None;
            self.focus_editor = false;
            c.request_repaint();
        }
        if scm_modal || self.scm.modal_open() {
            self.focus_editor = false;
            // Confirmation consumes its own keyboard input; never forward it
            // to an editable source hidden behind the Git review.
            c.input_mut(|i| i.events.retain(|e| !matches!(e,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut |
                egui::Event::Copy | egui::Event::Ime(_) | egui::Event::Key { .. }
            )));
        }
        if self.zen || !self.panel || !self.panel_dock.maximized() {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(paint.editor)
                    .rounding(6.)
                    .stroke(Stroke::new(1., paint.edge))
                    .outer_margin(self.panel_dock.editor_margins(self.panel && !self.zen)),
            )
            .show(c, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                if self.key_sheet {
                    if self.keys.show_keyboard_editor(ui, paint) {
                        self.key_sheet = false;
                        self.focus_editor = true;
                    }
                    return;
                }
                if self.prefs.settings_open() {
                    self.prefs.show_settings_editor(ui, paint, self.theme.effective_label(), self.theme.requested_local_label());
                    if !self.prefs.settings_open() {
                        self.focus_editor = true;
                    }
                    return;
                }
                if self.language.tools_open() {
                    self.focus_editor = false;
                    if let Some(widget) = self.focused_editor_widget() { c.memory_mut(|m| m.surrender_focus(widget)); }
                    ui.horizontal(|ui| {
                        ui.strong("Language Tools");
                        ui.weak(self.language.tools_status());
                        if ui.button("Close").clicked() {
                            self.language.close_tools();
                            self.focus_editor = self.current.is_some();
                        }
                    });
                    if self.language.tools_open() {
                        let cursor = self.active_input_selection(c, false).1;
                        let current = self.current.and_then(|i| self.tabs.get(i)).and_then(|tab| editor_ops::language_input_at(tab, cursor));
                        self.language.show_tools(ui, current, self.prefs.active_language(), paint);
                    }
                    return;
                }
                if self.scm.show_editor(ui) {
                    return;
                }
                if self.extensions.editor_visible() && !self.zen {
                    self.focus_editor=false;
                    if let Some(widget)=self.focused_editor_widget(){c.memory_mut(|m|m.surrender_focus(widget));}
                    self.tab_strip(ui);
                    if self.extensions.editor_visible(){self.extensions.show_editor_body(ui,paint,self.snippets.import_is_pending());return;}
                } else if self.groups.is_none() && (!self.tabs.is_empty() || self.extensions.editor_open()) && !self.zen {
                    self.tab_strip(ui);
                    if self.extensions.editor_visible(){self.extensions.show_editor_body(ui,paint,self.snippets.import_is_pending());return;}
                }
                self.external_banner(ui);
                if self.find.is_open() {
                    let range = self.active_input_selection(c, false);
                    if let Some(tab) = self.current.and_then(|i| self.tabs.get_mut(i)) {
                        if let Some(selected) = self.find.show(ui, tab, range) {
                            self.select = Some(selected);
                        }
                    } else {
                        self.find.close();
                    }
                }
                if self.groups.is_some() {
                    self.draw_group_workbench(ui, c, paint);
                } else if let Some(i) = self.current {
                    // One input owner for the entire native frame, not one new
                    // editor event batch per visible surface.
                    let mut input = group_surface::FrameInput::new(Some(egui::Id::new((
                        "editor",
                        self.tabs[i].id,
                    ))));
                    self.editor_surface(ui, c, i, paint, &mut input);
                } else {
                    welcome::show(self, ui);
                }
            });
        }
        self.apply_breakpoint_gutter_intent(c);
        self.debug.sync_source(
            self.current.and_then(|i| self.tabs.get(i)),
            self.root.as_ref().filter(|_| !self.multi_root.is_active()),
        );
        self.debug.show_overlays(c);
        self.show_language_overlay(c);
        self.show_layout_customization(c);
        if let Some(p) = self.palette {
            let mut pick = None;
            let mut pick_runtime = None;
            let q = paint.quick;
            quick_input::popup(c, q, |ui| {
                let hint = quick_input::placeholder(match p {
                    Overlay::Files => "files",
                    Overlay::Commands => "commands",
                    Overlay::GoTo => "line",
                    Overlay::Symbols => "symbols",
                });
                let r = quick_input::input(ui, &mut self.query, hint, q, &mut self.focus);
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                let mode = if self.query.starts_with('>') {
                    Overlay::Commands
                } else if self.query.starts_with('@') {
                    Overlay::Symbols
                } else if self.query.starts_with(':') {
                    Overlay::GoTo
                } else {
                    Overlay::Files
                };
                let switched = mode != p;
                if switched {
                    self.stop_job();
                    self.hits.clear();
                    self.selection_row = 0;
                    self.palette = Some(mode);
                }
                if mode == Overlay::Symbols {
                    self.quick_symbol_rows(ui, enter && !switched);
                } else if mode == Overlay::GoTo {
                    if self.requested.is_some() {
                        self.stop_job();
                    }
                    let query = self.query.strip_prefix(':').unwrap_or(&self.query);
                    if query.starts_with(':') {
                        ui.checkbox(&mut self.zero_offset, "Zero-based character offsets");
                    }
                    let button = quick_input::list(ui, "goto-results", |ui| {
                        quick_input::row(ui, quick_input::Row::plain("Go to line/column or ::character offset"), q, true)
                    });
                    let current = self.current.and_then(|i| self.tabs.get(i));
                    if let Some(tab) = current {
                        if enter || button.clicked() {
                            match goto::target(
                                &tab.model.doc,
                                query,
                                self.prefs.values.tab_size as usize,
                                self.zero_offset,
                            ) {
                                Ok(pos) => {
                                    self.select = Some((pos, pos));
                                    self.focus_editor = true;
                                    self.palette = None;
                                }
                                Err(why) => self.status = why.into(),
                            }
                        } else {
                            quick_input::empty(ui, &format!("1–{} lines · negative values count back from the end", tab.model.doc.line_count()), q);
                        }
                    } else {
                        quick_input::empty(ui, "Open a text editor first.", q);
                    }
                } else if mode == Overlay::Commands {
                    let live_runtime = self.extensions.runtime_command_rows();
                    let changed_runtime = self.runtime_palette_rows != live_runtime;
                    if changed_runtime {
                        self.runtime_palette_rows = live_runtime;
                        self.selection_row = 0;
                    }
                    // A host can disappear or become busy between frames.
                    // Suppress all acceptance for that frame so a shifted
                    // native row cannot inherit an old keyboard/pointer hit.
                    let runtime_labels: Vec<_> = self.runtime_palette_rows.iter()
                        .map(|row| format!("Extension: {}", row.title)).collect();
                    let mut catalog: Vec<_> = ACTIONS
                        .iter()
                        .map(|(a, label)| fe_quickopen::Command {
                            id: a.id(),
                            label,
                            alias: None,
                            recency: self.mru.get(a.id()).copied(),
                            suggested: false,
                            developer: false,
                        })
                        .collect();
                    catalog.extend(self.runtime_palette_rows.iter().zip(&runtime_labels).map(|(row,label)| fe_quickopen::Command {
                        id: &row.id,
                        label,
                        alias: None,
                        recency: None,
                        suggested: false,
                        developer: false,
                    }));
                    let opts = fe_quickopen::filter_commands(&self.query, &catalog, catalog.len()).items;
                    if r.changed() {
                        self.selection_row = 0
                    }
                    let down = ui.input_mut(|i| i.consume_key(M::NONE, Key::ArrowDown));
                    let up = ui.input_mut(|i| i.consume_key(M::NONE, Key::ArrowUp));
                    if down {
                        self.selection_row = self.selection_row.saturating_add(1)
                    }
                    if up {
                        self.selection_row = self.selection_row.saturating_sub(1)
                    }
                    self.selection_row = self.selection_row.min(opts.len().saturating_sub(1));
                    let keyboard_move = down || up;
                    quick_input::list(ui, "command-results", |ui| {
                        if opts.is_empty() {
                            quick_input::empty(ui, "No matching commands", q);
                        }
                        for (n, hit) in opts.iter().enumerate() {
                            let selected = self.selection_row == n;
                            if let Some((action,label)) = ACTIONS.get(hit.index) {
                                let response = quick_input::row(ui, quick_input::Row {
                                    label,
                                    detail: if hit.show_id { action.id() } else { "" },
                                    icon: None,
                                    icon_color: None,
                                    file: None,
                                    shortcut: self.keys.label(*action),
                                    matches: &hit.label_ranges,
                                }, q, selected).on_hover_text(action.id());
                                if selected && keyboard_move { response.scroll_to_me(None); }
                                if !changed_runtime && (response.clicked() || (enter && selected)) {
                                    pick = Some(*action);
                                }
                            } else if let Some(index) = hit.index.checked_sub(ACTIONS.len()) {
                                if let (Some(row), Some(label)) = (self.runtime_palette_rows.get(index), runtime_labels.get(index)) {
                                    let response = quick_input::row(ui, quick_input::Row {
                                        label,
                                        detail: &row.id,
                                        icon: None,
                                        icon_color: None,
                                        file: None,
                                        shortcut: "",
                                        matches: &hit.label_ranges,
                                    }, q, selected).on_hover_text(&row.id);
                                    if selected && keyboard_move { response.scroll_to_me(None); }
                                    if !changed_runtime && (response.clicked() || (enter && selected)) {
                                        pick_runtime = Some(row.clone());
                                    }
                                }
                            }
                        }
                    });
                } else {
                    if r.changed() {
                        self.run_search(true)
                    }
                    if r.changed() {
                        self.selection_row = 0
                    }
                    let down = ui.input_mut(|i| i.consume_key(M::NONE, Key::ArrowDown));
                    let up = ui.input_mut(|i| i.consume_key(M::NONE, Key::ArrowUp));
                    if down {
                        self.selection_row = self.selection_row.saturating_add(1);
                    }
                    if up {
                        self.selection_row = self.selection_row.saturating_sub(1);
                    }
                    self.selection_row = self.selection_row.min(self.hits.len().saturating_sub(1));
                    if enter {
                        if let Some(h) = self.hits.get(self.selection_row).cloned() {
                            self.jump(h);
                        }
                    }
                    if self.palette.is_some() {
                        self.hitlist(ui, down || up)
                    }
                }
            });
            if let Some(row) = pick_runtime {
                if self.extensions.execute_runtime_command(&row) {
                    self.palette = None;
                    self.status = format!("Running extension command: {}", row.id);
                } else {
                    self.status = "Extension command is no longer available.".into();
                }
            } else if let Some(a) = pick {
                self.palette = None;
                self.act(a)
            }
        }
        #[cfg(target_os = "macos")]
        self.native_menu_refresh(c, self.native_menu_additional_block());
    }
}
fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    let mut start = args.next().map(PathBuf::from);
    let mut location = None;
    let goto_file = matches!(start.as_deref().and_then(Path::to_str), Some("-g" | "--goto"));
    if goto_file {
        let Some(path) = args.next() else {
            eprintln!("Usage: fe-code --goto FILE[:LINE[:COLUMN]]");
            std::process::exit(2);
        };
        let (file, position) = file_location::argument(Path::new(&path));
        start = Some(file);
        location = position;
    }
    if !goto_file && matches!(start.as_deref().and_then(Path::to_str), Some("-v" | "--version")) {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if !goto_file && matches!(start.as_deref().and_then(Path::to_str), Some("-h" | "--help")) {
        println!("Fe Code (Ferrous Code)\nUsage: fe-code [FILE | DIRECTORY | --demo | --version | --goto FILE[:LINE[:COLUMN]]]");
        return Ok(());
    }
    if let Some(flag) = start
        .as_ref()
        .and_then(|p| p.to_str())
        .filter(|s| !goto_file && s.starts_with('-'))
    {
        let known = matches!(flag, "--capture-demo" | "--demo")
            || cfg!(feature = "gui-smoke")
                && matches!(flag, "--native-smoke" | "--native-viewport-smoke");
        if !known {
            eprintln!("Unknown option: {flag}. Use --help.");
            std::process::exit(2)
        }
    }
    let cap = if !goto_file && start.as_deref() == Some(Path::new("--capture-demo")) {
        std::env::args_os().nth(2).map(PathBuf::from)
    } else {
        None
    };
    let capture_scene = if cap.is_some() {
        let scene = std::env::args().nth(3).unwrap_or_else(|| "editor".into());
        if !matches!(scene.as_str(), "editor" | "quick" | "commands" | "search" | "scm" | "debug" | "settings" | "keys" | "terminal" | "tasks" | "extensions" | "extensions-empty" | "extension-detail") {
            eprintln!("Unknown capture scene: {scene}");
            std::process::exit(2);
        }
        Some(scene)
    } else { None };
    let demo = !goto_file && start.as_deref() == Some(Path::new("--demo")) || cap.is_some();
    let start = if demo {
        let temp = tempfile::Builder::new()
            .prefix("fe-code-playground-")
            .tempdir()
            .expect("create demo workspace");
        let workspace = temp.path().join("ferrous-playground");
        std::fs::create_dir_all(workspace.join("src")).expect("create demo folder");
        std::fs::write(
            workspace.join("Cargo.toml"),
            "[package]\nname = \"ferrous-playground\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("create demo manifest");
        std::fs::write(
            workspace.join("src/main.rs"),
            include_str!("../../../examples/first-session/hello.rs"),
        )
        .expect("write demo file");
        std::fs::write(
            workspace.join("README.md"),
            include_str!("../../../examples/first-session/README.md"),
        )
        .expect("write demo description");
        let _ = temp.keep();
        Some(workspace)
    } else {
        start
    };
    #[cfg(feature = "gui-smoke")]
    let smoke = if !goto_file && matches!(
        start.as_deref().and_then(Path::to_str),
        Some("--native-smoke" | "--native-viewport-smoke")
    ) {
        Some(
            smoke::Smoke::create(start.as_deref() == Some(Path::new("--native-viewport-smoke")))
                .expect("create disposable smoke fixture"),
        )
    } else {
        None
    };
    #[cfg(feature = "gui-smoke")]
    let start = smoke.as_ref().map(|s| s.path()).or(start);
    let viewport = egui::ViewportBuilder::default()
        .with_title("Fe Code — Ferrous Code")
        .with_fullsize_content_view(cfg!(target_os = "macos"))
        .with_title_shown(!cfg!(target_os = "macos"))
        .with_titlebar_shown(!cfg!(target_os = "macos"))
        .with_titlebar_buttons_shown(true)
        .with_inner_size([1080., 710.])
        .with_min_inner_size([480., 360.])
        .with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/fe-code-256.png"))
                .expect("valid app icon"),
        );
    let opt = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Fe Code",
        opt,
        Box::new(move |cc| {
            let demo_file = if demo {
                start.as_ref().map(|x| x.join("src/main.rs"))
            } else {
                None
            };
            let mut app = App::new(&cc.egui_ctx, start);
            if let (Some(loc), Some(index)) = (location, app.current) {
                let caret = app.tabs[index].model.doc.caret_at_line_utf16(loc.line, loc.column);
                app.select = Some((caret, caret));
            }
            app.capture = cap.map(|p| (p, 0));
            // Only interactive native app creation installs the application
            // menu. Headless draw, capture and GUI fixture tests don't request it.
            #[cfg(target_os = "macos")]
            if app.capture.is_none() {
                #[cfg(feature = "gui-smoke")]
                if smoke.is_none() { app.request_native_menu(false); }
                #[cfg(not(feature = "gui-smoke"))]
                app.request_native_menu(false);
            }
            if let Some(p) = demo_file {
                app.expand(PathBuf::from("src"));
                app.open(p);
                app.status = "Demo workspace · use Save As to keep a permanent copy".into();
            }
            // Deterministic visual scenes use the same disposable fixture and
            // actual workbench action path; no user profile or process starts.
            match capture_scene.as_deref() {
                Some("quick") => app.act(Action::QuickOpen),
                Some("commands") => app.act(Action::Commands),
                Some("search") => {
                    app.act(Action::Search);
                    app.search_view.query = "Ferris".into();
                    app.run_search(false);
                }
                Some("scm") => {
                    app.side = true;
                    app.mode = Mode::Scm;
                }
                Some("debug") => app.act(Action::DebugAdapter),
                Some("extension-detail") => {app.extensions.prepare_capture_detail();app.act(Action::Extensions);},
                Some("extensions") | Some("extensions-empty") => {
                    app.extensions.prepare_capture_catalog(capture_scene.as_deref()==Some("extensions"));
                    app.act(Action::Extensions);
                },
                Some("terminal") => {
                    app.panel = true;
                    app.panel_mode = PanelMode::Terminal;
                }
                Some("tasks") => app.act(Action::Tasks),
                Some("settings") => app.act(Action::Settings),
                Some("keys") => app.act(Action::ShowKeys),
                _ => {}
            }
            #[cfg(feature = "gui-smoke")]
            let app = {
                let mut app = app;
                app.smoke = smoke;
                app
            };
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    #[test]
    fn active_dirty_copy_refuses_reapproved_same_path_replacement_settings() {
        use crate::prefs::Preferences;
        use fe_settings::{LineNumbers, Settings};
        const CONFIG: &str = ".vscode/settings.json";
        let sandbox = tempfile::tempdir().unwrap();
        let path = sandbox.path().join("root");
        std::fs::create_dir_all(path.join(".vscode")).unwrap();
        std::fs::write(path.join(CONFIG),
            r#"{"editor.tabSize":3,"editor.lineNumbers":"off","workbench.colorTheme":"Light 2026"}"#).unwrap();
        std::fs::write(path.join("x.rs"), "fn original() {}").unwrap();
        let root = Arc::new(Workspace::open(&path).unwrap());
        let file = root.root().join("x.rs");
        let mut tab =
            crate::model::Tab::from_stamped(1, file.clone(), root.read_document("x.rs").unwrap())
                .unwrap();
        tab.model.doc.replace_bytes(0..0, "// unsaved\n").unwrap();
        tab.model.sync_small_mirror();
        let old_identity = tab.file_identity.unwrap();
        let old_text = tab.model.doc.to_string();
        assert!(tab.model.doc.is_dirty());
        let mut prefs = Preferences::default();
        prefs.sync_owned(Some(&root), Some(&file), Some(old_identity), None);
        assert_eq!(prefs.values.tab_size, 3);
        assert_eq!(prefs.values.line_numbers, LineNumbers::Off);

        std::fs::rename(&path, sandbox.path().join("held")).unwrap();
        std::fs::create_dir_all(path.join(".vscode")).unwrap();
        std::fs::write(path.join(CONFIG),
            r#"{"editor.tabSize":7,"editor.lineNumbers":"relative","workbench.colorTheme":"Dark Modern"}"#).unwrap();
        std::fs::write(path.join("x.rs"), "fn replacement() {}").unwrap();
        // No ordinary repaint discovers a replacement by pathname.
        prefs.sync_owned(Some(&root), Some(&file), Some(old_identity), None);
        assert_eq!(prefs.values.tab_size, 3);
        // The explicit refresh checks stale path identity and defaults.
        prefs.invalidate();
        prefs.sync_owned(Some(&root), Some(&file), Some(old_identity), None);
        assert_eq!(prefs.values, Settings::default());
        assert!(!prefs.issues.is_empty());

        // New explicit approval of the replacement root is NOT approval to
        // associate the retained dirty old working copy with a different
        // inode, even though the resource display path is exactly the same.
        let replacement = Arc::new(Workspace::open(&path).unwrap());
        assert_ne!(
            root.root_identity().unwrap(),
            replacement.root_identity().unwrap()
        );
        let new_identity = replacement.file_stamp("x.rs").unwrap().file_identity();
        assert_ne!(old_identity, new_identity);
        prefs.sync_owned(Some(&replacement), Some(&file), tab.file_identity, None);
        assert_eq!(prefs.values, Settings::default());
        assert!(!prefs.issues.is_empty());
        assert_eq!(tab.model.doc.to_string(), old_text);
        assert!(tab.model.doc.is_dirty());
        assert_eq!(
            std::fs::read_to_string(path.join("x.rs")).unwrap(),
            "fn replacement() {}"
        );

        // Explicitly restored or reopened physical copy can use its own
        // approved root's settings. Named resources without a stamp default.
        prefs.sync_owned(Some(&replacement), Some(&file), None, None);
        assert_eq!(prefs.values, Settings::default());
        prefs.sync_owned(Some(&replacement), Some(&file), Some(new_identity), None);
        assert_eq!(prefs.values.tab_size, 7);
        assert_eq!(prefs.values.line_numbers, LineNumbers::Relative);
        // Existing selected-root untitled defaults remain supported:
        // no named path/metadata probes, only inert descriptor config.
        prefs.sync_owned(Some(&replacement), None, None, None);
        assert_eq!(prefs.values.tab_size, 7);
    }

    fn frame(app: &mut App, c: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080., 710.),
            )),
            events,
            ..Default::default()
        };
        let _ = c.run(raw, |ctx| app.draw(ctx));
    }
    #[test]
    fn settings_window_owns_text_input_without_mutating_focused_document() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings-fixture.rs");
        let original = "fn main() {}\n";
        std::fs::write(&file, original).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(tmp.path().into()));
        app.open(file.clone());
        app.focus_editor = true;
        frame(&mut app, &c, vec![]);
        app.act(Action::Settings);
        assert!(app.prefs.settings_open());
        frame(&mut app, &c, vec![egui::Event::Text("should-not-edit".into())]);
        assert_eq!(app.tabs[0].model.doc.to_string(), original);
        assert!(!app.tabs[0].model.doc.is_dirty());
        key(&mut app, &c, Key::Escape, M::NONE);
        assert!(!app.prefs.settings_open());
        assert_eq!(std::fs::read_to_string(file).unwrap(), original);
    }
    /// Drive real frames until the explicitly requested bounded directory
    /// load has published. No timing assumption about worker scheduling.
    fn await_tree(app: &mut App, c: &egui::Context, path: &Path) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.tree.contains_key(path) {
            assert!(
                std::time::Instant::now() < deadline,
                "Explorer load timed out: {}",
                app.status
            );
            frame(app, c, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    fn click(app: &mut App, c: &egui::Context, x: f32, y: f32) {
        let p = egui::pos2(x, y);
        frame(
            app,
            c,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: M::NONE,
                },
            ],
        );
        frame(
            app,
            c,
            vec![egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: M::NONE,
            }],
        );
    }
    #[test]
    fn opened_file_aliases_share_one_dirty_model_and_save_as_refuses_owned_absent_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("a.rs");
        let alias = root.join("a-alias.rs");
        let other = root.join("b.rs");
        std::fs::write(&path, "first").unwrap();
        std::fs::hard_link(&path, &alias).unwrap();
        std::fs::write(&other, "second").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(root));
        app.open(path.clone());
        let id = app.tabs[0].id;
        egui::TextBuffer::insert_text(&mut app.tabs[0].model, "!", 5);
        app.open(alias.clone());
        assert_eq!(app.current, Some(0));
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].id, id);
        assert_eq!(app.tabs[0].model.doc.to_string(), "first!");
        // Hard links deliberately cannot be replaced by workspace atomic-save.
        app.save_tab_to(0, &path);
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(&alias).unwrap(), "first");
        // Unlink only the synthetic fixture alias; now the model can save to a new inode.
        std::fs::remove_file(&alias).unwrap();
        let old = app.tabs[0].file_identity;
        app.save_tab_to(0, &path);
        assert_ne!(old, app.tabs[0].file_identity);
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first!");
        app.open(other.clone());
        assert_eq!(app.tabs.len(), 2);
        std::fs::remove_file(&other).unwrap();
        app.save_tab_to(0, &other);
        assert!(!other.exists());
        assert_eq!(app.tabs[0].path.as_deref(), Some(path.as_path()));
        assert!(app.status.contains("another open editor"));
    }
    #[test]
    fn closing_an_inactive_copy_keeps_the_active_selection_but_closed_active_cannot_leak_it() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        for _ in 0..3 {
            app.act(Action::New);
        }
        let ids: Vec<_> = app.tabs.iter().map(|t| t.id).collect();
        app.focus_copy(1);
        app.select = Some((2, 1));
        app.focus_editor = false;
        app.close(0);
        assert_eq!(app.current, Some(0));
        assert_eq!(app.tabs[app.current.unwrap()].id, ids[1]);
        assert_eq!(app.select, Some((2, 1)));
        assert!(!app.focus_editor);
        app.close(0);
        assert_eq!(app.tabs[app.current.unwrap()].id, ids[2]);
        assert_eq!(app.select, None);
        assert!(app.focus_editor);
        app.close(0);
        assert!(app.current.is_none());
        assert!(!app.focus_editor);
    }
    #[test]
    fn a_discard_prompt_cannot_drop_a_different_or_newer_dirty_document() {
        let c = egui::Context::default();
        let mut a = App::new(&c, None);
        for _ in 0..3 {
            a.act(Action::New);
            let t = a.tabs.last_mut().unwrap();
            egui::TextBuffer::insert_text(&mut t.model, "first", 0);
        }
        a.request_close_tab(1);
        let old = a.pending.take().unwrap();
        a.tabs.swap(0, 1);
        egui::TextBuffer::insert_text(&mut a.tabs[0].model, " later", 5);
        assert!(!a.confirm_discard(old));
        assert_eq!(a.tabs.len(), 3);
        assert_eq!(a.tabs[0].model.text, "first later");
        let all = DiscardIntent::Window(a.dirty_versions());
        a.tabs[1].model.history(false);
        assert!(!a.confirm_discard(all));
        assert!(!a.allow_exit);
        a.request_close_tab(0);
        let valid = a.pending.take().unwrap();
        let expected = a.tabs[0].id;
        a.tabs.swap(0, 2);
        assert!(!a.confirm_discard(valid));
        assert_eq!(a.tabs.len(), 2);
        assert!(a.tabs.iter().all(|t| t.id != expected));
    }
    #[test]
    fn workspace_search_options_drive_worker_and_select_actual_match_width() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("source.txt"), "skip\r\n🦀 FOO FooBar fOoooo\n").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(tmp.path().to_owned()));
        app.act(Action::Search);
        fn run(app: &mut App, c: &egui::Context, query: &str) {
            app.search_view.query = query.into();
            app.run_search(false);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while app.requested.is_some() {
                assert!(std::time::Instant::now() < deadline, "{}", app.status);
                app.poll(c);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        run(&mut app, &c, "foo");
        assert_eq!(app.search_view.hits.len(), 3);
        app.search_options.whole_word = true;
        run(&mut app, &c, "foo");
        assert_eq!(app.search_view.hits.len(), 1);
        app.search_options.match_case = true;
        run(&mut app, &c, "foo");
        assert!(app.search_view.hits.is_empty());
        app.search_options.regex = true;
        app.search_options.match_case = false;
        run(&mut app, &c, "fo{2,}");
        assert_eq!(app.search_view.hits.len(), 2);
        let hit = app.search_view.hits[1].clone();
        assert_eq!(hit.position, Some((2, 14, 6)));
        app.jump(hit.clone());
        // "skip" + CRLF + 13 scalar positions on line two.
        assert_eq!(app.select, Some((19, 25)));
        // An equal-length unsaved edit invalidates the old disk-backed result.
        app.tabs[app.current.unwrap()].model.doc.replace_text("skip\r\n🦀 FOO FooBar nested\n");
        app.jump(hit);
        assert!(app.select.is_none());
        assert!(app.status.contains("changed since the search"));

        app.search_paths.include = "*.rs".into();
        run(&mut app, &c, "fo+");
        assert!(app.search_view.hits.is_empty());
        app.search_paths.include = "source.txt".into();
        run(&mut app, &c, "fo+");
        assert_eq!(app.search_view.hits.len(), 1); // dirty buffer no longer contains the old final match
        app.search_paths.exclude = "*.txt".into();
        run(&mut app, &c, "fo+");
        assert!(app.search_view.hits.is_empty());
        app.search_paths = Default::default();
        run(&mut app, &c, "[");
        assert!(app.search_view.hits.is_empty());
        assert!(app.status.contains("Invalid or unsupported"));
    }
    #[test]
    fn approved_folder_search_routes_duplicate_names_and_rejects_old_generation() {
        let tmp = tempfile::tempdir().unwrap();
        for (folder, text) in [("one", "first hit"), ("two", "second hit")] {
            std::fs::create_dir(tmp.path().join(folder)).unwrap();
            std::fs::write(tmp.path().join(folder).join("same.rs"), text).unwrap();
        }
        let manifest = tmp.path().join("project.code-workspace");
        std::fs::write(&manifest, r#"{"folders":[{"name":"A","path":"one"},{"name":"B","path":"two"}]}"#).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        let selected = app.multi_root.approve_fixture(&manifest, &[0, 1]).unwrap();
        app.apply_workspace_event(multiroot_ui::Event::ActiveRoot(selected.clone()));
        app.act(Action::Search);
        app.search_view.query = "hit".into();
        app.run_search(false);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while app.requested.is_some() {
            assert!(std::time::Instant::now() < until, "{}", app.status);
            app.poll(&c);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.search_view.hits.len(), 2, "{}", app.status);
        assert_eq!(app.search_view.hits[0].path, app.search_view.hits[1].path);
        let second = app.search_view.hits[1].clone();
        app.jump(second.clone());
        let expected = std::fs::canonicalize(tmp.path().join("two/same.rs")).unwrap();
        assert_eq!(app.tabs[app.current.unwrap()].path.as_deref(), Some(expected.as_path()));
        assert_eq!(app.select, Some((7, 10)));
        assert!(Arc::ptr_eq(app.root.as_ref().unwrap(), &selected.workspace));
        let reapproved = app.multi_root.approve_fixture(&manifest, &[0, 1]).unwrap();
        app.apply_workspace_event(multiroot_ui::Event::ActiveRoot(reapproved));
        app.jump(second);
        assert!(app.status.contains("earlier workspace"));
    }
    #[test]
    fn stale_search_hit_cannot_select_same_relative_file_in_later_folder() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        for p in [&a, &b] {
            std::fs::create_dir(p).unwrap();
            std::fs::write(p.join("same.rs"), p.to_str().unwrap()).unwrap()
        }
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(a));
        let old = Hit {
            scope: app.root.clone().unwrap(),
            origin: None,
            folder: None,
            open: None,
            source_line: None,
                        highlight: 0..0,
                        file_ranges: Default::default(),
            path: "same.rs".into(),
            position: None,
            preview: String::new(),
        };
        app.folder(b);
        app.jump(old);
        assert!(app.tabs.is_empty());
        assert!(app.status.contains("earlier workspace"));
    }
    #[test]
    fn replacement_of_selected_folder_refuses_terminal_before_any_spawn() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("selected");
        std::fs::create_dir(&old).unwrap();
        let ws = fe_workspace::Workspace::open(&old).unwrap();
        let display = ws.root().to_owned();
        assert!(multiroot_guard::verify_terminal(Some(&ws), &display).is_ok());
        std::fs::rename(&old, d.path().join("moved")).unwrap();
        std::fs::create_dir(&old).unwrap();
        assert!(multiroot_guard::verify_terminal(Some(&ws), &display).is_err());
    }
    #[test]
    fn choosing_language_services_opens_a_central_editor_without_spawning_a_process() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        assert!(!app.panel);
        app.act(Action::LanguageServices);
        for _ in 0..2 {
            frame(&mut app, &c, vec![]);
        }
        assert!(app.language.tools_open() && !app.panel);
        assert!(app.tabs.is_empty() && app.root.is_none());
        assert_eq!(app.language.tools_status(), "Language server disconnected");
        app.act(Action::Close);
        assert!(!app.language.tools_open() && !app.panel);
    }
    #[test]
    fn ctrl_g_routes_to_actual_virtual_caret_without_materializing_an_edit_mirror() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("main.rs");
        std::fs::write(&path, "0123456789\n".repeat(12000)).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(path));
        for _ in 0..3 {
            frame(&mut app, &c, vec![]);
        }
        let key = |k, modifiers| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(&mut app, &c, vec![key(Key::G, M::CTRL)]);
        assert!(app.palette == Some(Overlay::GoTo));
        app.query = ":11671:5".into();
        frame(&mut app, &c, vec![key(Key::Enter, M::NONE)]);
        frame(&mut app, &c, vec![]);
        let t = &app.tabs[0];
        assert!(app.palette.is_none() && t.model.text.is_empty());
        assert_eq!(
            t.viewport.as_ref().unwrap().index(&t.model.doc),
            11670 * 11 + 4
        );
        assert!(!t.model.doc.is_dirty());
    }
    #[test]
    fn explicit_terminal_action_starts_only_disposable_shell_and_generic_panel_does_not() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let tmp = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let c = egui::Context::default();
        let mut app=App::new(&c,Some(tmp.path().to_owned()));
        app.terminal.set_disposable_default_home(home.path());
        frame(&mut app,&c,vec![]);
        assert!(!app.terminal.has_session());
        app.act(Action::Panel);frame(&mut app,&c,vec![]);
        assert!(!app.terminal.has_session());
        app.act(Action::Terminal);
        for _ in 0..3 {frame(&mut app,&c,vec![]);}
        assert!(app.panel && app.panel_mode==PanelMode::Terminal);
        assert!(app.terminal.has_session());
        assert!(app.tabs.is_empty());
        app.act(Action::Panel);frame(&mut app,&c,vec![]);
        assert!(app.terminal.has_session());
        app.terminal.finish_fixture_sessions();
    }
    #[test]
    fn actual_panel_header_click_opens_home_terminal_without_picker() {
        let _scenario = crate::terminal_panel::pty_fixture_guard();
        let c=egui::Context::default();let home=tempfile::tempdir().unwrap();
        let mut app=App::new(&c,None);app.terminal.set_disposable_default_home(home.path());
        app.act(Action::Panel);frame(&mut app,&c,vec![]);
        assert!(!app.terminal.has_session());
        let out=c.run(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1080.,710.))),..Default::default()},|ctx|app.draw(ctx));
        let point=out.shapes.iter().find_map(|clipped|match &clipped.shape {egui::Shape::Text(t) if t.galley.text()=="Terminal"=>Some(t.pos+t.galley.rect.center().to_vec2()),_=>None}).expect("native Terminal tab");
        click(&mut app,&c,point.x,point.y);
        assert!(app.terminal.has_session() && app.panel_mode==PanelMode::Terminal);
        click(&mut app,&c,point.x,point.y);
        assert!(app.terminal.has_session());
        assert!(app.root.is_none());
        app.terminal.finish_fixture_sessions();
    }
    #[test]
    fn actual_title_history_and_secondary_layout_buttons() {
        let c=egui::Context::default();let mut app=App::new(&c,None);
        for _ in 0..3 {app.act(Action::New);frame(&mut app,&c,vec![]);}
        app.focus_copy(0);frame(&mut app,&c,vec![]);
        app.focus_copy(2);frame(&mut app,&c,vec![]);
        app.focus_copy(1);frame(&mut app,&c,vec![]);
        // RSCode-derived 1080px title geometry: centered 476.4px
        // cluster, 22px slots, 4px gaps and 12px toolbar exit margin.
        click(&mut app,&c,313.,18.5);assert_eq!(app.current,Some(2));
        click(&mut app,&c,339.,18.5);assert_eq!(app.current,Some(1));
        click(&mut app,&c,1057.,18.5);assert!(app.title_state.secondary);
        frame(&mut app,&c,vec![]);
        click(&mut app,&c,1057.,18.5);assert!(!app.title_state.secondary);
        click(&mut app,&c,979.,18.5);assert!(app.title_state.customize);
    }
    #[test]
    fn workspace_right_sidebar_moves_actual_activity_buttons_to_right_edge() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join(".vscode");
        std::fs::create_dir(&config).unwrap();
        std::fs::write(
            config.join("settings.json"),
            r#"{"workbench.sideBar.location":"right"}"#,
        )
        .unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(root.path().into()));
        for _ in 0..3 {
            frame(&mut app, &c, vec![]);
        }
        assert!(app.mode == Mode::Explorer && app.side);
        click(&mut app, &c, 1055., 102.);
        assert!(app.mode == Mode::Search && app.side);
        click(&mut app, &c, 1055., 57.);
        assert!(app.mode == Mode::Explorer && app.side);
    }
    #[test]
    fn native_comment_shortcut_is_one_undo_and_pair_is_not_inserted_twice() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("main.rs");
        std::fs::write(&f, "let a = 1;\n").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(f));
        for _ in 0..3 {
            frame(&mut app, &c, vec![]);
        }
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(&mut app, &c, vec![key(Key::Slash, M::COMMAND)]);
        assert_eq!(app.tabs[0].model.doc.to_string(), "// let a = 1;\n");
        frame(&mut app, &c, vec![key(Key::Z, M::COMMAND)]);
        assert_eq!(app.tabs[0].model.doc.to_string(), "let a = 1;\n");
        let empty = d.path().join("empty.rs");
        std::fs::write(&empty, "").unwrap();
        app.open(empty);
        frame(&mut app, &c, vec![]);
        frame(&mut app, &c, vec![egui::Event::Text("(".into())]);
        assert_eq!(app.tabs[1].model.doc.to_string(), "()");
        frame(&mut app, &c, vec![egui::Event::Text(")".into())]);
        assert_eq!(app.tabs[1].model.doc.to_string(), "()");
    }
    #[test]
    fn real_frame_routes_activity_command_center_edits_and_save_without_window() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("src.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, Some(tmp.path().into()));
        a.open(file.clone());
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![])
        }
        assert_eq!((a.line, a.col), (1, 1));
        click(&mut a, &ctx, 24., 102.);
        assert!(a.mode == Mode::Search && a.side);
        click(&mut a, &ctx, 24., 57.);
        assert!(a.mode == Mode::Explorer && a.side);
        click(&mut a, &ctx, 530., 17.);
        assert!(a.palette == Some(Overlay::Files));
        a.palette = None;
        a.focus_editor = true;
        frame(&mut a, &ctx, vec![]);
        frame(&mut a, &ctx, vec![egui::Event::Text("// ".into())]);
        a.act(Action::Save);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "// fn main() {}\n");
    }
    #[test]
    fn minimap_click_scrolls_document_without_editing_or_relocating_caret() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("many.rs");
        let text = "fn call() {}\n".repeat(600);
        std::fs::write(&f, &text).unwrap();
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, Some(tmp.path().into()));
        a.open(f);
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![])
        }
        assert_eq!(a.observed_first_row, 0);
        let prior = (a.line, a.col);
        click(&mut a, &ctx, 1040., 460.);
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![])
        }
        assert!(
            a.observed_first_row > 160,
            "actual first row {}",
            a.observed_first_row
        );
        assert_eq!(prior, (a.line, a.col));
        assert!(!a.tabs[0].model.doc.is_dirty());
        assert_eq!(a.tabs[0].model.text, text);
    }
    #[test]
    fn split_command_and_keyboard_groups_share_one_buffer_and_history() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        app.act(Action::New);
        frame(&mut app, &c, vec![]);
        frame(&mut app, &c, vec![egui::Event::Text("shared".into())]);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.text, "shared");
        let instance = app.tabs[0].model.doc.instance_id();
        key(&mut app, &c, Key::Backslash, M::COMMAND);
        frame(&mut app, &c, vec![]);
        assert_eq!(
            app.groups
                .as_ref()
                .expect("split from native key")
                .layout()
                .groups()
                .len(),
            2
        );
        let right = app.focused_editor_widget().unwrap();
        assert!(
            c.memory(|m| m.has_focus(right)),
            "right group must own native text"
        );
        frame(&mut app, &c, vec![egui::Event::Text("!".into())]);
        assert_eq!(app.tabs[0].model.text, "shared!");
        key(&mut app, &c, Key::Num1, M::COMMAND);
        frame(&mut app, &c, vec![]);
        let left = app.focused_editor_widget().unwrap();
        assert_ne!(left, right);
        assert!(c.memory(|m| m.has_focus(left)));
        key(&mut app, &c, Key::Z, M::COMMAND);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs[0].model.text, "shared");
        key(&mut app, &c, Key::Z, M::COMMAND | M::SHIFT);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs[0].model.text, "shared!");
        assert_eq!(app.tabs[0].model.doc.instance_id(), instance);
        app.act(Action::New);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.tabs.len(), 2);
        key(&mut app, &c, Key::PageUp, M::COMMAND);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.current, Some(0));
        key(&mut app, &c, Key::Num2, M::COMMAND);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.focused_editor_widget(), Some(right));
        key(&mut app, &c, Key::PageDown, M::COMMAND);
        assert_eq!(
            app.current,
            Some(0),
            "right group has only shared file; must not select unrelated left-group tab"
        );
    }
    #[test]
    fn real_native_key_moves_the_working_editor_without_closing_or_copying_its_text() {
        let c = egui::Context::default();
        let mut app = App::new(&c, None);
        app.act(Action::New);
        frame(&mut app, &c, vec![]);
        key(&mut app, &c, Key::Backslash, M::COMMAND);
        frame(&mut app, &c, vec![]);
        let left = app.groups.as_ref().unwrap().layout().groups()[0];
        let right = app.groups.as_ref().unwrap().active_group();
        app.act(Action::New);
        frame(&mut app, &c, vec![]);
        frame(
            &mut app,
            &c,
            vec![egui::Event::Text("keep me dirty".into())],
        );
        let id = app.tabs[1].model.doc.instance_id();
        let mods = M {
            ctrl: true,
            mac_cmd: cfg!(target_os = "macos"),
            command: true,
            alt: !cfg!(target_os = "macos"),
            ..M::NONE
        };
        key(&mut app, &c, Key::ArrowLeft, mods);
        frame(&mut app, &c, vec![]);
        let g = app.groups.as_ref().unwrap();
        assert_eq!(g.active_group(), left);
        assert_eq!(g.group(left).unwrap().tabs().len(), 2);
        assert_eq!(g.group(right).unwrap().tabs().len(), 1);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.tabs[1].model.doc.instance_id(), id);
        assert!(app.tabs[1].model.doc.is_dirty() && app.pending.is_none());
        frame(&mut app, &c, vec![egui::Event::Text("!".into())]);
        assert_eq!(app.tabs[1].model.text, "keep me dirty!");
        key(&mut app, &c, Key::ArrowRight, mods);
        frame(&mut app, &c, vec![]);
        assert_eq!(app.groups.as_ref().unwrap().active_group(), right);
        assert_eq!(app.tabs[1].model.doc.instance_id(), id);
    }
    #[test]
    fn quick_symbol_native_key_and_at_prefix_navigate_only_the_current_split_copy() {
        let c = egui::Context::default();
        let d = tempfile::tempdir().unwrap();
        let path = d.path().canonicalize().unwrap().join("work.rs");
        let source = "// 🦀 shared view
fn alpha() {}
fn selected_symbol() {}
";
        std::fs::write(&path, source).unwrap();
        let mut app = App::new(&c, Some(d.path().to_owned()));
        app.open(path.clone());
        frame(&mut app, &c, vec![]);
        app.act(Action::SplitEditor);
        frame(&mut app, &c, vec![]);
        let right = app.groups.as_ref().unwrap().active_view().unwrap();
        let instance = app.tabs[0].model.doc.instance_id();
        for by_prefix in [false, true] {
            if by_prefix {
                key(&mut app, &c, Key::P, M::COMMAND);
                frame(&mut app, &c, vec![]);
                frame(
                    &mut app,
                    &c,
                    vec![egui::Event::Paste("@selected_symbol".into())],
                );
            } else {
                key(&mut app, &c, Key::O, M::COMMAND | M::SHIFT);
                frame(&mut app, &c, vec![]);
                assert_eq!(app.query, "@");
                frame(
                    &mut app,
                    &c,
                    vec![egui::Event::Text("selected_symbol".into())],
                );
            }
            assert!(app.palette == Some(Overlay::Symbols));
            assert!(app.requested.is_none());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app
                .outline
                .current_outline(&path, &app.tabs[0].model.doc)
                .is_none()
            {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Outline worker timed out"
                );
                frame(&mut app, &c, vec![]);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            frame(&mut app, &c, vec![]);
            key(&mut app, &c, Key::Enter, M::NONE);
            assert!(app.palette.is_none(), "No symbol accepted");
            let start = source[..source.find("selected_symbol").unwrap()]
                .chars()
                .count();
            assert_eq!(app.select, Some((start, start)));
            frame(&mut app, &c, vec![]);
            assert_eq!(app.groups.as_ref().unwrap().active_view(), Some(right));
            assert_eq!(app.tabs.len(), 1);
            assert_eq!(app.tabs[0].model.doc.instance_id(), instance);
            assert!(!app.tabs[0].model.doc.is_dirty());
        }
    }

    #[test]
    fn quick_access_prefixes_switch_live_and_f1_opens_actual_commands() {
        let c = egui::Context::default();
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("one.rs"), "one\ntwo\nthree").unwrap();
        let mut app = App::new(&c, Some(temp.path().into()));
        app.open(temp.path().canonicalize().unwrap().join("one.rs"));
        frame(&mut app, &c, vec![]);
        key(&mut app, &c, Key::P, M::COMMAND);
        frame(&mut app, &c, vec![]);
        assert!(app.palette == Some(Overlay::Files));
        let picker = egui::Id::new("quick-input-field");
        assert!(c.memory(|m| m.has_focus(picker)));
        frame(
            &mut app,
            &c,
            vec![egui::Event::Paste(">New Text File".into())],
        );
        assert!(app.palette == Some(Overlay::Commands));
        assert!(app.requested.is_none() && app.hits.is_empty());
        assert!(c.memory(|m| m.has_focus(picker)));
        key(&mut app, &c, Key::Enter, M::NONE);
        assert!(app.palette.is_none());
        assert_eq!(app.tabs.len(), 2);
        frame(&mut app, &c, vec![]);
        key(&mut app, &c, Key::F1, M::NONE);
        frame(&mut app, &c, vec![]);
        assert!(app.palette == Some(Overlay::Commands));
        assert_eq!(app.query, ">");
        key(&mut app, &c, Key::Backspace, M::NONE);
        assert!(app.palette == Some(Overlay::Files));
        assert_eq!(app.query, "");
        frame(&mut app, &c, vec![egui::Event::Text(":1".into())]);
        assert!(app.palette == Some(Overlay::GoTo));
        key(&mut app, &c, Key::Enter, M::NONE);
        assert!(app.palette.is_none());
        assert_eq!(app.tabs[1].model.text, "");
    }
    fn key(a: &mut App, c: &egui::Context, k: Key, m: M) {
        let events = [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key: k,
                physical_key: Some(k),
                pressed,
                repeat: false,
                modifiers: m,
            })
            .collect();
        frame(a, c, events);
    }
    #[test]
    fn native_shortcuts_tab_save_undo_and_key_chord_use_context_without_global_hooks() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("notes.rs");
        std::fs::write(&p, "orig").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(d.path().into()));
        app.open(p.clone());
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        key(&mut app, &ctx, Key::Tab, M::NONE);
        assert_eq!(app.tabs[0].model.text, "    orig");
        key(&mut app, &ctx, Key::S, M::COMMAND);
        assert_eq!(std::fs::read_to_string(p).unwrap(), "    orig");
        assert!(!app.tabs[0].model.doc.is_dirty());
        key(&mut app, &ctx, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.text, "orig");
        key(&mut app, &ctx, Key::K, M::COMMAND);
        key(&mut app, &ctx, Key::S, M::COMMAND);
        assert!(app.key_sheet);
        key(&mut app, &ctx, Key::Escape, M::NONE);
        assert!(!app.key_sheet);
    }
    #[test]
    fn overflowing_tabs_follow_first_last_keyboard_target() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, None);
        for _ in 0..24 {
            a.act(Action::New)
        }
        for _ in 0..40 {
            frame(&mut a, &ctx, vec![])
        }
        assert_eq!(a.current, Some(23));
        assert!(a.active_tab_visible, "last active tab must be reachable");
        key(&mut a, &ctx, Key::PageDown, M::COMMAND);
        for _ in 0..40 {
            frame(&mut a, &ctx, vec![])
        }
        assert_eq!(a.current, Some(0));
        assert!(a.active_tab_visible, "first active tab must be reachable");
    }
    #[test]
    fn two_minimap_clicks_scroll_virtual_buffer_both_directions_without_changing_caret() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("big.txt");
        std::fs::write(&file, "abcdefghijklmnopqrstuv\n".repeat(4000)).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(d.path().into()));
        app.open(file);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![])
        }
        let at = |a: &App| a.tabs[0].viewport.as_ref().unwrap().first_visible_row();
        click(&mut app, &ctx, 1040., 635.);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![])
        }
        assert!(at(&app) > 3000);
        click(&mut app, &ctx, 1040., 114.);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![])
        }
        assert!(at(&app) < 400);
        assert_eq!((app.line, app.col), (1, 1));
        assert!(!app.tabs[0].model.doc.is_dirty());
    }
    #[test]
    fn workspace_theme_resolves_native_chrome_and_manual_user_choice_survives_leaving_workspace() {
        for &id in fe_settings::THEME_IDS {
            assert!(theme_ui::Builtin::from_id(id).is_some());
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".vscode")).unwrap();
        std::fs::write(
            dir.path().join(".vscode/settings.json"),
            r#"{"workbench.colorTheme":"Light 2026"}"#,
        )
        .unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(dir.path().into()));
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.theme.selected_builtin(), Some(theme_ui::Builtin::Light2026));
        assert_eq!(
            chrome::paint_palette(&ctx).editor,
            app.theme.palette().editor
        );
        app.prefs.set_session_theme(theme_ui::Builtin::HighContrastDark.id());
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.theme.selected_builtin(), Some(theme_ui::Builtin::Light2026));
        let another = tempfile::tempdir().unwrap();
        app.folder(another.path().to_owned());
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.theme.selected_builtin(), Some(theme_ui::Builtin::HighContrastDark));
    }
    #[test]
    fn delete_line_key_removes_separate_selected_rows_as_one_undo_and_preserves_disk() {
        let f = tempfile::tempdir().unwrap();
        let path = f.path().join("main.txt");
        let source = "foo α\r\nkeep here\r\nfoo 🦀\r\nend";
        std::fs::write(&path, source).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(path.clone()));
        for _ in 0..3 {
            frame(&mut app, &c, vec![]);
        }
        key(&mut app, &c, Key::L, M::COMMAND | M::SHIFT);
        assert!(app.multi.active(&app.tabs[0]));
        key(&mut app, &c, Key::K, M::COMMAND | M::SHIFT);
        assert_eq!(app.tabs[0].model.doc.to_string(), "keep here\r\nend");
        assert_eq!(app.tabs[0].model.text, "keep here\r\nend");
        key(&mut app, &c, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.doc.to_string(), source);
        assert!(app.multi.active(&app.tabs[0]));
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    }
    #[test]
    fn marked_text_is_not_a_saved_edit_and_native_commit_over_selection_is_one_undo() {
        use egui::{Event::Ime, ImeEvent};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("source.txt");
        std::fs::write(&path, "A🙂B\r\n").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(path.clone()));
        frame(&mut app, &c, vec![]);
        app.select = Some((2, 1));
        app.focus_editor = true;
        frame(&mut app, &c, vec![]);
        let rev = app.tabs[0].model.doc.revision();
        frame(
            &mut app,
            &c,
            vec![Ime(ImeEvent::Enabled), Ime(ImeEvent::Preedit("に".into()))],
        );
        assert!(app.small_ime.active());
        assert_eq!(app.tabs[0].model.doc.revision(), rev);
        key(&mut app, &c, Key::Tab, M::NONE);
        assert_eq!(app.tabs[0].model.text, "A🙂B\r\n");
        frame(
            &mut app,
            &c,
            vec![
                Ime(ImeEvent::Disabled),
                Ime(ImeEvent::Commit("日本".into())),
                Ime(ImeEvent::Disabled),
                egui::Event::Text("日本".into()),
            ],
        );
        assert_eq!(app.tabs[0].model.text, "A日本B\r\n");
        assert!(!app.small_ime.active());
        assert_eq!(
            app.tabs[0].model.doc.last_edit().unwrap().before_revision,
            rev
        );
        key(&mut app, &c, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.text, "A🙂B\r\n");
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(editor_ops::selection(&c, &app.tabs[0]), (2, 1));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "A🙂B\r\n");
    }
    #[test]
    fn regular_editor_crosses_crlf_once_and_normalizes_only_pasted_payload() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("windows.txt");
        let source = "a\r\nb\r\nc";
        std::fs::write(&path, source).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(path.clone()));
        for _ in 0..3 {
            frame(&mut app, &c, vec![])
        }
        app.select = Some((1, 1));
        app.focus_editor = true;
        frame(&mut app, &c, vec![]);
        key(&mut app, &c, Key::ArrowRight, M::NONE);
        assert_eq!(editor_ops::selection(&c, &app.tabs[0]), (3, 3));
        key(&mut app, &c, Key::Backspace, M::NONE);
        assert_eq!(app.tabs[0].model.text, "ab\r\nc");
        key(&mut app, &c, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.text, source);
        app.select = Some((3, 4));
        frame(&mut app, &c, vec![]);
        frame(&mut app, &c, vec![egui::Event::Paste("猫\n🦀\rZ".into())]);
        assert_eq!(app.tabs[0].model.text, "a\r\n猫\r\n🦀\r\nZ\r\nc");
        key(&mut app, &c, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.text, source);
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    }
    #[test]
    fn enter_uses_same_majority_eol_in_the_widget_and_large_editor_without_rewriting_existing_lines(
    ) {
        for large in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("source.txt");
            let original = format!(
                "a\nb\r\nc\r\n{}",
                if large {
                    "xyz\r\n".repeat(15000)
                } else {
                    String::new()
                }
            );
            std::fs::write(&path, &original).unwrap();
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, Some(path.clone()));
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            app.focus_editor = true;
            app.select = Some((1, 1));
            frame(&mut app, &ctx, vec![]);
            key(&mut app, &ctx, Key::Enter, M::NONE);
            let expected = format!("a\r\n{}", &original[1..]);
            assert_eq!(app.tabs[0].model.doc.to_string(), expected);
            assert_eq!(editor_ops::selection(&ctx, &app.tabs[0]), (3, 3));
            key(&mut app, &ctx, Key::Z, M::COMMAND);
            assert_eq!(app.tabs[0].model.doc.to_string(), original);
            assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        }
    }
    #[test]
    fn native_move_and_copy_line_commands_preserve_unicode_crlf_and_one_undo_on_both_surfaces() {
        for large in [false, true] {
            let h = tempfile::tempdir().unwrap();
            let path = h.path().join("lines.txt");
            let original = format!(
                "one\r\n🦀two\r\nthree\r\n{}",
                if large {
                    "xyz\r\n".repeat(15000)
                } else {
                    String::new()
                }
            );
            std::fs::write(&path, &original).unwrap();
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, Some(path.clone()));
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(app.tabs[0].model.is_virtualized(), large);
            app.select = Some((6, 6));
            app.focus_editor = true;
            frame(&mut app, &ctx, vec![]);
            key(&mut app, &ctx, Key::ArrowUp, M::ALT);
            assert!(
                app.tabs[0]
                    .model
                    .doc
                    .to_string()
                    .starts_with("🦀two\r\none\r\nthree\r\n"),
                "Move Line Up: {}",
                app.status
            );
            key(&mut app, &ctx, Key::Z, M::COMMAND);
            assert!(!app.tabs[0].model.doc.is_dirty());
            let mods = if cfg!(target_os = "linux") {
                M::CTRL | M::ALT | M::SHIFT
            } else {
                M::ALT | M::SHIFT
            };
            key(&mut app, &ctx, Key::ArrowDown, mods);
            assert!(
                app.tabs[0]
                    .model
                    .doc
                    .to_string()
                    .starts_with("one\r\n🦀two\r\n🦀two\r\nthree\r\n"),
                "Copy Line Down: {}",
                app.status
            );
            key(&mut app, &ctx, Key::Z, M::COMMAND);
            assert_eq!(app.tabs[0].model.doc.to_string(), original);
            assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        }
    }
    #[test]
    fn native_source_line_actions_route_and_undo_without_saving() {
        // Expected bytes and coordinates come from the separately pinned
        // Code-OSS line-action fixtures. Use the actual App action dispatch,
        // not the reference adapter, and verify native Undo and disk scope.
        for (action, original, expected, coords) in [
            (Action::ReverseLines, "alice\nbob\ncharlie", "charlie\nbob\nalice", (1,1,1,1)),
            (Action::RemoveDuplicateLines, "alpha\nbeta\nbeta\nbeta\nalpha\nomicron", "alpha\nbeta\nomicron", (1,3,6,4)),
            (Action::JoinLines, "hello my dear\nworld", "hello my dear world", (1,14,1,14)),
        ] {
            let h = tempfile::tempdir().unwrap();
            let path = h.path().join("lines.txt");
            std::fs::write(&path, original).unwrap();
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, Some(path.clone()));
            for _ in 0..3 { frame(&mut app, &ctx, vec![]); }
            let (a, b, c, d) = coords;
            let doc = &app.tabs[0].model.doc;
            // The pinned oracle uses one-based line/UTF-16 column; the
            // Rust document API takes zero-based coordinates.
            app.select = Some((doc.caret_at_line_utf16(a-1,b-1),doc.caret_at_line_utf16(c-1,d-1)));
            app.focus_editor = true;
            frame(&mut app, &ctx, vec![]);
            app.act(action);
            assert_eq!(app.tabs[0].model.doc.to_string(), expected, "{}", action.id());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
            app.act(Action::Undo);
            assert_eq!(app.tabs[0].model.doc.to_string(), original);
            assert!(!app.tabs[0].model.doc.is_dirty());
        }
    }
    #[test]
    fn ordinary_selected_text_replacement_uses_one_shared_undo_and_restores_directed_selection() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("original.txt");
        let original = "a🙂🦀z";
        std::fs::write(&p, original).unwrap();
        let c = egui::Context::default();
        let mut a = App::new(&c, Some(p.clone()));
        for _ in 0..3 {
            frame(&mut a, &c, vec![])
        }
        a.select = Some((3, 1));
        a.focus_editor = true;
        frame(&mut a, &c, vec![]);
        frame(&mut a, &c, vec![egui::Event::Paste("नमस्ते".into())]);
        assert_eq!(a.tabs[0].model.text, "aनमस्तेz");
        assert!(a.tabs[0].model.doc.is_dirty());
        key(&mut a, &c, Key::Z, M::COMMAND);
        assert_eq!(a.tabs[0].model.doc.to_string(), original);
        assert!(!a.tabs[0].model.doc.is_dirty());
        assert_eq!(editor_ops::selection(&c, &a.tabs[0]), (3, 1));
        key(&mut a, &c, Key::Z, M::COMMAND | M::SHIFT);
        assert_eq!(a.tabs[0].model.text, "aनमस्तेz");
        assert_eq!(std::fs::read_to_string(p).unwrap(), original);
    }
    #[test]
    fn actual_native_select_all_occurrences_and_type_roundtrip_as_one_undo() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("matches.rs");
        std::fs::write(&file, "value value value").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(file.clone()));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        key(&mut app, &ctx, Key::L, M::COMMAND | M::SHIFT);
        assert!(
            app.multi.active(&app.tabs[0]),
            "selection command: {}",
            app.status
        );
        frame(&mut app, &ctx, vec![egui::Event::Text("é".into())]);
        assert_eq!(app.tabs[0].model.doc.to_string(), "é é é");
        assert_eq!(app.tabs[0].model.text, "é é é");
        key(&mut app, &ctx, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.doc.to_string(), "value value value");
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "value value value");
    }
    #[test]
    fn snippet_command_preserves_document_until_explicit_choice_and_outline_is_real_view() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("main.js");
        std::fs::write(&p, "let a=1;").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(p));
        frame(&mut app, &ctx, vec![]);
        app.act(Action::InsertSnippet);
        frame(&mut app, &ctx, vec![]);
        assert!(app.snippets.is_open());
        assert_eq!(app.tabs[0].model.doc.to_string(), "let a=1;");
        app.snippets.close();
        app.act(Action::FocusOutline);
        frame(&mut app, &ctx, vec![]);
        assert!(app.outline_open && app.side && app.mode == Mode::Explorer);
        assert!(!app.tabs[0].model.doc.is_dirty());
    }
    #[test]
    fn opening_an_already_dirty_file_from_another_approved_group_never_replaces_its_working_copy() {
        let parent = tempfile::tempdir().unwrap();
        let base = parent.path().canonicalize().unwrap();
        let a = base.join("a");
        let b = base.join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let draft = fe_multiroot::WorkspaceDraft::parse(
            &base.join("test.code-workspace"),
            r#"{"folders":[{"path":"a"},{"path":"b"}]}"#,
        )
        .unwrap();
        let approved = draft
            .activate(
                &draft
                    .candidates()
                    .iter()
                    .map(|x| x.id())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        let first = multiroot_ui::ActiveRoot {
            workspace: Arc::new(Workspace::open(&a).unwrap()),
            name: "A".into(),
            root_count: 2,
            id: approved.roots()[0].id(),
        };
        let second = multiroot_ui::ActiveRoot {
            workspace: Arc::new(Workspace::open(&b).unwrap()),
            name: "B".into(),
            root_count: 2,
            id: approved.roots()[1].id(),
        };
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, None);
        let path = a.join("code.rs");
        app.apply_workspace_event(multiroot_ui::Event::OpenFile {
            root: first.clone(),
            path: path.clone(),
            text: "old".into(),
            identity: (1, 42),
        });
        app.tabs[0]
            .model
            .doc
            .replace_bytes(0..3, "unsaved")
            .unwrap();
        app.apply_workspace_event(multiroot_ui::Event::ActiveRoot(second));
        assert_eq!(app.root.as_ref().unwrap().root(), b);
        app.apply_workspace_event(multiroot_ui::Event::OpenFile {
            root: first,
            path,
            text: "later disk bytes".into(),
            identity: (1, 42),
        });
        assert_eq!(app.root.as_ref().unwrap().root(), a);
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].model.doc.to_string(), "unsaved");
        assert!(app.tabs[0].model.doc.is_dirty());
    }
    #[test]
    fn upstream_grammar_reaches_actual_small_and_virtual_native_text_shapes() {
        fn colored(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Vec(v) => v.iter().any(colored),
                egui::Shape::Text(t) => {
                    let j = &t.galley.job;
                    j.text.contains(".source_probe")
                        && j.sections
                            .iter()
                            .any(|x| j.sections.iter().any(|y| x.format.color != y.format.color))
                }
                _ => false,
            }
        }
        let d = tempfile::tempdir().unwrap();
        for big in [false, true] {
            let path = d.path().join(if big { "long.css" } else { "short.css" });
            let mut source = ".source_probe { color: red; }\n".to_owned();
            // Force the virtualized surface without asking a grammar worker to
            // parse thousands of unrelated rows in this renderer regression.
            if big {
                source.push_str(&" ".repeat(model::VIRTUAL_THRESHOLD));
            }
            std::fs::write(&path, &source).unwrap();
            let ctx = egui::Context::default();
            let mut a = App::new(&ctx, None);
            a.open(path.clone());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1080., 710.),
                    )),
                    ..Default::default()
                };
                let out = ctx.run(raw, |c| a.draw(c));
                if out.shapes.iter().any(|s| colored(&s.shape)) {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "valid CSS scope colors absent from actual native editor (virtual={big})"
                );
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            assert_eq!(a.tabs[0].model.doc.to_string(), source);
            assert!(!a.tabs[0].model.doc.is_dirty());
        }
    }
    #[test]
    fn painted_line_numbers_and_gutter_click_stay_fixed_when_text_scrolls_horizontally() {
        fn label(ctx: &egui::Context, app: &mut App) -> egui::Pos2 {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1080., 710.),
                    )),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "2" => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("actual line number")
        }
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("wide.txt");
        let source = format!("{}\nsecond line\nthird", "x".repeat(1800));
        std::fs::write(&file, &source).unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(file));
        for _ in 0..2 {
            frame(&mut app, &c, vec![]);
        }
        let before = label(&c, &mut app);
        let id = app.observed_text_scroll.unwrap().0;
        let mut scroll = egui::scroll_area::State::load(&c, id).unwrap();
        scroll.offset.x = 250.;
        scroll.store(&c, id);
        let after = label(&c, &mut app);
        assert!(
            app.observed_text_scroll.unwrap().1 > 100.,
            "actual text offset"
        );
        assert!((after.x - before.x).abs() < 0.01);
        click(&mut app, &c, after.x, after.y);
        frame(&mut app, &c, vec![]);
        assert_eq!(editor_ops::selection(&c, &app.tabs[0]), (1801, 1813));
    }
    #[test]
    fn click_actual_line_number_then_expand_line_in_both_editors() {
        fn number(shape: &egui::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Vec(v) => v.iter().find_map(number),
                egui::Shape::Text(t) if t.galley.job.text == "2" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            }
        }
        let folder = tempfile::tempdir().unwrap();
        for big in [false, true] {
            let file = folder
                .path()
                .join(if big { "large.rs" } else { "small.rs" });
            let mut source = "a\nβb\nccc\n".to_owned();
            if big {
                source.push_str(&"a\n".repeat(model::VIRTUAL_THRESHOLD / 2));
            }
            std::fs::write(&file, &source).unwrap();
            let c = egui::Context::default();
            let mut app = App::new(&c, None);
            app.open(file);
            frame(&mut app, &c, vec![]);
            let out = c.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1080., 710.),
                    )),
                    ..Default::default()
                },
                |ctx| app.draw(ctx),
            );
            let at = out
                .shapes
                .iter()
                .find_map(|s| number(&s.shape))
                .expect("painted line number");
            click(&mut app, &c, at.x, at.y);
            frame(&mut app, &c, vec![]);
            assert_eq!(
                editor_ops::selection(&c, &app.tabs[0]),
                (2, 5),
                "gutter on virtual={big}"
            );
            key(&mut app, &c, Key::L, M::COMMAND);
            frame(&mut app, &c, vec![]);
            assert_eq!(
                editor_ops::selection(&c, &app.tabs[0]),
                (2, 9),
                "native expand on virtual={big}"
            );
            assert_eq!(app.tabs[0].model.doc.to_string(), source);
            assert!(!app.tabs[0].model.doc.is_dirty());
        }
    }
    #[test]
    fn real_wrap_command_changes_visual_rows_without_inserting_newlines_or_dirtying_file() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("text.txt");
        let original = format!("{}\nend", "word ".repeat(200));
        std::fs::write(&f, &original).unwrap();
        let c = egui::Context::default();
        let mut a = App::new(&c, Some(f));
        for _ in 0..2 {
            frame(&mut a, &c, vec![]);
        }
        assert_eq!(a.observed_visual_rows, 2);
        key(&mut a, &c, Key::Z, M::ALT);
        frame(&mut a, &c, vec![]);
        assert!(a.observed_visual_rows > 5);
        assert_eq!(a.tabs[0].model.doc.to_string(), original);
        assert!(!a.tabs[0].model.doc.is_dirty());
        key(&mut a, &c, Key::Z, M::ALT);
        frame(&mut a, &c, vec![]);
        assert_eq!(a.observed_visual_rows, 2);
    }
    #[test]
    fn word_navigation_changes_native_selection_in_small_and_virtual_editors_without_dirtying() {
        let d = tempfile::tempdir().unwrap();
        for n in [1, 4500] {
            let file = d.path().join(format!("sample{n}.rs"));
            std::fs::write(&file, "alpha beta gamma\n".repeat(n)).unwrap();
            let c = egui::Context::default();
            let mut a = App::new(&c, Some(file));
            for _ in 0..3 {
                frame(&mut a, &c, vec![]);
            }
            let word_modifier = if cfg!(target_os = "macos") {
                M::ALT
            } else {
                M::CTRL
            };
            key(&mut a, &c, Key::ArrowRight, word_modifier);
            frame(&mut a, &c, vec![]);
            let (start, end) = editor_ops::selection(&c, &a.tabs[0]);
            assert!(start > 0 && start == end);
            key(&mut a, &c, Key::ArrowRight, word_modifier | M::SHIFT);
            frame(&mut a, &c, vec![]);
            let (anchor, head) = editor_ops::selection(&c, &a.tabs[0]);
            assert_eq!(anchor, start);
            assert!(head > start);
            assert!(!a.tabs[0].model.doc.is_dirty());
        }
    }
    #[test]
    fn active_line_uses_theme_fill_same_gutter_in_small_and_virtual_editors_and_hides_for_selection(
    ) {
        fn collect(shape: &egui::Shape, col: C, rects: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|shape| collect(shape, col, rects)),
                egui::Shape::Rect(r)
                    if r.fill == col
                        && r.rect.width() > 180.
                        && (14.0..22.0).contains(&r.rect.height()) =>
                {
                    rects.push(r.rect)
                }
                _ => {}
            }
        }
        fn highlights(a: &mut App, c: &egui::Context) -> Vec<egui::Rect> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1080., 710.),
                )),
                ..Default::default()
            };
            let result = c.run(input, |ctx| a.draw(ctx));
            let mut v = vec![];
            for s in result.shapes {
                collect(&s.shape, a.theme.palette().line_highlight, &mut v);
            }
            v
        }
        let d = tempfile::tempdir().unwrap();
        let mut left = vec![];
        for (name, text) in [
            ("small.rs", "fn main() {}\n".repeat(4)),
            ("large.rs", "fn main() {}\n".repeat(6500)),
        ] {
            let p = d.path().join(name);
            std::fs::write(&p, text).unwrap();
            let c = egui::Context::default();
            let mut app = App::new(&c, Some(p));
            for _ in 0..3 {
                frame(&mut app, &c, vec![]);
            }
            let found = highlights(&mut app, &c);
            assert_eq!(found.len(), 1, "{name}: {found:?}");
            left.push(found[0].left());
            app.select = Some((0, 2));
            frame(&mut app, &c, vec![]);
            assert!(
                highlights(&mut app, &c).is_empty(),
                "{name}: active row remains over selection"
            );
        }
        // UI layout wrappers may add a logical point. The editor content
        // should not shift by the old 62px vs font-dependent gutter.
        assert!((left[0] - left[1]).abs() <= 2.0, "gutter origins: {left:?}");
    }
    #[test]
    fn keyboard_explorer_navigates_the_real_tree_and_opens_without_leaking_input_into_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/leaf.rs"), "inside").unwrap();
        std::fs::write(root.join("z.rs"), "unchanged").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(root.clone()));
        await_tree(&mut app, &c, Path::new(""));
        key(&mut app, &c, Key::E, M::COMMAND | M::SHIFT);
        frame(&mut app, &c, vec![]);
        let selected = |a: &App| {
            a.explorer_keys
                .selected_path(&a.tree_rows)
                .map(Path::to_owned)
        };
        assert!(app.explorer_keys.focused(&c));
        assert_eq!(selected(&app), Some(PathBuf::from("src")));
        key(&mut app, &c, Key::ArrowRight, M::NONE);
        await_tree(&mut app, &c, Path::new("src"));
        assert!(app.tree.contains_key(Path::new("src")));
        key(&mut app, &c, Key::ArrowRight, M::NONE);
        assert_eq!(selected(&app), Some(PathBuf::from("src/leaf.rs")));
        key(&mut app, &c, Key::ArrowLeft, M::NONE);
        assert_eq!(selected(&app), Some(PathBuf::from("src")));
        key(&mut app, &c, Key::ArrowLeft, M::NONE);
        frame(&mut app, &c, vec![]);
        assert!(!app.tree.contains_key(Path::new("src")));
        key(&mut app, &c, Key::End, M::NONE);
        assert_eq!(selected(&app), Some(PathBuf::from("z.rs")));
        assert!(app.tabs.is_empty());
        frame(
            &mut app,
            &c,
            vec![
                egui::Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: M::NONE,
                },
                egui::Event::Text("not an edit".into()),
                egui::Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: false,
                    repeat: false,
                    modifiers: M::NONE,
                },
            ],
        );
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(
            app.tabs[0].path.as_deref(),
            Some(root.join("z.rs").as_path())
        );
        assert_eq!(app.tabs[0].model.text, "unchanged");
        assert!(!app.tabs[0].model.doc.is_dirty());
        frame(&mut app, &c, vec![]);
        assert!(!app.explorer_keys.focused(&c));
        assert!(c.memory(|m| m.has_focus(app.focused_editor_widget().unwrap())));
    }
    #[test]
    fn explorer_root_handoff_cancels_pending_branches_and_replacement_keeps_dirty_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().canonicalize().unwrap();
        let a = parent.join("a");
        let b = parent.join("b");
        std::fs::create_dir_all(a.join("src")).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("src/previous.rs"), "prior").unwrap();
        std::fs::write(b.join("current.rs"), "saved").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(a));
        app.expand("src".into());
        assert!(app.tree_loader.is_expanded(Path::new("src")));
        app.explorer_action(&c, explorer_keys::ExplorerAction::Collapse("src".into()));
        assert!(!app.tree_loader.is_expanded(Path::new("src")));
        app.folder(b.clone());
        await_tree(&mut app, &c, Path::new(""));
        assert_eq!(app.tree_rows.len(), 1);
        assert_eq!(app.tree_rows[0].0, Path::new("current.rs"));
        app.open(b.join("current.rs"));
        app.tabs[0]
            .model
            .doc
            .replace_bytes(0..0, "unsaved ")
            .unwrap();
        app.tabs[0].model.sync_small_mirror();
        std::fs::rename(&b, parent.join("previous-b")).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(b.join("wrong.rs"), "replacement").unwrap();
        // Even before a watcher notices, actions cannot read a second
        // detached file or publish changes into the previously named root.
        std::fs::write(parent.join("previous-b/detached.rs"), "detached").unwrap();
        app.open(b.join("detached.rs"));
        assert_eq!(app.tabs.len(), 1);
        assert!(app.status.starts_with("Open refused"));
        app.save_tab_to(0, &b.join("current.rs"));
        assert!(app.status.starts_with("Save refused"));
        app.run_search(true);
        assert!(app.requested.is_none() && app.hits.is_empty());
        app.refresh();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.tree_scope_lost {
            assert!(
                std::time::Instant::now() < deadline,
                "Expected root substitution refusal"
            );
            frame(&mut app, &c, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.tree_rows.is_empty() && app.tree.is_empty());
        assert_eq!(app.tabs[0].model.text, "unsaved saved");
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(
            std::fs::read_to_string(b.join("wrong.rs")).unwrap(),
            "replacement"
        );
        assert_eq!(
            std::fs::read_to_string(parent.join("previous-b/current.rs")).unwrap(),
            "saved"
        );
    }

    #[test]
    fn explorer_uses_real_workspace_sort_preference_and_numeric_filename_order() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".vscode")).unwrap();
        std::fs::create_dir(d.path().join("adir")).unwrap();
        std::fs::write(d.path().join("thing10.rs"), "").unwrap();
        std::fs::write(d.path().join("thing2.rs"), "").unwrap();
        std::fs::write(
            d.path().join(".vscode/settings.json"),
            r#"{ "explorer.sortOrder": "filesFirst" }"#,
        )
        .unwrap();
        let c = egui::Context::default();
        let mut a = App::new(&c, Some(d.path().into()));
        await_tree(&mut a, &c, Path::new(""));
        assert_eq!(
            a.prefs.values.explorer_order,
            fe_settings::ExplorerOrder::FilesFirst
        );
        let files: Vec<_> = a
            .tree_rows
            .iter()
            .filter(|(_, _, depth)| *depth == 0)
            .map(|(name, dir, _)| (name.to_string_lossy().into_owned(), *dir))
            .collect();
        assert_eq!(files[0], ("thing2.rs".into(), false));
        assert_eq!(files[1], ("thing10.rs".into(), false));
        assert!(files.iter().skip(2).all(|(_, d)| *d));
    }
    #[test]
    fn explorer_renders_only_visible_rows_of_expanded_tree() {
        let d = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, Some(d.path().into()));
        await_tree(&mut a, &ctx, Path::new(""));
        let listing = (0..10_000)
            .map(|n| fe_workspace::Entry {
                path: format!("file-{n:05}.rs").into(),
                is_dir: false,
            })
            .collect();
        a.tree.insert(PathBuf::new(), listing);
        a.tree_changed = true;
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![])
        }
        assert_eq!(a.tree_rows.len(), 10_000);
        assert!(
            a.painted_rows > 4 && a.painted_rows < 40,
            "drawn {}",
            a.painted_rows
        );
        assert!(!a.tree_changed);
    }
    #[test]
    fn large_paste_promotes_before_layout_and_undo_preserves_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("huge.rs");
        std::fs::write(&file, "base").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Some(dir.path().into()));
        app.open(file.clone());
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![])
        }
        let big = "fn text() {}\n".repeat(250_000);
        assert!(big.len() > 2 * 1024 * 1024);
        frame(&mut app, &ctx, vec![egui::Event::Paste(big.clone())]);
        let tab = &app.tabs[0];
        assert!(tab.viewport.is_some());
        assert!(tab.model.text.is_empty());
        assert_eq!(tab.model.doc.len_bytes(), big.len() + 4);
        key(&mut app, &ctx, Key::S, M::COMMAND);
        assert_eq!(
            std::fs::metadata(&file).unwrap().len() as usize,
            big.len() + 4
        );
        key(&mut app, &ctx, Key::Z, M::COMMAND);
        assert_eq!(app.tabs[0].model.doc.to_string(), "base");
        let reopened = Tab::open(99, file).unwrap();
        assert!(reopened.viewport.is_some() && reopened.model.text.is_empty());
        assert_eq!(reopened.model.doc.len_bytes(), big.len() + 4);
    }
    #[test]
    fn registered_ids_unique() {
        let mut seen = std::collections::HashSet::new();
        for (a, _) in ACTIONS {
            assert!(seen.insert(a.id()));
        }
    }
}
