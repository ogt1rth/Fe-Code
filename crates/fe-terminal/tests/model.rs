use fe_terminal::{
    Color, Error, TerminalKey, TerminalModel, TerminalSize, MAX_INPUT_BYTES, SCROLLBACK_ROWS,
};
#[test]
fn ansi_cursor_attributes_and_unicode_packets() {
    let mut m = TerminalModel::new(TerminalSize::new(3, 12).unwrap());
    m.process(b"\x1b[31;1mA\x1b[0m").unwrap();
    let utf8 = "犬".as_bytes();
    m.process(&utf8[..1]).unwrap();
    m.process(&utf8[1..]).unwrap();
    m.process(b"\x1b[2;3HZ\x1b[?25l").unwrap();
    let view = m.viewport();
    assert_eq!(view.cursor, None);
    let row = view.row(0).unwrap();
    assert_eq!(row[0].text, "A");
    assert_eq!(row[0].foreground, Color::Idx(1));
    assert!(row[0].bold);
    assert_eq!(row[1].text, "犬");
    assert!(row[1].wide);
    assert!(row[2].continuation);
    assert_eq!(view.row(1).unwrap()[2].text, "Z");
    m.process(b"\x1b[?25h").unwrap();
    assert_eq!(m.viewport().cursor, Some((1, 3)));
}
#[test]
fn scrollback_is_bounded_and_resize_retains_live_state() {
    let mut m = TerminalModel::new(TerminalSize::new(3, 12).unwrap());
    for i in 0..(SCROLLBACK_ROWS + 80) {
        m.process(format!("{i}\r\n").as_bytes()).unwrap();
    }
    assert!(m.scrollback_len() <= SCROLLBACK_ROWS);
    let live = m.contents();
    assert!(live.contains(&(SCROLLBACK_ROWS + 79).to_string()));
    m.set_scrollback(usize::MAX);
    assert!(m.scrollback_offset() <= SCROLLBACK_ROWS);
    assert_ne!(m.contents(), live);
    assert_eq!(m.viewport().cursor, None);
    m.set_scrollback(0);
    assert_eq!(m.contents(), live);
    m.resize(TerminalSize::new(6, 16).unwrap());
    assert_eq!(m.viewport().cells.len(), 96);
}
#[test]
fn alternate_screen_preserves_primary_prompt() {
    let mut m = TerminalModel::default();
    m.process(b"prompt").unwrap();
    m.process(b"\x1b[?1049h").unwrap();
    assert!(m.viewport().alternate_screen);
    m.process(b"alternate").unwrap();
    m.process(b"\x1b[?1049l").unwrap();
    assert!(!m.viewport().alternate_screen);
    assert!(m.contents().contains("prompt"));
    assert!(!m.contents().contains("alternate"));
}
#[test]
fn key_and_paste_modes_and_controls() {
    let mut m = TerminalModel::default();
    assert_eq!(m.key_bytes(TerminalKey::Up).unwrap(), b"\x1b[A");
    m.process(b"\x1b[?1h\x1b[?2004h").unwrap();
    assert_eq!(m.key_bytes(TerminalKey::Up).unwrap(), b"\x1bOA");
    assert_eq!(m.key_bytes(TerminalKey::Enter).unwrap(), b"\r");
    assert_eq!(m.key_bytes(TerminalKey::Control('C')).unwrap(), [3]);
    assert_eq!(
        m.key_bytes(TerminalKey::Character('犬')).unwrap(),
        "犬".as_bytes()
    );
    assert_eq!(m.text_bytes("abc", true).unwrap(), b"\x1b[200~abc\x1b[201~");
    assert_eq!(m.text_bytes("abc", false).unwrap(), b"abc");
    for text in ["a\nb", "a\rb", "a\tb", "\x1b[201~"] {
        assert_eq!(m.text_bytes(text, true), Err(Error::InvalidInput));
    }
    assert_eq!(
        m.text_bytes(&"a".repeat(MAX_INPUT_BYTES), false),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        m.key_bytes(TerminalKey::Character('\n')),
        Err(Error::InvalidInput)
    );
}
#[test]
fn parser_ignores_osc_clipboard_title_and_resize_requests() {
    let mut m = TerminalModel::default();
    // The model has no callbacks to clipboard, window, audio or remote clients.
    m.process(b"\x1b]52;c;QUJD\x07\x1b]2;fake title\x07\x1b[8;999;999t")
        .unwrap();
    assert_eq!(m.size(), TerminalSize::default());
    assert!(m.contents().is_empty());
    m.process(b"safe").unwrap();
    assert_eq!(m.contents(), "safe");
}
#[test]
fn invalid_dimensions_and_large_feed_are_rejected() {
    assert!(TerminalSize::new(0, 80).is_err());
    assert!(TerminalSize::new(24, 1000).is_err());
    let mut m = TerminalModel::default();
    m.process(b"ok").unwrap();
    assert_eq!(m.process(&vec![b'x'; 300 * 1024]), Err(Error::InvalidInput));
    assert_eq!(m.contents(), "ok");
}
