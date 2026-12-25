//! Xterm-style keyboard and reviewed paste protocol for an explicitly chosen
//! terminal. Control sequences come only from typed key variants; clipboard
//! text is validated and cannot inject an escape or bracketed-paste delimiter.
use super::{Error, TerminalModel, MAX_INPUT_BYTES};
#[cfg(test)]
use super::TerminalKey;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}
impl KeyModifiers {
    fn csi_value(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialKey {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    Tab,
    Backspace,
    Enter,
    Escape,
    F(u8),
}

/// Map one explicit keyboard event. Input bytes are bounded, never parsed
/// from a user-supplied escape-code string.
pub(super) fn modified_bytes(
    key: SpecialKey,
    modifiers: KeyModifiers,
    app_cursor: bool,
) -> Result<Vec<u8>, Error> {
    use SpecialKey::*;
    let n = modifiers.csi_value();
    if n == 1 {
        let bytes = match key {
            Up if app_cursor => b"\x1bOA".as_slice(),
            Down if app_cursor => b"\x1bOB",
            Left if app_cursor => b"\x1bOD",
            Right if app_cursor => b"\x1bOC",
            Home if app_cursor => b"\x1bOH",
            End if app_cursor => b"\x1bOF",
            Up => b"\x1b[A",
            Down => b"\x1b[B",
            Left => b"\x1b[D",
            Right => b"\x1b[C",
            Home => b"\x1b[H",
            End => b"\x1b[F",
            Insert => b"\x1b[2~",
            Delete => b"\x1b[3~",
            PageUp => b"\x1b[5~",
            PageDown => b"\x1b[6~",
            Tab => b"\t",
            Backspace => b"\x7f",
            Enter => b"\r",
            Escape => b"\x1b",
            F(1) => b"\x1bOP",
            F(2) => b"\x1bOQ",
            F(3) => b"\x1bOR",
            F(4) => b"\x1bOS",
            F(5) => b"\x1b[15~",
            F(6) => b"\x1b[17~",
            F(7) => b"\x1b[18~",
            F(8) => b"\x1b[19~",
            F(9) => b"\x1b[20~",
            F(10) => b"\x1b[21~",
            F(11) => b"\x1b[23~",
            F(12) => b"\x1b[24~",
            F(_) => return Err(Error::InvalidInput),
        };
        return Ok(bytes.to_vec());
    }
    let suffix = match key {
        Up => Some('A'),
        Down => Some('B'),
        Right => Some('C'),
        Left => Some('D'),
        Home => Some('H'),
        End => Some('F'),
        F(1) => Some('P'),
        F(2) => Some('Q'),
        F(3) => Some('R'),
        F(4) => Some('S'),
        _ => None,
    };
    if let Some(suffix) = suffix {
        return Ok(format!("\x1b[1;{n}{suffix}").into_bytes());
    }
    let tilde = match key {
        Insert => Some(2),
        Delete => Some(3),
        PageUp => Some(5),
        PageDown => Some(6),
        F(5) => Some(15),
        F(6) => Some(17),
        F(7) => Some(18),
        F(8) => Some(19),
        F(9) => Some(20),
        F(10) => Some(21),
        F(11) => Some(23),
        F(12) => Some(24),
        _ => None,
    };
    if let Some(code) = tilde {
        return Ok(format!("\x1b[{code};{n}~").into_bytes());
    }
    match key {
        Tab if modifiers.shift && !modifiers.ctrl && !modifiers.alt => Ok(b"\x1b[Z".to_vec()),
        Tab if modifiers.alt && !modifiers.ctrl && !modifiers.shift => Ok(b"\x1b\t".to_vec()),
        Backspace | Enter | Escape if !modifiers.shift => {
            let code = match key {
                Backspace if modifiers.ctrl => b'\x08',
                Backspace => b'\x7f',
                Enter => b'\r',
                Escape => b'\x1b',
                _ => unreachable!(),
            };
            let mut out = Vec::with_capacity(2);
            if modifiers.alt {
                out.push(0x1b);
            }
            out.push(code);
            Ok(out)
        }
        _ => Err(Error::InvalidInput),
    }
}

pub(super) fn control_byte(ch: char) -> Result<u8, Error> {
    Ok(match ch {
        'a'..='z' | 'A'..='Z' => ch.to_ascii_lowercase() as u8 - b'a' + 1,
        '@' | ' ' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return Err(Error::InvalidInput),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PastePlan {
    /// A single line with no controls. A sole trailing line ending is
    /// stripped, exactly to prevent an accidental terminal submission.
    Ready(String),
    /// All remaining control separators require explicit review. The
    /// private payload cannot be mutated after inspection.
    Review(PasteReview),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasteReview {
    text: String,
    lines: usize,
    bracketed: bool,
}
impl PasteReview {
    pub fn text(&self) -> &str { &self.text }
    pub fn lines(&self) -> usize { self.lines }
    pub fn bracketed(&self) -> bool { self.bracketed }
    pub fn one_line(&self) -> String {
        // Code OSS's "Paste as one line" removes the newline separators.
        self.text.replace('\n', "")
    }
}

impl TerminalModel {
    /// Adapt Code-OSS terminalClipboard.ts's single-trailing-newline
    /// safeguard. Keep the review even in bracketed mode; this native port
    /// never implicitly submits multi-line clipboard payloads.
    pub fn plan_paste(&self, text: &str) -> Result<PastePlan, Error> {
        if text.len() > MAX_INPUT_BYTES - 12
            || text.chars().any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(Error::InvalidInput);
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let count = normalized.bytes().filter(|&c| c == b'\n').count();
        if count == 0 && !normalized.contains('\t') {
            return Ok(PastePlan::Ready(normalized));
        }
        if count == 1 && !normalized.contains('\t') {
            if let Some((first, trailing)) = normalized.split_once('\n') {
                if trailing.trim().is_empty() {
                    return Ok(PastePlan::Ready(first.to_owned()));
                }
            }
        }
        Ok(PastePlan::Review(PasteReview {
            text: normalized,
            lines: count + 1,
            bracketed: self.bracketed_paste(),
        }))
    }

    /// A reviewed payload can send multiple lines only after the caller
    /// accepts an explicit dialog for the exact session and current mode.
    /// Never add a final Enter or allow embedded ESC/C1 injection.
    pub fn reviewed_paste_bytes(&self, review: &PasteReview, one_line: bool) -> Result<Vec<u8>, Error> {
        if review.bracketed != self.bracketed_paste() {
            return Err(Error::InvalidInput);
        }
        let text = if one_line { review.one_line() } else { review.text.clone() };
        let text = text.replace('\n', "\r");
        if text.len() > MAX_INPUT_BYTES - 12 {
            return Err(Error::InvalidInput);
        }
        if review.bracketed {
            let mut out = Vec::with_capacity(text.len() + 12);
            out.extend_from_slice(b"\x1b[200~");
            out.extend_from_slice(text.as_bytes());
            out.extend_from_slice(b"\x1b[201~");
            Ok(out)
        } else {
            Ok(text.into_bytes())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_modified_navigation_function_and_control_protocol() {
        let mut model = TerminalModel::default();
        for app in [false, true] {
            model.process(if app { b"\x1b[?1h" } else { b"\x1b[?1l" }).unwrap();
            let cases: &[(SpecialKey, KeyModifiers, &[u8])] = &[
                (SpecialKey::Left, KeyModifiers { shift: true, alt: false, ctrl: true }, b"\x1b[1;6D"),
                (SpecialKey::Home, KeyModifiers { shift: false, alt: true, ctrl: false }, b"\x1b[1;3H"),
                (SpecialKey::PageDown, KeyModifiers { shift: true, alt: false, ctrl: false }, b"\x1b[6;2~"),
                (SpecialKey::F(2), KeyModifiers { shift: true, alt: false, ctrl: false }, b"\x1b[1;2Q"),
                (SpecialKey::F(12), KeyModifiers { shift: false, alt: false, ctrl: true }, b"\x1b[24;5~"),
                (SpecialKey::Tab, KeyModifiers { shift: true, alt: false, ctrl: false }, b"\x1b[Z"),
            ];
            for &(key, modifiers, bytes) in cases {
                assert_eq!(model.key_bytes(TerminalKey::Modified(key, modifiers)).unwrap(), bytes);
            }
        }
        for (key, byte) in [(' ', 0), ('[', 27), ('\\', 28), (']', 29), ('^', 30), ('_', 31), ('?', 127)] {
            assert_eq!(model.key_bytes(TerminalKey::Control(key)).unwrap(), [byte]);
        }
        assert_eq!(model.key_bytes(TerminalKey::Alt('b')).unwrap(), b"\x1bb");
        assert!(model.key_bytes(TerminalKey::Modified(SpecialKey::F(99), Default::default())).is_err());
    }

    #[test]
    fn clipboard_single_trailing_newline_never_submits_and_multiline_requires_review() {
        let mut m = TerminalModel::default();
        assert_eq!(m.plan_paste("echo hi\r\n").unwrap(), PastePlan::Ready("echo hi".into()));
        let PastePlan::Review(review) = m.plan_paste("echo a\r\necho b\n").unwrap() else { panic!("missing review") };
        assert_eq!(review.lines(), 3);
        assert_eq!(m.reviewed_paste_bytes(&review, true).unwrap(), b"echo aecho b");
        assert_eq!(m.reviewed_paste_bytes(&review, false).unwrap(), b"echo a\recho b\r");
        m.process(b"\x1b[?2004h").unwrap();
        assert_eq!(m.reviewed_paste_bytes(&review, false), Err(Error::InvalidInput));
        let PastePlan::Review(bracketed) = m.plan_paste("a\nb").unwrap() else { panic!("missing review") };
        assert_eq!(m.reviewed_paste_bytes(&bracketed, false).unwrap(), b"\x1b[200~a\rb\x1b[201~");
        for payload in ["a\x1b[201~b", "a\0b", "a\u{0085}b"] {
            assert_eq!(m.plan_paste(payload), Err(Error::InvalidInput));
        }
    }
}
