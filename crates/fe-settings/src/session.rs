//! Typed, in-memory user overrides. No profile lookup or file writes.
use super::{resolve, Diagnostic, DiagnosticKind, Kind, Layer, Settings, REGISTRY};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Float(f64),
    Integer(u64),
    Choice(String),
    Text(String),
}

impl SettingValue {
    fn json(self) -> Value {
        match self {
            Self::Bool(b) => Value::from(b),
            Self::Float(n) => Value::from(n),
            Self::Integer(n) => Value::from(n),
            Self::Choice(s) | Self::Text(s) => Value::from(s),
        }
    }
}

impl Settings {
    /// A typed value for a registry row; unsupported names have no value.
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        use SettingValue::{Bool, Choice, Float, Integer};
        Some(match key {
            "workbench.colorTheme" => Choice(self.color_theme.into()),
            "files.insertFinalNewline" => Bool(self.insert_final_newline),
            "files.trimFinalNewlines" => Bool(self.trim_final_newlines),
            "editor.fontFamily" => SettingValue::Text(self.font_family.raw().into()),
            "editor.fontWeight" => SettingValue::Text(self.font_weight.to_string()),
            "editor.mouseWheelZoom" => Bool(self.mouse_wheel_zoom),
            "workbench.editor.splitOnDragAndDrop" => Bool(self.split_on_drag_and_drop),
            "workbench.editor.openSideBySideDirection" => Choice(self.open_side_by_side_direction.as_str().into()),
            "workbench.editor.closeEmptyGroups" => Bool(self.close_empty_groups),
            "workbench.editor.splitSizing" => Choice(self.split_sizing.as_str().into()),
            "workbench.statusBar.visible" => Bool(self.status_bar_visible),
            "editor.renderLineHighlight" => Choice(self.line_highlight.as_str().into()),
            "editor.renderLineHighlightOnlyWhenFocus" => Bool(self.line_highlight_only_when_focus),
            "editor.guides.indentation" => Bool(self.guides_indentation),
            "search.searchOnType" => Bool(self.search_on_type),
            "search.searchOnTypeDebouncePeriod" => Integer(u64::from(self.search_delay_ms)),
            "editor.fontSize" => Float(f64::from(self.font_size)),
            "editor.lineHeight" => Float(self.line_height),
            "editor.tabSize" => Integer(u64::from(self.tab_size)),
            "editor.insertSpaces" => Bool(self.insert_spaces),
            "editor.detectIndentation" => Bool(self.detect_indentation),
            "editor.lineNumbers" => Choice(self.line_numbers.as_str().into()),
            "editor.wordWrap" => Choice(self.word_wrap.as_str().into()),
            "editor.wordWrapColumn" => Integer(u64::from(self.word_wrap_column)),
            "editor.minimap.enabled" => Bool(self.minimap_enabled),
            "editor.renderWhitespace" => Choice(self.render_whitespace.as_str().into()),
            "explorer.sortOrder" => Choice(self.explorer_order.as_str().into()),
            "explorer.sortOrderLexicographicOptions" => Choice(self.explorer_names.as_str().into()),
            "explorer.sortOrderReverse" => Bool(self.explorer_reverse),
            "workbench.sideBar.location" => Choice(self.side_bar_location.as_str().into()),
            _ => return None,
        })
    }
}

/// Contains only explicit overrides, not a copy of the defaults. The cached
/// JSON source is regenerated on edit, never on a renderer paint. Workspace
/// and language models still merge normally with this user layer.
#[derive(Clone, Debug)]
pub struct SessionOverrides {
    entries: Map<String, Value>,
    source: String,
    base: Settings,
}

impl Default for SessionOverrides {
    fn default() -> Self {
        Self { entries: Map::new(), source: "{}".into(), base: Settings::default() }
    }
}

impl SessionOverrides {
    pub fn json(&self) -> &str { &self.source }
    pub fn values(&self) -> &Settings { &self.base }
    pub fn has_override(&self, key: &str) -> bool { self.entries.contains_key(key) }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }

    /// Reject unsupported keys and invalid values without changing the prior
    /// user layer. Session controls use a strict typed boundary, even for
    /// settings such as line height whose JSONC reader may clamp numbers.
    pub fn set(&mut self, key: &str, value: SettingValue) -> Result<bool, &'static str> {
        let spec = REGISTRY.iter().find(|s| s.key == key).ok_or("Unsupported setting")?;
        let valid = match (spec.kind, &value) {
            (Kind::FontFamily, SettingValue::Text(s)) => super::FontFamilies::parse(s).is_some(),
            (Kind::FontWeight, SettingValue::Text(s)) => super::FontWeight::parse(s).is_some(),
            (Kind::FontWeight, SettingValue::Integer(n)) => (1..=1000).contains(n),
            (Kind::Bool, SettingValue::Bool(_)) => true,
            (Kind::Float { min, max }, SettingValue::Float(n)) => n.is_finite() && (min..=max).contains(n),
            (Kind::Integer { min, max }, SettingValue::Integer(n)) => (min..=max).contains(n),
            (Kind::Choice(options), SettingValue::Choice(s)) => options.contains(&s.as_str()),
            _ => false,
        };
        if !valid { return Err("Invalid value for this setting"); }
        let value = value.json();
        if self.entries.get(key) == Some(&value) { return Ok(false); }
        self.entries.insert(key.to_owned(), value);
        self.rebuild();
        Ok(true)
    }

    pub fn reset(&mut self, key: &str) -> bool {
        if self.entries.remove(key).is_none() { return false; }
        self.rebuild();
        true
    }

    pub fn clear(&mut self) -> bool {
        if self.entries.is_empty() { return false; }
        *self = Self::default();
        true
    }

    /// Explicit paste/import of data only: project recognized base settings
    /// into the session model. Unsupported entries and invalid values are
    /// diagnosed and excluded. Language overrides aren't imported here.
    /// Reject an invalid document, keeping the currently installed layer.
    pub fn import_jsonc(&mut self, source: &str) -> Result<Vec<Diagnostic>, &'static str> {
        let resolved = resolve(Some(source), None, None);
        if resolved.diagnostics.iter().any(|d| d.kind == DiagnosticKind::InvalidDocument) {
            return Err("Settings must be a valid bounded JSONC object");
        }
        let mut next = Self::default();
        for spec in REGISTRY {
            if resolved.origin(spec.key) == Some(Layer::User) {
                let value = resolved.values.get(spec.key).ok_or("Invalid imported setting")?;
                next.set(spec.key, value)?;
            }
        }
        *self = next;
        Ok(resolved.diagnostics)
    }

    fn rebuild(&mut self) {
        // The registry caps entry count and every supported value is bounded.
        // Serialization of the typed inert map cannot fail.
        self.source = serde_json::to_string_pretty(&self.entries).expect("typed inert settings");
        self.base = resolve(Some(&self.source), None, None).values;
    }
}
