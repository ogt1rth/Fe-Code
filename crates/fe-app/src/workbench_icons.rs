//! Native Rust workbench icon helper using Microsoft's open Codicons.
//! Mappings adapted from the MIT-licensed Code OSS generated glyph library.
//! Font is CC BY 4.0. See assets/codicons/NOTICE.md and the adjacent licenses.

use eframe::egui;

const FONT: &str = "fe-code-codicons";

pub(crate) fn family() -> egui::FontFamily {
    egui::FontFamily::Name(FONT.into())
}

pub fn install(ctx: &egui::Context, mut defs: egui::FontDefinitions) {
    defs.font_data.insert(
        FONT.to_owned(),
        egui::FontData::from_static(include_bytes!("../../../assets/codicons/codicon.ttf")),
    );
    defs.families.insert(family(), vec![FONT.to_owned()]);
    crate::chrome::seti::install(&mut defs);
    crate::language_panel::install_parameter_fonts(&mut defs);
    ctx.set_fonts(defs);
}

pub fn glyph(name: &str) -> Option<char> {
    Some(match name {
        "keyboard" => '\u{ea65}',
        "account" => '\u{eb99}',
        "add" => '\u{ea60}',
        "arrow-up" => '\u{eaa1}',
        "arrow-down" => '\u{ea9a}',
        "replace-all" => '\u{eb3c}',
        "arrow-left" => '\u{ea9b}',
        "arrow-right" => '\u{ea9c}',
        "bell" => '\u{eaa2}',
        "case-sensitive" => '\u{eab1}',
        "check" => '\u{eab2}',
        "chevron-down" => '\u{eab4}',
        "chevron-left" => '\u{eab5}',
        "chevron-right" => '\u{eab6}',
        "chevron-up" => '\u{eab7}',
        "circle-filled" => '\u{ea71}',
        "circle-outline" => '\u{eabc}',
        "close" => '\u{ea76}',
        "clear-all" => '\u{eabf}',
        "expand-all" => '\u{eb95}',
        "collapse-all" => '\u{eac5}',
        "debug" => '\u{ead8}',
        "debug-continue" => '\u{eacf}',
        "debug-pause" => '\u{ead1}',
        "debug-step-into" => '\u{ead4}',
        "debug-step-out" => '\u{ead5}',
        "debug-step-over" => '\u{ead6}',
        "debug-disconnect" => '\u{ead0}',
        "debug-stop" => '\u{ead7}',
        "debug-alt" => '\u{eb91}',
        "comment-discussion" => '\u{eac7}',
        "diff" => '\u{eae1}',
        "ellipsis" => '\u{ea7c}',
        "error" => '\u{ea87}',
        "extensions" => '\u{eae6}',
        "file" => '\u{ea7b}',
        "file-code" => '\u{eae9}',
        "files" => '\u{eaf0}',
        "filter" => '\u{eaf1}',
        "folder" => '\u{ea83}',
        "folder-opened" => '\u{eaf7}',
        "gear" => '\u{eaf8}',
        "git-branch" => '\u{ec6f}',
        "go-to-file" => '\u{ea94}',
        "group-by-ref-type" => '\u{eb97}',
        "history" => '\u{ea82}',
        "info" => '\u{ea74}',
        "layout" => '\u{ebeb}',
        "layout-panel" => '\u{ebf2}',
        "layout-panel-dock" => '\u{ec49}',
        "screen-full" => '\u{eb4c}',
        "screen-normal" => '\u{eb4d}',
        "layout-sidebar-left" => '\u{ebf3}',
        "layout-sidebar-right" => '\u{ebf4}',
        "markdown" => '\u{eb1d}',
        "menu" => '\u{eb94}',
        "more" => '\u{ea7c}',
        "new-file" => '\u{ea7f}',
        "new-folder" => '\u{ea80}',
        "output" => '\u{eb9d}',
        "person" => '\u{ea67}',
        "play" => '\u{eb2c}',
        "question" => '\u{eb32}',
        "remove" => '\u{eb3b}',
        "refresh" => '\u{eb37}',
        "regex" => '\u{eb38}',
        "remote" => '\u{eb3a}',
        "preserve-case" => '\u{eb2e}',
        "replace" => '\u{eb3d}',
        "run" => '\u{eb2c}',
        "search" => '\u{ea6d}',
        "search-stop" => '\u{eb4e}',
        "settings-gear" => '\u{eb51}',
        "source-control" => '\u{ea68}',
        "split-horizontal" => '\u{eb56}',
        "split-vertical" => '\u{eb57}',
        "symbol-variable" => '\u{ea88}',
        "symbol-module" => '\u{ea8b}',
        "symbol-namespace" => '\u{ea8b}',
        "symbol-object" => '\u{ea8b}',
        "symbol-function" => '\u{ea8c}',
        "symbol-constructor" => '\u{ea8c}',
        "symbol-struct" => '\u{ea91}',
        "symbol-type-parameter" => '\u{ea92}',
        "symbol-key" => '\u{ea93}',
        "symbol-enum" => '\u{ea95}',
        "symbol-class" => '\u{eb5b}',
        "symbol-constant" => '\u{eb5d}',
        "symbol-enum-member" => '\u{eb5e}',
        "symbol-field" => '\u{eb5f}',
        "symbol-interface" => '\u{eb61}',
        "symbol-property" => '\u{eb65}',
        "symbol-array" => '\u{ea8a}',
        "symbol-boolean" => '\u{ea8f}',
        "symbol-number" => '\u{ea90}',
        "symbol-string" => '\u{eb8d}',
        "symbol-null" => '\u{ea8f}',
        "symbol-operator" => '\u{eb64}',
        "symbol-event" => '\u{ea86}',
        "symbol-file" => '\u{eb60}',
        "symbol-package" => '\u{ea8b}',
        "light-bulb" => '\u{ea61}',
        "symbol-method" => '\u{ea8c}',
        "trash" => '\u{ea81}',
        "terminal" => '\u{ea85}',
        "warning" => '\u{ea6c}',
        "whole-word" => '\u{eb7e}',
        "window" => '\u{eb7f}',
        _ => return None,
    })
}

/// Paint the named icon at its center. The fallback is the actual Codicons
/// question mark, not a system emoji or an untrusted font name.
pub fn paint(ui: &egui::Ui, at: egui::Pos2, name: &str, size: f32, color: egui::Color32) {
    let character = glyph(name).unwrap_or_else(|| glyph("question").unwrap());
    ui.painter().text(
        at,
        egui::Align2::CENTER_CENTER,
        character,
        egui::FontId::new(size, family()),
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_chrome_glyphs_load_in_egui_font_family() {
        let ctx = egui::Context::default();
        install(&ctx, egui::FontDefinitions::default());
        assert_eq!(glyph("files"), Some('\u{eaf0}'));
        assert_eq!(glyph("search"), Some('\u{ea6d}'));
        assert_eq!(glyph("source-control"), Some('\u{ea68}'));
        assert_eq!(glyph("unknown"), None);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let font = egui::FontId::new(24.0, family());
                for name in [
                    "files",
                    "search",
                    "source-control",
                    "debug-alt",
                    "extensions",
                ] {
                    let ch = glyph(name).unwrap();
                    assert!(ui.fonts(|fonts| fonts.has_glyph(&font, ch)), "{name}");
                }
                paint(
                    ui,
                    ui.cursor().center(),
                    "files",
                    24.0,
                    egui::Color32::WHITE,
                );
            });
        });
        assert!(!output.shapes.is_empty());
    }
}
