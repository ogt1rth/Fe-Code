//! A read-only, typed subset of the Code OSS configuration model.
//!
//! Only explicitly registered editor/workbench keys can become settings;
//! configuration strings, commands, executable paths, tasks, and unknown
//! extension settings are never dispatched. See README and upstream notice.

mod fonts;
pub use fonts::{FontFamilies, FontWeight, DEFAULT_FONT_FAMILY, MAX_FONT_FAMILY_BYTES};
mod session;
mod profile;
pub use session::{SessionOverrides, SettingValue};
pub use profile::{import_profile, export_profile, ImportedProfile, read_selected_font, MAX_IMPORTED_FONT_BYTES};

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;

pub const MAX_CONFIG_BYTES: usize = 512 * 1024;
pub const MAX_DIAGNOSTICS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Default,
    User,
    Workspace,
    UserLanguage,
    WorkspaceLanguage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    InvalidDocument,
    InvalidValue,
    UnsupportedSetting,
    ReadError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub source: Layer,
    pub kind: DiagnosticKind,
    pub key: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Float { min: f64, max: f64 },
    Integer { min: u64, max: u64 },
    Choice(&'static [&'static str]),
    FontFamily,
    FontWeight,
}

#[derive(Debug, Clone, Copy)]
pub struct SettingSpec {
    pub key: &'static str,
    pub kind: Kind,
    pub language_overridable: bool,
    pub description: &'static str,
}

macro_rules! spec {
    ($key:literal, $kind:expr, $lang:expr, $desc:literal) => {
        SettingSpec {
            key: $key,
            kind: $kind,
            language_overridable: $lang,
            description: $desc,
        }
    };
}

/// Built-in IDs in the pinned theme-defaults/package.json. Extension-provided
/// colors aren't interpreted as file paths or executable data.
pub const THEME_IDS: &[&str] = &["Dark 2026","Light 2026","Dark Modern","Light Modern","Dark+","Light+","Visual Studio Dark","Visual Studio Light","Default High Contrast","Default High Contrast Light"];
// Pinned Search configuration has a true/300ms default. Values are integer
// milliseconds accepted by a signed 32-bit timer; keep worker delays bounded.
pub const DEFAULT_SEARCH_DELAY_MS: u32 = 300;
pub const MAX_SEARCH_DELAY_MS: u32 = i32::MAX as u32;

