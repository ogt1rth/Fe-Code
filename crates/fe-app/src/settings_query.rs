//! Adapted from Code OSS settingsTreeModels.ts parseQuery/matchesAnyId.
//! One parse per (already 128-character bounded) search field, not per row.
use fe_settings::SettingSpec;

#[derive(Default)]
pub(super) struct SettingsQuery {
    modified: bool,
    ids: Vec<String>,
    words: Vec<String>,
}

impl SettingsQuery {
    pub(super) fn empty(&self) -> bool { !self.modified && self.ids.is_empty() && self.words.is_empty() }
    pub(super) fn parse(input: &str) -> Self {
        let mut result = Self::default();
        let mut token = String::new();
        let mut quoted = false;
        for ch in input.chars().chain(std::iter::once(' ')) {
            if ch == '"' { quoted = !quoted; }
            else if ch.is_whitespace() && !quoted { result.add(&token); token.clear(); }
            else { token.push(ch); }
        }
        if !token.is_empty() { result.add(token.trim()); }
        result
    }
    fn add(&mut self, token: &str) {
        if token == "@modified" { self.modified = true; }
        else if let Some(ids) = token.strip_prefix("@id:") {
            self.ids.extend(ids.split(',').map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned));
        } else {
            self.words.extend(token.split_whitespace().map(str::to_ascii_lowercase));
        }
    }
    pub(super) fn matches(&self, spec: &SettingSpec, modified: bool) -> bool {
        if self.modified && !modified { return false; }
        if !self.ids.is_empty() && !self.ids.iter().any(|id| id == spec.key || id.strip_suffix('*').is_some_and(|prefix| spec.key.starts_with(prefix))) { return false; }
        self.words.is_empty() || {
            let key = spec.key.to_ascii_lowercase();
            let desc = spec.description.to_ascii_lowercase();
            self.words.iter().all(|t| key.contains(t) || desc.contains(t))
        }
    }
}

#[test]
fn ids_are_an_exact_or_wildcard_union_intersected_with_scope_and_text() {
    let spec = fe_settings::REGISTRY.iter().find(|s| s.key == "editor.renderLineHighlight").unwrap();
    assert!(SettingsQuery::parse(r#"@id:"workbench.*, editor.renderLineHighlight" @modified HIGHLIGHT"#).matches(spec, true));
    assert!(SettingsQuery::parse("@id:editor.render* @id:editor.fontSize").matches(spec, false));
    assert!(!SettingsQuery::parse("@id:editor.render").matches(spec, true));
    assert!(!SettingsQuery::parse("@id:editor.render* @modified").matches(spec, false));
    assert!(!SettingsQuery::parse("@id:editor.render* tab").matches(spec, true));
}
