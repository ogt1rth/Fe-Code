//! Opt-in navigation bindings from an explicitly reviewed local manifest.
//! No command registration, execution, arguments or workspace auto-discovery.
use super::*;
use fe_extensions::{Keybinding, Platform};
use fe_keybindings::When;

const BOOLEAN_CONTEXTS: &[&str] = &["editorTextFocus", "editorVisible", "inQuickOpen"];

/// Deliberately allow only navigation within the native workbench. Every
/// target is an existing, parameterless action: never forward a command ID
/// to an extension host, process launcher, write action or command palette.
fn navigation_action(id: &str) -> Option<Action> {
    [
        Action::GoTo, Action::GoToSymbol, Action::QuickOpen, Action::MatchBracket,
        Action::NextTab, Action::PrevTab, Action::FocusFirst, Action::FocusSecond,
        Action::Explore, Action::Search, Action::Find, Action::Problems,
    ].into_iter().find(|a| a.id() == id)
}

impl Keys {
    pub(crate) fn installed_navigation(&self) -> Option<&str> {
        self.installed_navigation.as_deref()
    }

    pub(crate) fn clear_navigation(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_navigation_declaration(decl: &Keybinding) -> bool {
        !decl.has_args && navigation_action(&decl.command).is_some()
    }

    /// One explicitly selected shortcut per session. On any error preserve
    /// the prior resolver, active chord and shortcut labels exactly.
    pub(crate) fn install_navigation(
        &mut self,
        package: &str,
        decl: &Keybinding,
        platform: Platform,
    ) -> Result<(), String> {
        if decl.has_args {
            return Err("Command arguments are not supported.".into());
        }
        let action = navigation_action(&decl.command)
            .ok_or("Only supported native navigation commands can be imported.")?;
        let sequence = decl.key_for(platform).ok_or("No shortcut for this platform.")?;
        // This deliberately narrows even the default native action's context:
        // no terminal, no picker, no text field outside a focused editor.
        let guard = When::parse("editorTextFocus && editorVisible && !inQuickOpen")
            .expect("valid native navigation guard");
        let binding = Binding::guarded_booleans(
            sequence, action.id(), decl.when.as_deref().unwrap_or(""), BOOLEAN_CONTEXTS, &guard
        ).map_err(|e| e.to_string())?;
        if binding.when().is_never() {
            return Err("The contributed condition conflicts with editor navigation.".into());
        }
        let chords = binding.chords();
        if chords.is_empty() || chords.len() > 2 || chords.iter().any(|c| {
            let name = c.key().as_bytes();
            // Use modified ASCII letters/digits that the GUI can dispatch
            // without hijacking ordinary typing or native clipboard actions.
            let modifiers = match platform {
                Platform::Mac => c.meta() && (c.ctrl() || c.alt() || c.shift()),
                // On some layouts Ctrl+Alt is AltGr and produces printable text.
                _ => c.ctrl() && c.shift() && !c.alt() && !c.meta(),
            };
            !modifiers || name.len() != 1 || !name[0].is_ascii_alphanumeric()
        }) {
            return Err("Use one or two modified letter/digit strokes: Cmd plus Ctrl, Option or Shift on Mac; Ctrl+Shift elsewhere.".into());
        }
        let defaults = default_bindings();
        if defaults.iter().any(|b| {
            b.chords().starts_with(chords) || chords.starts_with(b.chords())
        }) {
            return Err("This shortcut or its chord prefix is already a native binding.".into());
        }
        let label = binding_label(&binding, platform == Platform::Mac, platform == Platform::Windows);
        let resolver = Resolver::new(defaults, vec![binding]).map_err(|e| e.to_string())?;
        let mut next = Self::from_resolver(
            resolver, Some(format!("{label} → {} ({package})", action.id()))
        );
        // This is the advertised shortcut for this editor-context-only import,
        // even if the action also has an unconditional default.
        next.labels.insert(action.id(), label);
        next.navigation_origin = Some(package.to_owned());
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn host() -> Platform {
        if cfg!(target_os = "macos") { Platform::Mac } else if cfg!(target_os = "windows") { Platform::Windows } else { Platform::Linux }
    }
    fn declaration() -> Keybinding {
        Keybinding {
            command: Action::QuickOpen.id().into(),
            key: Some("ctrl+shift+9".into()),
            mac: Some("cmd+shift+9".into()),
            win: None,
            linux: None,
            when: Some("editorTextFocus".into()),
            has_args: false,
        }
    }

    fn frame(keys: &mut Keys, editor: bool, has: bool, picker: bool, key: Key) -> Vec<Action> {
        let modifiers = M { command: true, shift: true, mac_cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..Default::default() };
        let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let c = egui::Context::default();
        let mut actions = vec![];
        let _ = c.run(egui::RawInput { events: vec![event], focused: true, ..Default::default() }, |ctx| {
            actions = keys.read(ctx, editor, has, picker);
        });
        actions
    }

    #[test]
    fn opt_in_native_dispatch_requires_focused_editor_and_keeps_default_binding() {
        let mut keys = Keys::default();
        assert!(frame(&mut keys, true, true, false, Key::Num9).is_empty());
        let baseline = keys.label(Action::QuickOpen).to_owned();
        keys.install_navigation("fixture.nav", &declaration(), host()).unwrap();
        assert!(keys.installed_navigation().unwrap().contains("fixture.nav"));
        assert_ne!(keys.label(Action::QuickOpen), baseline);
        assert!(frame(&mut keys, false, true, false, Key::Num9).is_empty());
        assert!(frame(&mut keys, true, false, false, Key::Num9).is_empty());
        assert!(frame(&mut keys, true, true, true, Key::Num9).is_empty());
        assert!(frame(&mut keys, true, true, false, Key::Num9) == [Action::QuickOpen]);
        let default = stroke(Key::P, M::COMMAND).unwrap();
        assert!(matches!(keys.resolver.resolve(&Context::default(), &[default]), Resolution::Found(b) if b.command() == Action::QuickOpen.id()));
        keys.clear_navigation();
        assert_eq!(keys.label(Action::QuickOpen), baseline);
        assert!(keys.installed_navigation().is_none());
        assert!(frame(&mut keys, true, true, false, Key::Num9).is_empty());
    }

    #[test]
    fn rejected_contributions_do_not_change_shortcut_or_labels() {
        let mut keys = Keys::default();
        keys.install_navigation("fixture.nav", &declaration(), host()).unwrap();
        let original = keys.installed_navigation().unwrap().to_owned();
        for bad in [
            Keybinding { command: Action::Save.id().into(), ..declaration() },
            Keybinding { command: "^workbench.action.quickOpen".into(), ..declaration() },
            Keybinding { command: "-workbench.action.quickOpen".into(), ..declaration() },
            Keybinding { has_args: true, ..declaration() },
            Keybinding { when: Some("notRegistered".into()), ..declaration() },
            Keybinding { when: Some("!editorTextFocus".into()), ..declaration() },
            Keybinding { key: Some("q".into()), mac: None, ..declaration() },
            Keybinding { key: Some("ctrl+shift+s".into()), mac: Some("cmd+shift+s".into()), ..declaration() },
            Keybinding { key: Some("ctrl+shift+s ctrl+shift+9".into()), mac: Some("cmd+shift+s cmd+shift+9".into()), ..declaration() },
            Keybinding { key: Some("".into()), mac: Some("".into()), ..declaration() },
        ] {
            assert!(keys.install_navigation("fixture.bad", &bad, host()).is_err(), "{bad:?}");
            assert_eq!(keys.installed_navigation(), Some(original.as_str()));
        }
        assert!(frame(&mut keys, true, true, false, Key::Num9) == [Action::QuickOpen]);
    }

    #[test]
    fn replacing_an_imported_chord_resets_pending_state() {
        let mut keys = Keys::default();
        let mut two = declaration();
        two.key = Some("ctrl+shift+9 ctrl+shift+8".into());
        two.mac = Some("cmd+shift+9 cmd+shift+8".into());
        keys.install_navigation("fixture.first", &two, host()).unwrap();
        assert!(frame(&mut keys, true, true, false, Key::Num9).is_empty());
        assert!(keys.pending());
        keys.install_navigation("fixture.second", &declaration(), host()).unwrap();
        assert!(!keys.pending());
        assert!(frame(&mut keys, true, true, false, Key::Num8).is_empty());
    }
}