pub const REGISTRY: &[SettingSpec] = &[
    spec!("search.searchOnType", Kind::Bool, false, "Search workspace files as you type. Turn this off to submit with Enter."),
    spec!("search.searchOnTypeDebouncePeriod", Kind::Integer { min: 0, max: MAX_SEARCH_DELAY_MS as u64 }, false, "Milliseconds to wait after typing before starting Search. Broad regexes may wait longer."),
    spec!("workbench.colorTheme",Kind::Choice(THEME_IDS),false,"Built-in color theme used by the native workbench."),
    spec!("files.insertFinalNewline", Kind::Bool, true, "Insert a final newline when saving a file whose last line contains text."),
    spec!("files.trimFinalNewlines", Kind::Bool, true, "Trim empty lines after the final newline when saving a file."),
    spec!("workbench.editor.splitOnDragAndDrop", Kind::Bool, false, "Split the editor group when an editor is dropped on an edge. Use the platform split modifier to invert this behavior."),
    spec!("workbench.editor.openSideBySideDirection", Kind::Choice(&["right","down"]), false, "Direction for opening an editor to the side of the active editor."),
    spec!("workbench.editor.closeEmptyGroups", Kind::Bool, false, "Close an empty editor group after its last tab closes. Explicitly closing a group is separate."),
    spec!("workbench.editor.splitSizing", Kind::Choice(&["auto","distribute","split"]), false, "When splitting, distribute all groups, split only the active group, or distribute only if they already had equal sizes."),
    spec!("workbench.statusBar.visible", Kind::Bool, false, "Show the status bar at the bottom of the workbench."),
    spec!("editor.fontFamily", Kind::FontFamily, true, "Ordered editor font family names, separated by commas. Unavailable names fall back to the next family."),
    spec!("editor.fontWeight", Kind::FontWeight, true, "Editor font weight: normal, bold, or 1 to 1000. Uses the nearest installed native face."),
    spec!("editor.mouseWheelZoom", Kind::Bool, true, "Zoom the editor font when scrolling over an editor with Control or, on macOS, Command."),
    spec!("editor.renderLineHighlight", Kind::Choice(&["none", "gutter", "line", "all"]), true, "Highlight the current line in the text area, gutter, both, or neither."),
    spec!("editor.renderLineHighlightOnlyWhenFocus", Kind::Bool, true, "Show the current line highlight only while the editor is focused."),
    spec!("editor.guides.indentation",Kind::Bool,true,"Render leading indentation guides."),
    spec!("editor.fontSize", Kind::Float { min: 6.0, max: 100.0 }, true, "Editor text size in logical pixels."),
    spec!("editor.lineHeight", Kind::Float { min: 0.0, max: 150.0 }, true, "Line height: 0 is automatic, positive values below 8 multiply font size, and values from 8 are logical pixels."),
    spec!("editor.tabSize", Kind::Integer { min: 1, max: 100 }, true, "Width of a tab in space columns."),
    spec!("editor.insertSpaces", Kind::Bool, true, "Insert spaces rather than tab characters."),
    spec!("editor.detectIndentation", Kind::Bool, true, "Request indentation detection on file open."),
    spec!("editor.lineNumbers", Kind::Choice(&["off", "on", "relative", "interval"]), true, "Line number display mode."),
    spec!("editor.wordWrap", Kind::Choice(&["off", "on", "wordWrapColumn", "bounded"]), true, "Line wrap mode."),
    spec!("editor.wordWrapColumn", Kind::Integer { min: 1, max: u16::MAX as u64 }, true, "Column requested for column-based wrapping."),
    spec!("editor.minimap.enabled", Kind::Bool, true, "Request a minimap."),
    spec!("editor.renderWhitespace", Kind::Choice(&["none", "boundary", "selection", "trailing", "all"]), true, "Whitespace marker display mode."),
    spec!("explorer.sortOrder", Kind::Choice(&["default","mixed","filesFirst","type"]),false,"Explorer grouping order; modified and nesting need additional metadata."),
    spec!("explorer.sortOrderLexicographicOptions",Kind::Choice(&["default","upper","lower","unicode"]),false,"Explorer filename ordering."),
    spec!("explorer.sortOrderReverse",Kind::Bool,false,"Reverse Explorer sorting."),
    spec!("workbench.sideBar.location", Kind::Choice(&["left", "right"]), false, "Primary side bar location."),
];

macro_rules! choices {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $value),+ }
            }
            fn parse(s: &str) -> Option<Self> {
                match s { $($value => Some(Self::$variant)),+, _ => None }
            }
        }
    };
}

choices!(LineHighlight { None => "none", Gutter => "gutter", Line => "line", All => "all" });
choices!(LineNumbers { Off => "off", On => "on", Relative => "relative", Interval => "interval" });
choices!(WordWrap { Off => "off", On => "on", WordWrapColumn => "wordWrapColumn", Bounded => "bounded" });
choices!(RenderWhitespace { None => "none", Boundary => "boundary", Selection => "selection", Trailing => "trailing", All => "all" });
choices!(ExplorerOrder { Default => "default", Mixed => "mixed", FilesFirst => "filesFirst", Type => "type" });
choices!(ExplorerNames { Default => "default", Upper => "upper", Lower => "lower", Unicode => "unicode" });
choices!(SideBySideDirection { Right => "right", Down => "down" });
choices!(SplitSizing { Auto => "auto", Distribute => "distribute", Split => "split" });
choices!(SideBarLocation { Left => "left", Right => "right" });

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub search_on_type: bool,
    pub search_delay_ms: u32,
    pub insert_final_newline: bool,
    pub trim_final_newlines: bool,
    pub font_family: FontFamilies,
    pub font_weight: FontWeight,
    pub mouse_wheel_zoom: bool,
    pub split_on_drag_and_drop: bool,
    pub open_side_by_side_direction: SideBySideDirection,
    pub close_empty_groups: bool,
    pub split_sizing: SplitSizing,
    pub status_bar_visible: bool,
    pub line_highlight: LineHighlight,
    pub line_highlight_only_when_focus: bool,
    pub guides_indentation:bool,
    pub font_size: f32,
    /// Raw Code-OSS editor.lineHeight; retain f64 precision at the 8px boundary.
    pub line_height: f64,
    pub tab_size: u8,
    pub insert_spaces: bool,
    pub detect_indentation: bool,
    pub line_numbers: LineNumbers,
    pub word_wrap: WordWrap,
    pub word_wrap_column: u16,
    pub minimap_enabled: bool,
    pub render_whitespace: RenderWhitespace,
    pub color_theme: &'static str,
    pub explorer_order:ExplorerOrder,
    pub explorer_names:ExplorerNames,
    pub explorer_reverse:bool,
    pub side_bar_location: SideBarLocation,
}

