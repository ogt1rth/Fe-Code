//! Actual Fe virtual-editor CPU shape + tessellation contract. No GPU or window.
//! Kept separate from the older headless-contract CSV and peer-engine timings.
use super::{make_source, markers, virtual_editor, Document, FONT, HEIGHT, WIDTH};
use eframe::egui;
use egui::epaint::{Primitive, Shape};
use std::time::{Duration, Instant};

const SEL: egui::Color32 = egui::Color32::from_rgb(173, 21, 232);
const CARET: egui::Color32 = egui::Color32::from_rgb(255, 17, 129);

#[derive(Debug, Clone)]
struct Frame {
    phase: &'static str,
    doc_rows: usize,
    first: usize,
    last: usize,
    rendered_row_shapes: usize,
    paint_shapes: usize,
    selection_rects: usize,
    carets: usize,
    mesh_count: usize,
    vertices: usize,
    triangles: usize,
    shape_us: u128,
    tessellation_us: u128,
    repaint_ms: u128,
}
fn tagged(shape: &Shape, sel: &mut usize, caret: &mut usize) {
    match shape {
        Shape::Vec(v) => {
            for s in v {
                tagged(s, sel, caret)
            }
        }
        Shape::Rect(r) if r.fill == SEL && r.rect.is_positive() => *sel += 1,
        // The actual virtual renderer now paints a CSS-style solid 2px
        // rectangle instead of a centered stroked line. Require its marker
        // AND the exact positive caret geometry, not just color or count.
        Shape::Rect(r) if r.fill == CARET && (r.rect.width() - 2.).abs() <= 0.01
            && r.rect.height() > FONT && r.rounding == egui::Rounding::ZERO =>
        {
            *caret += 1
        }
        _ => {}
    }
}
struct Harness {
    ctx: egui::Context,
    state: virtual_editor::State,
    doc: Document,
    settings: fe_settings::Settings,
    time: f64,
}
impl Harness {
    fn new(source: &str) -> Self {
        let ctx = egui::Context::default();
        // Distinct color markers identify actual selection/caret paint shapes;
        // use same themed paint channel as the production editor, not fake geometry.
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new("fe.editor.paint"),
                [
                    egui::Color32::LIGHT_GRAY,
                    SEL,
                    egui::Color32::GRAY,
                    CARET,
                    egui::Color32::from_gray(70),
                    egui::Color32::from_gray(90),
                    egui::Color32::from_gray(110),
                ],
            )
        });
        Self {
            ctx,
            state: virtual_editor::State::default(),
            doc: Document::from(source),
            settings: fe_settings::Settings {
                font_size: FONT,
                // Preserve the original 18pt measured fixture on every host.
                line_height: f64::from(FONT * 1.5),
                line_numbers: fe_settings::LineNumbers::On,
                minimap_enabled: false,
                word_wrap: fe_settings::WordWrap::Off,
                render_whitespace: fe_settings::RenderWhitespace::None,
                guides_indentation: false,
                ..Default::default()
            },
            time: 0.,
        }
    }
    fn frame(&mut self, phase: &'static str, advance: f64, focused: bool) -> Frame {
        self.time += advance;
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, HEIGHT),
            )),
            time: Some(self.time),
            focused,
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(focused);
        let start = Instant::now();
        let out = self.ctx.run(raw, |c| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(c, |ui| {
                    virtual_editor::show(
                        ui,
                        egui::Id::new("fe-paint-contract"),
                        &mut self.state,
                        &mut self.doc,
                        focused,
                        &self.settings,
                    )
                });
        });
        let shape_us = start.elapsed().as_micros();
        let painted = markers(&out);
        let first = self.state.first_visible_row();
        assert!(!painted.is_empty());
        assert_eq!(painted[0], first);
        assert_eq!(painted, (first..first + painted.len()).collect::<Vec<_>>());
        assert!(painted.len() <= (HEIGHT / (FONT * 1.5)).ceil() as usize + 1);
        let mut selection_rects = 0;
        let mut carets = 0;
        for s in &out.shapes {
            tagged(&s.shape, &mut selection_rects, &mut carets);
        }
        let repaint = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport")
            .repaint_delay;
        let paint_shapes = out.shapes.len();
        // Move real egui shapes into its actual tessellator. This counts triangles
        // and CPU work before rasterization; no renderer/device is initialized.
        let start = Instant::now();
        let meshes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let tessellation_us = start.elapsed().as_micros();
        let mut vertices = 0;
        let mut indices = 0;
        for p in &meshes {
            let Primitive::Mesh(mesh) = &p.primitive else {
                panic!("unexpected renderer-specific callback")
            };
            assert!(p.clip_rect.is_finite() && mesh.indices.len() % 3 == 0);
            assert!(mesh
                .indices
                .iter()
                .all(|&i| (i as usize) < mesh.vertices.len()));
            vertices += mesh.vertices.len();
            indices += mesh.indices.len();
        }
        assert!(vertices > 0 && vertices <= 250_000 && indices <= 1_500_000);
        Frame {
            phase,
            doc_rows: self.doc.line_count(),
            first,
            last: *painted.last().unwrap(),
            rendered_row_shapes: painted.len(),
            paint_shapes,
            selection_rects,
            carets,
            mesh_count: meshes.len(),
            vertices,
            triangles: indices / 3,
            shape_us,
            tessellation_us,
            repaint_ms: repaint.as_millis(),
        }
    }
}
fn probe(rows: usize) -> Vec<Frame> {
    let text = make_source(rows);
    let mut h = Harness::new(&text);
    let _ = h.frame("warmup", 0., true);
    let _ = h.frame("warmup", 0.016, true);
    let mut observed = Vec::new();
    // The same number of logical-line seeks at both sizes, independent of
    // number of total document rows.
    for target in [0, rows / 3, rows / 2, rows - 1, rows / 2] {
        h.state.scroll_to_row(target);
        let f = h.frame("seek", 0.016, true);
        assert!((f.first..=f.last).contains(&target));
        assert_eq!(f.selection_rects, 0);
        observed.push(f);
    }
    let row = rows / 2;
    let start = h.doc.line_start_char(row).unwrap();
    let end = h.doc.line_start_char(row + 2).unwrap() + 4;
    h.state.select(&h.doc, start, end);
    let a = text.find(&format!("ROW_{row:06}_")).unwrap();
    let b = text.find(&format!("ROW_{:06}_", row + 2)).unwrap() + 4;
    assert_eq!(h.state.selected(&h.doc), text[a..b]);
    let f = h.frame("selection-three-rows", 0.016, true);
    assert_eq!(f.selection_rects, 3, "actual visible selection fill shapes");
    assert_eq!(h.state.endpoints(&h.doc), (start, end));
    observed.push(f);
    h.state.select(&h.doc, start, start);
    // Explicit caret reset and deterministic virtual timestamps. Sample actual
    // painted on/off phases, not a sleep or guessed monitor's refresh rate.
    let reset = h.frame("caret-reset", 0.016, true);
    assert_eq!(reset.carets, 1);
    assert_eq!(reset.selection_rects, 0);
    observed.push(reset);
    let visible = h.frame("caret-quiet-on", 0.2, true);
    assert_eq!(visible.carets, 1);
    assert!(visible.repaint_ms <= Duration::from_millis(500).as_millis());
    observed.push(visible);
    let hidden = h.frame("caret-quiet-off", 0.5, true);
    assert_eq!(hidden.carets, 0);
    assert!(hidden.repaint_ms <= Duration::from_millis(500).as_millis());
    observed.push(hidden);
    let on_again = h.frame("caret-quiet-on-again", 0.5, true);
    assert_eq!(on_again.carets, 1);
    observed.push(on_again);
    let out_of_focus = h.frame("unfocused", 0.016, false);
    assert_eq!(out_of_focus.carets, 0);
    observed.push(out_of_focus);
    assert_eq!(h.doc.to_string(), text);
    assert!(!h.doc.is_dirty());
    observed
}
pub fn run(samples: usize) {
    assert!((1..=5).contains(&samples));
    println!("sample,phase,doc_rows,first,last,visible_text_rows,paint_shapes,selection_rects,carets,meshes,vertices,triangles,shape_us,tessellation_us,repaint_delay_ms");
    for sample in 1..=samples {
        for rows in [4_000, 40_000] {
            for f in probe(rows) {
                println!(
                    "{sample},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                    f.phase,
                    f.doc_rows,
                    f.first,
                    f.last,
                    f.rendered_row_shapes,
                    f.paint_shapes,
                    f.selection_rects,
                    f.carets,
                    f.mesh_count,
                    f.vertices,
                    f.triangles,
                    f.shape_us,
                    f.tessellation_us,
                    f.repaint_ms
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_mesh_selection_and_focused_caret_contract() {
        let a = probe(4_000);
        let b = probe(40_000);
        assert_eq!(a.len(), b.len());
        // Each tested region has visible row cost bounded independently of doc size.
        assert!(a.iter().chain(&b).all(|f| f.rendered_row_shapes <= 21));
    }
}
