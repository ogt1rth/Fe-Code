//! App-local Code-OSS command dispatch. OS key events are consumed only when
//! the resolver matches the current native workbench context; no global hooks.
use super::*;
use fe_keybindings::{Binding, Chord, ChordState, Context, Resolution, Resolver};
#[path = "extension_keys.rs"]
mod extension_keys;
#[path = "keybindings_ui.rs"]
mod keybindings_ui;
pub struct Keys {
    installed_navigation: Option<String>,
    navigation_origin: Option<String>,
    shortcut_rows: std::cell::OnceCell<Vec<keybindings_ui::ShortcutRow>>,
    resolver: Resolver,
    labels: std::collections::HashMap<&'static str, String>,
    chord: ChordState,
    since: f64,
}
fn default_bindings() -> Vec<Binding> {
    let main = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let mut v = Vec::new();
    let mut push = |key: &str, id: &str, when: &str| {
        v.push(
            Binding::new(&key.replace("main", main), id, when).expect("valid builtin keybinding"),
        )
    };
    if cfg!(target_os = "macos") {
        push("ctrl+j", Action::JoinLines.id(), "editorTextFocus && !inQuickOpen");
    }
    for (k, a, ctx) in [
        (
            "alt+z",
            Action::ToggleWrap,
            "editorTextFocus && !inQuickOpen",
        ),
        (
            "main+l",
            Action::ExpandLine,
            "editorTextFocus && !inQuickOpen",
        ),
        (
            "main+shift+k",
            Action::DeleteLines,
            "editorTextFocus && !inQuickOpen",
        ),
        ("ctrl+g", Action::GoTo, "editorVisible && !inQuickOpen"),
        ("main+shift+o", Action::GoToSymbol, "editorVisible"),
        ("f12", Action::GoToDefinition, "editorTextFocus && !inQuickOpen"),
        (if cfg!(target_os="linux") {"main+shift+f10"}else{"alt+f12"}, Action::PeekDefinition, "editorTextFocus && !inQuickOpen"),
        ("shift+f12", Action::GoToReferences, "editorTextFocus && !inQuickOpen"),
        ("main+f12", Action::GoToImplementation, "editorTextFocus && !inQuickOpen"),
        ("ctrl+space", Action::TriggerSuggest, "editorTextFocus && !inQuickOpen"),
        ("main+k main+i", Action::ShowHover, "editorTextFocus && !inQuickOpen"),
        ("main+shift+space", Action::TriggerParameterHints, "editorTextFocus && !inQuickOpen"),
        ("alt+f8", Action::NextMarker, "editorTextFocus && !inQuickOpen"),
        ("shift+alt+f8", Action::PrevMarker, "editorTextFocus && !inQuickOpen"),
        ("f2", Action::RenameSymbol, "editorTextFocus && !inQuickOpen"),
        ("f9", Action::ToggleBreakpoint, "editorTextFocus && !inQuickOpen"),
        ("main+.", Action::QuickFix, "editorTextFocus && !inQuickOpen"),
        (if cfg!(target_os = "linux") { "main+shift+i" } else { "shift+alt+f" }, Action::FormatDocument, "editorTextFocus && !inQuickOpen"),
        ("main+shift+x", Action::Extensions, "!inQuickOpen"),
        ("main+/", Action::ToggleComment, "editorTextFocus"),
        (
            "main+d",
            Action::SelectNext,
            "editorTextFocus && !inQuickOpen",
        ),
        (
            "main+shift+l",
            Action::SelectAllOccurrences,
            "editorTextFocus && !inQuickOpen",
        ),
        ("main+shift+\\", Action::MatchBracket, "editorTextFocus"),
        ("main+[", Action::Outdent, "editorTextFocus"),
        ("main+]", Action::Indent, "editorTextFocus"),
        ("main+k main+t", Action::Theme, "!inQuickOpen"),
        (
            "main+k main+x",
            Action::TrimTrailingWhitespace,
            "editorTextFocus && !inQuickOpen",
        ),
        ("main+shift+m", Action::Problems, "!inQuickOpen"),
        ("main+n", Action::New, "!inQuickOpen"),
        ("main+o", Action::Open, "!inQuickOpen"),
        ("main+s", Action::Save, "!inQuickOpen"),
        ("main+shift+s", Action::SaveAs, "!inQuickOpen"),
        ("main+w", Action::Close, "!inQuickOpen"),
        ("main+f", Action::Find, "editorVisible && !inQuickOpen"),
        ("main+z", Action::Undo, "editorTextFocus"),
        ("main+shift+z", Action::Redo, "editorTextFocus"),
        ("main+shift+e", Action::Explore, "!inQuickOpen"),
        ("ctrl+shift+g", Action::SourceControl, "!inQuickOpen"),
        (if cfg!(target_os="windows") {"alt+left"} else if cfg!(target_os="macos") {"ctrl+-"} else {"main+alt+-"}, Action::NavigateBack, "!inQuickOpen"),
        (if cfg!(target_os="windows") {"alt+right"} else if cfg!(target_os="macos") {"ctrl+shift+-"} else {"main+shift+-"}, Action::NavigateForward, "!inQuickOpen"),
        ("main+shift+f", Action::Search, "!inQuickOpen"),
        ("main+shift+h", Action::ReplaceInFiles, "!inQuickOpen"),
        ("main+p", Action::QuickOpen, ""),
        // CommandsQuickAccess: F1 is secondary; the later Ctrl/Cmd chord
        // stays the primary displayed shortcut.
        ("f1", Action::Commands, ""),
        ("main+shift+p", Action::Commands, ""),
        ("main+b", Action::Side, "!inQuickOpen"),
        ("main+j", Action::Panel, "!inQuickOpen"),
        (if cfg!(target_os="macos"){"main+ctrl+i"}else{"main+alt+i"},Action::ChatOpen,"!inQuickOpen"),
        ("ctrl+backquote", Action::ToggleTerminal, "!inQuickOpen"),
        (
            "main+backslash",
            Action::SplitEditor,
            "editorVisible && !inQuickOpen",
        ),
        ("main+1", Action::FocusFirst, "!inQuickOpen"),
        ("main+2", Action::FocusSecond, "!inQuickOpen"),
        ("main+pagedown", Action::NextTab, "!inQuickOpen"),
        ("main+pageup", Action::PrevTab, "!inQuickOpen"),
        ("main+k main+s", Action::ShowKeys, "!inQuickOpen"),
        ("main+comma", Action::Settings, "!inQuickOpen"),
        ("main+k z", Action::Zen, "!inQuickOpen"),
    ] {
        push(k, a.id(), ctx);
    }
    // Pinned editorActions.ts: MoveEditorToPreviousGroup/NextGroup.
    let group_move_mods = if cfg!(target_os = "macos") {
        "ctrl+cmd"
    } else {
        "ctrl+alt"
    };
    for (key, action) in [
        ("left", Action::MoveToPreviousGroup),
        ("right", Action::MoveToNextGroup),
    ] {
        push(
            &format!("{group_move_mods}+{key}"),
            action.id(),
            "editorVisible && !inQuickOpen",
        );
    }
    push(
        if cfg!(target_os = "macos") { "ctrl+shift+backquote" } else { "main+shift+backquote" },
        Action::Terminal.id(), "!inQuickOpen",
    );
    let editable = "editorTextFocus && !inQuickOpen";
    for (suffix, move_action, copy_action) in [
        ("up", Action::MoveLineUp, Action::CopyLineUp),
        ("down", Action::MoveLineDown, Action::CopyLineDown),
    ] {
        push(&format!("alt+{suffix}"), move_action.id(), editable);
        let copy_mods = if cfg!(target_os = "linux") {
            "ctrl+alt+shift"
        } else {
            "alt+shift"
        };
        push(&format!("{copy_mods}+{suffix}"), copy_action.id(), editable);
    }
    // Code OSS editorExtensions.ts: Redo is Cmd+Shift+Z on macOS;
    // Ctrl+Y is primary on the other platforms, with Ctrl+Shift+Z secondary.
    if !cfg!(target_os = "macos") {
        push("main+y", Action::Redo.id(), "editorTextFocus");
    }
    push(
        if cfg!(target_os = "macos") {
            "cmd+alt+f"
        } else {
            "ctrl+h"
        },
        Action::Replace.id(),
        "editorVisible && !inQuickOpen",
    );
    v
}
// Port of Code-OSS src/vs/base/common/keybindingLabels.ts (UILabelProvider
// and _simpleAsString). Modifier order and separator are local to the OS.
// The input is the same registered binding that dispatches the command.
fn binding_label(binding: &Binding, mac: bool, win: bool) -> String {
    let sep = if mac { "" } else { "+" };
    binding
        .chords()
        .iter()
        .map(|chord| {
            let mut parts = Vec::with_capacity(5);
            for (yes, glyph, word) in [
                (chord.ctrl(), "⌃", "Ctrl"),
                (chord.shift(), "⇧", "Shift"),
                (chord.alt(), "⌥", "Alt"),
                (chord.meta(), "⌘", if win { "Windows" } else { "Super" }),
            ] {
                if yes {
                    parts.push(if mac { glyph } else { word });
                }
            }
            let ascii;
            let key = match (chord.key(), mac) {
                ("up", true) => "↑",
                ("down", true) => "↓",
                ("left", true) => "←",
                ("right", true) => "→",
                ("up", false) => "UpArrow",
                ("down", false) => "DownArrow",
                ("left", false) => "LeftArrow",
                ("right", false) => "RightArrow",
                ("pageup", _) => "PageUp",
                ("pagedown", _) => "PageDown",
                ("escape", _) => "Escape",
                ("enter", _) => "Enter",
                ("tab", _) => "Tab",
                ("space", _) => "Space",
                ("backspace", _) => "Backspace",
                ("delete", _) => "Delete",
                (key, _) => {
                    ascii = key.to_ascii_uppercase();
                    &ascii
                }
            };
            parts.push(key);
            parts.join(sep)
        })
        .collect::<Vec<_>>()
        .join(" ")
}
impl Default for Keys {
    fn default() -> Self {
        let resolver = Resolver::new(default_bindings(), vec![]).expect("valid command defaults");
        Self::from_resolver(resolver, None)
    }
}
impl Keys {
    fn from_resolver(resolver: Resolver, installed_navigation: Option<String>) -> Self {
        let context = Context::default();
        let labels = ACTIONS
            .iter()
            .filter_map(|(action, _)| {
                resolver
                    .lookup_primary(action.id(), &context, false)
                    .map(|binding| {
                        (
                            action.id(),
                            binding_label(
                                binding,
                                cfg!(target_os = "macos"),
                                cfg!(target_os = "windows"),
                            ),
                        )
                    })
            })
            .collect();
        Self {
            installed_navigation,
            navigation_origin: None,
            shortcut_rows: std::cell::OnceCell::new(),
            resolver,
            labels,
            chord: ChordState::default(),
            since: 0.,
        }
    }
}
fn stroke(k: Key, m: M) -> Option<Chord> {
    let mut s = String::new();
    if cfg!(target_os = "macos") && (m.mac_cmd || m.command && !m.ctrl) {
        s.push_str("cmd+")
    }
    if m.ctrl || (!cfg!(target_os = "macos") && m.command) {
        s.push_str("ctrl+")
    }
    if m.alt {
        s.push_str("alt+")
    }
    if m.shift {
        s.push_str("shift+")
    }
    match k {
        Key::OpenBracket => s.push('['),
        Key::CloseBracket => s.push(']'),
        Key::Backtick => s.push('`'),
        _ => s.push_str(&k.name().to_ascii_lowercase()),
    }
    Chord::parse(&s).ok()
}
impl Keys {
    pub fn label(&self, action: Action) -> &str {
        self.labels.get(action.id()).map_or("", String::as_str)
    }
    pub fn tooltip(&self, title: &str, action: Action) -> String {
        let key = self.label(action);
        if key.is_empty() {
            title.to_owned()
        } else {
            format!("{title} ({key})")
        }
    }
    pub fn read(
        &mut self,
        c: &egui::Context,
        editor: bool,
        has: bool,
        picker: bool,
    ) -> Vec<Action> {
        let mut ctx = Context::default();
        ctx.set_bool("editorTextFocus", editor);
        ctx.set_bool("editorVisible", has);
        ctx.set_bool("inQuickOpen", picker);
        c.input_mut(|i| {
            let mut queue = Vec::new();
            let time = i.time;
            if !self.chord.pending().is_empty() && time - self.since > 5. {
                self.chord.reset()
            }
            let mut suppress_text = false;
            i.events.retain(|e| {
                let (key, modifiers) = match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => (*key, *modifiers),
                    // egui-winit delivers the native Cmd/Ctrl-X stroke as a
                    // Cut event. Only interpret it as a key inside a chord.
                    egui::Event::Cut if !self.chord.pending().is_empty() => (Key::X, M::COMMAND),
                    egui::Event::Text(_) if suppress_text => {
                        suppress_text = false;
                        return false;
                    }
                    _ => return true,
                };
                suppress_text = false;
                if key == Key::Escape {
                    self.chord.reset();
                    return true;
                }
                if !matches!(key, Key::F1 | Key::F2 | Key::F9 | Key::F12)
                    && !modifiers.command
                    && !modifiers.mac_cmd
                    && !modifiers.ctrl
                    && !modifiers.alt
                    && self.chord.pending().is_empty()
                {
                    return true;
                }
                let Some(st) = stroke(key, modifiers) else {
                    return true;
                };
                let in_chord = !self.chord.pending().is_empty();
                match self.chord.feed(&self.resolver, &ctx, st) {
                    Resolution::Found(binding) => {
                        if let Some((action, _)) =
                            ACTIONS.iter().find(|(a, _)| a.id() == binding.command())
                        {
                            queue.push(*action);
                            suppress_text = in_chord;
                            return binding.bubble();
                        }
                        true
                    }
                    Resolution::MoreChords(_) => {
                        self.since = time;
                        false
                    }
                    Resolution::NoMatch => !in_chord,
                }
            });
            queue
        })
    }
    pub fn pending(&self) -> bool {
        !self.chord.pending().is_empty()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn displayed_shortcuts_follow_real_bindings_and_the_host_os() {
        let b = Binding::new("ctrl+alt+shift+cmd+left cmd+k", "test.action", "").unwrap();
        assert_eq!(binding_label(&b, true, false), "⌃⇧⌥⌘← ⌘K");
        assert_eq!(
            binding_label(&b, false, false),
            "Ctrl+Shift+Alt+Super+LeftArrow Super+K"
        );
        assert_eq!(
            binding_label(&b, false, true),
            "Ctrl+Shift+Alt+Windows+LeftArrow Windows+K"
        );
        let keys = Keys::default();
        assert_eq!(
            keys.label(Action::Save),
            if cfg!(target_os = "macos") {
                "⌘S"
            } else {
                "Ctrl+S"
            }
        );
        assert_eq!(
            keys.label(Action::ShowKeys),
            if cfg!(target_os = "macos") {
                "⌘K ⌘S"
            } else {
                "Ctrl+K Ctrl+S"
            }
        );
        assert_eq!(
            keys.label(Action::Replace),
            if cfg!(target_os = "macos") {
                "⌥⌘F"
            } else {
                "Ctrl+H"
            }
        );
        assert_eq!(keys.label(Action::SplitBelow), "");
    }
    #[test]
    fn resolver_requires_actual_editor_for_undo() {
        let keys = Keys::default();
        let mut c = Context::default();
        c.set_bool("editorTextFocus", false);
        let z = stroke(Key::Z, M::COMMAND).unwrap();
        assert_eq!(
            keys.resolver.resolve(&c, std::slice::from_ref(&z)),
            Resolution::NoMatch
        );
        c.set_bool("editorTextFocus", true);
        assert!(
            matches!(keys.resolver.resolve(&c,&[z]),Resolution::Found(b) if b.command()=="undo")
        )
    }
}
