//! One native editor surface over a canonical working copy. The workbench
//! owns document lifecycle outside the renderer. Each view supplies its own
//! viewport, widget identity and local render state; it never owns text.
#[path="editor_fonts.rs"]
pub(crate) mod fonts;
#[path="marker_zone_geometry.rs"]
pub(crate) mod marker_zone_geometry;
use super::*;
use crate::group_surface::{FrameInput, Refusal, SurfaceStamp};

/// Distinct namespaces preserve legacy widget and scroll IDs exactly while
/// reserving a separate identity for each group tab view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SurfaceKey {
    Legacy(u64),
    #[allow(dead_code)] // interactive group controls are not yet exposed
    Group(u64),
}

impl SurfaceKey {
    pub(crate) fn widget_id(self) -> egui::Id {
        match self {
            Self::Legacy(copy) => egui::Id::new(("editor", copy)),
            Self::Group(view) => egui::Id::new(("editor-group-view", view)),
        }
    }

    fn scroll_area(self, horizontal: bool) -> egui::ScrollArea {
        let area = egui::ScrollArea::new([horizontal, true]);
        match self {
            Self::Legacy(copy) => area.id_salt(copy),
            Self::Group(view) => area.id_salt(("editor-group-scroll", view)),
        }
    }
}

/// Source editorOptions.ts and scrollbarState.ts: auto-visible editor
/// thumb, default width 14, min slider 20; Modern UI rounded slider radius 4.
/// egui exposes one width for both axes, so the horizontal bar currently
/// shares 14px rather than Code OSS's separate 12px default.
fn editor_scroll_style(ui: &mut egui::Ui, paint: theme_ui::PaintPalette) {
    let style = ui.style_mut();
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: false,
        bar_width: 14.,
        handle_min_length: 20.,
        bar_inner_margin: 0.,
        bar_outer_margin: 0.,
        foreground_color: false,
        ..egui::style::ScrollStyle::solid()
    };
    let [idle, hover, active] = paint.scrollbars_over(paint.editor);
    // This child contains the actual editor surface only. Do not change
    // workbench controls, text selection, caret, or glyph colors.
    style.visuals.extreme_bg_color = paint.editor;
    for (widget, color) in [
        (&mut style.visuals.widgets.inactive, idle),
        (&mut style.visuals.widgets.hovered, hover),
        (&mut style.visuals.widgets.active, active),
    ] {
        widget.bg_fill = color;
        widget.weak_bg_fill = color;
        widget.rounding = 4.0.into();
        widget.expansion = 0.;
    }
}

/// Sole canonical model and independent live virtual State. The expected
/// stamp must come from the exact coordinator token. The supplied scalar
/// selection, if any, must have been remapped to that same document stamp;
/// it is mandatory for a passive small view.
pub(crate) struct SurfaceView<'a> {
    pub key: SurfaceKey,
    pub copy_id: u64,
    pub path: Option<&'a Path>,
    pub model: &'a mut model::Model,
    pub viewport: Option<&'a mut virtual_editor::State>,
    pub expected: SurfaceStamp,
    pub current_selection: Option<(usize, usize)>,
    /// Explicit small-view restoration against the current layout, not old
    /// screen pixels. Virtual State owns its own retained viewport.
    pub scroll_restore: Option<SurfaceScroll>,
}

/// Borrow only the render services and local view context. Simultaneous
/// group panes supply distinct layout, minimap and selection state and
/// unique parent UIs. Shared copy-level services (syntax workers, canonical
/// edit history) are serially borrowed, not duplicated. Only the elected
/// input owner consumes pending focus/selection or updates active status.
pub(crate) struct SurfaceContext<'a> {
    pub root: Option<&'a Path>,
    pub settings: &'a fe_settings::Settings,
    pub theme: &'a theme_ui::ThemePicker,
    pub layout: &'a mut syntax_view::LayoutCache,
    pub big_syntax: &'a mut virtual_syntax::VirtualSyntax,
    pub textmate: &'a mut textmate_ui::TextMateUi,
    pub mini: &'a mut minimap::Minimap,
    pub edits: &'a mut edit_commands::EditDriver,
    pub multi: &'a mut multicursor::MultiCursorDriver,
    pub small_ime: &'a mut small_ime::SmallIme,
    pub gutter_drag: &'a mut Option<(u64, usize)>,
    pub status_column: &'a mut cursor_columns::StatusCache,
    pub focus_editor: &'a mut bool,
    pub select: &'a mut Option<(usize, usize)>,
    pub focus_on_pending_selection: bool,
    pub wrap_override: Option<bool>,
    pub status: &'a mut String,
    pub line: &'a mut usize,
    pub col: &'a mut usize,
}

/// Scroll coordinates independent of a particular galley wrap width. The
/// intra-line displacement is in physical UI points from the first visual
/// row of this logical line; it may span multiple wrapped rows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SurfaceScroll {
    pub first_row: usize,
    pub within_row: f32,
    pub horizontal: f32,
}

/// Exact post-paint information for coordinator recording before another
/// view paints the same document. Virtual State retains its own fractional
/// scroll directly. The virtual response is observational: the workbench
/// must revalidate any pointer-selection stamp before activating a pane.
#[allow(dead_code)] // interactive groups will consume this after the live extraction gate
pub(crate) struct SurfaceObservation {
    pub before: SurfaceStamp,
    pub after: SurfaceStamp,
    pub selection: (usize, usize),
    pub first_row: usize,
    pub painted_first_row: usize,
    pub scroll_id: Option<egui::Id>,
    pub scroll_offset: egui::Vec2,
    pub scroll: SurfaceScroll,
    /// Real editor viewport (virtual includes its own scrollbar, so this
    /// rectangle alone is never sufficient to accept pointer selection).
    pub content_rect: egui::Rect,
    pub pointer_selection: Option<(usize, usize)>,
    pub pointer_stamp: Option<(u64, u64)>,
    pub visual_rows: usize,
    pub virtual_response: Option<virtual_editor::OwnedResponse>,
}

