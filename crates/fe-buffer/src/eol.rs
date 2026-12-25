//! New-input EOL policy shared by both editor sizes. Exact document edits
//! and protocol ranges are intentionally not normalized by the rope itself.
use std::{borrow::Cow, ops::Range};

fn separators(input: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = input.as_bytes();
    memchr::memchr2_iter(b'\r', b'\n', bytes).filter_map(move |at| {
        if bytes[at] == b'\n' && at > 0 && bytes[at - 1] == b'\r' {
            None // Already covered by the preceding CR.
        } else {
            let len = 1 + usize::from(bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n'));
            Some(at..at + len)
        }
    })
}

/// Change only new input separators to the requested mode (LF/CRLF/CR).
/// Return the original slice when no conversion is necessary.
pub fn normalize_insert<'a>(input: &'a str, mode: &str) -> Cow<'a, str> {
    normalize_insert_bounded(input, mode, usize::MAX).expect("str lengths fit usize")
}

/// Like normalize_insert, with an explicit cap on *normalized* UTF-8 bytes.
/// A refused replacement allocates no output and never mutates the document.
/// A shrinking CRLF conversion can fit even when raw input exceeds the cap.
pub fn normalize_insert_bounded<'a>(
    input: &'a str,
    mode: &str,
    max_bytes: usize,
) -> Option<Cow<'a, str>> {
    if !matches!(mode, "\n" | "\r\n" | "\r") {
        return (input.len() <= max_bytes).then_some(Cow::Borrowed(input));
    }
    // Converting CRLF to a one-byte separator can at most halve the input.
    if input.len().div_ceil(2) > max_bytes {
        return None;
    }
    let mut bytes = input.len();
    let mut changed = false;
    for span in separators(input) {
        if &input[span.clone()] != mode {
            changed = true;
            bytes = bytes.checked_sub(span.len())?.checked_add(mode.len())?;
        }
    }
    if bytes > max_bytes {
        return None;
    }
    if !changed {
        return Some(Cow::Borrowed(input));
    }
    let mut output = String::with_capacity(bytes);
    let mut start = 0;
    for span in separators(input) {
        if &input[span.clone()] != mode {
            output.push_str(&input[start..span.start]);
            output.push_str(mode);
            start = span.end;
        }
    }
    output.push_str(&input[start..]);
    debug_assert_eq!(output.len(), bytes);
    Some(Cow::Owned(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_bounds_handle_growth_shrinking_and_mixed_unicode() {
        assert_eq!(normalize_insert_bounded("x\n", "\r\n", 2), None);
        assert_eq!(normalize_insert_bounded("x\n", "\r\n", 3).as_deref(), Some("x\r\n"));
        assert_eq!(normalize_insert_bounded("\r\n\r\n", "\n", 2).as_deref(), Some("\n\n"));
        assert_eq!(normalize_insert_bounded("\r\n\r\n", "\n", 1), None);
        assert!(matches!(normalize_insert_bounded("é🦀\r\n", "\r\n", 8), Some(Cow::Borrowed(_))));
        assert_eq!(normalize_insert_bounded("é\r🦀\r\n", "\n", 8).as_deref(), Some("é\n🦀\n"));
        assert_eq!(normalize_insert_bounded("", "\n", 0).as_deref(), Some(""));
    }
}
