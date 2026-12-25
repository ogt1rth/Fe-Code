# Search: single-file Replace Preview

The Search view's replace disclosure and file-group action start a **read-only preview**. The action targets every match in only that explicitly selected file, regardless of how many matching lines were visible in the result list. Opening a review does not open an editor, write a file, or modify a working copy.

- All matching lines are shown before and after. Case and whole-word options use the same matcher as Find in Files. Unicode and original CR, LF and CRLF separators are preserved. Outside regex mode, dollar signs are literal. Regex previews support numbered captures, `$0` / `$&`, escaped dollars, and bounded case modifiers. Preserve Case follows the matched word’s capitalization, including corresponding hyphen/underscore segments.
- An open dirty editor is the source of the review if its saved baseline and disk identity still match. A closed file is read through its held, no-follow workspace. Multi-root receipts bind the owning approved root, not just the displayed filename or the active folder.
- **Apply to Editor** is an explicit, single-file, undoable editor operation. Before it acts, the app revalidates scope, physical identity, exact disk contents and any live editor's revision and bytes. An already-open alias, replaced file, changed editor, superseded workspace or read-only editor refuses the edit. A late or dismissed check cannot edit in the background.
- Applying does **not** save the result to disk. The user can inspect, Undo or Save normally. Refresh Search to see the new matches in this named working copy; no Save is required.

Limits are intentional: one approved file, single-line patterns and replacement output, at most 1 MiB input/output, 512 matches, 4 KiB per affected before/after line, and 64 KiB of fully displayed changed lines. A limit refuses the entire review rather than staging a partial edit. Named/whole-input replacement references, multiline output, multi-file transactions, replacement history, and a full VS Code side-by-side diff editor are not implemented by this slice.

References: pinned Code-OSS Search widget/view/actions under `src/vs/workbench/contrib/search/browser`. Native implementation is integrated into FE Code's own editor/undo and explicit workspace-approval model; this is not a claim of pixel- or feature-complete Replace in Files.
