//! A native palette and explicit theme picker from bundled Code OSS themes.
//! Missing UI colors use selected registry-default values or a documented
//! native fallback; explicit inherited theme colors always take precedence.

use eframe::egui::{self, Color32 as C, Stroke};
use fe_syntax::TokenKind;
pub use fe_theme::Builtin;
use fe_theme::{ThemeKey, ThemeSnapshot};
use fe_theme::{Color, Kind, Theme};

pub fn color(value: Color) -> C {
    let [r, g, b, a] = value.rgba();
    C::from_rgba_unmultiplied(r, g, b, a)
}
fn hex(value: &str) -> C {
    color(Color::from_hex(value).expect("static palette fallback"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandCenterPalette {
    pub background:C,
    pub hover:C,
    pub foreground:C,
    pub hover_foreground:C,
    pub border:C,
    pub hover_border:C,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxPalette {
    pub plain: C,
    pub comment: C,
    pub string: C,
    pub number: C,
    pub keyword: C,
    pub ty: C,
    pub function: C,
    pub variable: C,
    pub constant: C,
    pub operator: C,
    pub punctuation: C,
    pub tag: C,
    pub property: C,
    pub invalid: C,
}
impl SyntaxPalette {
    fn from_theme(theme: &Theme) -> Self {
        let category = |name| {
            theme
                .syntax_style(name)
                .foreground
                .map(color)
                .unwrap_or_else(|| color(theme.editor_foreground()))
        };
        Self {
            plain: category("Plain"),
            comment: category("Comment"),
            string: category("String"),
            number: category("Number"),
            keyword: category("Keyword"),
            ty: category("Type"),
            function: category("Function"),
            variable: category("Variable"),
            constant: category("Constant"),
            operator: category("Operator"),
            punctuation: category("Punctuation"),
            tag: category("Tag"),
            property: category("Property"),
            invalid: category("Invalid"),
        }
    }
    pub fn color(self, kind: TokenKind) -> C {
        match kind {
            TokenKind::Plain => self.plain,
            TokenKind::Comment => self.comment,
            TokenKind::String => self.string,
            TokenKind::Number => self.number,
            TokenKind::Keyword => self.keyword,
            TokenKind::Type => self.ty,
            TokenKind::Function => self.function,
            TokenKind::Variable => self.variable,
            TokenKind::Constant => self.constant,
            TokenKind::Operator => self.operator,
            TokenKind::Punctuation => self.punctuation,
            TokenKind::Tag => self.tag,
            TokenKind::Property => self.property,
            TokenKind::Invalid => self.invalid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaintPalette {
    pub file_icons_light: bool,
    pub tree_guide: C,
    pub editor: C,
    pub editor_group_border: C,
    pub editor_sash_hover: C,
    pub editor_drop: C,
    pub editor_drop_border: Option<C>,
    pub tab_drop_border: C,
    pub sidebar: C,
    pub title: C,
    pub command_center: CommandCenterPalette,
    pub status: C,
    pub tab: C,
    pub active_tab: C,
    pub rail: C,
    pub panel: C,
    pub control: C,
    pub widget: C,
    pub menu: C,
    pub tab_bar: C,
    pub fg: C,
    pub editor_fg: C,
    pub sidebar_fg: C,
    pub title_fg: C,
    pub status_fg: C,
    pub active_tab_fg: C,
    pub inactive_tab_fg: C,
    pub rail_fg: C,
    pub icon: C,
    pub edge: C,
    pub control_edge: C,
    pub dim: C,
    pub disabled: C,
    pub selection: C,
    pub inactive_selection: C,
    pub list_selection: C,
    list_active_css: CssOverlay,
    list_inactive_css: CssOverlay,
    list_hover_css: CssOverlay,
    focus_css: CssOverlay,
    search_match_css: CssOverlay,
    pub list_active_fg: C,
    pub list_inactive_fg: C,
    pub search_match: C,
    pub badge_fg: C,
    pub badge_bg: C,
    pub hover: C,
    pub chip_selected: C,
    pub accent: C,
    pub focus: C,
    pub gutter: C,
    pub active_gutter: C,
    pub caret: C,
    pub line_highlight: C,
    pub inactive_line: C,
    pub line_border: C,
    pub whitespace: C,
    pub guide: C,
    pub link: C,
    pub link_active: C,
    pub warning: C,
    pub error: C,
    pub added: C,
    pub deleted: C,
    pub modified: C,
    pub scrollbar: C,
    pub scrollbar_hover: C,
    pub scrollbar_active: C,
    pub terminal_bg: C,
    pub terminal_fg: C,
    pub terminal_cursor: C,
    pub terminal_cursor_bg: C,
    pub terminal_ansi: [C; 16],
    pub terminal_selection_fg: Option<C>,
    terminal_selection_css: CssOverlay,
    terminal_inactive_selection_css: CssOverlay,
    scrollbar_css: [CssOverlay; 3],
    pub diff_added_line: C,
    pub diff_removed_line: C,
    pub diff_added_gutter: C,
    pub diff_removed_gutter: C,
    pub diff_added_text: C,
    pub diff_removed_text: C,
    pub diff_border: C,
    pub quick: QuickPalette,
    pub buttons: ButtonPalette,
    pub extension_buttons: ExtensionButtonPalette,
    pub scm_added: C,
    pub scm_modified: C,
    pub scm_deleted: C,
    pub scm_conflicting: C,
    pub scm_badge_bg: C,
    pub scm_badge_fg: C,
    pub syntax: SyntaxPalette,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickPalette {
    pub surface: C,
    pub foreground: C,
    pub border: C,
    pub input: C,
    pub input_fg: C,
    pub input_border: C,
    pub placeholder: C,
    pub focus_border: C,
    pub active: C,
    pub active_fg: C,
    pub active_icon: C,
    pub active_highlight: C,
    pub highlight: C,
    pub hover: C,
    pub dim: C,
    pub key_bg: C,
    pub key_fg: C,
    pub key_border: C,
    pub key_bottom: C,
}

/// Monaco button colors are semantic roles, separate from editor selection
/// and generic list focus. Keep these available to every native panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonPalette {
    pub primary: C,
    pub primary_fg: C,
    pub primary_hover: C,
    pub primary_border: C,
    pub secondary: C,
    pub secondary_fg: C,
    pub secondary_hover: C,
    pub secondary_border: C,
}
/// Filled prominent extension actions use their own registry tokens; a
/// custom theme may intentionally make Install distinct from generic buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtensionButtonPalette {
    pub prominent: C,
    pub prominent_fg: C,
    pub prominent_hover: C,
    pub border: C,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
}

/// Real native button with source-derived 12px text, 4x8 padding, 26px
/// minimum height, 4px corner and semantic fill/stroke. Owns only this
/// control's style so it cannot change editor/caret/list colors.
pub fn button(
    ui: &mut egui::Ui,
    paint: PaintPalette,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    button_on(ui, paint, paint.sidebar, label, kind, enabled)
}

/// Explicit underlying card when a caller is painting controls on the
/// editor, panel, dropdown or a different native surface.
pub fn button_on(
    ui: &mut egui::Ui,
    paint: PaintPalette,
    surface: C,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    let b = paint.buttons;
    let (fill, fg, hover, border) = match kind {
        ButtonKind::Primary => (b.primary, b.primary_fg, b.primary_hover, b.primary_border),
        ButtonKind::Secondary => (b.secondary, b.secondary_fg, b.secondary_hover, b.secondary_border),
    };
    let fill = css_over(fill, surface);
    let hover = css_over(hover, surface);
    let border = css_over(border, fill);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(8., 4.);
        ui.spacing_mut().interact_size.y = 26.;
        let v = ui.visuals_mut();
        v.override_text_color = Some(fg);
        let apply = |w: &mut egui::style::WidgetVisuals, color| {
            w.bg_fill = color;
            w.weak_bg_fill = color;
            w.bg_stroke = Stroke::new(1., border);
            w.fg_stroke = Stroke::new(1., fg);
            w.rounding = 4.0.into();
            w.expansion = 0.;
        };
        apply(&mut v.widgets.inactive, fill);
        apply(&mut v.widgets.noninteractive, fill);
        apply(&mut v.widgets.hovered, hover);
        apply(&mut v.widgets.active, hover);
        apply(&mut v.widgets.open, fill);
        let response = ui.add_enabled(enabled,
            egui::Button::new(egui::RichText::new(label).size(12.).color(fg))
                .rounding(4.)
                .min_size(egui::vec2(0., 26.)),
        );
        if response.has_focus() && enabled {
            ui.painter().rect_stroke(response.rect.expand(2.), 4., Stroke::new(1., paint.focus_over(surface)));
        }
        response
    }).inner
}

/// Compact filled extension-list action from pinned extensionActions.css,
/// extension.css and actionbar.css: 16px line height plus 1px border per
/// side, 5px horizontal padding, small 4px corner and 1px outline offset.
/// Use only for actual prominent extension install/review actions.
pub fn extension_prominent_button(ui:&mut egui::Ui,paint:PaintPalette,label:&str,enabled:bool)->egui::Response{
    let b=paint.extension_buttons;
    let fill=css_over(b.prominent,paint.sidebar);
    let hover=css_over(b.prominent_hover,paint.sidebar);
    let border=css_over(b.border,fill);
    let fg=b.prominent_fg;
    ui.scope(|ui|{
        ui.spacing_mut().button_padding=egui::vec2(5.,0.);
        ui.spacing_mut().interact_size.y=18.;
        let v=ui.visuals_mut();
        v.override_text_color=Some(fg);
        let apply=|w:&mut egui::style::WidgetVisuals,background|{
            w.bg_fill=background;
            w.weak_bg_fill=background;
            w.bg_stroke=Stroke::new(1.,border);
            w.fg_stroke=Stroke::new(1.,fg);
            w.rounding=4.0.into();
            w.expansion=0.;
        };
        apply(&mut v.widgets.inactive,fill);
        apply(&mut v.widgets.noninteractive,fill);
        apply(&mut v.widgets.hovered,hover);
        apply(&mut v.widgets.active,hover);
        apply(&mut v.widgets.open,fill);
        let response=ui.add_enabled(enabled,egui::Button::new(egui::RichText::new(label).size(12.).color(fg))
            .rounding(4.).min_size(egui::vec2(0.,18.)));
        if response.has_focus()&&enabled{
            ui.painter().rect_stroke(response.rect.expand(1.),4.,Stroke::new(1.,paint.focus_over(paint.sidebar)));
        }
        response
    }).inner
}

/// Native text field with the real egui widget, but its border and background
/// are painted explicitly. In egui 0.29 a focused TextEdit otherwise uses the
/// editor's selection text stroke as its outline (often white), which is not
/// the source input focusBorder. Preserve field selection/caret behavior.
pub fn field_on(
    ui: &mut egui::Ui,
    paint: PaintPalette,
    surface: C,
    size: impl Into<egui::Vec2>,
    text_edit: egui::TextEdit<'_>,
) -> egui::Response {
    ui.scope(|ui| {
        let fill = css_over(paint.quick.input, surface);
        let edge = css_over(paint.quick.input_border, fill);
        let focus = paint.focus_over(fill);
        ui.visuals_mut().text_cursor.stroke = Stroke::new(1., paint.quick.input_fg);
        let background = ui.painter().add(egui::Shape::Noop);
        let mut response = ui.add_sized(size,
            text_edit
                .font(egui::FontId::proportional(13.))
                .text_color(paint.quick.input_fg)
                .margin(egui::Margin::symmetric(6., 4.))
                .frame(false),
        );
        response.rect = response.rect.expand2(egui::vec2(6., 4.));
        ui.painter().set(background, egui::Shape::rect_filled(response.rect, 4., fill));
        ui.painter().rect_stroke(response.rect, 4.,
            Stroke::new(1., if response.has_focus() { focus } else { edge }));
        response
    }).inner
}

/// CSS composites translucent UI colors in sRGB. egui's Color32 stores
/// linearly premultiplied components and its Glow path can render such
/// overlays much brighter than the web reference. Preserve the original
/// unassociated token values when the destination surface is an opaque
/// workbench card, and emit its final opaque CSS-equivalent pixel color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CssOverlay([u8; 4]);
impl CssOverlay {
    fn over(self, surface: C) -> C {
        let bg = surface.to_srgba_unmultiplied();
        let [r, g, b, a] = self.0;
        let a = u16::from(a);
        let mix = |fg: u8, background: u8| {
            ((u16::from(fg) * a + u16::from(background) * (255 - a) + 127) / 255) as u8
        };
        C::from_rgb(mix(r, bg[0]), mix(g, bg[1]), mix(b, bg[2]))
    }
}

/// Use for a resolved alpha token when the original raw CSS token is not
/// available (for example, a keycap drawn on a dynamic selected row).
pub fn css_over(token: C, surface: C) -> C {
    CssOverlay(token.to_srgba_unmultiplied()).over(surface)
}

/// Pinned terminalColorRegistry.ts ansiColorMap in xterm cell index order.
/// Explicit/inherited/custom theme tokens precede registry variant defaults.
fn terminal_ansi(theme: &Theme) -> [C; 16] {
    const REGISTRY: [(&str, [&str; 4]); 16] = [
        ("terminal.ansiBlack", ["#000000", "#000000", "#000000", "#292929"]),
        ("terminal.ansiRed", ["#cd3131", "#cd3131", "#cd0000", "#cd3131"]),
        ("terminal.ansiGreen", ["#0DBC79", "#107C10", "#00cd00", "#136C13"]),
        ("terminal.ansiYellow", ["#e5e510", "#949800", "#cdcd00", "#949800"]),
        ("terminal.ansiBlue", ["#2472c8", "#0451a5", "#0000ee", "#0451a5"]),
        ("terminal.ansiMagenta", ["#bc3fbc", "#bc05bc", "#cd00cd", "#bc05bc"]),
        ("terminal.ansiCyan", ["#11a8cd", "#0598bc", "#00cdcd", "#0598bc"]),
        ("terminal.ansiWhite", ["#e5e5e5", "#555555", "#e5e5e5", "#555555"]),
        ("terminal.ansiBrightBlack", ["#666666", "#666666", "#7f7f7f", "#666666"]),
        ("terminal.ansiBrightRed", ["#f14c4c", "#f14c4c", "#ff0000", "#cd3131"]),
        ("terminal.ansiBrightGreen", ["#23d18b", "#14CE14", "#00ff00", "#00bc00"]),
        ("terminal.ansiBrightYellow", ["#f5f543", "#b5ba00", "#ffff00", "#b5ba00"]),
        ("terminal.ansiBrightBlue", ["#3b8eea", "#3b8eea", "#5c5cff", "#0451a5"]),
        ("terminal.ansiBrightMagenta", ["#d670d6", "#d670d6", "#ff00ff", "#bc05bc"]),
        ("terminal.ansiBrightCyan", ["#29b8db", "#29b8db", "#00ffff", "#0598bc"]),
        ("terminal.ansiBrightWhite", ["#e5e5e5", "#a5a5a5", "#ffffff", "#a5a5a5"]),
    ];
    let variant = match theme.kind {
        Kind::Dark => 0, Kind::Light => 1,
        Kind::HighContrastDark => 2, Kind::HighContrastLight => 3,
    };
    REGISTRY.map(|(key, variants)| theme.color(key).map(color).unwrap_or_else(|| hex(variants[variant])))
}

impl PaintPalette {
    pub fn from_theme(theme: &Theme) -> Self {
        // Selected defaults from src/vs/platform/theme/common/colors/*.ts and
        // src/vs/workbench/common/theme.ts. Where upstream registry computes
        // dynamic transformations or null backgrounds, use a native fallback
        // derived from an already resolved surface, not a fake theme value.
        let defaults = |dark, light, hc_dark, hc_light| {
            hex(match theme.kind {
                Kind::Dark => dark,
                Kind::Light => light,
                Kind::HighContrastDark => hc_dark,
                Kind::HighContrastLight => hc_light,
            })
        };
        let get = |keys: &[&str], fallback: C| {
            keys.iter()
                .find_map(|key| theme.color(key).map(color))
                .unwrap_or(fallback)
        };
        let get_css = |keys: &[&str], fallback: C| {
            CssOverlay(keys.iter().find_map(|key| theme.color(key).map(Color::rgba))
                .unwrap_or_else(|| fallback.to_srgba_unmultiplied()))
        };
        let editor = color(theme.editor_background());
        let editor_fg = color(theme.editor_foreground());
        let fg = get(
            &["foreground"],
            defaults("#CCCCCC", "#616161", "#FFFFFF", "#292929"),
        );
        let dim = get(
            &["descriptionForeground"],
            defaults("#A0A0A0", "#717171", "#A5A5A5", "#595959"),
        );
        let sidebar = get(
            &["sideBar.background"],
            defaults("#252526", "#F3F3F3", "#000000", "#FFFFFF"),
        );
        let title = get(
            &["titleBar.activeBackground"],
            defaults("#3C3C3C", "#DDDDDD", "#000000", "#FFFFFF"),
        );
        let status = get(
            &["statusBar.background"],
            defaults("#007ACC", "#007ACC", "#000000", "#FFFFFF"),
        );
        let tab = get(
            &["tab.inactiveBackground"],
            defaults("#2D2D2D", "#ECECEC", "#000000", "#FFFFFF"),
        );
        let rail = get(
            &["activityBar.background"],
            defaults("#333333", "#2C2C2C", "#000000", "#FFFFFF"),
        );
        let panel = get(&["panel.background"], editor);
        let terminal_bg = get(&["terminal.background"], panel);
        let terminal_fg = get(&["terminal.foreground"], defaults("#CCCCCC", "#333333", "#FFFFFF", "#292929"));
        let widget = get(
            &["editorWidget.background"],
            defaults("#252526", "#F3F3F3", "#000000", "#FFFFFF"),
        );
        let control = get(
            &["input.background"],
            defaults("#3C3C3C", "#FFFFFF", "#000000", "#FFFFFF"),
        );
        let edge = get(
            &[
                "surface.border",
                "sideBar.border",
                "tab.border",
                "widget.border",
                "contrastBorder",
            ],
            defaults("#303031", "#D4D4D4", "#6FC3DF", "#0F4A85"),
        );
        let focus = get(
            &["focusBorder"],
            defaults("#007FD4", "#0090F1", "#F38518", "#006BBD"),
        );
        let accent = get(
            &[
                "tab.activeBorderTop",
                "activityBar.activeBorder",
                "button.background",
            ],
            focus,
        );
        let selection = get(
            &["editor.selectionBackground"],
            defaults("#264F78", "#ADD6FF", "#264F78", "#ADD6FF"),
        );
        let list_selection = get(
            &[
                "list.activeSelectionBackground",
                "list.inactiveSelectionBackground",
            ],
            defaults("#04395E", "#0060C0", "#000000", "#D6EBFF"),
        );
        let chip_selected = get(
            &[
                "activityBar.activeBackground",
                "list.inactiveSelectionBackground",
            ],
            list_selection,
        );
        let hover = get(
            &["list.hoverBackground", "tab.hoverBackground"],
            defaults("#2A2D2E", "#E8E8E8", "#333333", "#E8E8E8"),
        );
        let list_active_css = get_css(&["list.activeSelectionBackground"], list_selection);
        let list_inactive_css = get_css(&["list.inactiveSelectionBackground"], defaults("#37373D", "#E4E6F1", "#000000", "#D6EBFF"));
        let list_hover_css = get_css(&["list.hoverBackground", "tab.hoverBackground"], hover);
        let focus_css = get_css(&["focusBorder"], focus);
        let quick_surface = get(&["quickInput.background"], widget);
        let scrollbar_defaults = [
            defaults("#79797966", "#64646466", "#6FC3DF66", "#0F4A8566"),
            defaults("#646464B3", "#646464B3", "#6FC3DFB3", "#0F4A85B3"),
            defaults("#BFBFBF66", "#00000099", "#6FC3DF", "#0F4A85"),
        ];
        let scrollbar_css = [
            get_css(&["scrollbarSlider.background"], scrollbar_defaults[0]),
            get_css(&["scrollbarSlider.hoverBackground"], scrollbar_defaults[1]),
            get_css(&["scrollbarSlider.activeBackground"], scrollbar_defaults[2]),
        ];
        let diff_added_line = get_css(&["diffEditor.insertedLineBackground"], defaults("#9CCC2C33", "#9CCC2C40", "#00000000", "#00000000")).over(editor);
        let diff_removed_line = get_css(&["diffEditor.removedLineBackground"], defaults("#FF000033", "#FF000033", "#00000000", "#00000000")).over(editor);
        let link = get(
            &["textLink.foreground"],
            defaults("#3794FF", "#006AB1", "#21A6FF", "#0F4A85"),
        );
        let terminal_selection = get_css(&["terminal.selectionBackground", "editor.selectionBackground"], selection);
        // Registry transparent() multiplies the original alpha by 0.5
        // (0.7 in HC dark), not the already-composited selection pixel.
        let [r, g, b, a] = terminal_selection.0;
        let opacity = if theme.kind == Kind::HighContrastDark { 7 } else { 5 };
        let terminal_inactive_selection = CssOverlay(theme.color("terminal.inactiveSelectionBackground")
            .map(Color::rgba).unwrap_or([r, g, b, ((u16::from(a) * opacity + 5) / 10) as u8]));
        Self {
            tree_guide: get(&["tree.indentGuidesStroke"], defaults("#585858","#A9A9A9","#A9A9A9","#A5A5A5")),
            file_icons_light: matches!(theme.kind, Kind::Light | Kind::HighContrastLight),
            search_match: get(&["editor.findMatchHighlightBackground"], C::from_rgba_unmultiplied(234, 92, 0, 85)),
            search_match_css: get_css(&["editor.findMatchHighlightBackground"], C::from_rgba_unmultiplied(234, 92, 0, 85)),
            badge_fg: get(&["badge.foreground"], fg),
            badge_bg: get(&["badge.background"], control),
            editor,
            // Native overlay divider: idle editorGroup.border, active or
            // hovered sash.hoverBorder (registry fallback focusBorder).
            // Preserve CSS alpha over the actual opaque editor surface.
            editor_group_border: get_css(if matches!(theme.kind,Kind::HighContrastDark|Kind::HighContrastLight) {
                    &["editorGroup.border","contrastBorder"]
                }else{&["editorGroup.border"]},
                defaults("#444444","#E7E7E7","#6FC3DF","#0F4A85")).over(editor),
            editor_sash_hover: get_css(&["sash.hoverBorder","focusBorder"],focus).over(editor),
            // Pinned editorDropTarget uses the transparent group overlay
            // and optional 2px active contrast outline; tab insertion
            // marker is independently resolved from the tab registry.
            editor_drop: get(&["editorGroup.dropBackground"],defaults("#53595D80","#2677CB2E","#00000000","#0F4A8580")),
            editor_drop_border: theme.color("contrastActiveBorder").map(color).or(
                if matches!(theme.kind,Kind::HighContrastDark|Kind::HighContrastLight){Some(focus)}else{None}),
            tab_drop_border: get(&["tab.dragAndDropBorder"],if matches!(theme.kind,Kind::HighContrastDark|Kind::HighContrastLight){
                get(&["contrastActiveBorder"],focus)
            }else{get(&["tab.activeForeground"],fg)}),
            sidebar,
            title,
            // Pinned workbench/common/theme.ts commandCenter.* registry is
            // distinct from the generic input/widget roles. Blend CSS tokens
            // over the title surface rather than treating alpha as fill.
            command_center: CommandCenterPalette {
                background:get_css(&["commandCenter.background"],defaults("#FFFFFF0D","#0000000D","#00000000","#00000000")).over(title),
                hover:get_css(&["commandCenter.activeBackground"],defaults("#FFFFFF14","#00000014","#FFFFFF14","#00000014")).over(title),
                foreground:get(&["commandCenter.foreground","titleBar.activeForeground"],fg),
                hover_foreground:get(&["commandCenter.activeForeground","menubar.selectionForeground","titleBar.activeForeground"],fg),
                border:get_css(&["commandCenter.border","contrastBorder"],get(&["titleBar.activeForeground"],fg).gamma_multiply(0.2)).over(title),
                hover_border:get_css(&["commandCenter.activeBorder","contrastBorder"],get(&["titleBar.activeForeground"],fg).gamma_multiply(0.3)).over(title),
            },
            status,
            tab,
            active_tab: get(&["tab.activeBackground"], editor),
            rail,
            panel,
            control,
            widget,
            menu: get(&["menu.background"], widget),
            tab_bar: get(&["editorGroupHeader.connectedTabsBackground", "editorGroupHeader.tabsBackground"], sidebar),
            fg,
            editor_fg,
            sidebar_fg: get(&["sideBar.foreground"], fg),
            title_fg: get(&["titleBar.activeForeground"], fg),
            status_fg: get(
                &["statusBar.foreground"],
                defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929"),
            ),
            active_tab_fg: get(&["tab.activeForeground"], fg),
            inactive_tab_fg: get(&["tab.inactiveForeground"], dim),
            rail_fg: get(
                &["activityBar.foreground"],
                defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929"),
            ),
            icon: get(
                &["icon.foreground"],
                defaults("#C5C5C5", "#424242", "#FFFFFF", "#292929"),
            ),
            edge,
            control_edge: get(&["input.border"], edge),
            dim,
            disabled: get(
                &["disabledForeground"],
                defaults("#CCCCCC80", "#61616180", "#A5A5A5", "#7F7F7F"),
            ),
            selection,
            inactive_selection: get(&["editor.inactiveSelectionBackground"], selection),
            list_selection,
            hover,
            list_active_css,
            list_inactive_css,
            list_hover_css,
            focus_css,
            list_active_fg: get(&["list.activeSelectionForeground"], defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929")),
            list_inactive_fg: get(&["list.inactiveSelectionForeground"], fg),
            chip_selected,
            accent,
            focus,
            gutter: get(&["editorLineNumber.foreground"], dim),
            active_gutter: get(&["editorLineNumber.activeForeground"], editor_fg),
            caret: get(&["editorCursor.foreground"], editor_fg),
            whitespace: get(
                &["editorWhitespace.foreground"],
                defaults("#e3e4e229", "#33333333", "#FFFFFF", "#292929"),
            ),
            guide: get(
                &[
                    "editorIndentGuide.background1",
                    "editorIndentGuide.background",
                ],
                edge,
            ),
            line_highlight: get(&["editor.lineHighlightBackground"], C::TRANSPARENT),
            inactive_line: get(&["editor.inactiveLineHighlightBackground"], C::TRANSPARENT),
            line_border: if theme.color("editor.lineHighlightBorder").is_some()
                || theme
                    .color("editor.lineHighlightBackground")
                    .is_none_or(|c| c.a == 0)
            {
                get(
                    &["editor.lineHighlightBorder"],
                    defaults("#282828", "#eeeeee", "#f38518", "#0F4A85"),
                )
            } else {
                C::TRANSPARENT
            },
            link,
            link_active: get(&["textLink.activeForeground"], link),
            warning: get(
                &["list.warningForeground", "editorWarning.foreground"],
                defaults("#CCA700", "#BF8803", "#FFD370", "#895503"),
            ),
            error: get(
                &["errorForeground", "list.errorForeground"],
                defaults("#F48771", "#A1260D", "#F48771", "#B5200D"),
            ),
            added: get(
                &[
                    "editorGutter.addedBackground",
                    "gitDecoration.addedResourceForeground",
                ],
                defaults("#2EA043", "#1A7F37", "#00FF00", "#1A7F37"),
            ),
            deleted: get(
                &[
                    "editorGutter.deletedBackground",
                    "gitDecoration.deletedResourceForeground",
                ],
                defaults("#F85149", "#CF222E", "#FF0000", "#CF222E"),
            ),
            modified: get(
                &[
                    "editorGutter.modifiedBackground",
                    "gitDecoration.modifiedResourceForeground",
                ],
                defaults("#0078D4", "#005FB8", "#66B3FF", "#005FB8"),
            ),
            scrollbar: get(&["scrollbarSlider.background"], scrollbar_defaults[0]),
            scrollbar_hover: get(&["scrollbarSlider.hoverBackground"], scrollbar_defaults[1]),
            scrollbar_active: get(&["scrollbarSlider.activeBackground"], scrollbar_defaults[2]),
            terminal_bg,
            terminal_fg,
            // xterm ThemeService blends cursor and cursorAccent onto the
            // terminal background even when explicit theme tokens use alpha.
            terminal_cursor: get_css(&["terminalCursor.foreground"], terminal_fg).over(terminal_bg),
            terminal_cursor_bg: get_css(&["terminalCursor.background"], terminal_bg).over(terminal_bg),
            terminal_ansi: terminal_ansi(theme),
            // CellColorResolver's explicit selection override extracts RGB.
            terminal_selection_fg: theme.color("terminal.selectionForeground").map(|value| {
                    let [r,g,b,_]=value.rgba();C::from_rgb(r,g,b)
                })
                .or(match theme.kind {
                    Kind::HighContrastDark => Some(C::BLACK),
                    Kind::HighContrastLight => Some(C::WHITE),
                    _ => None,
                }),
            terminal_selection_css: terminal_selection,
            terminal_inactive_selection_css: terminal_inactive_selection,
            scrollbar_css,
            diff_added_line,
            diff_removed_line,
            diff_added_gutter: get_css(&["diffEditorGutter.insertedLineBackground"], diff_added_line).over(editor),
            diff_removed_gutter: get_css(&["diffEditorGutter.removedLineBackground"], diff_removed_line).over(editor),
            diff_added_text: get_css(&["diffEditor.insertedTextBackground"], defaults("#9CCC2C33", "#9CCC2C40", "#00000000", "#00000000")).over(diff_added_line),
            diff_removed_text: get_css(&["diffEditor.removedTextBackground"], defaults("#FF000033", "#FF000033", "#00000000", "#00000000")).over(diff_removed_line),
            diff_border: get(&["diffEditor.border", "contrastBorder"], C::TRANSPARENT),
            quick: QuickPalette {
                surface: quick_surface,
                foreground: get(&["quickInput.foreground", "editorWidget.foreground"], fg),
                border: get(&["widget.border", "contrastBorder"], C::TRANSPARENT),
                input: control,
                input_fg: get(&["input.foreground"], fg),
                input_border: get(&["input.border", "contrastBorder"], C::TRANSPARENT),
                placeholder: get(&["input.placeholderForeground"], dim),
                focus_border: focus_css.over(control),
                active: get_css(&["quickInputList.focusBackground", "quickInput.list.focusBackground", "list.activeSelectionBackground"], list_selection).over(quick_surface),
                active_fg: get(&["quickInputList.focusForeground", "list.activeSelectionForeground"], defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929")),
                active_icon: get(&["quickInputList.focusIconForeground", "list.activeSelectionIconForeground"], defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929")),
                active_highlight: get(&["quickInputList.focusHighlightForeground", "list.focusHighlightForeground"], defaults("#FFFFFF", "#FFFFFF", "#FFFFFF", "#292929")),
                highlight: get(&["list.highlightForeground"], defaults("#2AAAFF", "#0066BF", "#F38518", "#0F4A85")),
                hover: list_hover_css.over(quick_surface),
                dim,
                key_bg: get(&["keybindingLabel.background"], defaults("#8080802B", "#DDDDDD66", "#00000000", "#00000000")),
                key_fg: get(&["keybindingLabel.foreground"], defaults("#CCCCCC", "#555555", "#FFFFFF", "#292929")),
                key_border: get(&["keybindingLabel.border"], defaults("#33333399", "#CCCCCC66", "#6FC3DF", "#0F4A85")),
                key_bottom: get(&["keybindingLabel.bottomBorder"], defaults("#44444499", "#BBBBBB66", "#6FC3DF", "#292929")),
            },
            buttons: ButtonPalette {
                primary: get(&["button.background"], defaults("#0E639C", "#007ACC", "#000000", "#0F4A85")),
                primary_fg: get(&["button.foreground"], C::WHITE),
                primary_hover: get(&["button.hoverBackground"], defaults("#1177BB", "#0062A3", "#000000", "#0F4A85")),
                primary_border: get(&["button.border", "contrastBorder"], C::TRANSPARENT),
                secondary: get(&["button.secondaryBackground", "list.hoverBackground"], hover),
                secondary_fg: get(&["button.secondaryForeground"], fg),
                secondary_hover: get(&["button.secondaryHoverBackground"], hover),
                secondary_border: get(&["button.secondaryBorder", "contrastBorder"], fg.gamma_multiply(0.15)),
            },
            // extensionsActions.ts: regular dark/light prominent roles fall
            // back to the corresponding generic primary token; HC defaults
            // are null (transparent fill, inherited foreground). The border
            // uses extensionButton.border → button.secondaryBorder.
            extension_buttons: ExtensionButtonPalette {
                prominent: get(&["extensionButton.prominentBackground"], match theme.kind {
                    Kind::HighContrastDark|Kind::HighContrastLight=>C::TRANSPARENT,
                    _=>get(&["button.background"],defaults("#0E639C","#007ACC","#000000","#0F4A85")),
                }),
                prominent_fg: get(&["extensionButton.prominentForeground"], match theme.kind {
                    Kind::HighContrastDark|Kind::HighContrastLight=>fg,
                    _=>get(&["button.foreground"],C::WHITE),
                }),
                prominent_hover: get(&["extensionButton.prominentHoverBackground"], match theme.kind {
                    Kind::HighContrastDark|Kind::HighContrastLight=>C::TRANSPARENT,
                    _=>get(&["button.hoverBackground"],defaults("#1177BB","#0062A3","#000000","#0F4A85")),
                }),
                border: get(&["extensionButton.border","button.secondaryBorder","contrastBorder"], match theme.kind {
                    Kind::HighContrastDark|Kind::HighContrastLight=>defaults("#00000000","#00000000","#6FC3DF","#0F4A85"),
                    _=>fg.gamma_multiply(0.15),
                }),
            },
            scm_added: get(&["gitDecoration.addedResourceForeground"], defaults("#81B88B", "#587C0C", "#A1E3AD", "#374E06")),
            scm_modified: get(&["gitDecoration.modifiedResourceForeground"], defaults("#E2C08D", "#895503", "#F2DCA6", "#663902")),
            scm_deleted: get(&["gitDecoration.deletedResourceForeground"], defaults("#C74E39", "#AD0707", "#F48771", "#9A0000")),
            scm_conflicting: get(&["gitDecoration.conflictingResourceForeground"], defaults("#E4676B", "#AD0707", "#F48771", "#9A0000")),
            scm_badge_bg: get(&["badge.background"], defaults("#4D4D4D", "#C4C4C4", "#000000", "#FFFFFF")),
            scm_badge_fg: get(&["badge.foreground"], defaults("#FFFFFF", "#333333", "#FFFFFF", "#292929")),
            syntax: SyntaxPalette::from_theme(theme),
        }
    }

    /// Actual CSS-style list selection over the precise underlying card.
    pub fn list_row_over(self, surface: C, focused: bool) -> C {
        if focused { self.list_active_css } else { self.list_inactive_css }.over(surface)
    }
    pub fn hover_over(self, surface: C) -> C {
        self.list_hover_css.over(surface)
    }
    pub fn focus_over(self, surface: C) -> C {
        self.focus_css.over(surface)
    }
    pub fn search_match_over(self, surface: C) -> C {
        self.search_match_css.over(surface)
    }

    pub fn terminal_selection_for(&self, surface: C, focused: bool) -> C {
        if focused { self.terminal_selection_css } else { self.terminal_inactive_selection_css }.over(surface)
    }

    pub fn scrollbars_over(self, surface: C) -> [C; 3] {
        let raw = [self.scrollbar, self.scrollbar_hover, self.scrollbar_active];
        std::array::from_fn(|i| if raw[i].a() == 255 { raw[i] } else { self.scrollbar_css[i].over(surface) })
    }

    pub fn apply_visuals(self, ctx: &egui::Context, kind: Kind) {
        let mut v = if kind.is_dark() {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        // Code OSS viewCursors: default line cursor 2 logical px, 500ms
        // blink interval. The native text widget paints the primary caret.
        v.text_cursor.stroke = Stroke::new(2., self.caret);
        v.text_cursor.preview = false;
        v.text_cursor.blink = true;
        v.text_cursor.on_duration = 0.5;
        v.text_cursor.off_duration = 0.5;
        v.panel_fill = self.editor;
        v.window_fill = self.widget;
        v.extreme_bg_color = self.control;
        v.faint_bg_color = self.line_highlight;
        v.selection.bg_fill = self.selection;
        v.selection.stroke = Stroke::new(1.0, self.editor_fg);
        v.override_text_color = Some(self.fg);
        v.hyperlink_color = self.link;
        v.warn_fg_color = self.warning;
        v.error_fg_color = self.error;
        v.window_stroke = Stroke::new(1.0, self.edge);
        v.widgets.inactive.bg_fill = self.control;
        v.widgets.inactive.weak_bg_fill = self.control;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.control_edge);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, self.fg);
        v.widgets.noninteractive.bg_fill = self.editor;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.edge);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.fg);
        v.widgets.hovered.bg_fill = self.hover_over(self.control);
        v.widgets.hovered.weak_bg_fill = self.hover_over(self.control);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, self.fg);
        v.widgets.active.bg_fill = self.chip_selected;
        v.widgets.active.weak_bg_fill = self.chip_selected;
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.focus_over(self.chip_selected));
        v.widgets.active.fg_stroke = Stroke::new(1.0, self.fg);
        // Unscoped fallback controls are inputs/secondary interactions,
        // not selected list rows. Match the Modern UI controls radius and
        // keep the border in place on hover instead of egui's default halo.
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, self.control_edge);
        v.widgets.open.bg_fill = self.control;
        v.widgets.open.weak_bg_fill = self.control;
        v.widgets.open.bg_stroke = Stroke::new(1.0, self.focus_over(self.control));
        v.widgets.open.fg_stroke = Stroke::new(1.0, self.fg);
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.rounding = 4.0.into();
            w.expansion = 0.;
        }
        v.window_rounding = 8.0.into();
        ctx.set_visuals(v);
    }
}

