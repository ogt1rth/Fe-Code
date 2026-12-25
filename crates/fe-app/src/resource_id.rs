//! Conservative Save As preflight. The filesystem identity of an opened file
//! handles existing case aliases. This guard also protects another open buffer
//! whose file was deleted since open; its path still belongs to that editor.
use std::path::Path;
#[cfg(target_os = "macos")]
use unicode_normalization::UnicodeNormalization;
pub fn same_or_ambiguous_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if let (Some(a), Some(b)) = (a.to_str(), b.to_str()) {
            return a
                .nfd()
                .flat_map(char::to_lowercase)
                .eq(b.nfd().flat_map(char::to_lowercase));
        }
    }
    false
}

#[cfg(all(target_os = "macos", test))]
mod tests {
    use super::*;
    #[test]
    fn case_and_normalization_aliases_remain_reserved_after_unlink() {
        assert!(same_or_ambiguous_path(
            Path::new("/f/Café.RS"),
            Path::new("/f/cafe\u{301}.rs")
        ));
        assert!(!same_or_ambiguous_path(
            Path::new("/f/one.rs"),
            Path::new("/f/two.rs")
        ));
    }
}
