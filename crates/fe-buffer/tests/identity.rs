use fe_buffer::Document;

#[test]
fn model_replacement_with_identical_text_revision_epoch_has_distinct_identity() {
    let mut first = Document::from("same\r\n🦀");
    let identity = first.instance_id();
    let reopened = Document::from("same\r\n🦀");
    assert_eq!(first.revision(), reopened.revision());
    assert_eq!(first.change_epoch(), reopened.change_epoch());
    assert_eq!(first.to_string(), reopened.to_string());
    assert_ne!(identity, reopened.instance_id());
    assert_eq!(
        first.snapshot().chunks().collect::<String>(),
        first.to_string()
    );
    first.replace_bytes(0..0, "x").unwrap();
    first.mark_saved();
    assert_eq!(first.instance_id(), identity);
    assert!(first.undo());
    assert_eq!(first.instance_id(), identity);
    assert!(first.redo());
    assert_eq!(first.instance_id(), identity);
    let retired = reopened.instance_id();
    drop(reopened);
    let replacement = Document::from("same\r\n🦀");
    assert!(replacement.instance_id() > retired);
    assert_ne!(replacement.instance_id(), identity);
}
#[test]
fn simultaneous_construction_allocates_unique_process_local_ids() {
    let mut ids = std::thread::scope(|scope| {
        let threads = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    (0..32)
                        .map(|_| Document::new().instance_id())
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 128);
}