#[derive(Clone)]
struct LocalThemeRequest {
    snapshot: ThemeSnapshot,
    user_theme_generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThemeChoice {
    Builtin(Builtin),
    Imported,
}

pub struct ThemePicker {
    effective: ThemeSnapshot,
    imported: Option<ThemeSnapshot>,
    desired_local: Option<LocalThemeRequest>,
    palette: PaintPalette,
    visible: bool,
    query: String,
    focus: bool,
    active_row: usize,
    error: Option<String>,
}

impl Default for ThemePicker {
    fn default() -> Self {
        // The bundled, immutable inputs are verified in fe-theme tests.
        let effective = ThemeSnapshot::builtin(Builtin::Dark2026).expect("bundled Dark 2026 must resolve");
        Self {
            palette: PaintPalette::from_theme(effective.resolved()),
            effective,
            imported: None,
            desired_local: None,
            visible: false,
            query: String::new(),
            focus: false,
            active_row: 0,
            error: None,
        }
    }
}

impl ThemePicker {
    pub fn selected_builtin(&self) -> Option<Builtin> { self.effective.builtin_id() }
    pub fn snapshot(&self) -> &ThemeSnapshot { &self.effective }
    pub fn theme_key(&self) -> ThemeKey { self.effective.key() }
    pub fn effective_label(&self) -> &str { self.effective.label() }
    pub fn requested_local_label(&self) -> Option<&str> {
        self.desired_local.as_ref().map(|request| request.snapshot.label())
    }

