//! Non-window CPU-side editor/worker contract using the actual virtual editor
//! source. No GUI entry point, graphics device, profile, or user files.
//! Only this module's synthetic fixtures and temporary workspace are used.
use eframe::egui;
use fe_buffer::Document;
#[path = "paint_contract.rs"]
mod paint_contract;
use fe_workspace::{SearchKind, SearchOutput, Workspace, WorkspaceSearch};
pub use paint_contract::run as run_paint;
use std::{
    fmt::Write,
    path::PathBuf,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

// Compile the same rendering/input and line-label code the application uses.
// No application App construction and no file picker. This single constant is
// identical to model.rs's MAX, shared from the workspace's actual I/O contract.
mod model {
    pub const MAX: usize = fe_workspace::MAX_EDIT_BYTES;
}
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/prefs.rs"]
mod prefs;
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/line_select.rs"]
mod line_select;
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/row_decor.rs"]
mod row_decor;
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/tab_geometry.rs"]
mod tab_geometry;
// The real virtual renderer references the glyph margin core. Compile
// that exact core, without the application-only approved target owner.
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/breakpoint_gutter/paint.rs"]
mod breakpoint_gutter;
#[allow(dead_code)]
#[path = "../../crates/fe-app/src/virtual_editor.rs"]
mod virtual_editor;

const WIDTH: f32 = 900.;
const HEIGHT: f32 = 360.;
const FONT: f32 = 12.;
const INSERTED: &str = " Δ🦀";
const LONG_REPEAT: usize = 8192;
const LONG_ROW_MARKER: &str = " λ🦀";
const NEEDLE: &str = "HEADLESS_UNIQUE_HIT";
const MAX_ROWS: usize = 40_000;
const MAX_SAMPLES: usize = 5;
const WAIT: Duration = Duration::from_secs(5);

fn make_source(rows: usize) -> String {
    // Every row starts with a unique ASCII marker, including the long mixed
    // Unicode row. Mixed LF/CRLF/CR exercise the real indexed document model.
    assert!((4_000..=MAX_ROWS).contains(&rows));
    let mut s = String::new();
    for i in 0..rows {
        write!(&mut s, "ROW_{i:06}_ λ🦀e\u{301} tail").unwrap();
        if i == rows / 3 {
            s.push_str(&LONG_ROW_MARKER.repeat(LONG_REPEAT));
        }
        if i + 1 < rows {
            s.push_str(match i % 3 {
                0 => "\n",
                1 => "\r\n",
                _ => "\r",
            });
        }
    }
    assert!(s.len() <= fe_workspace::MAX_EDIT_BYTES);
    s
}

fn draw(
    ctx: &egui::Context,
    state: &mut virtual_editor::State,
    doc: &mut Document,
    settings: &fe_settings::Settings,
    events: Vec<egui::Event>,
) -> (u128, egui::FullOutput) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(WIDTH, HEIGHT),
        )),
        focused: true,
        events,
        ..Default::default()
    };
    let start = Instant::now();
    let out = ctx.run(raw, |ctx| {
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                virtual_editor::show(
                    ui,
                    egui::Id::new("fe-headless-contract"),
                    state,
                    doc,
                    true,
                    settings,
                );
            });
    });
    (start.elapsed().as_micros(), out)
}
fn collect_markers(shape: &egui::epaint::Shape, rows: &mut Vec<usize>) {
    match shape {
        egui::epaint::Shape::Vec(v) => {
            for child in v {
                collect_markers(child, rows)
            }
        }
        egui::epaint::Shape::Text(t) => {
            let text = &t.galley.job.text;
            if let Some(s) = text.strip_prefix("ROW_") {
                assert!(
                    text.chars().count() <= 808,
                    "virtual line shape exceeds horizontal slice budget"
                );
                let prefix = s.get(..6).expect("rendered row marker shortened");
                let row = prefix.parse::<usize>().expect("invalid row marker");
                assert!(s[6..].starts_with('_'));
                rows.push(row);
            }
        }
        _ => {}
    }
}
fn markers(out: &egui::FullOutput) -> Vec<usize> {
    let mut rows = Vec::new();
    for shape in &out.shapes {
        collect_markers(&shape.shape, &mut rows);
    }
    rows
}
#[derive(Debug)]
struct FrameObservation {
    target: usize,
    first: usize,
    last: usize,
    visible_text_rows: usize,
    frame_us: u128,
}
#[derive(Debug)]
struct EditorObservation {
    rows: usize,
    bytes: usize,
    warm_scroll_frames: Vec<FrameObservation>,
    long_slice_checks: usize,
    long_slice_us: u128,
    cursor_edit_frame_us: u128,
    quiet_frame_us: u128,
    quiet_repaint_delay_ms: u128,
}
fn editor(rows: usize, checks: usize) -> EditorObservation {
    assert!((1..=512).contains(&checks));
    let text = make_source(rows);
    let mut doc = Document::from(text.as_str());
    assert_eq!(doc.line_count(), rows);
    let ctx = egui::Context::default();
    let mut state = virtual_editor::State::default();
    let settings = fe_settings::Settings {
        font_size: FONT,
        // Preserve the original 18pt measured fixture on every host.
        line_height: f64::from(FONT * 1.5),
        line_numbers: fe_settings::LineNumbers::On,
        ..Default::default()
    };
    // Warm font/layout caches with a real (CPU-only) draw.
    let _ = draw(&ctx, &mut state, &mut doc, &settings, vec![]);
    let mut frames = Vec::new();
    for target in [0, rows / 3, rows / 2, rows - 1] {
        state.scroll_to_row(target);
        let (frame_us, out) = draw(&ctx, &mut state, &mut doc, &settings, vec![]);
        let actual = markers(&out);
        let first = state.first_visible_row();
        assert!(!actual.is_empty(), "missing content text paint shapes");
        assert_eq!(
            actual[0], first,
            "paint output must start at visible logical row"
        );
        let count = actual.len();
        let expected: Vec<_> = (first..first + count).collect();
        assert_eq!(
            actual, expected,
            "painted row markers must be contiguous/unique"
        );
        let hard_bound = (HEIGHT / (FONT * 1.5)).ceil() as usize + 1;
        assert!(count <= hard_bound, "unbounded rendered row count {count}");
        assert!(
            actual.contains(&target),
            "target did not appear in painted text"
        );
        frames.push(FrameObservation {
            target,
            first,
            last: *actual.last().unwrap(),
            visible_text_rows: count,
            frame_us,
        });
    }

    let long_row = rows / 3;
    let long_line = doc.line_text(long_row).expect("long row");
    let start_offsets = (0..checks)
        .map(|i| 100 + (i * 997) % 10_000)
        .collect::<Vec<_>>();
    let expected: Vec<String> = start_offsets
        .iter()
        .map(|&at| long_line.chars().skip(at).take(64).collect())
        .collect();
    let started = Instant::now();
    let actual: Vec<_> = start_offsets
        .iter()
        .map(|&at| doc.line_segment(long_row, at, 64).unwrap())
        .collect();
    let long_slice_us = started.elapsed().as_micros();
    assert_eq!(actual, expected);

    // A cursor placed at the end of a normal Unicode line receives the same
    // Event::Text processing as the application virtual editor. No stock editor
    // replacement, no pasteboard/OS input. Verify exact changed text + undo.
    let edit_row = rows / 2;
    let before = doc.line_text(edit_row).unwrap();
    let pos = doc.line_start_char(edit_row).unwrap() + before.chars().count();
    state.select(&doc, pos, pos);
    let _ = draw(&ctx, &mut state, &mut doc, &settings, vec![]);
    let (cursor_edit_frame_us, _) = draw(
        &ctx,
        &mut state,
        &mut doc,
        &settings,
        vec![egui::Event::Text(INSERTED.into())],
    );
    assert_eq!(
        doc.line_text(edit_row).unwrap(),
        format!("{before}{INSERTED}")
    );
    assert_eq!(state.index(&doc), pos + INSERTED.chars().count());
    assert!(doc.is_dirty() && doc.undo());
    assert_eq!(doc.to_string(), text);
    assert!(!doc.is_dirty());

    // A no-input virtual-editor frame. This is *not* the native app event
    // loop: only report egui Context's root repaint hint, not FPS or idle CPU.
    let (quiet_frame_us, out) = draw(&ctx, &mut state, &mut doc, &settings, vec![]);
    let quiet_repaint_delay_ms = out
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .expect("root viewport output")
        .repaint_delay
        .as_millis();
    EditorObservation {
        rows,
        bytes: text.len(),
        warm_scroll_frames: frames,
        long_slice_checks: checks,
        long_slice_us,
        cursor_edit_frame_us,
        quiet_frame_us,
        quiet_repaint_delay_ms,
    }
}

