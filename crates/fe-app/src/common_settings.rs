//! Pinned settingsLayout.ts COMMONLY_USED_SETTINGS. Only implemented registry
//! entries appear. Never advertise a control simply because upstream lists it.
use fe_settings::SettingSpec;
const PINNED: &[&str] = &[
    "editor.fontSize", "editor.formatOnSave", "files.autoSave",
    "GitHub.copilot-chat.manageExtension", "editor.defaultFormatter",
    "editor.fontFamily", "editor.wordWrap", "chat.agent.maxRequests",
    "files.exclude", "workbench.colorTheme", "editor.tabSize",
    "editor.mouseWheelZoom", "editor.formatOnPaste",
];
pub(super) fn specs() -> impl Iterator<Item=&'static SettingSpec> {
    PINNED.iter().filter_map(|id| fe_settings::REGISTRY.iter().find(|spec| spec.key == *id))
}
