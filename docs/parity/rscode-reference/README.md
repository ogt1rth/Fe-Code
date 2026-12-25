# RSCode Rust UI/UX reference

[RSCode](https://github.com/rokartur/rscode), exact revision
dafea1fcdf7d9282d90fbd74d361bcbfd6827402, is an additional licensed UI and
interaction reference. The included LICENSE.txt and NOTICE.txt are exact
files from that revision. Preserve the Apache-2.0 license, applicable
notices and change annotations for adaptations; review individual
third-party assets separately. Do not copy third-party product marks
or imply endorsement.

- LICENSE.txt SHA-256: 05bf016a195705b31fd4eda22d6b558ee3749437742b5c3eee258897867bf46e
- NOTICE.txt SHA-256: 900df0fe5aab4e325def11d647ca2d629e1a50087bce0f429e62473685829699

The pinned RSCode architecture uses GPUI for its Rust workbench and an
extension host on Bun, with upstream VS Code 1.151.0 source as specification.
Fe Code uses egui/Glow and its own checked Rust rope, PTY, Git, filesystem
and language services. The reference is not a drop-in toolkit or a bundled
extension host. Adapt specific Rust view/interaction code while preserving
real service boundaries, identity and measured behavior.

Source anchors: native/crates/app/src/workbench/ (parts, layout/grid,
titlebar, extension view/list, settings, search, terminal, editor, menus
and context/keybindings). See exact pinned source paths in the port files
and retain source revision, licenses, changes, intentional deviations
and actual native fixture tests. Independent screenshot/interaction
comparison is different from checking source geometry. Do not trade
correctness for a performance claim.

An installed RSCode binary is a separate artifact from this source pin.
Match exact comparator version, workload, enabled features and secure
isolation for tests, and report measured medians, sample counts, output
correctness and unresolved gaps.