#[derive(Debug)]
struct WorkerObservation {
    files: usize,
    bytes: usize,
    superseded_requests: usize,
    latest_matches: usize,
    burst_to_latest_reply_us: u128,
}
fn expect_reply(worker: &WorkspaceSearch, id: u64, expected: &[PathBuf]) {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(reply) = worker.take_result() {
            assert_eq!(reply.id, id, "stale result published");
            match reply.result.expect("search result") {
                SearchOutput::Text(result) => {
                    assert!(!result.truncated && !result.cancelled && result.skipped == 0);
                    assert!(result
                        .items
                        .iter()
                        .all(|x| x.line == 2 && x.column == 1 && x.preview.contains(NEEDLE)));
                    let mut paths = result.items.into_iter().map(|x| x.path).collect::<Vec<_>>();
                    paths.sort();
                    assert_eq!(paths, expected);
                    return;
                }
                SearchOutput::Files(_) => panic!("unexpected search kind"),
            }
        }
        assert!(Instant::now() < end, "latest result timed out");
        thread::sleep(Duration::from_millis(1));
    }
}
fn worker() -> WorkerObservation {
    // All file access is restricted to a generated 12-file disposable tempdir.
    // No application lookup, profile scan, or source-workspace search.
    let tmp = tempfile::tempdir().unwrap();
    let mut expected = Vec::new();
    let mut bytes = 0;
    for i in 0..12 {
        let name = PathBuf::from(format!("note-{i:02}.txt"));
        let mut content = "head λ\n".to_string();
        if i % 4 == 0 {
            content.push_str(NEEDLE);
            expected.push(name.clone());
        } else {
            content.push_str("no target")
        }
        content.push('\n');
        content.push_str(&"test line\n".repeat(64));
        bytes += content.len();
        std::fs::write(tmp.path().join(&name), content).unwrap();
    }
    expected.sort();
    let ws = Workspace::open(tmp.path()).unwrap();
    let cancelled = ws.search_text(NEEDLE, 64, &AtomicBool::new(true)).unwrap();
    assert!(cancelled.cancelled && cancelled.items.is_empty());
    let worker = WorkspaceSearch::new(ws).unwrap();
    let started = Instant::now();
    for i in 0..32 {
        worker.submit(SearchKind::Text, format!("superseded-{i}"), 64);
    }
    let id = worker.submit(SearchKind::Text, NEEDLE.to_string(), 64);
    expect_reply(&worker, id, &expected);
    let burst_to_latest_reply_us = started.elapsed().as_micros();

    // Cancel drops queued and completed-undelivered results under the mailbox
    // lock, and prevents later stale publication. Verify while accepting that
    // a worker may finish before cancellation (not claiming active abort time).
    worker.submit(SearchKind::Text, NEEDLE.to_string(), 64);
    worker.cancel();
    assert!(worker.take_result().is_none());
    thread::sleep(Duration::from_millis(8));
    assert!(worker.take_result().is_none());
    let id = worker.submit(SearchKind::Text, NEEDLE.to_string(), 64);
    expect_reply(&worker, id, &expected);
    drop(worker);
    WorkerObservation {
        files: 12,
        bytes,
        superseded_requests: 32,
        latest_matches: expected.len(),
        burst_to_latest_reply_us,
    }
}

