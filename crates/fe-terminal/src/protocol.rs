//! Terminal parser callbacks. A small truthful device/status response subset
//! is sent only to the exact connected PTY. No OS/window/clipboard actions,
//! arbitrary text, application data, or unsupported capabilities are exposed.
use crate::ShellIntegration;
const MAX_REPLIES: usize = 256;

#[derive(Default)]
pub(crate) struct Protocol {
    replies: Vec<u8>,
    pub(crate) integration: Option<ShellIntegration>,
}
impl Protocol {
    fn append(&mut self, bytes: &[u8]) {
        if self.replies.len() + bytes.len() <= MAX_REPLIES {
            self.replies.extend_from_slice(bytes);
        }
    }
    pub(crate) fn take_replies(&mut self) -> Vec<u8> { std::mem::take(&mut self.replies) }
    pub(crate) fn restore_replies(&mut self, bytes: Vec<u8>) {
        // Only the previous bounded batch can be returned on a full owned
        // queue. Never accumulate unbounded queries or echo arbitrary data.
        debug_assert!(self.replies.is_empty() && bytes.len() <= MAX_REPLIES);
        self.replies = bytes;
    }
}
impl vt100::Callbacks for Protocol {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, i1: Option<u8>, i2: Option<u8>, params: &[&[u16]], c: char) {
        if i1.is_some() || i2.is_some() { return; }
        match (c, params) {
            // Minimal VT100-class primary attributes: advanced video only,
            // not xterm's larger optional graphics/editing capability set.
            ('c', [] | [[0]]) => self.append(b"\x1b[?1;2c"),
            ('n', [[5]]) => self.append(b"\x1b[0n"),
            ('n', [[6]]) => {
                let (row, col) = screen.cursor_position();
                let (rows, cols) = screen.size();
                let row = row.saturating_add(1).min(rows.get());
                let col = col.saturating_add(1).min(cols.get());
                self.append(format!("\x1b[{row};{col}R").as_bytes());
            }
            _ => {}
        }
    }
    fn unhandled_osc(&mut self, _screen: &mut vt100::Screen, params: &[&[u8]]) {
        if let Some(integration) = self.integration.as_mut() { integration.accept(params); }
    }
}

#[cfg(test)]
mod tests {
    use crate::{CommandPhase, TerminalModel, TerminalSize};
    use std::path::Path;
    #[test]
    fn fragmented_device_queries_reply_to_only_supported_requests_with_live_cursor() {
        let mut model = TerminalModel::new(TerminalSize::new(4, 12).unwrap());
        for byte in b"\x1b[2;4H\x1b[c\x1b[5n\x1b[6n\x1b[>c\x1b[?6n\x1b[1c\x1b[5;6n\x1b]52;c;?\x07" {
            model.process(&[*byte]).unwrap();
        }
        assert_eq!(model.take_replies(), b"\x1b[?1;2c\x1b[0n\x1b[2;4R");
        for _ in 0..20 { model.process(b"a\r\n").unwrap(); }
        model.set_scrollback(4);
        model.process(b"\x1b[6n").unwrap();
        assert_eq!(model.scrollback_offset(), 4);
        assert_eq!(model.take_replies(), b"\x1b[4;1R");
        model.process(&b"\x1b[c".repeat(1024)).unwrap();
        let full = model.take_replies();
        assert!(full.len() <= super::MAX_REPLIES);
        assert!(full.chunks(7).all(|b| b == b"\x1b[?1;2c"));
        model.restore_replies(full.clone());
        assert_eq!(model.take_replies(), full);
    }
    #[test]
    fn opt_in_fragmented_osc_commands_and_utf8_are_metadata_only() {
        let mut model = TerminalModel::default();
        model.process(b"\x1b]633;P;Cwd=/tmp/ignored\x07").unwrap();
        assert!(model.integration().is_none());
        model.enable_integration();
        for byte in b"\x1b]633;P;Cwd=/private/tmp/".iter().copied().chain("犬".bytes())
            .chain(b" space\\x3bname\\\\tail\x1b\\\x1b]633;A\x07\x1b]633;C\x07\x1b]633;E;arbitrary-command\x07\x1b]633;D;7\x07\x1b]633;A\x07".iter().copied()) {
            model.process(&[byte]).unwrap();
        }
        let integration = model.integration().unwrap();
        assert_eq!(integration.reported_cwd(), Some(Path::new("/private/tmp/犬 space;name\\tail")));
        assert_eq!(integration.phase(), CommandPhase::Prompt);
        assert_eq!(integration.last_exit(), Some(7));
        assert_eq!(integration.completed_commands(), 1);
        assert!(model.take_replies().is_empty());
    }
    #[test]
    fn unsafe_oversized_or_unrelated_osc_cannot_become_a_command_or_path_authority() {
        let mut model = TerminalModel::default();
        model.enable_integration();
        model.process(b"\x1b]633;P;Cwd=/tmp/safe\x07").unwrap();
        for value in ["relative", "/tmp/evil\\x0afoo", "/tmp/a;evil", "/tmp/\\bad", "/tmp/\u{202e}exe"] {
            model.process(format!("\x1b]633;P;Cwd={value}\x07").as_bytes()).unwrap();
            assert_eq!(model.integration().unwrap().reported_cwd(), Some(Path::new("/tmp/safe")));
        }
        model.process(b"\x1b]633;P;Cwd=/").unwrap();
        model.process(&vec![b'a'; 8200]).unwrap();
        model.process(b"\x07\x1b]52;c;?\x07\x1b]633;D;0\x07\x1b]133;C;arbitrary-command\x07").unwrap();
        assert_eq!(model.integration().unwrap().completed_commands(), 0);
        assert_eq!(model.integration().unwrap().reported_cwd(), Some(Path::new("/tmp/safe")));
        assert!(model.take_replies().is_empty());
    }
}