impl App {
    pub(crate) fn editor_surface(
        &mut self,
        ui: &mut egui::Ui,
        c: &egui::Context,
        i: usize,
        paint: theme_ui::PaintPalette,
        input: &mut FrameInput,
    ) {
        let t = &mut self.tabs[i];
        let key = SurfaceKey::Legacy(t.id);
        let id = key.widget_id();
        if let Err(reason) = input.preflight(id) {
            self.status = format!("Stale editor surface: {reason:?}");
            c.request_repaint();
            return;
        }
        // A large paste must not hit the whole-document editor for
        // even one frame. Transfer selection before events are applied.
        if t.viewport.is_none() && !self.small_ime.active() && input.is_owner(id) {
            let incoming = if c.memory(|m| m.has_focus(id)) {
                c.input(|i| {
                    i.events
                        .iter()
                        .map(|e| match e {
                            egui::Event::Text(s) | egui::Event::Paste(s) => s.len(),
                            _ => 0,
                        })
                        .sum::<usize>()
                })
            } else {
                0
            };
            if t.model.text.len().saturating_add(incoming) >= model::VIRTUAL_THRESHOLD {
                let sel = egui::TextEdit::load_state(c, id)
                    .and_then(|s| s.cursor.char_range())
                    .map(|r| (r.secondary.index, r.primary.index))
                    .unwrap_or((0, 0));
                let mut state = virtual_editor::State::default();
                state.select(&t.model.doc, sel.0, sel.1);
                t.promote(state);
            }
        }
        let expected = SurfaceStamp::capture(&t.model.doc);
        let result = paint_surface(
            ui,
            c,
            paint,
            input,
            SurfaceContext {
                root: self.root.as_ref().map(|w| w.root()),
                settings: &self.prefs.values,
                theme: &self.theme,
                layout: &mut self.layout,
                big_syntax: &mut self.big_syntax,
                textmate: &mut self.textmate,
                mini: &mut self.mini,
                edits: &mut self.edits,
                multi: &mut self.multi,
                small_ime: &mut self.small_ime,
                gutter_drag: &mut self.gutter_drag,
                status_column: &mut self.status_column,
                focus_editor: &mut self.focus_editor,
                select: &mut self.select,
                focus_on_pending_selection: !self.find.is_open(),
                wrap_override: self.wrap_override,
                status: &mut self.status,
                line: &mut self.line,
                col: &mut self.col,
            },
            SurfaceView {
                key,
                copy_id: t.id,
                path: t.path.as_deref(),
                model: &mut t.model,
                viewport: t.viewport.as_mut(),
                expected,
                current_selection: None,
                scroll_restore: None,
            },
        );
        match result {
            Ok(_observation) =>
            {
                #[cfg(test)]
                if let Some(id) = _observation.scroll_id {
                    self.observed_text_scroll = Some((id, _observation.scroll_offset.x));
                    self.observed_first_row = _observation.painted_first_row;
                    self.observed_visual_rows = _observation.visual_rows;
                }
            }
            Err(reason) => {
                self.status = format!("Stale editor surface: {reason:?}");
                c.request_repaint();
            }
        }
    }
}

fn logical_top(doc: &fe_buffer::Document, galley: &egui::Galley, row: usize) -> f32 {
    let scalar = doc
        .line_start_char(row.min(doc.line_count().saturating_sub(1)))
        .unwrap_or_default();
    // Lone CR is projected to LF by the real cache without changing scalar
    // offsets. Canonical line starts are therefore also galley scalar starts.
    let cursor = galley.from_ccursor(egui::text::CCursor {
        index: scalar,
        prefer_next_row: true,
    });
    galley
        .rows
        .get(cursor.rcursor.row)
        .map_or(0., |r| r.rect.top())
}

fn finite_positive(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.)
    } else {
        0.
    }
}

fn scroll_from_anchor(
    doc: &fe_buffer::Document,
    galley: &egui::Galley,
    anchor: SurfaceScroll,
    horizontal: bool,
) -> egui::Vec2 {
    let row = anchor.first_row.min(doc.line_count().saturating_sub(1));
    let start = logical_top(doc, galley, row);
    let end = if row + 1 < doc.line_count() {
        logical_top(doc, galley, row + 1)
    } else {
        galley.size().y
    };
    // If the pane width changed, the old wrap-continuation offset might
    // extend past this paragraph. Do not accidentally restore into the next
    // logical line. ScrollArea clamps again against its actual viewport.
    let inside = finite_positive(anchor.within_row).min((end - start - 0.01).max(0.));
    egui::vec2(
        if horizontal {
            finite_positive(anchor.horizontal)
        } else {
            0.
        },
        start + inside,
    )
}

fn anchor_from_scroll(
    doc: &fe_buffer::Document,
    galley: &egui::Galley,
    offset: egui::Vec2,
) -> SurfaceScroll {
    let y = finite_positive(offset.y);
    let visual = galley
        .rows
        .partition_point(|r| r.rect.top() <= y)
        .saturating_sub(1);
    let row = galley
        .from_rcursor(egui::epaint::text::cursor::RCursor {
            row: visual,
            column: 0,
        })
        .pcursor
        .paragraph
        .min(doc.line_count().saturating_sub(1));
    SurfaceScroll {
        first_row: row,
        within_row: (y - logical_top(doc, galley, row)).max(0.),
        horizontal: finite_positive(offset.x),
    }
}

