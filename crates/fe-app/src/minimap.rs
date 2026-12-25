//! Content-derived minimap with bounded per-revision rasterization. Based on
//! Code-OSS minimap.ts' separation of a character-color backing image and the
//! draggable viewport slider. This Rust implementation uses block coverage and
//! proportional row sampling, not Monaco's font atlas or sampling algorithm.
use eframe::egui::{self, Color32, ColorImage, Galley, Rect, TextureOptions};
use fe_buffer::Document;

const WIDTH: usize = 100;
const MAX_ROWS: usize = 800;
#[derive(Default)]
pub struct Minimap {
    key: Option<(u64, u64, u64, usize, bool)>,
    image: Option<egui::TextureHandle>,
    drag_offset: Option<f32>,
}
fn source_row(i: usize, slots: usize, total: usize) -> usize {
    if slots <= 1 {
        0
    } else {
        i.saturating_mul(total.saturating_sub(1)) / (slots - 1)
    }
}
fn sample(doc: &Document, g: Option<&Galley>, slots: usize) -> ColorImage {
    let mut im = ColorImage::new([WIDTH, slots * 2], Color32::TRANSPARENT);
    for y in 0..slots {
        let row = source_row(y, slots, doc.line_count());
        if let Some(line) = g.and_then(|gal| gal.rows.get(row)) {
            let mut col = 0;
            for ch in &line.glyphs {
                if col >= WIDTH {
                    break;
                }
                if !ch.chr.is_whitespace() {
                    let color = g.unwrap().job.sections[ch.section_index as usize]
                        .format
                        .color;
                    im[(col, y * 2)] = color.gamma_multiply(0.71);
                }
                col += if ch.chr == '\t' { 4 - col % 4 } else { 1 };
            }
        } else if let Some(line) = doc.line_segment(row, 0, WIDTH) {
            let mut x = 0;
            for ch in line.chars() {
                if x >= WIDTH {
                    break;
                }
                if !ch.is_whitespace() {
                    im[(x, y * 2)] = Color32::from_gray(120)
                }
                x += if ch == '\t' { 4 - x % 4 } else { 1 }
            }
        }
    }
    im
}
impl Minimap {
    #[allow(clippy::too_many_arguments)]
    pub fn render_owned(
        &mut self,
        ui: &mut egui::Ui,
        id: u64,
        doc: &Document,
        rect: Rect,
        first: usize,
        page: usize,
        gal: Option<&Galley>,
        allow_input: bool,
    ) -> Option<usize> {
        if rect.width() < 1. || rect.height() < 1. {
            return None;
        }
        let n = doc.line_count().max(1);
        let slots = n
            .min((rect.height() / 2.).floor().max(1.) as usize)
            .clamp(1, MAX_ROWS);
        let key = (id, doc.instance_id(), doc.revision(), slots, gal.is_some());
        if self.key != Some(key) {
            let im = sample(doc, gal, slots);
            if let Some(tex) = &mut self.image {
                tex.set(im, TextureOptions::NEAREST)
            } else {
                self.image = Some(ui.ctx().load_texture(
                    "fe-code/minimap",
                    im,
                    TextureOptions::NEAREST,
                ));
            }
            self.key = Some(key);
        }
        let image_rect = Rect::from_min_size(rect.min, egui::vec2(rect.width(), slots as f32 * 2.));
        ui.painter().image(
            self.image.as_ref().unwrap().id(),
            image_rect,
            Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
            Color32::WHITE,
        );
        let hit = ui
            .interact(
                image_rect,
                ui.id().with(("minimap", id)),
                if allow_input {
                    egui::Sense::click_and_drag()
                } else {
                    egui::Sense::hover()
                },
            )
            .on_hover_text("Scroll editor · drag to navigate");
        let max_first = n.saturating_sub(page);
        let thumb_h = (page as f32 / n as f32 * image_rect.height()).clamp(2., image_rect.height());
        let travel = image_rect.height() - thumb_h;
        let thumb_top = if max_first > 0 {
            travel * first.min(max_first) as f32 / max_first as f32
        } else {
            0.
        };
        let thumb = Rect::from_min_size(
            image_rect.min + egui::vec2(0., thumb_top),
            egui::vec2(rect.width(), thumb_h),
        );
        if hit.hovered() || hit.dragged() {
            ui.painter().rect_filled(
                thumb,
                0.,
                Color32::from_white_alpha(if hit.dragged() { 47 } else { 24 }),
            );
        }
        if !allow_input {
            return None;
        }
        if hit.drag_stopped() || (hit.hovered() && ui.input(|i| i.pointer.any_pressed())) {
            self.drag_offset = None
        }
        if max_first == 0 || travel < 0.01 {
            return None;
        }
        let down = hit.is_pointer_button_down_on();
        let p = hit.interact_pointer_pos()?;
        if !down && !hit.clicked() {
            return None;
        }
        let offset = *self.drag_offset.get_or_insert_with(|| {
            if thumb.contains(p) {
                p.y - thumb.top()
            } else {
                thumb_h * 0.5
            }
        });
        let y = (p.y - image_rect.top() - offset).clamp(0., travel);
        Some(((y / travel) * max_first as f32).round() as usize)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_is_source_derived_and_bounded() {
        let d = Document::from("\n  foo\n\tbar\n");
        let i = sample(&d, None, 4);
        assert_eq!(i.size, [100, 8]);
        assert_eq!(i[(0, 0)], Color32::TRANSPARENT);
        assert_ne!(i[(2, 2)], Color32::TRANSPARENT);
        assert_eq!(i[(3, 4)], Color32::TRANSPARENT);
        assert_ne!(i[(4, 4)], Color32::TRANSPARENT);
        assert_eq!(source_row(3, 4, 1000), 999)
    }
}
