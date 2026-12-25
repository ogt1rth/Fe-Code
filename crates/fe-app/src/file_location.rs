use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub line: usize,
    pub column: usize,
}

fn split_number(value: &str) -> Option<(&str, usize)> {
    let (prefix, digits) = value.rsplit_once(':')?;
    if prefix.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((prefix, digits.parse::<usize>().unwrap_or(usize::MAX).saturating_sub(1)))
}

/// Only terminal numeric fields denote a position. Earlier colons belong to the path.
pub fn split(value: &str) -> (&str, Option<Location>) {
    let Some((prefix, last)) = split_number(value) else {
        return (value, None);
    };
    match split_number(prefix) {
        Some((path, line)) => (path, Some(Location { line, column: last })),
        None => (prefix, Some(Location { line: last, column: 0 })),
    }
}

pub fn argument(path: &Path) -> (PathBuf, Option<Location>) {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return (path.into(), None);
    };
    let (name, location) = split(name);
    match location {
        Some(_) => (path.with_file_name(name), location),
        None => (path.into(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_buffer::Document;

    #[test]
    fn file_location_is_one_based_and_preserves_path_colons() {
        let (path, loc) = argument(Path::new("parent:6/test:name.rs:2:4"));
        assert_eq!(path, Path::new("parent:6/test:name.rs"));
        assert_eq!(loc, Some(Location { line: 1, column: 3 }));
        assert_eq!(split("src/main.rs:7").1, Some(Location { line: 6, column: 0 }));
        assert_eq!(split("test:notes"), ("test:notes", None));
        assert_eq!(split(":23"), (":23", None));
    }

    #[test]
    fn editor_columns_count_utf16_and_clamp_before_line_endings() {
        let doc = Document::from("one\r\n\t😀z\r\n");
        assert_eq!(doc.caret_at_line_utf16(1, 2), 6);
        assert_eq!(doc.caret_at_line_utf16(1, 3), 7);
        assert_eq!(doc.caret_at_line_utf16(1, usize::MAX), 8);
        assert_eq!(doc.caret_at_line_utf16(99, 99), doc.len_chars());
    }
}
