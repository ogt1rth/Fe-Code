#![cfg(unix)]
use fe_settings::{read_selected_font, MAX_IMPORTED_FONT_BYTES};
use std::{fs, os::unix::fs::symlink};

#[test]
fn chosen_font_file_is_bounded_regular_read_only_and_never_follows_links() {
    let d=tempfile::tempdir().unwrap();let root=d.path().canonicalize().unwrap();let real=root.join("real");fs::create_dir(&real).unwrap();
    let path=real.join("Typeface.TTF");let data=b"reader returns bytes without interpreting or modifying them";
    fs::write(&path,data).unwrap();assert_eq!(read_selected_font(&path).unwrap(),data);
    let alias=root.join("alias");symlink(&real,&alias).unwrap();let leaf=root.join("leaf.otf");symlink(&path,&leaf).unwrap();
    let wrong=root.join("font.json");fs::write(&wrong,data).unwrap();let dir=root.join("folder.ttc");fs::create_dir(&dir).unwrap();
    let empty=root.join("empty.ttf");fs::write(&empty,b"").unwrap();let large=root.join("huge.otf");
    fs::File::create(&large).unwrap().set_len(MAX_IMPORTED_FONT_BYTES as u64+1).unwrap();
    for candidate in [alias.join("Typeface.TTF"),leaf,real.join("../real/Typeface.TTF"),wrong,dir,empty,large] {assert!(read_selected_font(&candidate).is_err(),"{candidate:?}");}
    assert_eq!(fs::read(&path).unwrap(),data);
}
