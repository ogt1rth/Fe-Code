//! Asynchronous bounded prefix syntax for large-file viewports. The renderer
//! never flattens the full rope. Unknown/stale/out-of-budget regions are plain.
use crate::{theme_ui::SyntaxPalette, virtual_editor::RowText};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};
use fe_buffer::{Document, Snapshot};
use fe_syntax::{Highlighter, Language, Token};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};
use std::time::{Duration, Instant};

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
struct Key {
    tab: u64,
    instance: u64,
    epoch: u64,
    lang: Language,
}
// One slot per simultaneously visible editor group at most. Pending slots
// hold only timestamps and keys; no queued old rope or contiguous string.
// On its own visible request, the oldest quiet copy may take the single
// in-flight snapshot. Completed slots hold bounded token streams only.
// Same canonical copy shares its cached spans across views.
const MAX_SLOTS: usize = fe_editor_groups::MAX_GROUPS;
const QUIET: Duration = Duration::from_millis(120);
const POLL: Duration = Duration::from_millis(75);
const CACHE_HOLD: Duration = Duration::from_millis(600);
const INACTIVE: Duration = Duration::from_millis(600);
const MAX_UNSTABLE_RESIDENCY: Duration = Duration::from_secs(2);

struct Slot {
    desired: Key,
    pending: Option<Instant>,
    ready: Option<Vec<Token>>,
    failed: bool,
    entered: Instant,
    last_request: Instant,
    completed: Option<Instant>,
}
impl Slot {
    fn new(key: Key, now: Instant) -> Self {
        Self {
            desired: key,
            pending: Some(now),
            ready: None,
            failed: false,
            entered: now,
            last_request: now,
            completed: None,
        }
    }
}
struct Running {
    key: Key,
    receiver: Receiver<(Key, Vec<Token>)>,
}
#[derive(Default)]
pub struct VirtualSyntax {
    slots: BTreeMap<u64, Slot>,
    // FIFO admission to the eligible queue. A continuously edited front
    // does not block a different copy whose own debounce has completed.
    pending: VecDeque<u64>,
    running: Option<Running>,
}
fn compute(s: Snapshot, lang: Language) -> Vec<Token> {
    let mut prefix = String::with_capacity(fe_syntax::MAX_BYTES);
    for chunk in s.chunks() {
        let remaining = fe_syntax::MAX_BYTES - prefix.len();
        let mut count = remaining.min(chunk.len());
        while !chunk.is_char_boundary(count) {
            count -= 1;
        }
        prefix.push_str(&chunk[..count]);
        if count < chunk.len() || prefix.len() == fe_syntax::MAX_BYTES {
            break;
        }
    }
    // Release the persistent whole-document snapshot before grammar work.
    // Only the checked <=MAX_BYTES prefix stays live on this worker.
    drop(s);
    Highlighter::default().highlight(lang, &prefix).to_vec()
}
impl VirtualSyntax {
    pub(crate) fn forget(&mut self, tab: u64) {
        self.slots.remove(&tab);
        self.pending.retain(|id| *id != tab);
    }
    fn poll(&mut self, now: Instant) {
        let Some(running) = self.running.as_ref() else {
            return;
        };
        let key = running.key;
        let output = match running.receiver.try_recv() {
            Ok((returned, tokens)) => Some((returned == key).then_some(tokens)),
            Err(TryRecvError::Disconnected) => Some(None),
            Err(TryRecvError::Empty) => None,
        };
        if let Some(output) = output {
            self.running = None;
            if let Some(slot) = self.slots.get_mut(&key.tab).filter(|s| s.desired == key) {
                slot.completed = Some(now);
                // The same key may have been forgotten and re-admitted
                // while its worker still held the immutable source. Accept
                // that exact result once and drop any duplicate queued job.
                slot.pending = None;
                self.pending.retain(|id| *id != key.tab);
                match output {
                    Some(tokens) => slot.ready = Some(tokens),
                    None => slot.failed = true,
                }
            }
            // A different rendered copy or an edit made while computing
            // cannot consume this reply. Its latest debounce metadata remains queued.
        }
    }