pub(crate) fn paint_surface(
    ui: &mut egui::Ui,
    c: &egui::Context,
    paint: theme_ui::PaintPalette,
    input: &mut FrameInput,
    ctx: SurfaceContext<'_>,
    view: SurfaceView<'_>,
) -> Result<SurfaceObservation, Refusal> {
    let SurfaceView {
        key,
        copy_id,
        path,
        model,
        viewport,
        expected,
        current_selection,
        scroll_restore,
    } = view;
    if SurfaceStamp::capture(&model.doc) != expected {
        return Err(Refusal::StaleDocument);
    }
    if viewport.is_some() != model.is_virtualized() {
        return Err(Refusal::MismatchedViewport);
    }
    let id = key.widget_id();
    let owner = input.preflight(id)?;
    if !owner && viewport.is_none() && current_selection.is_none() {
        return Err(Refusal::MissingPassiveSelection);
    }
    let (crumb, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.), egui::Sense::hover());
    let rel = path
        .and_then(|p| {
            ctx.root
                .and_then(|root| p.strip_prefix(root).ok())
                .or_else(|| p.file_name().map(Path::new))
        })
        .unwrap_or_else(|| Path::new("Untitled"));
    let mut x = crumb.left() + 12.;
    for (n, seg) in rel.iter().enumerate() {
        if n > 0 {
            workbench_icons::paint(
                ui,
                egui::pos2(x + 7., crumb.center().y),
                "chevron-right",
                14.,
                paint.dim,
            );
            x += 18.
        }
        if n + 1 == rel.iter().count() {
            workbench_icons::paint(
                ui,
                egui::pos2(x + 8., crumb.center().y),
                "file-code",
                14.,
                paint.dim,
            );
            x += 20.;
        }
        let g = ui.painter().layout_no_wrap(
            seg.to_string_lossy().into_owned(),
            egui::FontId::proportional(13.),
            paint.dim,
        );
        let w = g.size();
        ui.painter()
            .galley(egui::pos2(x, crumb.center().y - w.y * 0.5), g, paint.dim);
        x += w.x + 2.;
    }
    // Keep minimap independent of caret: navigation scrolls but never selects text.
    let bounds = ui.available_rect_before_wrap();
    let width = if ctx.settings.minimap_enabled && bounds.width() >= 430. {
        (bounds.width() * 0.12).clamp(60., 100.)
    } else {
        0.
    };
    let edrect = egui::Rect::from_min_max(
        bounds.min,
        egui::pos2(bounds.right() - width, bounds.bottom()),
    );
    let maprect = egui::Rect::from_min_max(
        egui::pos2(edrect.right() + 2., bounds.top() + 3.),
        bounds.max,
    );
    virtual_editor::font_zoom::observe(ui, edrect, ctx.settings.mouse_wheel_zoom);
    let (fontsize, lineheight) = virtual_editor::font_zoom::metrics(c, ctx.settings);
    let surface_font=fonts::id(c,ctx.settings,fontsize);
    let linenos = ctx.settings.line_numbers;
    let page = (bounds.height() / lineheight).floor().max(1.) as usize;
    let mut editor_ui = ui.new_child(egui::UiBuilder::new().max_rect(edrect));
    editor_ui.set_clip_rect(edrect.intersect(ui.clip_rect()));
    let syntax_path = path.unwrap_or(Path::new(""));
    let lang = fe_syntax::Language::from_path(syntax_path);
    let epoch = model.doc.change_epoch();
    let instance = model.doc.instance_id();
    let tab_id = copy_id;
    let theme = ctx.theme.theme_key();
    if lang == fe_syntax::Language::Plain && !syntax_path.as_os_str().is_empty() {
        ctx.textmate
            .request(c, tab_id, syntax_path, &model.doc, ctx.theme.snapshot());
    }
    let external = ctx
        .textmate
        .for_revision(tab_id, instance, epoch, syntax_path, theme)
        .filter(|h| !h.tokens.is_empty());
    if let Some(v) = viewport {
        // The same frame gate covers small and virtual views.
        let allowed = input.claim_virtual(id)?;
        let focus = allowed && std::mem::take(ctx.focus_editor);
        // Legacy State may have been created before the owned renderer
        // existed (new large file or one-view promotion). Bind its real
        // existing endpoints, not a new synthetic selection. Grouped views
        // must supply exact coordinator-remapped endpoints when stale.
        let restore = current_selection
            .or_else(|| matches!(key, SurfaceKey::Legacy(_)).then(|| v.endpoints(&model.doc)));
        if let Some((a, b)) = restore {
            v.remap_selection(&model.doc, a, b);
        }
        if allowed {
            if let Some((a, b)) = ctx.select.take() {
                v.select(&model.doc, a, b);
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        ctx.big_syntax.request(c, copy_id, &model.doc, lang);
        let virtual_response = if ctx
            .big_syntax
            .for_revision(copy_id, instance, model.doc.change_epoch())
            .is_some()
            || external.is_some()
        {
            let tab_id = copy_id;
            let mut style = |ui: &egui::Ui,
                             frag: virtual_editor::RowText,
                             font: &egui::FontId,
                             col: C| {
                if let Some(h) = external.filter(|_| frag.epoch == epoch) {
                    let mut job =
                        grammar_paint::job(&frag.text, frag.start_byte, h, font.clone(), col, None);
                    job.tab_width_overrides = frag.tab_width_overrides;
                    return ui.fonts(|f| f.layout_job(job));
                }
                let spans = ctx.big_syntax.for_revision(tab_id, instance, frag.epoch);
                virtual_syntax::row(ui, frag, font, col, spans, paint.syntax)
            };
            virtual_editor::show_styled_owned_font(
                &mut editor_ui,
                id,
                v,
                &mut model.doc,
                focus,
                ctx.settings,
                &surface_font,
                Some(&mut style),
                allowed,
            )
        } else {
            virtual_editor::show_styled_owned_font(
                &mut editor_ui,
                id,
                v,
                &mut model.doc,
                focus,
                ctx.settings,
                &surface_font,
                None,
                allowed,
            )
        };
        let can_navigate =
            allowed && !virtual_response.stale_selection && !virtual_response.input_claim_denied;
        if let Some(first) = ctx.mini.render_owned(
            ui,
            copy_id,
            &model.doc,
            maprect,
            v.first_visible_row(),
            page,
            None,
            can_navigate,
        ) {
            v.scroll_to_row(first + page / 2);
            c.request_repaint();
        }

        if can_navigate {
            *ctx.line = v.head.row + 1;
            *ctx.col = ctx.status_column.get(
                copy_id,
                &model.doc,
                v.head.row,
                v.head.col,
                ctx.settings.tab_size as usize,
            );
        }
        return Ok(SurfaceObservation {
            before: expected,
            after: SurfaceStamp::capture(&model.doc),
            selection: v.endpoints(&model.doc),
            first_row: v.first_visible_row(),
            painted_first_row: v.first_visible_row(),
            scroll_id: None,
            scroll_offset: egui::Vec2::ZERO,
            scroll: SurfaceScroll {
                first_row: v.first_visible_row(),
                ..Default::default()
            },
            content_rect: edrect.intersect(ui.clip_rect()),
            pointer_selection: virtual_response.pointer_selection,
            pointer_stamp: virtual_response.pointer_stamp,
            visual_rows: 0,
            virtual_response: Some(virtual_response),
        });
    }
    let request_focus = owner && std::mem::take(ctx.focus_editor);
    let command_selection = if owner { ctx.select.take() } else { None };
    let pending_selection = command_selection.or(current_selection);
    let focus_on_pending_selection =
        owner && command_selection.is_some() && ctx.focus_on_pending_selection;
    let mode = ctx.wrap_override.map_or(ctx.settings.word_wrap, |on| {
        if on {
            fe_settings::WordWrap::On
        } else {
            fe_settings::WordWrap::Off
        }
    });
    let wrapping = mode != fe_settings::WordWrap::Off;
    let horizontal = matches!(
        mode,
        fe_settings::WordWrap::Off | fe_settings::WordWrap::WordWrapColumn
    );
    let font = surface_font;
    let digit_width = editor_ui.fonts(|f| {
        ('0'..='9')
            .map(|ch| f.glyph_width(&font, ch))
            .fold(0., f32::max)
    });
    let indent = prefs::content_left(model.doc.line_count(), linenos, lineheight, digit_width);
    let wrap = prefs::wrap_width(
        mode,
        edrect.width() - indent - 14. - 6.,
        ctx.settings.word_wrap_column,
        digit_width,
    );
    // Only a caller-requested restore needs the current galley before
    // ScrollArea begins. This is the very same layout cache and arguments
    // that the widget will use, so its subsequent layouter reuses the result.
    let zone=if owner{marker_zone_geometry::active(c,id,model.doc.instance_id(),model.doc.change_epoch())}else{None};
    let restore = scroll_restore.map(|anchor| {
        let galley = ctx.layout.layout_with_font(
            &editor_ui,
            lang,
            &model.text,
            wrap,
            font.clone(),
            lineheight,
            ctx.settings.tab_size,
            external.map(|h| (tab_id, epoch, h)),
        );
        let galley=marker_zone_geometry::reserve(c,zone,lineheight,galley);
        scroll_from_anchor(&model.doc, &galley, anchor, horizontal)
    });
    // A passive view may scroll independently with its actual wheel or bar;
    // only the chosen text owner may drag content or take editor focus.
    editor_scroll_style(&mut editor_ui, paint);
    let mut area = key
        .scroll_area(horizontal)
        .drag_to_scroll(owner)
        .auto_shrink([false, false]);
    if let Some(offset) = restore {
        area = area.scroll_offset(offset);
    }
    let breakpoint_markers=super::breakpoint_gutter::for_document(c,Some(copy_id),instance,epoch);
    let drawn = area.show(&mut editor_ui, |ui| {
        let h = ui.available_height();
        let cache = &mut *ctx.layout;
        let mut layouter = |ui: &egui::Ui, s: &str, _width: f32| {
            let base=cache.layout_with_font(
                ui,
                lang,
                s,
                wrap,
                font.clone(),
                lineheight,
                ctx.settings.tab_size,
                external.map(|h| (tab_id, epoch, h)),
            );
            marker_zone_geometry::reserve(c,zone,lineheight,base)
        };
        // Code-OSS margin/margin.ts and lineNumbers.ts: the gutter
        // shares vertical scroll with text, never horizontal scroll.
        let original_clip = ui.clip_rect();
        let content_left = edrect.left() + indent;
        let textclip = original_clip.intersect(egui::Rect::from_min_max(
            egui::pos2(content_left, edrect.top()),
            edrect.max,
        ));
        let margin_clip = original_clip.intersect(egui::Rect::from_min_max(
            edrect.min,
            egui::pos2(content_left, edrect.bottom()),
        ));
        let gutter_painter = ui.painter().with_clip_rect(margin_clip);
        let breakpoint_hover=if owner {breakpoint_markers.as_ref().and_then(|markers|markers.hover(ui,edrect,original_clip,lineheight))}else{None};
        let highlight_painter = ui.painter().with_clip_rect(edrect.intersect(original_clip));
        ui.set_clip_rect(textclip);
        let underlay = highlight_painter.add(egui::Shape::Noop);
        let spec = group_surface::SmallSurface {
            widget_id: id,
            copy_id,
            expected,
            pending_selection,
            request_focus,
            focus_on_pending_selection,
            min_size: egui::vec2(ui.available_width(), h),
            margin: egui::Margin {
                left: indent,
                right: 6.,
                top: 2.,
                bottom: 2.,
            },
        };
        let frame = match group_surface::paint_small(ui, input, model, spec, &mut layouter) {
            Ok(result) => result,
            Err(reason) => {
                ui.set_clip_rect(original_clip);
                return Err(reason);
            }
        };
        if let Some((copy, before, after, old, new)) = frame.audit.external_edit() {
            ctx.edits.note_external(copy, before, after, old, new);
        }
        if let group_surface::EditAudit::Rejected(reason) = frame.audit.edit {
            *ctx.status = reason.into();
            *ctx.select = frame.audit.recovery_selection();
            c.request_repaint();
            ui.set_clip_rect(original_clip);
            return Ok((layouter(ui, &model.text, wrap), frame.audit.selection, None));
        }
        let selection = frame.audit.selection;
        let out = frame.output;
        if let Some(r)=zone.filter(|r|r.instance==model.doc.instance_id() && r.epoch==model.doc.change_epoch()){
            marker_zone_geometry::publish(ui,Some(r),&out.galley,out.galley_pos,egui::Rect::from_min_max(egui::pos2(content_left,edrect.top()),edrect.max),original_clip);
        }
        // Passive native TextEdit owns immutable text; this is only a
        // geometric intent from the real galley, never a focus/selection
        // change or replay of the frame's keyboard input.
        let hit_rect = textclip.intersect(out.text_clip_rect);
        let pressed = ui.input(|i| {
            if i.pointer.primary_pressed()
                && !(i.modifiers.shift
                    || i.modifiers.ctrl
                    || i.modifiers.alt
                    || i.modifiers.command
                    || i.modifiers.mac_cmd)
            {
                i.pointer.interact_pos()
            } else {
                None
            }
        });
        let pointer = pressed
            .filter(|pt| {
                !owner
                    && hit_rect.contains(*pt)
                    && out.response.contains_pointer()
                    && ui.rect_contains_pointer(hit_rect)
            })
            .map(|pt| {
                let scalar = out
                    .galley
                    .cursor_from_pos(pt - out.galley_pos)
                    .ccursor
                    .index;
                small_input::snap_selection_with_mirror(&model.doc, &model.text, (scalar, scalar))
            });
        // Use this frame's caret rather than stale status-bar metadata.
        let render_range = out.cursor_range.or_else(|| {
            if owner {
                None
            } else {
                out.state.cursor.range(&out.galley)
            }
        });
        if owner {
            if let Some(range)=out.cursor_range.or_else(||out.state.cursor.range(&out.galley)) {
                let caret=out.galley.pos_from_cursor(&range.primary).translate(out.galley_pos.to_vec2());
                virtual_editor::surface_caret::publish(ui,id,&model.doc,range.primary.ccursor.index,caret,
                    edrect.intersect(original_clip),lineheight,fontsize);
            }
        }
        let active_line = render_range.map_or(*ctx.line, |r| r.primary.pcursor.paragraph + 1);
        if owner {
            let (press, down, point) = ui.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.pointer.primary_down(),
                    i.pointer.interact_pos(),
                )
            });
            if let Some(point) =
                point.filter(|pt| original_clip.contains(*pt) && edrect.contains(*pt))
            {
                let hit=out.galley.cursor_from_pos(point-out.galley_pos);
                let row=hit.pcursor.paragraph;
                let before = content_left;
                if press {
                    // First fixed glyph lane is distinct from line-number
                    // selection. Require the actual visual row's y bounds;
                    // blank area below text must not toggle the last line.
                    if let Some(markers)=breakpoint_markers.as_ref().filter(|_|model.doc.change_epoch()==epoch) {
                        if out.galley.rows.get(hit.rcursor.row).is_some_and(|visual|{
                            let y=visual.rect.translate(out.galley_pos.to_vec2());point.y>=y.top()&&point.y<y.bottom()
                        }) && markers.click(ui,point,edrect,original_clip,lineheight,row) {
                            // The glyph lane is outside TextEdit's clipped
                            // text response. Keep its exact owner focused
                            // without changing the existing caret/selection.
                            ui.memory_mut(|m|m.request_focus(id));
                        }
                    }
                    *ctx.gutter_drag = (linenos != fe_settings::LineNumbers::Off
                        && point.x >= edrect.left() + lineheight
                        && point.x < before - super::prefs::DECORATIONS + 4.)
                        .then_some((copy_id, row));
                }
                if let Some((tab, a)) = *ctx.gutter_drag {
                    if tab == copy_id && (down || press) {
                        let next = line_select::rows(&model.doc, a, row);
                        let same = out.cursor_range.is_some_and(|range| {
                            (range.secondary.ccursor.index, range.primary.ccursor.index) == next
                        });
                        if !same {
                            *ctx.select = Some(next);
                            *ctx.focus_editor = true;
                            c.request_repaint();
                        }
                    }
                }
            }
            if !down && !press {
                *ctx.gutter_drag = None;
            }
            ctx.multi.paint_model(ui, copy_id, model, &out);
            ctx.small_ime.paint_model(
                ui,
                small_ime::View {
                    widget: id,
                    copy: copy_id,
                    path,
                },
                model,
                &out,
                &font,
            );
        }
        if let Some(cur) = render_range {
            let focused = out.response.has_focus() && ui.input(|i| i.focused && i.viewport().focused.unwrap_or(true));
            let (margin, content) = ctx.settings.current_line_regions(focused, cur.primary.ccursor.index == cur.secondary.ccursor.index);
            if margin || content {
                if let Some(row) = out.galley.rows.get(cur.primary.rcursor.row) {
                    let r = egui::Rect::from_min_max(
                        egui::pos2(if margin { edrect.left() } else { content_left }, out.galley_pos.y + row.rect.top()),
                        egui::pos2(if content { edrect.right() } else { content_left }, out.galley_pos.y + row.rect.bottom()),
                    );
                    if r.is_positive() {
                        let mut shapes = vec![egui::Shape::rect_filled(r, 0., if focused { paint.line_highlight } else { paint.inactive_line })];
                        if paint.line_border != C::TRANSPARENT {
                            shapes.push(egui::Shape::rect_stroke(r.shrink(1.), 0., Stroke::new(2., paint.line_border)));
                        }
                        highlight_painter.set(underlay, egui::Shape::Vec(shapes));
                    }
                }
            }
        }
        let mut n = 0;
        let mut first = true;
        let mut scalar = 0;
        let primary = render_range
            .map(|r| {
                r.primary.ccursor.index.min(r.secondary.ccursor.index)
                    ..r.primary.ccursor.index.max(r.secondary.ccursor.index)
            })
            .unwrap_or(0..0);
        for row in &out.galley.rows {
            let y = out.galley_pos.y + row.rect.center().y;
            if y > ui.clip_rect().bottom() {
                break;
            }
            if y >= ui.clip_rect().top() - lineheight {
                row_decor::paint(
                    ui.painter(),
                    row_decor::Decoration {
                        mode: ctx.settings.render_whitespace,
                        selection: primary.clone(),
                        base: scalar,
                        prefix: first,
                        suffix: row.ends_with_newline
                            || scalar + row.glyphs.len() == model.doc.len_chars(),
                        tab: ctx.settings.tab_size as usize,
                        guides: ctx.settings.guides_indentation,
                        color: paint.whitespace,
                        guide: paint.guide,
                        glyphs: &row.glyphs,
                        origin: out.galley_pos,
                        y: (out.galley_pos.y + row.rect.top())
                            ..(out.galley_pos.y + row.rect.bottom()),
                    },
                );
            }
            scalar += row.glyphs.len() + usize::from(row.ends_with_newline);
            if first && y >= ui.clip_rect().top() - 10. {
                if let Some(markers)=breakpoint_markers.as_ref().filter(|_|model.doc.change_epoch()==epoch) {
                    let hovered=breakpoint_hover.is_some_and(|point|point.y>=out.galley_pos.y+row.rect.top()&&point.y<out.galley_pos.y+row.rect.bottom());
                    markers.paint(&gutter_painter,n,edrect.left(),y,lineheight,hovered);
                }
                if let Some(label) = prefs::line_label(linenos, n + 1, active_line) {
                    let (number_x, left_align) = prefs::line_number_anchor(
                        linenos, n + 1, active_line, edrect.left(), content_left, lineheight,
                    );
                    gutter_painter.text(
                        egui::pos2(number_x, y + prefs::line_number_y_offset(lineheight)),
                        if left_align { egui::Align2::LEFT_CENTER } else { egui::Align2::RIGHT_CENTER },
                        label,
                        font.clone(),
                        if active_line == n + 1 {
                            paint.active_gutter
                        } else {
                            paint.gutter
                        },
                    );
                }
            }
            first = row.ends_with_newline;
            if row.ends_with_newline {
                n += 1
            }
        }
        if let Some(cur) = render_range.filter(|_| owner) {
            let row = cur.primary.pcursor.paragraph;
            let offset = cur.primary.pcursor.offset;
            *ctx.line = row + 1;
            *ctx.col = ctx.status_column.get(
                copy_id,
                &model.doc,
                row,
                offset,
                ctx.settings.tab_size as usize,
            );
        }
        ui.set_clip_rect(original_clip);
        Ok((out.galley, selection, pointer))
    });
    let (galley, selection, pointer_selection) = drawn.inner?;
    let view_row = (drawn.state.offset.y / lineheight) as usize;
    let logical_at = |visual_row| {
        if wrapping {
            galley
                .from_rcursor(egui::epaint::text::cursor::RCursor {
                    row: visual_row,
                    column: 0,
                })
                .pcursor
                .paragraph
        } else {
            visual_row
        }
    };
    let legacy = matches!(key, SurfaceKey::Legacy(_));
    let actual_scroll = anchor_from_scroll(&model.doc, &galley, drawn.state.offset);
    let first_logical = if legacy {
        logical_at(view_row)
    } else {
        actual_scroll.first_row
    };
    let logical_page = if !legacy {
        let end = anchor_from_scroll(
            &model.doc,
            &galley,
            drawn.state.offset + egui::vec2(0., drawn.inner_rect.height()),
        );
        end.first_row.saturating_sub(first_logical).max(1)
    } else if wrapping {
        logical_at(view_row.saturating_add(page))
            .saturating_sub(first_logical)
            .max(1)
    } else {
        page
    };
    let mut scroll_offset = drawn.state.offset;
    if let Some(first) = ctx.mini.render_owned(
        ui,
        copy_id,
        &model.doc,
        maprect,
        first_logical,
        logical_page,
        if wrapping { None } else { Some(&galley) },
        owner,
    ) {
        let mut area = drawn.state;
        let visual = if wrapping {
            galley
                .from_pcursor(egui::epaint::text::cursor::PCursor {
                    paragraph: first,
                    offset: 0,
                    prefer_next_row: false,
                })
                .rcursor
                .row
        } else {
            first
        };
        let y = if legacy {
            visual as f32 * lineheight
        } else {
            logical_top(&model.doc, &galley, first)
        };
        area.offset.y = y.min((drawn.content_size.y - drawn.inner_rect.height()).max(0.));
        scroll_offset = area.offset;
        area.store(c, drawn.id);
        c.request_repaint();
    }
    let after = SurfaceStamp::capture(&model.doc);
    let scroll = anchor_from_scroll(&model.doc, &galley, scroll_offset);
    Ok(SurfaceObservation {
        before: expected,
        after,
        selection,
        first_row: scroll.first_row,
        painted_first_row: first_logical,
        scroll_id: Some(drawn.id),
        scroll_offset,
        scroll,
        content_rect: drawn.inner_rect.intersect(edrect).intersect(ui.clip_rect()),
        pointer_selection,
        pointer_stamp: pointer_selection.map(|_| (after.instance, after.epoch)),
        visual_rows: galley.rows.len(),
        virtual_response: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_small_editor_scroll_area_paints_source_width_and_css_slider_color() {
        let ctx = egui::Context::default();
        let p = theme_ui::ThemePicker::default().palette();
        p.apply_visuals(&ctx, fe_theme::Kind::Dark);
        let frame = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500., 240.))),
            ..Default::default()
        };
        let draw = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let selection = ui.visuals().selection;
                editor_scroll_style(ui, p);
                assert_eq!(ui.visuals().selection.bg_fill, selection.bg_fill);
                egui::ScrollArea::vertical().id_salt("source-slider").show(ui, |ui| {
                    ui.allocate_space(egui::vec2(20., 40_000.));
                });
            });
        };
        // The native ScrollArea animates visible width from zero when
        // overflow first appears. Deterministically settle it, then prove
        // final actual paint geometry instead of inspecting an early fade.
        for i in 0..16 {
            let mut warm = frame.clone();
            warm.time = Some(i as f64 * 0.05);
            let _ = ctx.run(warm, draw);
        }
        let mut frame = frame;
        frame.time = Some(0.85);
        let output = ctx.run(frame, draw);
        let [idle, _, _] = p.scrollbars_over(p.editor);
        fn thumb(shape: &egui::Shape, idle: C) -> bool {
            match shape {
                egui::Shape::Rect(r) => r.fill == idle && (r.rect.width() - 14.).abs() < 1.
                    && r.rect.height() >= 19. && r.rounding.nw == 4.,
                egui::Shape::Vec(v) => v.iter().any(|s| thumb(s, idle)),
                _ => false,
            }
        }
        let painted = output.shapes.iter().any(|s| thumb(&s.shape, idle));
        if !painted {
            let actual: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == idle => Some((r.rect, r.rounding)),
                _ => None,
            }).collect();
            panic!("missing actual native slider: expected {idle:?}, marker rects {actual:?}");
        }
    }

    #[derive(Default)]
    struct Shared {
        prefs: fe_settings::Settings,
        theme: theme_ui::ThemePicker,
        syntax: virtual_syntax::VirtualSyntax,
        textmate: textmate_ui::TextMateUi,
        edits: edit_commands::EditDriver,
    }

    #[derive(Default)]
    struct Local {
        layout: syntax_view::LayoutCache,
        minimap: minimap::Minimap,
        multi: multicursor::MultiCursorDriver,
        ime: small_ime::SmallIme,
        gutter: Option<(u64, usize)>,
        status_column: cursor_columns::StatusCache,
        focus: bool,
        select: Option<(usize, usize)>,
        status: String,
        line: usize,
        col: usize,
    }

    impl Local {
        fn context<'a>(&'a mut self, shared: &'a mut Shared) -> SurfaceContext<'a> {
            SurfaceContext {
                root: None,
                settings: &shared.prefs,
                theme: &shared.theme,
                layout: &mut self.layout,
                big_syntax: &mut shared.syntax,
                textmate: &mut shared.textmate,
                mini: &mut self.minimap,
                edits: &mut shared.edits,
                multi: &mut self.multi,
                small_ime: &mut self.ime,
                gutter_drag: &mut self.gutter,
                status_column: &mut self.status_column,
                focus_editor: &mut self.focus,
                select: &mut self.select,
                focus_on_pending_selection: true,
                wrap_override: None,
                status: &mut self.status,
                line: &mut self.line,
                col: &mut self.col,
            }
        }
    }

    #[test]
    fn full_shared_painter_distinct_views_one_canonical_commit_and_passive_state() {
        let c = egui::Context::default();
        chrome::font_setup(&c);
        let mut shared = Shared::default();
        shared.prefs.minimap_enabled = false;
        let paint = shared.theme.palette();
        let mut doc = model::Model::new("a🦀b".into());
        let initial = SurfaceStamp::capture(&doc.doc);
        let mut first = Local {
            focus: true,
            select: Some((1, 1)),
            ..Default::default()
        };
        let mut second = Local {
            focus: true,
            select: Some((0, 0)),
            line: 42,
            ..Default::default()
        };
        let (a, b) = (SurfaceKey::Group(17), SurfaceKey::Group(18));
        assert_ne!(a.widget_id(), SurfaceKey::Legacy(17).widget_id());
        assert_eq!(
            SurfaceKey::Legacy(17).widget_id(),
            egui::Id::new(("editor", 17u64))
        );
        let _ = c.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 680.),
                )),
                events: vec![egui::Event::Text("é".into())],
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    let mut frame = FrameInput::new(Some(a.widget_id()));
                    ui.columns(2, |views| {
                        let active = paint_surface(
                            &mut views[0],
                            c,
                            paint,
                            &mut frame,
                            first.context(&mut shared),
                            SurfaceView {
                                key: a,
                                copy_id: 91,
                                path: None,
                                model: &mut doc,
                                viewport: None,
                                expected: initial,
                                current_selection: Some((1, 1)),
                                scroll_restore: None,
                            },
                        )
                        .unwrap();
                        assert_eq!(active.before, initial);
                        assert_eq!(active.selection, (2, 2));
                        assert_eq!(active.after, SurfaceStamp::capture(&doc.doc));
                        assert_eq!(doc.text, "aé🦀b");
                        // A later sibling must be remapped against the actual
                        // edited copy before its own native geometry is built.
                        let stale = paint_surface(
                            &mut views[1],
                            c,
                            paint,
                            &mut frame,
                            second.context(&mut shared),
                            SurfaceView {
                                key: b,
                                copy_id: 91,
                                path: None,
                                model: &mut doc,
                                viewport: None,
                                expected: initial,
                                current_selection: Some((3, 3)),
                                scroll_restore: None,
                            },
                        );
                        assert!(matches!(stale, Err(Refusal::StaleDocument)));
                        let passive = paint_surface(
                            &mut views[1],
                            c,
                            paint,
                            &mut frame,
                            second.context(&mut shared),
                            SurfaceView {
                                key: b,
                                copy_id: 91,
                                path: None,
                                model: &mut doc,
                                viewport: None,
                                expected: active.after,
                                current_selection: Some((4, 3)),
                                scroll_restore: None,
                            },
                        )
                        .unwrap();
                        assert_eq!(passive.before, active.after);
                        assert_eq!(passive.after, active.after);
                        assert_eq!(passive.selection, (4, 3));
                        assert_ne!(active.scroll_id, passive.scroll_id);
                        assert_eq!(second.select, Some((0, 0)));
                        assert!(second.focus);
                        assert_eq!(second.line, 42);
                        assert!(c.memory(|m| m.has_focus(a.widget_id())));
                        assert_eq!(doc.doc.to_string(), doc.text);
                    });
                });
            },
        );
        doc.history(false);
        assert_eq!(doc.text, "a🦀b");
        assert!(!doc.doc.is_dirty());
    }

    fn passive_frame(
        c: &egui::Context,
        shared: &mut Shared,
        local: &mut Local,
        model: &mut model::Model,
        width: f32,
        events: Vec<egui::Event>,
        restore: Option<SurfaceScroll>,
    ) -> SurfaceObservation {
        let mut observation = None;
        let expected = SurfaceStamp::capture(&model.doc);
        let paint = shared.theme.palette();
        let _ = c.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.),
                )),
                events,
                ..Default::default()
            },
            |c| {
                egui::CentralPanel::default().show(c, |ui| {
                    let mut gate = FrameInput::new(None);
                    observation = Some(
                        paint_surface(
                            ui,
                            c,
                            paint,
                            &mut gate,
                            local.context(shared),
                            SurfaceView {
                                key: SurfaceKey::Group(9),
                                copy_id: 101,
                                path: None,
                                model,
                                viewport: None,
                                expected,
                                current_selection: Some((0, 0)),
                                scroll_restore: restore,
                            },
                        )
                        .unwrap(),
                    );
                });
            },
        );
        observation.expect("actual passive renderer ran")
    }

    #[test]
    fn passive_primary_hit_reports_current_native_caret_without_mutating_selection() {
        let c = egui::Context::default();
        chrome::font_setup(&c);
        let mut shared = Shared::default();
        shared.prefs.minimap_enabled = false;
        let mut local = Local::default();
        let mut model = model::Model::new("é🦀b".into());
        let expected = SurfaceStamp::capture(&model.doc);
        // Register actual widget geometry before the pointer input frame.
        let warm = passive_frame(&c, &mut shared, &mut local, &mut model, 480., vec![], None);
        let point = egui::pos2(
            warm.content_rect.right() - 18.,
            warm.content_rect.top() + 9.,
        );
        let hit = passive_frame(
            &c,
            &mut shared,
            &mut local,
            &mut model,
            480.,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            None,
        );
        // Click to the right of a short line: real galley maps to its end.
        assert_eq!(hit.pointer_selection, Some((3, 3)));
        assert_eq!(hit.pointer_stamp, Some((expected.instance, expected.epoch)));
        assert_eq!(hit.selection, (0, 0));
        assert_eq!(hit.before, hit.after);
        assert_eq!(model.text, "é🦀b");
        assert!(!model.doc.is_dirty());
        assert!(!c.memory(|m| m.has_focus(SurfaceKey::Group(9).widget_id())));
    }

    #[test]
    fn restore_wrapped_actual_logical_top_and_passive_wheel() {
        let c = egui::Context::default();
        chrome::font_setup(&c);
        let mut shared = Shared::default();
        shared.prefs.minimap_enabled = false;
        shared.prefs.word_wrap = fe_settings::WordWrap::On;
        let mut local = Local::default();
        // Mixed CR/CRLF and actual long rows exercise native layout mapping
        // instead of assuming a paragraph equals one visual row.
        let mut source = String::new();
        for i in 0..45 {
            source.push_str(&format!("{i:02}: {}", "éword 🦀 text ".repeat(12)));
            source.push_str(if i % 2 == 0 { "\r\n" } else { "\r" });
        }
        let mut model = model::Model::new(source);
        let stamp = SurfaceStamp::capture(&model.doc);
        let first = passive_frame(&c, &mut shared, &mut local, &mut model, 320., vec![], None);
        assert!(first.visual_rows > model.doc.line_count());
        let requested = SurfaceScroll {
            first_row: 12,
            within_row: 22.,
            horizontal: 0.,
        };
        let restored = passive_frame(
            &c,
            &mut shared,
            &mut local,
            &mut model,
            320.,
            vec![],
            Some(requested),
        );
        assert_eq!(restored.scroll.first_row, requested.first_row);
        assert!((restored.scroll.within_row - requested.within_row).abs() <= 1.0);
        assert!(restored.scroll_offset.y > 0.);
        assert_eq!(restored.scroll_id, first.scroll_id);
        // A different pane width restores to the same logical paragraph, not
        // that paragraph's old rendered pixel position.
        let wider = passive_frame(
            &c,
            &mut shared,
            &mut local,
            &mut model,
            520.,
            vec![],
            Some(restored.scroll),
        );
        assert_eq!(wider.scroll.first_row, 12);
        assert!(wider.scroll_offset.y < restored.scroll_offset.y);
        let point = wider.content_rect.center();
        let wheel = passive_frame(
            &c,
            &mut shared,
            &mut local,
            &mut model,
            520.,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -180.),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            None,
        );
        assert!(wheel.scroll_offset.y > wider.scroll_offset.y);
        assert_eq!(wheel.selection, (0, 0));
        assert_eq!(wheel.after, stamp);
        assert!(wheel.pointer_selection.is_none());
        assert!(!model.doc.is_dirty());
    }

    #[test]
    fn actual_small_and_virtual_group_panes_use_their_configured_row_geometry() {
        let c = egui::Context::default();
        chrome::font_setup(&c);
        let mut left = Shared::default();
        let mut right = Shared::default();
        for prefs in [&mut left.prefs, &mut right.prefs] {
            prefs.font_size = 14.;
            prefs.minimap_enabled = false;
        }
        let mut a = Local::default();
        let mut b = Local::default();
        let small_source = "SM_ROW_000\nSM_ROW_001\nSM_ROW_002\nSM_ROW_003";
        let mut small = model::Model::new(small_source.into());
        let mut long_source = String::new();
        for i in 0..5000 {
            long_source.push_str(&format!("VI_ROW_{i:05}_ sample text\n"));
        }
        let mut large = model::Model::new(long_source);
        assert!(!small.is_virtualized());
        assert!(large.is_virtualized());
        let mut viewport = virtual_editor::State::default();
        let small_stamp = SurfaceStamp::capture(&small.doc);
        let large_stamp = SurfaceStamp::capture(&large.doc);

        fn geometry(
            shape: &egui::Shape,
            small_source: &str,
            small_rows: &mut Vec<(f32, f32)>,
            virtual_rows: &mut Vec<(usize, f32)>,
        ) {
            match shape {
                egui::Shape::Text(t) => {
                    let text = t.galley.text();
                    if text == small_source {
                        small_rows.extend(
                            t.galley
                                .rows
                                .iter()
                                .map(|r| (r.rect.top(), r.rect.height())),
                        );
                    } else if let Some(row) = text
                        .strip_prefix("VI_ROW_")
                        .and_then(|t| t.get(..5))
                        .and_then(|t| t.parse::<usize>().ok())
                    {
                        virtual_rows.push((row, t.pos.y));
                    }
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        geometry(item, small_source, small_rows, virtual_rows);
                    }
                }
                _ => {}
            }
        }

        // Same row heights in both actual native renderers; then independent
        // values for two visible owners. Font size and content stay the same,
        // exercising the layout cache key rather than forcing another text.
        for (small_raw, virtual_raw) in [(0., 0.), (24., 24.), (24., 8.5), (0., 0.)] {
            left.prefs.line_height = small_raw;
            right.prefs.line_height = virtual_raw;
            let pa = left.theme.palette();
            let pb = right.theme.palette();
            let output = c.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100., 400.),
                    )),
                    ..Default::default()
                },
                |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        let mut input = FrameInput::new(None);
                        ui.columns(2, |views| {
                            let first = paint_surface(
                                &mut views[0],
                                c,
                                pa,
                                &mut input,
                                a.context(&mut left),
                                SurfaceView {
                                    key: SurfaceKey::Group(201),
                                    copy_id: 301,
                                    path: None,
                                    model: &mut small,
                                    viewport: None,
                                    expected: small_stamp,
                                    current_selection: Some((0, 0)),
                                    scroll_restore: None,
                                },
                            )
                            .unwrap();
                            let second = paint_surface(
                                &mut views[1],
                                c,
                                pb,
                                &mut input,
                                b.context(&mut right),
                                SurfaceView {
                                    key: SurfaceKey::Group(202),
                                    copy_id: 302,
                                    path: None,
                                    model: &mut large,
                                    viewport: Some(&mut viewport),
                                    expected: large_stamp,
                                    current_selection: Some((0, 0)),
                                    scroll_restore: None,
                                },
                            )
                            .unwrap();
                            assert_eq!(first.after, small_stamp);
                            assert_eq!(second.after, large_stamp);
                            assert_eq!(first.selection, (0, 0));
                            assert_eq!(second.selection, (0, 0));
                            assert_eq!(second.painted_first_row, 0);
                        });
                    });
                },
            );
            let h_small = left.prefs.native_line_height(c.pixels_per_point());
            let h_large = right.prefs.native_line_height(c.pixels_per_point());
            let mut small_rows = vec![];
            let mut virtual_rows = vec![];
            for s in &output.shapes {
                geometry(&s.shape, small_source, &mut small_rows, &mut virtual_rows);
            }
            assert_eq!(small_rows.len(), 4, "small actual painted galley rows");
            for (i, (top, height)) in small_rows.iter().enumerate() {
                assert!(
                    (*height - h_small).abs() < 0.01,
                    "small configured row height"
                );
                assert!((*top - i as f32 * h_small).abs() < 0.01, "small row top");
            }
            virtual_rows.sort_unstable_by_key(|r| r.0);
            assert!(virtual_rows.len() >= 4, "actual virtual marker paint");
            assert_eq!(virtual_rows[0].0, 0);
            for adjacent in virtual_rows.windows(2) {
                assert_eq!(adjacent[1].0, adjacent[0].0 + 1);
                assert!(
                    (adjacent[1].1 - adjacent[0].1 - h_large).abs() < 0.01,
                    "virtual configured row spacing"
                );
            }
            if small_raw == virtual_raw {
                assert_eq!(h_small, h_large);
            }
        }
        assert!(!small.doc.is_dirty());
        assert!(!large.doc.is_dirty());
    }
}