    /// Import publishes only a reviewed data snapshot into the picker; it
    /// never changes the active palette until the user explicitly selects it.
    pub fn register_imported(&mut self, snapshot: ThemeSnapshot) {
        if snapshot.builtin_id().is_none() { self.imported = Some(snapshot); }
    }

    fn set_effective(&mut self, snapshot: ThemeSnapshot, ctx: &egui::Context) -> bool {
        if self.effective.key() == snapshot.key() { return false; }
        self.palette = PaintPalette::from_theme(snapshot.resolved());
        self.effective = snapshot;
        self.apply(ctx);
        true
    }

    /// Resolve the effective theme without conflating a workspace override
    /// with a user choice. A local request survives switching roots, but an
    /// explicit user colorTheme edit/reset supersedes it.
    pub fn sync_configured(
        &mut self, configured: Builtin, workspace_override: bool,
        user_theme_generation: u64, ctx: &egui::Context,
    ) -> Result<bool, String> {
        if self.desired_local.as_ref().is_some_and(|request|
            request.user_theme_generation != user_theme_generation) {
            self.desired_local = None;
        }
        if !workspace_override {
            if let Some(request) = &self.desired_local {
                return Ok(self.set_effective(request.snapshot.clone(), ctx));
            }
        }
        if self.selected_builtin() == Some(configured) { return Ok(false); }
        let snapshot = ThemeSnapshot::builtin(configured).map_err(|e| e.to_string())?;
        Ok(self.set_effective(snapshot, ctx))
    }

