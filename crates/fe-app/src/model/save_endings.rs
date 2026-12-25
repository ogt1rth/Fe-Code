//! An explicit Save participant, not an auto-save policy. Model the pinned Code
//! OSS saveParticipants.ts final-newline participants without normalizing any
//! existing separators (including mixed LF, CRLF and lone CR).
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct EndEdit {
    /// First byte of the original suffix to replace, always a scalar boundary.
    pub(super) keep: usize,
    pub(super) append: &'static str,
}

impl EndEdit {
    /// Return a borrowed prefix for trim only; allocate only when appending.
    pub(super) fn output<'a>(self, input: &'a str) -> Cow<'a, str> {
        let prefix = &input[..self.keep];
        if self.append.is_empty() { prefix.into() } else {
            let mut combined = String::with_capacity(self.keep + self.append.len());
            combined.push_str(prefix);
            combined.push_str(self.append);
            combined.into()
        }
    }
}

pub(super) fn plan(text: &str, insert: bool, trim: bool, eol: impl FnOnce() -> &'static str) -> Option<EndEdit> {
    if (!insert && !trim) || text.is_empty() { return None; }
    let bytes = text.as_bytes();
    if matches!(bytes.last(), Some(b'\r' | b'\n')) {
        if !trim { return None; }
        let tail = bytes.iter().rposition(|b| !matches!(b, b'\r' | b'\n')).map_or(0, |i| i+1);
        // A document made only of newlines has no nonempty logical line.
        // Otherwise preserve the *first* actual terminator in the suffix.
        let keep = if tail == 0 { 0 } else { tail + usize::from(bytes[tail..].starts_with(b"\r\n")) + 1 };
        (keep < bytes.len()).then_some(EndEdit { keep, append: "" })
    } else if insert {
        // strings.lastNonWhitespaceIndex treats precisely ASCII space & tab as
        // whitespace, not Unicode whitespace. Don't insert on a blank last line.
        let nonempty = bytes.iter().rev().take_while(|b| !matches!(b, b'\r' | b'\n')).any(|b| !matches!(b, b' ' | b'\t'));
        nonempty.then(|| EndEdit { keep: bytes.len(), append: eol() })
    } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_newline_preserves_mixed_eol_empty_lines_unicode_and_explicit_settings() {
        for (input, insert, trim, expected) in [
            ("", true, true, ""), ("\r\n\n\r", true, true, ""),
            ("a\r\n\n\r\n", true, true, "a\r\n"), ("x\n\r\n", false, true, "x\n"),
            ("x\r\r\n", false, true, "x\r"), ("x\n \t\n\n", true, true, "x\n \t\n"),
            ("a\r\n \t", true, true, "a\r\n \t"), ("雪\u{a0}", true, true, "雪\u{a0}\r\n"),
            ("λ", true, false, "λ\r\n"), ("a\n\n", true, false, "a\n\n"),
            ("a", false, true, "a"), ("a\n", false, true, "a\n"),
            ("a\n\n", false, false, "a\n\n"), ("a", false, false, "a"),
        ] {
            let edit = plan(input, insert, trim, || "\r\n");
            assert_eq!(edit.is_some(), input != expected, "{input:?}");
            assert_eq!(edit.map_or_else(|| Cow::Borrowed(input), |e| e.output(input)), expected);
            assert_eq!(plan(expected, insert, trim, || "\r\n"), None);
        }
    }
}