impl Default for Settings {
    fn default() -> Self {
        // Defaults adapted from Code OSS's editorOptions, fontInfo,
        // textModelDefaults, and workbench configuration registration.
        Self {
            search_on_type: true,
            search_delay_ms: DEFAULT_SEARCH_DELAY_MS,
            insert_final_newline: false,
            trim_final_newlines: false,
            font_family: FontFamilies::default(),
            font_weight: FontWeight::Normal,
            mouse_wheel_zoom: false,
            split_on_drag_and_drop: true,
            open_side_by_side_direction: SideBySideDirection::Right,
            close_empty_groups: true,
            split_sizing: SplitSizing::Auto,
            status_bar_visible: true,
            line_highlight: LineHighlight::Line,
            line_highlight_only_when_focus: false,
            guides_indentation:true,
            font_size: if cfg!(target_os = "macos") { 12.0 } else { 14.0 },
            line_height: 0.0,
            tab_size: 4,
            insert_spaces: true,
            detect_indentation: true,
            line_numbers: LineNumbers::On,
            word_wrap: WordWrap::Off,
            word_wrap_column: 80,
            minimap_enabled: true,
            render_whitespace: RenderWhitespace::Selection,
            color_theme:"Dark 2026", explorer_order:ExplorerOrder::Default, explorer_names:ExplorerNames::Default, explorer_reverse:false,
            side_bar_location: SideBarLocation::Left,
        }
    }
}

impl Settings {
    /// Code OSS currentLineHighlight.ts gates gutter and content independently.
    /// A text selection suppresses the content overlay, not the margin overlay.
    pub fn current_line_regions(&self, focused: bool, selection_empty: bool) -> (bool, bool) {
        if self.line_highlight_only_when_focus && !focused { return (false, false); }
        (matches!(self.line_highlight, LineHighlight::Gutter | LineHighlight::All),
         selection_empty && matches!(self.line_highlight, LineHighlight::Line | LineHighlight::All))
    }

    /// Logical row height before device-pixel quantization. Ported from the
    /// pinned Code-OSS editorOptions.ts EditorLineHeight and fontInfo.ts
    /// BareFontInfo._create (Microsoft Corporation, MIT, UPSTREAM-LICENSE.txt).
    pub fn computed_line_height(&self) -> f32 {
        self.computed_line_height_for(cfg!(target_os = "macos"))
    }

    /// Exposes the platform decision to tests without pretending that one
    /// host actually ran the other operating system's native renderer.
    pub fn computed_line_height_for(&self, macos: bool) -> f32 {
        let font = if self.font_size.is_finite() && self.font_size > 0. {
            f64::from(self.font_size)
        } else if macos { 12. } else { 14. };
        let raw = if self.line_height.is_finite() { self.line_height.clamp(0., 150.) } else { 0. };
        let height = if raw == 0. {
            font * if macos { 1.5 } else { 1.35 }
        } else if raw < 8. {
            font * raw
        } else {
            raw
        };
        height.round().max(8.) as f32
    }

    /// Both native egui renderers use epaint's round-to-device-pixel rule
    /// for the same logical row height; no independent virtual approximation.
    pub fn native_line_height(&self, pixels_per_point: f32) -> f32 {
        let logical = self.computed_line_height();
        if !pixels_per_point.is_finite() || pixels_per_point <= 0. {
            return logical;
        }
        let native = (logical * pixels_per_point).round().max(1.) / pixels_per_point;
        if native.is_finite() && native > 0. { native } else { logical }
    }