    fn choose(&mut self, choice: ThemeChoice, user_theme_generation: u64, workspace_override: bool,
        ctx: &egui::Context) -> Result<(), String> {
        match choice {
            ThemeChoice::Builtin(builtin) => {
                self.desired_local = None;
                if !workspace_override { self.set(builtin, ctx)?; }
            }
            ThemeChoice::Imported => {
                let snapshot = self.imported.clone().ok_or("No imported local theme")?;
                self.desired_local = Some(LocalThemeRequest { snapshot: snapshot.clone(), user_theme_generation });
                if !workspace_override { self.set_effective(snapshot, ctx); }
            }
        }
        self.error = None;
        Ok(())
    }
    pub fn palette(&self) -> PaintPalette {
        self.palette
    }
    pub fn is_open(&self) -> bool {
        self.visible
    }
    pub fn open(&mut self) {
        self.visible = true;
        self.query.clear();
        self.focus = true;
        self.active_row = Builtin::ALL.into_iter().position(|theme| Some(theme) == self.selected_builtin())
            .unwrap_or_else(|| if self.imported.as_ref().is_some_and(|theme| theme.key() == self.theme_key()) { Builtin::ALL.len() } else { 0 });
    }
    pub fn close(&mut self) {
        self.visible = false;
        self.focus = false;
    }
    pub fn apply(&self, ctx: &egui::Context) {
        self.palette.apply_visuals(ctx, self.effective.kind());
    }