/// Explicit optional bounded benchmark. No unlimited loops, no file/path args,
/// refuses accidental heavy sample count, no native app invocation.
pub fn run(samples: usize) {
    assert!(
        (1..=MAX_SAMPLES).contains(&samples),
        "samples must be 1..=5"
    );
    println!("kind,sample,rows,target_row,first_row,last_row,visible_row_text_shapes,fixture_bytes,elapsed_us,operation_count,root_repaint_delay_ms");
    for sample in 1..=samples {
        for rows in [4_000, 40_000] {
            let r = editor(rows, 256);
            for f in r.warm_scroll_frames {
                println!(
                    "cpu_shape_frame,{sample},{},{},{},{},{},{},{},1,",
                    r.rows, f.target, f.first, f.last, f.visible_text_rows, r.bytes, f.frame_us
                );
            }
            println!(
                "line_slices,{sample},{},,,,,{},{},{},",
                r.rows, r.bytes, r.long_slice_us, r.long_slice_checks
            );
            println!(
                "cursor_input_frame,{sample},{},,,,,{},{},1,",
                r.rows, r.bytes, r.cursor_edit_frame_us
            );
            println!(
                "quiet_component_frame,{sample},{},,,,,{},{},1,{}",
                r.rows, r.bytes, r.quiet_frame_us, r.quiet_repaint_delay_ms
            );
        }
        let w = worker();
        // Distinct schema for worker to avoid mislabeling row fields.
        eprintln!("worker sample={sample} files={} bytes={} superseded={} latest_matches={} burst_to_latest_reply_us={}",w.files,w.bytes,w.superseded_requests,w.latest_matches,w.burst_to_latest_reply_us);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_virtual_frame_is_bounded_and_unicode_edit_undo_roundtrips() {
        let r = editor(4_000, 16);
        assert_eq!(r.warm_scroll_frames.len(), 4);
    }
    #[test]
    fn latest_query_mailbox_and_cancel_are_correct_on_disposable_workspace() {
        let r = worker();
        assert_eq!(r.latest_matches, 3)
    }
}
