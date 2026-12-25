# Fe Code: differential editor-action gate

Private, reviewable staging for Fe Code. This is not a Mac commit, a running IDE, or evidence that these commands are integrated in Fe Code. It is a ready-to-integrate Rust implementation plus an independent, versioned reference from the user's Code-OSS baseline.

## What actually ran

- Pinned Microsoft Code-OSS commit: `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.
- Three real command bodies were extracted from the unchanged MIT-licensed source file at runtime after checking its SHA-256. Their 22 unchanged upstream tests ran under a bounded Node 24 in-memory model adapter. This is not the entire upstream test harness, UI, Monaco, or Electron.
- The reference corpus contains the 26 command invocations in those tests and 14 additional explicitly constructed input cases for Unicode, backward/multiple selections, whitespace, terminal newlines, LF and CRLF.
- A compiled, dependency-free Rust test driver exercised the three **actual planner functions** against all 40 outputs (40 case tests plus one independent fixture for rejected invalid inputs, overlaps and byte budgets). Full output and provenance are in `results.txt` and `provenance.json`.
- A separate results verifier rejected seven synthetic broken controls. Its self-test is not application evidence.
- Inputs use one-based line and UTF-16 column and directed anchor, active positions. The primary cursor must remain first. `expectedSelections: null` means upstream deliberately delegates cursor mapping to the editor; no exact final selection is asserted for these cases.
- The reference adapter treats each command's string edits as one batch, preserves the fixture EOL when serializing, and tracks undo stop requests. The compiled planner tests validate edit text and explicit cursor state, **not undo behavior**. The official Join Lines undo-stop test runs against the reference fixture's undo model only.

## Delivered command planners

`line_actions.rs` exposes `reverse_lines`, `delete_duplicate_lines`, and `join_lines` against the tiny immutable `Lines` trait. SQL, network, GUI, shell, filesystem and third-party crates are not required. Each function validates its coordinates, preserves source-order or explicitly primary selections according to the pinned action, and returns atomic replacements over complete affected line contents. Output byte limits are enforced before text growth; no partial plan is returned on failure.

Commands: `editor.action.reverseLines`, `editor.action.removeDuplicateLines`, and `editor.action.joinLines`. For the last command the pinned Mac keybinding is Ctrl+J (not Cmd+J); check keybinding conflicts in the actual UI.

## Integration acceptance gate

1. Check the actual Mac HEAD and dirty files. Do not overwrite a newer implementation or assume these commands are missing. If already implemented, run real command entry points against this corpus before merging any code.
2. Adapt `Lines` to the existing immutable editor revision. `content()` supplies the original line without a CR/LF terminator. Reject mixed line endings unless the current model can apply its own verified normalization/preservation rules. Do not flatten the whole rope: narrow selections only need the selected lines, endpoints and specified edge conditions.
3. Apply returned replacements in a single undo group via the existing document transaction API, retaining canonical file/disk/source identity, read-only checks, active group routing and independent per-group caret state. Apply selected ranges as **half-open spans from line start through final content, without the final line separator**. Never apply part of a rejected plan. `None` final selection means use ordinary tracked-selection mapping.
4. Wire command palette/menu/keybindings through live document and view identity. Instrument an **actual app entry point**, send commands to it (not the reference code) and record text/selection output, expected read-only refusal and one-step undo/redo. Add explicit user-visible tests for one and multiple split views, multiselections, keyboard focus and clipboard-independent use.
5. Use `verify-results.mjs` to compare user-entry-point results with all 40 canonical fixtures; never construct a candidate report from the expected results file. Duplicate, unknown, missing, skipped and altered cases are rejected. Add a separate windowed or independent native/headless UI gate after source wiring. Only then call a command integrated. Even a pass does not prove all VS Code parity.

## Reproduce

Requires Node 24 and Rust 1.94 (no Cargo dependencies). Run inside this directory:

```sh
node --disable-warning=ExperimentalWarning reference-oracle.mjs
node verify-results.mjs --self-test
RUSTC=rustc node test-rust.mjs
rustfmt --edition 2021 --check line_actions.rs
```

Reference replay checks pinned source SHA before invoking upstream code. To regenerate the golden after reviewing a version change, use `reference-oracle.mjs --write`. Never regenerate goldens merely to make a candidate pass.

For the full app driver, save `{"schema":1,"upstream":"<full-pin>","results":[{"id":"case-1","executed":true,"command":"...","text":"...","selections":[[1,1,1,1]]}, ...]}` and run `node verify-results.mjs native-results.json`. This verifier compares recorded outputs; caller still needs matching source/binary hash, command event provenance and UI test metadata.

## Honest boundaries

- Refuses ambiguous overlapping replacement ranges (some upstream editor configurations may merge such inputs); refuses invalid ranges, non-normalized pathological inputs and >4096 cursor groups rather than guessing.
- This core operates on immutable Unicode strings and a single declared LF/CRLF mode; caller must ensure valid editor UTF-16 boundaries. The planner does not modify system files, symlinks or live documents.
- Not a command registry, virtual layout, multi-cursor input system, undo implementation, all-language/editor coverage, GUI benchmark, or applied Fe Code patch. The complete 1:1 release gate is separate.
- Microsoft Code-OSS source, tests, data derived from them and ported algorithm attribution: see `reference/LICENSE.txt`. No license selection for Fe Code's first-party project is made here.