    /// Permit bounded rotation only after a previous slot has actually
    /// completed and had a chance to display, or the requester vanished /
    /// remained unstable for a long time. Protect the active worker and
    /// eligible waiting jobs. At <=MAX_GROUPS visible copies no rotation
    /// occurs: repainting one cannot evict another's ready tokens.
    fn eviction_candidate(&self, now: Instant) -> Option<u64> {
        self.slots
            .iter()
            .filter_map(|(&tab, s)| {
                if self.running.as_ref().is_some_and(|r| r.key.tab == tab) {
                    return None;
                }
                let elapsed = |at: Instant| now.saturating_duration_since(at);
                let class = if elapsed(s.last_request) >= INACTIVE {
                    0
                } else if s.completed.is_some_and(|at| elapsed(at) >= CACHE_HOLD) {
                    1
                } else if s.pending.is_some_and(|since| elapsed(since) < QUIET)
                    && elapsed(s.entered) >= MAX_UNSTABLE_RESIDENCY
                {
                    2
                } else {
                    return None;
                };
                Some((class, s.last_request, s.entered, tab))
            })
            .min()
            .map(|(_, _, _, tab)| tab)
    }

    fn schedule(&mut self, c: &egui::Context, current: Option<(Key, &Document)>, now: Instant) {
        if self.running.is_some() {
            c.request_repaint_after(POLL);
            return;
        }
        // FIFO among recent, quiet copies. Dispatch only when that copy's
        // actual live document is available on its own renderer request.
        // No pending/hidden slot pins an obsolete persistent rope. A hidden
        // queue head expires after INACTIVE rather than starving its sibling.
        let eligible = self.pending.iter().position(|id| {
            self.slots.get(id).is_some_and(|s| {
                now.saturating_duration_since(s.last_request) < INACTIVE
                    && s.pending
                        .is_some_and(|since| now.saturating_duration_since(since) >= QUIET)
            })
        });
        let Some(index) = eligible else {
            return;
        };
        let id = self.pending[index];
        let Some((key, doc)) =
            current.filter(|(key, _)| key.tab == id && self.slots[&id].desired == *key)
        else {
            c.request_repaint_after(POLL);
            return;
        };
        self.pending.remove(index);
        let slot = self.slots.get_mut(&id).expect("bounded pending slot");
        slot.pending = None;
        let snapshot = doc.snapshot();
        let (tx, rx) = mpsc::sync_channel(1);
        let ctx = c.clone();
        if std::thread::Builder::new()
            .name("fe-visible-syntax".into())
            .spawn(move || {
                if tx.send((key, compute(snapshot, key.lang))).is_ok() {
                    ctx.request_repaint();
                }
            })
            .is_ok()
        {
            self.running = Some(Running { key, receiver: rx });
            c.request_repaint_after(POLL);
        } else {
            slot.failed = true;
            slot.completed = Some(now);
            if !self.pending.is_empty() {
                c.request_repaint_after(POLL);
            }
        }
    }