    /// Explicit builtin selection clears the separate local user request.
    pub fn set(&mut self, builtin: Builtin, ctx: &egui::Context) -> Result<(), String> {
        self.desired_local = None;
        if self.selected_builtin() != Some(builtin) {
            self.set_effective(ThemeSnapshot::builtin(builtin).map_err(|e| e.to_string())?, ctx);
        } else {
            self.apply(ctx);
        }
        self.error = None;
        Ok(())
    }

    /// A returned choice means explicit acceptance, even for the current
    /// rendering. A workspace theme remains authoritative.
    pub(crate) fn show(&mut self, ctx: &egui::Context, user_theme_generation: u64, workspace_override: bool) -> Option<ThemeChoice> {
        if !self.visible {
            return None;
        }
        use super::quick_input;
        let mut chosen = None;
        let mut dismiss = false;
        let p = self.palette.quick;
        quick_input::popup_with_id(ctx, egui::Id::new("fe-code-color-theme-picker"), p, |ui| {
            let response = quick_input::input_with_id(
                ui,
                egui::Id::new("fe-code-color-theme-field"),
                &mut self.query,
                "Select Color Theme",
                p,
                &mut self.focus,
                200,
            );
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                dismiss = true;
            }
            let query = self.query.to_ascii_lowercase();
            let mut options: Vec<_> = Builtin::ALL
                .into_iter()
                .filter(|t| {
                    t.label().to_ascii_lowercase().contains(&query)
                        || t.id().to_ascii_lowercase().contains(&query)
                })
                .map(ThemeChoice::Builtin)
                .collect();
            if self.imported.as_ref().is_some_and(|theme|
                theme.label().to_ascii_lowercase().contains(&query)
                    || theme.resolved().id.to_ascii_lowercase().contains(&query)) {
                options.push(ThemeChoice::Imported);
            }
            if response.changed() {
                self.active_row = 0;
            }
            let down = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));
            let up = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
            if down {
                self.active_row = self.active_row.saturating_add(1);
            }
            if up {
                self.active_row = self.active_row.saturating_sub(1);
            }
            self.active_row = self.active_row.min(options.len().saturating_sub(1));
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            quick_input::list(ui, "builtin-color-theme-options", |ui| {
                if options.is_empty() {
                    quick_input::empty(ui, "No matching color theme", p);
                }
                for (row, theme) in options.iter().enumerate() {
                    let (label, current, local) = match theme {
                        ThemeChoice::Builtin(builtin) => (builtin.label(), Some(*builtin) == self.selected_builtin(), false),
                        ThemeChoice::Imported => {
                            let Some(snapshot) = &self.imported else { continue; };
                            (snapshot.label(), snapshot.key() == self.theme_key(), true)
                        }
                    };
                    let detail = if local && current { "Imported · Current" } else if current { "Current" } else if local { "Imported · Session" } else { "" };
                    let selected = row == self.active_row;
                    let item = quick_input::row(ui, quick_input::Row {
                        label,
                        detail,
                        icon: Some(if current { "check" } else { "" }),
                        icon_color: None,
                        file: None,
                        shortcut: "",
                        matches: &[],
                    }, p, selected);
                    if selected && (up || down) {
                        item.scroll_to_me(None);
                    }
                    if item.clicked() || (enter && selected) {
                        chosen = Some(*theme);
                    }
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(self.palette.error, error);
            }
        });
        self.visible = !dismiss;
        if let Some(theme) = chosen.filter(|_| !dismiss) {
            match self.choose(theme, user_theme_generation, workspace_override, ctx) {
                Ok(()) => {
                    self.close();
                    Some(theme)
                }
                Err(err) => {
                    self.error = Some(err);
                    None
                }
            }
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dark_2026_native_palette_uses_pinned_explicit_colors() {
        let theme = ThemePicker::default();
        let p = theme.palette();
        assert_eq!(p.editor, hex("#121314"));
        assert_eq!(p.sidebar, hex("#191A1B"));
        assert_eq!(p.fg, hex("#BFBFBF"));
        assert_eq!(p.editor_fg, hex("#BBBEBF"));
        assert_eq!(p.accent, hex("#3994BC"));
        assert_eq!(p.link, hex("#48A0C7"));
        assert_eq!(p.syntax.color(TokenKind::Comment), hex("#8b949e"));
    }
    #[test]
    fn dark_connected_tabs_and_css_alpha_match_original_srgb_tokens() {
        let p = ThemePicker::default().palette();
        assert_eq!(p.tab_bar, hex("#202122"));
        assert_eq!(p.list_row_over(p.sidebar, true), hex("#383939"));
        assert_eq!(p.list_row_over(p.sidebar, false), hex("#2C2D2E"));
        assert_eq!(p.hover_over(p.sidebar), hex("#2B2C2D"));
        assert_eq!(p.hover_over(p.quick.surface), hex("#313233"));
        assert_eq!(p.quick.hover, hex("#313233"));
        assert_eq!(p.list_active_fg, hex("#EDEDED"));
        assert_eq!(p.selection, color(Builtin::Dark2026.load().unwrap().color("editor.selectionBackground").unwrap()));
    }

    #[test]
    fn source_scrollbar_and_diff_overlays_are_composited_on_editor() {
        let p = ThemePicker::default().palette();
        let [idle, hover, active] = p.scrollbars_over(p.editor);
        assert_eq!(idle, hex("#606162"));
        assert_eq!(hover, hex("#676869"));
        assert_eq!(active, hex("#6E6F70"));
        assert_eq!(p.diff_added_line, hex("#17231A"));
        assert_eq!(p.diff_removed_line, hex("#2D1919"));
        assert_eq!(p.diff_added_gutter, p.diff_added_line);
        assert_eq!(p.diff_removed_gutter, p.diff_removed_line);
        assert_eq!(p.diff_border, C::TRANSPARENT);
        assert_ne!(p.diff_added_text, p.diff_added_line);
        assert_ne!(p.diff_removed_text, p.diff_removed_line);
        assert_eq!(p.editor_group_border,hex("#272829"));
        assert_eq!(p.editor_sash_hover,hex("#2D6E8A"));
    }

    #[test]
    fn terminal_ansi16_registry_and_inherited_cursor_colors_match_pinned_themes() {
        let cases = [
            (Builtin::Dark2026, ["000000","CD3131","0DBC79","E5E510","2472C8","BC3FBC","11A8CD","E5E5E5","666666","F14C4C","23D18B","F5F543","3B8EEA","D670D6","29B8DB","E5E5E5"]),
            (Builtin::Light2026, ["000000","CD3131","107C10","949800","0451A5","BC05BC","0598BC","555555","666666","F14C4C","14CE14","B5BA00","3B8EEA","D670D6","29B8DB","A5A5A5"]),
            (Builtin::HighContrastDark, ["000000","CD0000","00CD00","CDCD00","0000EE","CD00CD","00CDCD","E5E5E5","7F7F7F","FF0000","00FF00","FFFF00","5C5CFF","FF00FF","00FFFF","FFFFFF"]),
            (Builtin::HighContrastLight, ["292929","CD3131","136C13","949800","0451A5","BC05BC","0598BC","555555","666666","CD3131","00BC00","B5BA00","0451A5","BC05BC","0598BC","A5A5A5"]),
        ];
        for (theme, expected) in cases {
            let p = PaintPalette::from_theme(&theme.load().unwrap());
            assert_eq!(p.terminal_ansi, expected.map(|s| hex(&format!("#{s}"))), "{theme:?}");
        }
        let dark = PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        assert_eq!(dark.terminal_fg, hex("#CCCCCC"));
        assert_eq!(dark.terminal_bg, hex("#191A1B"));
        assert_eq!(dark.terminal_cursor, hex("#BFBFBF"));
        assert_eq!(dark.terminal_cursor_bg, hex("#191A1B"));
        assert_eq!(dark.terminal_selection_for(dark.terminal_bg,true), hex("#1F323B"));
        assert_eq!(dark.terminal_selection_for(dark.terminal_bg,false), hex("#3A3D41"));
        assert!(dark.terminal_selection_fg.is_none());
        let light = PaintPalette::from_theme(&Builtin::Light2026.load().unwrap());
        assert_eq!(light.terminal_fg, hex("#3B3B3B"));
        assert_eq!(light.terminal_bg, hex("#FAFAFD"));
        assert_eq!(light.terminal_cursor, hex("#202020"));
        assert_eq!(light.terminal_cursor_bg, C::WHITE);
        assert_eq!(light.terminal_selection_for(light.terminal_bg,true), hex("#D5E4F6"));
        assert_eq!(light.terminal_selection_for(light.terminal_bg,false), hex("#E5EBF1"));
        let hc_dark = PaintPalette::from_theme(&Builtin::HighContrastDark.load().unwrap());
        let hc_light = PaintPalette::from_theme(&Builtin::HighContrastLight.load().unwrap());
        assert_eq!(hc_dark.terminal_selection_fg, Some(C::BLACK));
        assert_eq!(hc_light.terminal_selection_fg, Some(C::WHITE));
    }

    #[test]
    fn terminal_custom_theme_tokens_override_registry_without_changing_editor() {
        let source = r##"{"colors":{"terminal.ansiGreen":"#019283","terminal.foreground":"#123456",
            "terminal.background":"#202020","terminal.selectionBackground":"#80604080",
            "terminal.selectionForeground":"#FEDCBA","editor.foreground":"#AABBCC"}}"##;
        let theme = fe_theme::resolve_sources("local.json", Kind::Light, |_| Some(source)).unwrap();
        let p = PaintPalette::from_theme(&theme);
        assert_eq!(p.editor_fg, hex("#AABBCC"));
        assert_eq!(p.terminal_fg, hex("#123456"));
        assert_eq!(p.terminal_ansi[2], hex("#019283"));
        assert_eq!(p.terminal_ansi[4], hex("#0451A5"));
        assert_eq!(p.terminal_cursor, p.terminal_fg);
        assert_eq!(p.terminal_cursor_bg, p.terminal_bg);
        assert_eq!(p.terminal_selection_fg, Some(hex("#FEDCBA")));
        assert_eq!(p.terminal_selection_for(p.terminal_bg,true), hex("#504030"));
        assert_eq!(p.terminal_selection_for(p.terminal_bg,false), hex("#383028"));
        let alpha = r##"{"colors":{"terminal.background":"#202020","terminalCursor.foreground":"#80402080",
            "terminalCursor.background":"#20206040","terminal.selectionForeground":"#FEDCBA80"}}"##;
        let theme = fe_theme::resolve_sources("local.json", Kind::Light, |_| Some(alpha)).unwrap();
        let p = PaintPalette::from_theme(&theme);
        assert_eq!(p.terminal_cursor,hex("#503020"));
        assert_eq!(p.terminal_cursor_bg,hex("#202030"));
        assert_eq!(p.terminal_selection_fg,Some(hex("#FEDCBA")));
    }

    #[test]
    fn focused_native_field_uses_theme_border_not_editor_selection_stroke() {
        let p = ThemePicker::default().palette();
        let ctx = egui::Context::default();
        p.apply_visuals(&ctx, Kind::Dark);
        let selection_before = ctx.style().visuals.selection.stroke;
        let mut value = String::from("Search");
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.memory_mut(|m| m.request_focus(egui::Id::new("field-style-test")));
                let response = field_on(ui, p, p.sidebar, egui::vec2(200., 26.),
                    egui::TextEdit::singleline(&mut value).id(egui::Id::new("field-style-test")));
                assert!(response.has_focus());
                assert!((response.rect.height() - 26.).abs() <= 1.);
                assert_eq!(ui.visuals().selection.stroke, selection_before);
            });
        });
        fn focus(shape: &egui::Shape, color: C) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.stroke.color == color && r.rect.height() >= 25.,
                egui::Shape::Vec(v) => v.iter().any(|s| focus(s, color)),
                _ => false,
            }
        }
        let color = p.focus_over(p.quick.input);
        assert!(output.shapes.iter().any(|s| focus(&s.shape, color)));
    }

    #[test]
    fn extension_prominent_button_uses_pinned_independent_tokens_and_compact_geometry(){
        let dark=PaintPalette::from_theme(&Builtin::Dark2026.load().unwrap());
        assert_eq!(dark.extension_buttons.prominent,hex("#297AA0"));
        assert_eq!(dark.extension_buttons.prominent_fg,C::WHITE);
        assert_eq!(dark.extension_buttons.prominent_hover,hex("#2B7DA3"));
        let light=PaintPalette::from_theme(&Builtin::Light2026.load().unwrap());
        assert_eq!(light.extension_buttons.prominent,hex("#0069CC"));
        assert_eq!(light.extension_buttons.prominent_hover,hex("#0064CC"));
        let custom=r##"{"colors":{"button.background":"#111111","button.foreground":"#CCCCCC","button.hoverBackground":"#222222","extensionButton.prominentBackground":"#AABBCC","extensionButton.prominentHoverBackground":"#DDEEFF","extensionButton.prominentForeground":"#123456","extensionButton.border":"#246824"}}"##;
        let theme=fe_theme::resolve_sources("custom.json",Kind::Dark,|_|Some(custom)).unwrap();
        let p=PaintPalette::from_theme(&theme);
        assert_eq!(p.buttons.primary,hex("#111111"));
        assert_eq!(p.extension_buttons.prominent,hex("#AABBCC"));
        assert_eq!(p.extension_buttons.prominent_hover,hex("#DDEEFF"));
        assert_eq!(p.extension_buttons.prominent_fg,hex("#123456"));
        assert_eq!(p.extension_buttons.border,hex("#246824"));
        let fallback=r##"{"colors":{"button.background":"#111111","button.foreground":"#CCCCCC","button.hoverBackground":"#222222"}}"##;
        let theme=fe_theme::resolve_sources("fallback.json",Kind::Light,|_|Some(fallback)).unwrap();
        let fallback_palette=PaintPalette::from_theme(&theme);
        assert_eq!(fallback_palette.extension_buttons.prominent,fallback_palette.buttons.primary);
        assert_eq!(fallback_palette.extension_buttons.prominent_fg,fallback_palette.buttons.primary_fg);
        assert_eq!(fallback_palette.extension_buttons.prominent_hover,fallback_palette.buttons.primary_hover);
        for builtin in [Builtin::HighContrastDark,Builtin::HighContrastLight]{
            let hc=PaintPalette::from_theme(&builtin.load().unwrap());
            assert_eq!(hc.extension_buttons.prominent,C::TRANSPARENT);
            assert_eq!(hc.extension_buttons.prominent_hover,C::TRANSPARENT);
            assert_eq!(hc.extension_buttons.prominent_fg,hc.fg);
        }
        let ctx=egui::Context::default();dark.apply_visuals(&ctx,Kind::Dark);
        let selection=ctx.style().visuals.selection.stroke;
        let output=ctx.run(egui::RawInput::default(),|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                let first=extension_prominent_button(ui,dark,"Install",true);
                let second=extension_prominent_button(ui,dark,"Install",false);
                assert!((first.rect.height()-18.).abs()<=1.);
                assert!((second.rect.height()-18.).abs()<=1.);
                assert!(first.enabled()&&!second.enabled());
                assert_eq!(ui.visuals().selection.stroke,selection);
            });
        });
        fn filled(shape:&egui::Shape,color:C)->bool{
            match shape{
                egui::Shape::Rect(r)=>r.fill==color&&(r.rect.height()-18.).abs()<=1.,
                egui::Shape::Vec(v)=>v.iter().any(|s|filled(s,color)),
                _=>false,
            }
        }
        assert!(output.shapes.iter().any(|s|filled(&s.shape,hex("#297AA0"))));
    }

    #[test]
    fn native_button_roles_resolve_pinned_theme_color_and_paint_source_height() {
        let p = ThemePicker::default().palette();
        assert_eq!(p.buttons.primary, hex("#297AA0"));
        assert_eq!(p.buttons.primary_hover, hex("#2B7DA3"));
        assert_eq!(p.buttons.secondary_hover, hex("#FFFFFF10"));
        assert_eq!(p.buttons.secondary_border, hex("#333536"));
        assert_eq!(p.scm_added, hex("#73C991"));
        assert_eq!(p.scm_modified, hex("#E5BA7D"));
        assert_eq!(p.scm_deleted, hex("#F48771"));
        let ctx = egui::Context::default();
        p.apply_visuals(&ctx, Kind::Dark);
        let global = ctx.style().visuals.selection.stroke;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let first = button(ui, p, "Run", ButtonKind::Primary, true);
                let second = button(ui, p, "Cancel", ButtonKind::Secondary, false);
                assert!((first.rect.height() - 26.).abs() <= 1.);
                assert!((second.rect.height() - 26.).abs() <= 1.);
                assert!(first.enabled() && !second.enabled());
                assert_eq!(ui.visuals().selection.stroke, global);
            });
        });
        fn primary(shape: &egui::Shape, col: C) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == col && (r.rect.height() - 26.).abs() <= 1.,
                egui::Shape::Vec(v) => v.iter().any(|s| primary(s, col)),
                _ => false,
            }
        }
        assert!(output.shapes.iter().any(|s| primary(&s.shape, p.buttons.primary)));
    }

    #[test]
    fn actual_theme_quick_picker_navigation_escape_and_explicit_accept_are_isolated() {
        let ctx = egui::Context::default();
        super::super::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut picker = ThemePicker::default();
        let frame = |picker: &mut ThemePicker, key: Option<egui::Key>| {
            let events = key.map_or_else(Vec::new, |key| {
                [true, false].into_iter().map(|pressed| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }).collect()
            });
            let mut chosen = false;
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000., 700.))),
                events,
                ..Default::default()
            }, |ctx| chosen |= picker.show(ctx, 0, false).is_some());
            chosen
        };
        picker.open();
        assert!(!frame(&mut picker, None));
        assert!(!frame(&mut picker, Some(egui::Key::ArrowDown)));
        assert_eq!(picker.active_row, 1);
        assert_eq!(picker.selected_builtin(), Some(Builtin::Dark2026));
        assert!(!frame(&mut picker, Some(egui::Key::Escape)));
        assert!(!picker.is_open());
        assert_eq!(picker.selected_builtin(), Some(Builtin::Dark2026));
        picker.open();
        assert!(!frame(&mut picker, None));
        assert!(!frame(&mut picker, Some(egui::Key::ArrowDown)));
        assert!(frame(&mut picker, Some(egui::Key::Enter)));
        assert!(!picker.is_open());
        assert_eq!(picker.selected_builtin(), Some(Builtin::Light2026));
        assert!(!ctx.style().visuals.dark_mode);
    }

    fn resolved_local(color: &str, kind: Kind) -> ThemeSnapshot {
        let source=format!(r##"{{"name":"Local theme","colors":{{"editor.background":"{color}","editor.foreground":"#123456"}}}}"##);
        let mut resolved=fe_theme::resolve_sources("local.json",kind, |_|Some(source.as_str())).unwrap();
        resolved.label="Local theme".into();
        ThemeSnapshot::imported(resolved)
    }

    #[test]
    fn desired_local_theme_survives_workspace_override_and_reimport_without_aliasing() {
        let ctx=egui::Context::default();
        let mut picker=ThemePicker::default();
        let before=picker.theme_key();
        let old=resolved_local("#f0e0d0",Kind::Light);
        let old_key=old.key();
        picker.register_imported(old);
        assert_eq!(picker.theme_key(),before); // inventory import is not selection
        picker.choose(ThemeChoice::Imported,7,false,&ctx).unwrap();
        assert_eq!(picker.theme_key(),old_key);
        assert_eq!(picker.palette().editor,hex("#f0e0d0"));
        assert_eq!(picker.effective_label(),"Local theme");
        assert!(picker.selected_builtin().is_none());
        assert!(!ctx.style().visuals.dark_mode);
        // Explicit workspace builtin overrides the local session request;
        // leaving that scope restores exactly the prior snapshot.
        assert!(picker.sync_configured(Builtin::DarkModern,true,7,&ctx).unwrap());
        assert_eq!(picker.selected_builtin(),Some(Builtin::DarkModern));
        assert_eq!(picker.requested_local_label(),Some("Local theme"));
        assert!(picker.sync_configured(Builtin::Dark2026,false,7,&ctx).unwrap());
        assert_eq!(picker.theme_key(),old_key);
        let changed=resolved_local("#101112",Kind::Dark);
        let new_key=changed.key();
        picker.register_imported(changed);
        assert_eq!(picker.theme_key(),old_key);
        picker.choose(ThemeChoice::Imported,7,false,&ctx).unwrap();
        assert_eq!(picker.theme_key(),new_key);
        assert_eq!(picker.palette().editor,hex("#101112"));
        assert!(ctx.style().visuals.dark_mode);
        assert!(picker.sync_configured(Builtin::Light2026,false,8,&ctx).unwrap());
        assert_eq!(picker.requested_local_label(),None);
        assert_eq!(picker.selected_builtin(),Some(Builtin::Light2026));
    }

    #[test]
    fn local_theme_picker_enter_selects_real_registered_generation() {
        let ctx=egui::Context::default();
        super::super::workbench_icons::install(&ctx,egui::FontDefinitions::default());
        let mut picker=ThemePicker::default();
        let theme=resolved_local("#224466",Kind::Dark);
        let key=theme.key();
        picker.register_imported(theme);
        picker.open();
        picker.query="Local theme".into();
        let draw=|picker:&mut ThemePicker, events| {
            let mut result=None;
            let _=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1000.,700.))),events,..Default::default()},|ctx| result=picker.show(ctx,42,false));
            result
        };
        assert_eq!(draw(&mut picker,vec![]),None);
        let enter=egui::Event::Key { key:egui::Key::Enter, physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:egui::Modifiers::NONE };
        assert_eq!(draw(&mut picker,vec![enter]),Some(ThemeChoice::Imported));
        assert_eq!(picker.theme_key(),key);
        assert_eq!(picker.palette().editor,hex("#224466"));
    }

    #[test]
    fn choosing_builtin_updates_real_egui_style_and_palette() {
        let ctx = egui::Context::default();
        let mut theme = ThemePicker::default();
        theme.apply(&ctx);
        assert!(ctx.style().visuals.dark_mode);
        theme.set(Builtin::LightModern, &ctx).unwrap();
        assert!(!ctx.style().visuals.dark_mode);
        assert_eq!(theme.palette().editor, C::WHITE);
        assert_eq!(ctx.style().visuals.panel_fill, C::WHITE);
        theme.set(Builtin::HighContrastLight, &ctx).unwrap();
        assert_eq!(theme.palette().editor_fg, hex("#292929"));
        theme.set(Builtin::Dark2026, &ctx).unwrap();
        assert!(ctx.style().visuals.dark_mode);
    }
}
