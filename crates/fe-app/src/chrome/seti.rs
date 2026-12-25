//! Default Code-OSS vs-seti file decorations. Product/action glyphs remain Codicons.
use super::*;
mod generated;
pub(in crate) const FAMILY: &str = "fe-code-file-seti";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Icon { glyph: char, rgb: Option<u32> }
fn resolve(name: &str, light: bool) -> Icon {
    // Scrolling a lowercase ASCII file list need not allocate lowercase keys.
    let key: std::borrow::Cow<'_,str> = if name.is_ascii() && !name.bytes().any(|b| b.is_ascii_uppercase()) {
        name.into()
    } else {name.to_lowercase().into()};
    if let Some(i) = generated::filename(&key,light) { return i; }
    // Longest compound suffix wins (e.g. foo.test.ts over plain ts).
    for (dot, _) in key.match_indices('.') {
        if let Some(i) = generated::extension(&key[dot + 1..],light) { return i; }
    }
    let lang = generated::language_filename(&key).or_else(|| key.match_indices('.')
        .find_map(|(dot,_)| generated::language_extension(&key[dot+1..])));
    lang.and_then(|l| generated::language(l,light)).unwrap_or_else(|| generated::generic(light))
}
fn family() -> egui::FontFamily {
    static FAMILY_ID: std::sync::OnceLock<egui::FontFamily> = std::sync::OnceLock::new();
    FAMILY_ID.get_or_init(||egui::FontFamily::Name(FAMILY.into())).clone()
}
pub(in crate) fn install(defs: &mut egui::FontDefinitions) {
    defs.font_data.insert(FAMILY.into(), egui::FontData::from_static(include_bytes!("../../../../assets/seti/seti.ttf")));
    defs.families.insert(family(), vec![FAMILY.into()]);
}
pub(crate) fn paint(ui: &egui::Ui, at: Pos2, name: &str, palette: theme_ui::PaintPalette) {
    let icon = resolve(name,palette.file_icons_light);
    let color = icon.rgb.map(|c| C::from_rgb((c>>16) as u8, (c>>8) as u8,c as u8)).unwrap_or(palette.dim);
    // Upstream font source specifies 150% and fits its glyph inside a 16px icon slot.
    ui.painter().text(at, Align2::CENTER_CENTER, icon.glyph, FontId::new(24.,family()),color);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_bundled_font_contains_all_ids_and_resolves_theme_precedence() {
        let ctx=egui::Context::default();
        chrome::font_setup(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            let id=FontId::new(24.,family());
            for glyph in generated::ALL_GLYPHS {
                assert!(ctx.fonts(|f| f.has_glyph(&id,*glyph)), "missing native Seti glyph {glyph:?}");
            }
            for name in ["main.rs","README.md","Cargo.toml","component.test.ts","main.ts","file.weird"] {
                assert!(ctx.fonts(|f| f.has_glyph(&id,resolve(name,false).glyph)), "missing Seti glyph: {name}");
            }
        });
        assert_eq!(resolve("main.rs",false),generated::language("rust",false).unwrap());
        assert_eq!(resolve("README.md",false),generated::filename("readme.md",false).unwrap());
        assert_eq!(resolve("Cargo.toml",false),generated::extension("toml",false).unwrap());
        assert_ne!(resolve("main.rs",false).rgb,resolve("main.rs",true).rgb);
    }
}