    pub fn request(&mut self, c: &egui::Context, tab: u64, d: &Document, lang: Language) {
        self.request_at(c, tab, d, lang, Instant::now());
    }
    fn request_at(
        &mut self,
        c: &egui::Context,
        tab: u64,
        d: &Document,
        lang: Language,
        now: Instant,
    ) {
        self.poll(now);
        let key = Key {
            tab,
            instance: d.instance_id(),
            epoch: d.change_epoch(),
            lang,
        };
        if lang == Language::Plain {
            self.forget(tab);
            self.schedule(c, None, now);
            return;
        }
        if let Some(slot) = self.slots.get_mut(&tab) {
            slot.last_request = now;
            if slot.desired != key {
                slot.desired = key;
                slot.ready = None;
                slot.failed = false;
                slot.completed = None;
                if slot.pending.is_none() {
                    self.pending.push_back(tab);
                }
                // Replace debounce metadata rather than queue older revisions.
                // Preserve its FIFO position, but wait for this copy's
                // newest key to become quiet independently of other views.
                slot.pending = Some(now);
            }
        } else {
            if self.slots.len() >= MAX_SLOTS {
                if let Some(evict) = self.eviction_candidate(now) {
                    self.forget(evict);
                } else {
                    self.schedule(c, None, now);
                    // Oversubscribed renderers retry when an existing slot
                    // had time to show; no full-speed repaint or queue growth.
                    c.request_repaint_after(CACHE_HOLD / 4);
                    return;
                }
            }
            self.slots.insert(tab, Slot::new(key, now));
            self.pending.push_back(tab);
        }
        if let Some(since) = self.slots.get(&tab).and_then(|s| s.pending) {
            let wait = QUIET.saturating_sub(now.saturating_duration_since(since));
            if !wait.is_zero() {
                c.request_repaint_after(wait);
            }
        }
        self.schedule(c, Some((key, d)), now);
    }
    pub fn for_revision(&self, tab: u64, instance: u64, epoch: u64) -> Option<&[Token]> {
        self.slots
            .get(&tab)
            .filter(|s| {
                s.desired.instance == instance
                    && s.desired.epoch == epoch
                    && s.desired.lang != Language::Plain
                    && !s.failed
            })
            .and_then(|s| s.ready.as_deref())
    }
}
/// Compose just one on-screen line fragment. Receives the live edit epoch
/// after input processing, so a cached pre-keypress span cannot color new text.
pub fn row(
    ui: &egui::Ui,
    fragment: RowText,
    font: &FontId,
    plain: Color32,
    spans: Option<&[Token]>,
    pal: SyntaxPalette,
) -> Arc<egui::Galley> {
    let Some(spans) = spans else {
        return crate::tab_geometry::row_galley(
            ui,
            fragment.text,
            font,
            plain,
            fragment.tab_width_overrides,
        );
    };
    let start = fragment.start_byte;
    let end = start + fragment.text.len();
    let first = spans.partition_point(|t| t.range.end <= start);
    if spans.get(first).is_none_or(|t| t.range.start >= end) {
        return crate::tab_geometry::row_galley(
            ui,
            fragment.text,
            font,
            plain,
            fragment.tab_width_overrides,
        );
    }
    let mut j = LayoutJob::default();
    j.wrap.max_width = f32::INFINITY;
    let mut from = 0;
    for t in &spans[first..] {
        if t.range.start >= end {
            break;
        }
        let a = t.range.start.max(start) - start;
        let b = t.range.end.min(end) - start;
        if a > from {
            j.append(
                &fragment.text[from..a],
                0.,
                TextFormat::simple(font.clone(), plain),
            );
        }
        j.append(
            &fragment.text[a..b],
            0.,
            TextFormat::simple(font.clone(), pal.color(t.kind)),
        );
        from = b;
    }
    if from < fragment.text.len() {
        j.append(
            &fragment.text[from..],
            0.,
            TextFormat::simple(font.clone(), plain),
        );
    }
    j.tab_width_overrides = fragment.tab_width_overrides;
    ui.fonts(|f| f.layout_job(j))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_clip_preserves_content_boundaries_and_stops_at_budget() {
        let text = format!("fn main() {{}}\n{}", "let price=8; // 🦀\n".repeat(9000));
        let d = Document::from(text.as_str());
        let t = compute(d.snapshot(), Language::Rust);
        assert!(t.iter().any(|x| x.kind == fe_syntax::TokenKind::Keyword));
        for s in &t {
            assert!(s.range.end <= fe_syntax::MAX_BYTES);
            assert!(text.is_char_boundary(s.range.start) && text.is_char_boundary(s.range.end));
        }
    }
    fn ready(v: &VirtualSyntax, id: u64, d: &Document) -> bool {
        v.for_revision(id, d.instance_id(), d.change_epoch())
            .is_some()
    }
    // Drive the actual background worker with deterministic debounce time.
    // Bounded waiting is only for scheduler/OS thread completion, never
    // for a live GUI or real project commands.
    fn drive(
        v: &mut VirtualSyntax,
        c: &egui::Context,
        docs: &[(u64, &Document, Language)],
        base: Instant,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut n = 0u64;
        loop {
            n += 1;
            let now = base + Duration::from_millis(n);
            for &(id, doc, lang) in docs {
                v.request_at(c, id, doc, lang, now);
            }
            if docs.iter().all(|(id, d, _)| ready(v, *id, d)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "background syntax jobs did not complete"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn alternating_distinct_large_documents_both_resolve_and_stay_ready() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let a = Document::from("fn main() { let x=1; }\n".repeat(5000));
        let b = Document::from("{\"item\":42}\n".repeat(6000));
        let t = Instant::now();
        v.request_at(&c, 1, &a, Language::Rust, t);
        v.request_at(&c, 2, &b, Language::Json, t);
        // Swapping render order no longer replaces the other desired key.
        drive(
            &mut v,
            &c,
            &[(2, &b, Language::Json), (1, &a, Language::Rust)],
            t + QUIET,
        );
        let aa = v
            .for_revision(1, a.instance_id(), a.change_epoch())
            .unwrap()
            .to_vec();
        let bb = v
            .for_revision(2, b.instance_id(), b.change_epoch())
            .unwrap()
            .to_vec();
        assert!(aa.iter().any(|t| t.kind == fe_syntax::TokenKind::Keyword));
        assert!(bb.iter().any(|t| matches!(
            t.kind,
            fe_syntax::TokenKind::Property | fe_syntax::TokenKind::Number
        )));
        for i in 0..10 {
            let now = t + Duration::from_secs(1) + Duration::from_millis(i);
            v.request_at(&c, 2, &b, Language::Json, now);
            v.request_at(&c, 1, &a, Language::Rust, now);
            assert_eq!(
                v.for_revision(1, a.instance_id(), a.change_epoch()),
                Some(aa.as_slice())
            );
            assert_eq!(
                v.for_revision(2, b.instance_id(), b.change_epoch()),
                Some(bb.as_slice())
            );
        }
        assert!(v.running.is_none() && v.pending.is_empty() && v.slots.len() == 2);
    }

    #[test]
    fn stale_epoch_instance_and_language_never_publish_old_highlighting() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let mut d = Document::from("fn main(){}");
        let t = Instant::now();
        v.request_at(&c, 2, &d, Language::Rust, t);
        v.request_at(&c, 2, &d, Language::Rust, t + QUIET);
        let old = d.change_epoch();
        d.replace_bytes(0..2, "//").unwrap();
        v.request_at(
            &c,
            2,
            &d,
            Language::Rust,
            t + QUIET + Duration::from_millis(1),
        );
        assert!(v.for_revision(2, d.instance_id(), old).is_none());
        assert!(!ready(&v, 2, &d));
        drive(&mut v, &c, &[(2, &d, Language::Rust)], t + QUIET * 3);
        let replacement = Document::from("{\"x\":1}");
        assert!(!ready(&v, 2, &replacement));
        v.request_at(
            &c,
            2,
            &replacement,
            Language::Json,
            t + Duration::from_secs(1),
        );
        assert!(!ready(&v, 2, &d) && !ready(&v, 2, &replacement));
        drive(
            &mut v,
            &c,
            &[(2, &replacement, Language::Json)],
            t + Duration::from_secs(2),
        );
        v.request_at(
            &c,
            2,
            &replacement,
            Language::Rust,
            t + Duration::from_secs(3),
        );
        assert!(!ready(&v, 2, &replacement));
        v.request_at(
            &c,
            2,
            &replacement,
            Language::Plain,
            t + Duration::from_secs(3),
        );
        assert!(!ready(&v, 2, &replacement) && v.slots.is_empty() && v.pending.is_empty());
    }

    #[test]
    fn rapid_edits_coalesce_latest_snapshot_while_quiet_copy_gets_fair_turn() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let mut a = Document::from("fn a(){}");
        let b = Document::from("{\"n\":2}");
        let t = Instant::now();
        v.request_at(&c, 1, &a, Language::Rust, t);
        v.request_at(&c, 2, &b, Language::Json, t);
        for i in 1..=20 {
            a.replace_bytes(3..4, if i % 2 == 0 { "a" } else { "b" })
                .unwrap();
            let now = t + Duration::from_millis(i * 20);
            v.request_at(&c, 1, &a, Language::Rust, now);
            v.request_at(&c, 2, &b, Language::Json, now);
            assert_eq!(v.pending.iter().filter(|&&id| id == 1).count(), 1);
            assert_eq!(v.slots[&1].pending, Some(now));
            assert_eq!(v.slots[&1].desired.epoch, a.change_epoch());
            assert!(!ready(&v, 1, &a));
        }
        // B should complete even though A was continuously unstable.
        drive(
            &mut v,
            &c,
            &[(2, &b, Language::Json)],
            t + Duration::from_millis(401),
        );
        // Stop editing A; only the final snapshot is highlighted.
        drive(
            &mut v,
            &c,
            &[(1, &a, Language::Rust), (2, &b, Language::Json)],
            t + Duration::from_secs(1),
        );
        assert_eq!(v.slots[&1].desired.epoch, a.change_epoch());
        assert!(v.pending.is_empty() && v.running.is_none());
    }

    #[test]
    fn oversubscribed_admission_never_restarts_every_pending_job_and_is_bounded() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let docs = (0..MAX_SLOTS + 2)
            .map(|i| Document::from(format!("fn f{i}(){{}}")))
            .collect::<Vec<_>>();
        let t = Instant::now();
        for (i, d) in docs.iter().enumerate() {
            v.request_at(&c, i as u64, d, Language::Rust, t);
        }
        assert_eq!(v.slots.len(), MAX_SLOTS);
        assert_eq!(v.pending.len(), MAX_SLOTS);
        assert!(v.slots.values().all(|s| s.pending == Some(t)));
        for (i, d) in docs.iter().enumerate() {
            v.request_at(&c, i as u64, d, Language::Rust, t + QUIET / 2);
        }
        assert_eq!(v.slots.len(), MAX_SLOTS);
        assert_eq!(v.pending.front(), Some(&0));
        let admitted = docs
            .iter()
            .take(MAX_SLOTS)
            .enumerate()
            .map(|(i, d)| (i as u64, d, Language::Rust))
            .collect::<Vec<_>>();
        drive(&mut v, &c, &admitted, t + QUIET);
        assert_eq!(v.slots.len(), MAX_SLOTS);
        // Resolved entries are retained briefly, then an excess visible
        // canonical copy may acquire a slot and eventually resolve.
        let id = MAX_SLOTS as u64;
        let new = &docs[MAX_SLOTS];
        v.request_at(&c, id, new, Language::Rust, t + Duration::from_secs(2));
        assert_eq!(v.slots.len(), MAX_SLOTS);
        assert!(v.slots.contains_key(&id));
        drive(
            &mut v,
            &c,
            &[(id, new, Language::Rust)],
            t + Duration::from_secs(3),
        );
        assert!(ready(&v, id, new));
        assert!(v.pending.len() <= MAX_SLOTS);
    }
    #[test]
    fn worker_disconnect_is_attributed_only_to_its_exact_copy_and_close_releases_state() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let a = Document::from("fn a(){}");
        let b = Document::from("{\"b\":1}");
        let now = Instant::now();
        v.request_at(&c, 1, &a, Language::Rust, now);
        let key = v.slots[&1].desired;
        // Deterministic worker disconnection, independent of the render
        // order or actual OS scheduling of the following healthy job.
        let (tx, rx) = mpsc::sync_channel(1);
        drop(tx);
        v.slots.get_mut(&1).unwrap().pending = None;
        v.pending.retain(|id| *id != 1);
        v.running = Some(Running { key, receiver: rx });
        v.request_at(&c, 2, &b, Language::Json, now + QUIET);
        assert!(v.slots[&1].failed);
        assert!(!v.slots[&2].failed);
        drive(&mut v, &c, &[(2, &b, Language::Json)], now + QUIET * 2);
        assert!(ready(&v, 2, &b));
        v.forget(1);
        v.forget(2);
        assert!(v.slots.is_empty() && v.pending.is_empty());
    }
    #[test]
    fn forgotten_running_key_re_admitted_does_not_duplicate_the_same_result() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let d = Document::from("fn a(){}");
        let t = Instant::now();
        v.request_at(&c, 3, &d, Language::Rust, t);
        let key = v.slots[&3].desired;
        let (tx, rx) = mpsc::sync_channel(1);
        v.running = Some(Running { key, receiver: rx });
        v.forget(3);
        v.request_at(&c, 3, &d, Language::Rust, t + QUIET);
        tx.send((key, compute(d.snapshot(), Language::Rust)))
            .unwrap();
        v.request_at(&c, 3, &d, Language::Rust, t + QUIET * 2);
        assert!(ready(&v, 3, &d));
        assert!(v.running.is_none() && v.pending.is_empty() && v.slots[&3].pending.is_none());
    }
    #[test]
    fn hidden_queue_head_cannot_starve_a_visible_stable_copy() {
        let c = egui::Context::default();
        let mut v = VirtualSyntax::default();
        let hidden = Document::from("fn hidden(){}");
        let shown = Document::from("{\"live\":true}");
        let t = Instant::now();
        v.request_at(&c, 1, &hidden, Language::Rust, t);
        v.request_at(&c, 2, &shown, Language::Json, t);
        // The earlier copy is still recent: wait for its own request,
        // rather than cloning its document or skipping to later work.
        v.request_at(&c, 2, &shown, Language::Json, t + QUIET);
        assert!(v.running.is_none());
        // Hidden head is stale after a bounded inactivity interval.
        drive(&mut v, &c, &[(2, &shown, Language::Json)], t + INACTIVE);
        assert!(ready(&v, 2, &shown));
        assert!(!ready(&v, 1, &hidden));
        assert_eq!(v.pending.front(), Some(&1));
    }
}