    /// Export only known, inert, typed settings; never export unknown JSON.
    pub fn as_json(&self) -> Value {
        serde_json::json!({
            "search.searchOnType": self.search_on_type,
            "search.searchOnTypeDebouncePeriod": self.search_delay_ms,
            "files.insertFinalNewline": self.insert_final_newline,
            "files.trimFinalNewlines": self.trim_final_newlines,
            "editor.fontFamily": self.font_family.raw(),
            "editor.fontWeight": self.font_weight.to_string(),
            "editor.mouseWheelZoom": self.mouse_wheel_zoom,
            "workbench.editor.splitOnDragAndDrop": self.split_on_drag_and_drop,
            "workbench.editor.openSideBySideDirection": self.open_side_by_side_direction.as_str(),
            "workbench.editor.closeEmptyGroups": self.close_empty_groups,
            "workbench.editor.splitSizing": self.split_sizing.as_str(),
            "workbench.statusBar.visible": self.status_bar_visible,
            "editor.renderLineHighlight": self.line_highlight.as_str(),
            "editor.renderLineHighlightOnlyWhenFocus": self.line_highlight_only_when_focus,
            "editor.guides.indentation":self.guides_indentation,
            "editor.fontSize": self.font_size,
            "editor.lineHeight": self.line_height,
            "editor.tabSize": self.tab_size,
            "editor.insertSpaces": self.insert_spaces,
            "editor.detectIndentation": self.detect_indentation,
            "editor.lineNumbers": self.line_numbers.as_str(),
            "editor.wordWrap": self.word_wrap.as_str(),
            "editor.wordWrapColumn": self.word_wrap_column,
            "editor.minimap.enabled": self.minimap_enabled,
            "editor.renderWhitespace": self.render_whitespace.as_str(),
            "workbench.colorTheme":self.color_theme,
            "explorer.sortOrder":self.explorer_order.as_str(),
            "explorer.sortOrderLexicographicOptions":self.explorer_names.as_str(),
            "explorer.sortOrderReverse":self.explorer_reverse,
            "workbench.sideBar.location": self.side_bar_location.as_str()
        })
    }

