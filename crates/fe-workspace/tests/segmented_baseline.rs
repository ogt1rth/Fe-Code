#![cfg(unix)]

use fe_workspace::Workspace;
#[test]
fn exact_segmented_saved_text_preserves_conflicts_even_across_chunk_boundaries() {
    let d = tempfile::tempdir().unwrap();
    let w = Workspace::open(d.path()).unwrap();
    w.create_text("note", "abc😀\r\n").unwrap();
    assert!(w
        .save_text_from_chunks("note", ["ab", "", "c😀", "\r", "\n"], "new")
        .is_ok());
    assert!(w.save_text_from_chunks("note", ["n", "e"], "bad").is_err());
    assert!(w
        .save_text_from_chunks("note", ["ne", "w!"], "bad")
        .is_err());
    assert_eq!(w.read_text("note").unwrap(), "new");
}