#[cfg(test)]
mod styled_clipped_tab_tests {
    use super::*;
    #[test]
    fn plain_and_tree_sitter_styled_fragments_keep_identical_tab_cursor_geometry() {
        let ctx = egui::Context::default();
        let palette = crate::theme_ui::ThemePicker::default().palette().syntax;
        let text = "\tlet x=\t42";
        let start = 7usize;
        let spans = vec![
            Token {
                range: start + 1..start + 4,
                kind: fe_syntax::TokenKind::Keyword,
            },
            Token {
                range: start + 8..start + 10,
                kind: fe_syntax::TokenKind::Number,
            },
        ];
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let frag = || RowText {
                    start_byte: start,
                    epoch: 0,
                    text: text.into(),
                    tab_width_overrides: crate::tab_geometry::widths_at(text, 8, 5),
                };
                let font = FontId::monospace(14.);
                let plain = row(ui, frag(), &font, Color32::WHITE, None, palette);
                let styled = row(ui, frag(), &font, Color32::WHITE, Some(&spans), palette);
                assert_eq!(plain.text(), text);
                assert_eq!(styled.text(), text);
                assert_eq!(
                    plain.job.tab_width_overrides,
                    styled.job.tab_width_overrides
                );
                assert_eq!(styled.job.tab_width_overrides, vec![(0, 3), (7, 2)]);
                let a = &plain.rows[0];
                let b = &styled.rows[0];
                for i in 0..=text.chars().count() {
                    assert!((a.x_offset(i) - b.x_offset(i)).abs() < 0.002);
                }
                assert!(styled.job.sections.len() > 1);
            });
        });
    }
}