    fn apply(&mut self, assignment: &Assignment) {
        let v = &assignment.value;
        match assignment.key {
            "files.insertFinalNewline" => self.insert_final_newline = v.as_bool().unwrap(),
            "files.trimFinalNewlines" => self.trim_final_newlines = v.as_bool().unwrap(),
            "editor.fontFamily" => self.font_family=FontFamilies::parse(v.as_str().unwrap()).unwrap(),
            "editor.fontWeight" => self.font_weight=FontWeight::json(v).unwrap(),
            "editor.mouseWheelZoom" => self.mouse_wheel_zoom = v.as_bool().unwrap(),
            "workbench.editor.splitOnDragAndDrop" => self.split_on_drag_and_drop = v.as_bool().unwrap(),
            "workbench.editor.openSideBySideDirection" => self.open_side_by_side_direction = SideBySideDirection::parse(v.as_str().unwrap()).unwrap(),
            "workbench.editor.closeEmptyGroups" => self.close_empty_groups = v.as_bool().unwrap(),
            "workbench.editor.splitSizing" => self.split_sizing = SplitSizing::parse(v.as_str().unwrap()).unwrap(),
            "workbench.statusBar.visible" => self.status_bar_visible = v.as_bool().unwrap(),
            "editor.renderLineHighlight" => self.line_highlight = LineHighlight::parse(v.as_str().unwrap()).unwrap(),
            "editor.renderLineHighlightOnlyWhenFocus" => self.line_highlight_only_when_focus = v.as_bool().unwrap(),
            "editor.guides.indentation"=>self.guides_indentation=v.as_bool().unwrap(),
            "search.searchOnType" => self.search_on_type = v.as_bool().unwrap(),
            "search.searchOnTypeDebouncePeriod" => self.search_delay_ms = v.as_u64().unwrap() as u32,
            "editor.fontSize" => self.font_size = v.as_f64().unwrap() as f32,
            "editor.lineHeight" => self.line_height = v.as_f64().unwrap(),
            "editor.tabSize" => self.tab_size = v.as_u64().unwrap() as u8,
            "editor.insertSpaces" => self.insert_spaces = v.as_bool().unwrap(),
            "editor.detectIndentation" => self.detect_indentation = v.as_bool().unwrap(),
            "editor.lineNumbers" => self.line_numbers = LineNumbers::parse(v.as_str().unwrap()).unwrap(),
            "editor.wordWrap" => self.word_wrap = WordWrap::parse(v.as_str().unwrap()).unwrap(),
            "editor.wordWrapColumn" => self.word_wrap_column = v.as_u64().unwrap() as u16,
            "editor.minimap.enabled" => self.minimap_enabled = v.as_bool().unwrap(),
            "editor.renderWhitespace" => self.render_whitespace = RenderWhitespace::parse(v.as_str().unwrap()).unwrap(),
            "workbench.colorTheme" => self.color_theme=THEME_IDS.iter().copied().find(|id|Some(*id)==v.as_str()).expect("validated theme id"),
            "explorer.sortOrder" => self.explorer_order=ExplorerOrder::parse(v.as_str().unwrap()).unwrap(),
            "explorer.sortOrderLexicographicOptions"=>self.explorer_names=ExplorerNames::parse(v.as_str().unwrap()).unwrap(),
            "explorer.sortOrderReverse"=>self.explorer_reverse=v.as_bool().unwrap(),
            "workbench.sideBar.location" => self.side_bar_location = SideBarLocation::parse(v.as_str().unwrap()).unwrap(),
            _ => unreachable!("assignments are validated against the registry"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedSettings {
    pub values: Settings,
    pub diagnostics: Vec<Diagnostic>,
    /// Number of warnings/errors beyond the diagnostic display budget.
    pub additional_diagnostics: usize,
    origins: BTreeMap<&'static str, Layer>,
}

impl Default for ResolvedSettings {
    fn default() -> Self {
        Self {
            values: Settings::default(),
            diagnostics: Vec::new(),
            additional_diagnostics: 0,
            origins: REGISTRY.iter().map(|s| (s.key, Layer::Default)).collect(),
        }
    }
}

impl ResolvedSettings {
    pub fn origin(&self, key: &str) -> Option<Layer> {
        self.origins.get(key).copied()
    }

    fn diagnostic(&mut self, source: Layer, kind: DiagnosticKind, key: Option<&str>, message: impl Into<String>) {
        if self.diagnostics.len() >= MAX_DIAGNOSTICS {
            self.additional_diagnostics += 1;
        } else {
            self.diagnostics.push(Diagnostic {
                source,
                kind,
                // Do not retain arbitrary large/secret-bearing unknown values.
                key: key.map(|k| k.chars().take(160).collect()),
                message: message.into(),
            });
        }
    }

    fn apply(&mut self, assignments: &[Assignment]) {
        for assignment in assignments {
            self.values.apply(assignment);
            self.origins.insert(assignment.key, assignment.source);
        }
    }
}

#[derive(Clone)]
struct Assignment {
    key: &'static str,
    value: Value,
    source: Layer,
}

#[derive(Default)]
struct ParsedLayer {
    base: Vec<Assignment>,
    groups: Vec<Group>,
}

struct Group {
    identifiers: Vec<String>,
    assignments: Vec<Assignment>,
}

/// Resolve configuration from JSONC strings without reading or writing any files.
/// Malformed documents are discarded as a whole; malformed known values are
/// rejected individually, retaining the lower valid layer. Base layer values
/// merge first; applicable language overrides are then applied.
pub fn resolve(user: Option<&str>, workspace: Option<&str>, language: Option<&str>) -> ResolvedSettings {
    let mut out = ResolvedSettings::default();
    merge_inputs(&mut out, user, workspace, language);
    out
}

fn merge_inputs(out: &mut ResolvedSettings, user: Option<&str>, workspace: Option<&str>, language: Option<&str>) {
    let user = user.map(|s| parse_layer(out, s, Layer::User)).unwrap_or_default();
    let workspace = workspace.map(|s| parse_layer(out, s, Layer::Workspace)).unwrap_or_default();
    out.apply(&user.base);
    out.apply(&workspace.base);
    let Some(language) = language else { return };
    // Adapted Code OSS merge/override specificity: merge equal identifier lists;
    // multi-language groups keep their insertion order; the matching
    // single-language group is applied last even over a broader group.
    let mut groups: Vec<Group> = user.groups;
    for group in workspace.groups {
        if let Some(existing) = groups.iter_mut().find(|g| g.identifiers == group.identifiers) {
            existing.assignments.extend(group.assignments);
        } else {
            groups.push(group);
        }
    }
    for group in &groups {
        if group.identifiers.len() > 1 && group.identifiers.iter().any(|id| id == language) {
            out.apply(&group.assignments);
        }
    }
    for group in &groups {
        if group.identifiers.len() == 1 && group.identifiers[0] == language {
            out.apply(&group.assignments);
        }
    }
}

fn parse_layer(out: &mut ResolvedSettings, text: &str, source: Layer) -> ParsedLayer {
    let object = match parse_jsonc(text) {
        Ok(Value::Object(object)) => object,
        Ok(_) => {
            out.diagnostic(source, DiagnosticKind::InvalidDocument, None, "Settings must be a JSON object.");
            return ParsedLayer::default();
        }
        Err(err) => {
            out.diagnostic(source, DiagnosticKind::InvalidDocument, None, err);
            return ParsedLayer::default();
        }
    };
    let mut layer = ParsedLayer::default();
    for (key, value) in object {
        if key.starts_with('[') {
            let Some(identifiers) = parse_identifiers(&key) else {
                out.diagnostic(source, DiagnosticKind::InvalidValue, Some(&key), "Invalid language override selector.");
                continue;
            };
            let Value::Object(settings) = value else {
                out.diagnostic(source, DiagnosticKind::InvalidValue, Some(&key), "Language override must be an object.");
                continue;
            };
            let language_source = if source == Layer::User { Layer::UserLanguage } else { Layer::WorkspaceLanguage };
            let mut assignments = Vec::new();
            parse_object(out, &settings, "", language_source, &mut assignments);
            if let Some(existing) = layer.groups.iter_mut().find(|g| g.identifiers == identifiers) {
                existing.assignments.extend(assignments);
            } else {
                layer.groups.push(Group { identifiers, assignments });
            }
        } else {
            parse_key(out, &key, &value, source, &mut layer.base);
        }
    }
    layer
}

fn parse_identifiers(mut key: &str) -> Option<Vec<String>> {
    let mut ids = Vec::new();
    while let Some(rest) = key.strip_prefix('[') {
        let close = rest.find(']')?;
        let id = rest[..close].trim();
        if id.is_empty() || id.len() > 128 || id.contains('[') || id.chars().any(char::is_control) {
            return None;
        }
        if !ids.iter().any(|x| x == id) {
            ids.push(id.to_owned());
        }
        key = &rest[close + 1..];
        if ids.len() > 32 {
            return None;
        }
    }
    (!ids.is_empty() && key.is_empty()).then_some(ids)
}

fn parse_object(out: &mut ResolvedSettings, settings: &Map<String, Value>, prefix: &str, source: Layer, assignments: &mut Vec<Assignment>) {
    for (key, value) in settings {
        let full = format!("{prefix}{key}");
        parse_key(out, &full, value, source, assignments);
    }
}

fn parse_key(out: &mut ResolvedSettings, key: &str, value: &Value, source: Layer, assignments: &mut Vec<Assignment>) {
    let Some(spec) = REGISTRY.iter().find(|spec| spec.key == key) else {
        // Accept a nested dictionary only if at least one known setting lies
        // below its exact prefix; never recursively inspect arbitrary objects.
        let prefix = format!("{key}.");
        if REGISTRY.iter().any(|s| s.key.starts_with(&prefix)) {
            if let Value::Object(nested) = value {
                parse_object(out, nested, &prefix, source, assignments);
                return;
            }
        }
        out.diagnostic(source, DiagnosticKind::UnsupportedSetting, Some(key), "Setting is not part of the current Fe Code registry.");
        return;
    };
    if matches!(source, Layer::UserLanguage | Layer::WorkspaceLanguage) && !spec.language_overridable {
        out.diagnostic(source, DiagnosticKind::InvalidValue, Some(key), "This setting does not support a language override.");
        return;
    }
    // EditorLineHeight's pinned validator clamps numeric input to 0..150.
    // Retain Fe's explicit typed JSON boundary (no JavaScript string coercion)
    // and diagnose out-of-schema numbers while honoring numeric clamping.
    if spec.key == "editor.lineHeight" {
        if let Some(number) = value.as_f64().filter(|n| n.is_finite()) {
            let clamped = number.clamp(0., 150.);
            if clamped != number {
                out.diagnostic(source, DiagnosticKind::InvalidValue, Some(key), "Numeric line height clamped to the registered 0..150 range.");
            }
            assignments.push(Assignment { key: spec.key, value: Value::from(clamped), source });
            return;
        }
    }
    if key == "editor.fontWeight" {
        // Pinned clampedInt clamps first, then truncates toward zero. A typed
        // session control still refuses values outside the published schema.
        if let Some(raw)=value.as_f64().filter(|n|n.is_finite()) {
            let numeric=raw.clamp(1.,1000.).trunc() as u64;
            if !(1.0..=1000.).contains(&raw) {
                out.diagnostic(source, DiagnosticKind::InvalidValue, Some(key), "Numeric font weight clamped to the registered 1..1000 range.");
            }
            assignments.push(Assignment{key:spec.key,value:Value::from(numeric),source});
            return;
        }
    }
    let valid = match spec.kind {
        Kind::FontFamily => value.as_str().and_then(FontFamilies::parse).is_some(),
        Kind::FontWeight => FontWeight::json(value).is_some(),
        Kind::Bool => value.is_boolean(),
        Kind::Float { min, max } => value.as_f64().is_some_and(|n| n.is_finite() && (min..=max).contains(&n)),
        Kind::Integer { min, max } => value.as_u64().is_some_and(|n| (min..=max).contains(&n)),
        Kind::Choice(choices) => value.as_str().is_some_and(|s| choices.contains(&s)),
    };
    if !valid {
        out.diagnostic(source, DiagnosticKind::InvalidValue, Some(key), format!("Expected {:?}; retained the lower valid value.", spec.kind));
        return;
    }
    assignments.push(Assignment { key: spec.key, value: value.clone(), source });
}

/// Parse UTF-8 JSONC: line/block comments and trailing commas are accepted.
/// Comments/commas are replaced with spaces rather than removed, retaining
/// original byte and line positions for serde_json syntax errors.
pub fn parse_jsonc(text: &str) -> Result<Value, String> {
    if text.len() > MAX_CONFIG_BYTES {
        return Err(format!("Settings exceed {MAX_CONFIG_BYTES} bytes."));
    }
    let mut data = text.as_bytes().to_vec();
    if data.starts_with(b"\xef\xbb\xbf") {
        data[..3].fill(b' ');
    }
    let mut quoted = false;
    let mut i = 0;
    while i < data.len() {
        match (quoted, data[i], data.get(i + 1).copied()) {
            (true, b'\\', _) => i = (i + 2).min(data.len()),
            (true, b'"', _) => { quoted = false; i += 1; }
            (true, _, _) => i += 1,
            (false, b'"', _) => { quoted = true; i += 1; }
            (false, b'/', Some(b'/')) => {
                while i < data.len() && !matches!(data[i], b'\n' | b'\r') {
                    data[i] = b' ';
                    i += 1;
                }
            }
            (false, b'/', Some(b'*')) => {
                let start = i;
                data[i] = b' ';
                data[i + 1] = b' ';
                i += 2;
                loop {
                    if i >= data.len() {
                        return Err(format!("Unterminated block comment at byte {start}."));
                    }
                    if data[i] == b'*' && data.get(i + 1) == Some(&b'/') {
                        data[i] = b' ';
                        data[i + 1] = b' ';
                        i += 2;
                        break;
                    }
                    if !matches!(data[i], b'\n' | b'\r') { data[i] = b' '; }
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    let mut previous = None;
    quoted = false;
    i = 0;
    while i < data.len() {
        let c = data[i];
        if quoted {
            if c == b'\\' {
                i = (i + 2).min(data.len());
                continue;
            }
            if c == b'"' { quoted = false; previous = Some(c); }
        } else if c == b'"' {
            quoted = true;
        } else if c == b',' {
            let next = data[i + 1..].iter().copied().find(|b| !b.is_ascii_whitespace());
            if previous.is_some_and(|p| !matches!(p, b'[' | b'{' | b',' | b':'))
                && next.is_some_and(|n| matches!(n, b']' | b'}'))
            {
                data[i] = b' ';
            }
            previous = Some(c);
        } else if !c.is_ascii_whitespace() {
            previous = Some(c);
        }
        i += 1;
    }
    serde_json::from_slice(&data).map_err(|err| format!("Invalid JSONC at line {}, column {}: {}", err.line(), err.column(), err))
}

/// Load only the paths given by the caller: an optional explicit Fe Code user
/// settings file, and `.vscode/settings.json` beneath the selected workspace.
/// Missing files are normal. No global directory search or configuration writes.
pub fn load(user_file: Option<&Path>, workspace_root: Option<&Path>, language: Option<&str>) -> ResolvedSettings {
    let mut out = ResolvedSettings::default();
    let user = user_file.and_then(|path| report_read(&mut out, Layer::User, read_user(path)));
    let workspace = workspace_root.and_then(|root| report_read(&mut out, Layer::Workspace, read_workspace(root)));
    merge_inputs(&mut out, user.as_deref(), workspace.as_deref(), language);
    out
}

fn report_read(out: &mut ResolvedSettings, source: Layer, read: io::Result<Option<String>>) -> Option<String> {
    match read {
        Ok(text) => text,
        Err(err) => {
            out.diagnostic(source, DiagnosticKind::ReadError, None, format!("Could not read settings: {err}"));
            None
        }
    }
}

fn read_regular(file: std::fs::File) -> io::Result<Option<String>> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Settings must be a regular file."));
    }
    if meta.len() > MAX_CONFIG_BYTES as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Settings file exceeds size limit."));
    }
    let mut data = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64).read_to_end(&mut data)?;
    if data.len() > MAX_CONFIG_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Settings file exceeds size limit."));
    }
    String::from_utf8(data).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Settings file is not UTF-8."))
}

#[cfg(unix)]
fn read_user(path: &Path) -> io::Result<Option<String>> {
    use rustix::fs::{open, Mode, OFlags};
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "Settings must be a regular non-symlink file.")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    }
    let fd = match open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()) {
        Ok(fd) => fd,
        Err(err) if err == rustix::io::Errno::NOENT => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    read_regular(fd.into())
}

#[cfg(unix)]
fn read_workspace(root: &Path) -> io::Result<Option<String>> {
    use rustix::fs::{open, openat, statat, AtFlags, FileType, Mode, OFlags};
    let root = open(root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    let dir = match openat(&root, ".vscode", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()) {
        Ok(fd) => fd,
        Err(err) if err == rustix::io::Errno::NOENT => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    match statat(&dir, "settings.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(meta) if FileType::from_raw_mode(meta.st_mode) == FileType::RegularFile => {}
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "Settings must be a regular non-symlink file.")),
        Err(err) if err == rustix::io::Errno::NOENT => return Ok(None),
        Err(err) => return Err(err.into()),
    }
    let file = match openat(&dir, "settings.json", OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()) {
        Ok(fd) => fd,
        Err(err) if err == rustix::io::Errno::NOENT => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    read_regular(file.into())
}

#[cfg(not(unix))]
fn read_user(path: &Path) -> io::Result<Option<String>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Settings must be a regular non-symlink file."));
    }
    read_regular(std::fs::File::open(path)?)
}

#[cfg(not(unix))]
fn read_workspace(root: &Path) -> io::Result<Option<String>> {
    let dir = root.join(".vscode");
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => read_user(&dir.join("settings.json")),
        Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidInput, ".vscode must be a regular directory.")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}
