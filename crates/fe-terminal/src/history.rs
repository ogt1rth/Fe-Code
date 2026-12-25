//! Exact retained terminal buffer history for an explicit Select All/copy
//! (or future terminal Find). Source: xterm SelectionModel.finalSelectionEnd
//! and SelectionService.selectionText. This does not mutate a live viewport
//! or expose hidden sessions, files, clipboard/access or process controls.
use super::TerminalModel;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    /// Trim untouched cells on the right; preserve explicit spaces and wide
    /// characters once, as in the source buffer line translation.
    pub text: String,
    pub wraps_to_next: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySnapshot {
    /// Oldest retained row first. History rows precede the live screen.
    pub rows: Vec<HistoryRow>,
    pub retained_rows: usize,
    pub visible_rows: u16,
    pub cols: u16,
    pub alternate_screen: bool,
}

pub(super) fn clipboard_newline() -> &'static str {
    if cfg!(target_os="windows") { "\r\n" } else { "\n" }
}
pub(super) fn append_clipboard_text(out:&mut String,text:&str) {
    // xterm's selectionText converts non-breaking spaces to ordinary
    // clipboard spaces; preserve all other scalar values and explicit space.
    if text.contains('\u{A0}') {
        out.extend(text.chars().map(|ch|if ch=='\u{A0}'{' '}else{ch}));
    } else { out.push_str(text); }
}
impl HistorySnapshot {
    pub fn copy_text(&self) -> String {
        let cap=self.rows.iter().map(|r|r.text.len()).sum::<usize>()+
            self.rows.len().saturating_sub(1)*clipboard_newline().len();
        let mut out=String::with_capacity(cap);
        let mut previous_wrapped=false;
        for (index,row) in self.rows.iter().enumerate() {
            if index>0 && !previous_wrapped {out.push_str(clipboard_newline());}
            append_clipboard_text(&mut out,&row.text);
            previous_wrapped=row.wraps_to_next;
        }
        out
    }
}
impl TerminalModel {
    /// Clone only the already bounded emulator screen when explicitly
    /// requested. Read each retained physical row once in viewport-sized
    /// batches, preserving the real active screen's scroll offset, cursor,
    /// styles, generation and alternate-buffer identity. No per-frame scan.
    pub fn history_snapshot(&self) -> HistorySnapshot {
        let mut screen=self.parser.screen().clone();
        let retained=screen.scrollback_len();
        let (visible_rows,cols)= (self.size().rows(),self.size().cols());
        let total=retained+usize::from(visible_rows);
        let mut rows=Vec::with_capacity(total);
        while rows.len()<total {
            let next=rows.len();
            let first=next.min(retained);
            screen.set_scrollback(retained-first);
            let skip=next-first;
            // vt100's row iterator walks each actual line once and avoids
            // per-cell visible-row lookup. Ask for the full retained width
            // because an older row can retain content past a later resize.
            for (i,text) in screen.rows(0,u16::MAX).enumerate().skip(skip) {
                rows.push(HistoryRow{text,wraps_to_next:screen.row_wrapped(i as u16)});
            }
            // A valid bounded screen always gives visible_rows. Guard
            // against incomplete rows rather than looping on bad geometry.
            if rows.len()==next {break;}
        }
        HistorySnapshot{rows,retained_rows:retained,visible_rows,cols,alternate_screen:screen.alternate_screen()}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TerminalSize,SCROLLBACK_ROWS};
    #[test]
    fn full_history_wide_wrap_nbsp_and_scrolled_view_are_exact_and_immutable() {
        let mut model=TerminalModel::new(TerminalSize::new(3,6).unwrap());
        model.process("ab犬cdEF\r\nxy\u{a0}z\r\nlast\r\nMORE".as_bytes()).unwrap();
        assert_eq!(model.scrollback_len(),2);
        model.set_scrollback(1);
        let before=model.viewport();
        let snapshot=model.history_snapshot();
        assert_eq!(snapshot.retained_rows,2);
        assert_eq!(snapshot.rows.len(),5);
        assert!(snapshot.rows[0].wraps_to_next);
        assert_eq!(snapshot.copy_text(),["ab犬cdEF","xy z","last","MORE"].join(clipboard_newline()));
        assert_eq!(model.viewport(),before);
        model.set_scrollback(0);
        assert_eq!(model.history_snapshot(),snapshot);
    }
    #[test]
    fn all_buffer_preserves_explicit_spaces_blank_live_rows_and_alternate_screen() {
        let mut model=TerminalModel::new(TerminalSize::new(3,8).unwrap());
        model.process(b"normal  \r\n").unwrap();
        let normal=model.history_snapshot();
        assert_eq!(normal.copy_text(),["normal  ","", ""].join(clipboard_newline()));
        model.process(b"\x1b[?1049h\x1b[Halt").unwrap();
        let alternate=model.history_snapshot();
        assert!(alternate.alternate_screen);
        assert_eq!(alternate.retained_rows,0);
        assert!(alternate.copy_text().contains("alt"));
        assert!(!alternate.copy_text().contains("normal"));
        model.process(b"\x1b[?1049l").unwrap();
        assert_eq!(model.history_snapshot().copy_text(),normal.copy_text());
    }
    #[test]
    fn history_rows_are_bounded_and_evicted_rows_never_reappear() {
        let mut model=TerminalModel::new(TerminalSize::new(3,12).unwrap());
        let count=SCROLLBACK_ROWS+100;
        for i in 0..count {model.process(format!("row{i:04}\r\n").as_bytes()).unwrap();}
        let snapshot=model.history_snapshot();
        assert_eq!(snapshot.retained_rows,SCROLLBACK_ROWS);
        assert_eq!(snapshot.rows.len(),SCROLLBACK_ROWS+3);
        let first=count+1-snapshot.rows.len();
        assert_eq!(snapshot.rows[0].text,format!("row{first:04}"));
        assert_eq!(snapshot.rows[snapshot.rows.len()-2].text,format!("row{:04}",count-1));
        assert!(snapshot.rows.last().unwrap().text.is_empty());
        assert!(!snapshot.copy_text().contains("row0000"));
    }
}
