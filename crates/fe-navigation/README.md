# fe-navigation

Fe Code's shared checked word/line cursor engine. The Rust document remains
authoritative; all endpoints are UTF-8 bytes validated against scalar and CRLF
boundaries. Selections preserve anchor direction. Key dispatch stays in the
native workbench, not this library.

- move_selection: word start, fast-left (single punctuation separator joined
  with the previous word when appropriate), word end, accessibility-style
  punctuation skipping, smart Home toggling first non-blank/start, logical line
  endpoints and document endpoints. Shift movement preserves the actual anchor;
  unextended movement computes the target from the active endpoint.
- delete_word_range / delete_word: separate from movement, matching source
  whitespace and EOL rules, with one checked atomic document replacement and
  existing undo. Selection deletes exactly its range. Left at start-of-line
  deletes the logical LF/CRLF/CR; right at end-of-line joins through the next
  indentation (not the next word). Snap newly formed CRLF-interior carets.
- Fast movement/deletion examines only a near-caret logical-line window (bounded
  16,384 scalars on each side, at most ~128 KiB of UTF-8 data). A word or run
  extending beyond the known window returns an explicit limit error; it doesn't
  allocate or scan the entire huge line. End/document navigation uses the rope
  index; Home scans only a bounded prefix.

## Upstream and limits

Source: local, pinned MIT Code-OSS commit
37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d. Algorithms/observable fixtures adapted
from:

- src/vs/editor/common/cursor/cursorWordOperations.ts
- src/vs/editor/common/core/wordCharacterClassifier.ts
- src/vs/editor/common/core/wordHelper.ts
- src/vs/editor/common/cursor/cursorMoveOperations.ts (smart Home, endpoints)
- src/vs/editor/contrib/wordOperations/browser/wordOperations.ts (anchor
  handling and platform modifiers)
- src/vs/editor/browser/coreCommands.ts (Home/End and document endpoints)
- src/vs/editor/contrib/wordOperations/test/browser/wordOperations.test.ts
  and pipe-position test utility: 11 fixture groups preserve exact original
  stop strings, issue reproduction text, and expectations for ordinary
  navigation, punctuation, accessibility, line joins, selection and deletion.
- src/vs/editor/test/browser/controller/cursor.test.ts smart Home cases
  (endpoint expectations supplemented with CRLF and Unicode checks).

The local MIT notice is in LICENSE-Code-OSS.txt. This is a bounded logical
cursor subset, not Monaco's full view cursor model: configured Intl word
segmenter locales, wrapped visual-line movement, bidi, grapheme navigation,
sticky vertical visible-column memory, injected text, multi-cursor command
routing, and generated-pair-aware word deletion are not implemented here.
The multicursor option only models source fast-left's stop rule; it doesn't
apply full multi-cursor navigation transactions. navigation_ui owns platform
key events in the focused native small or virtual editor only; it leaves IME,
paste/cut/copy, ambiguous batches, and ordinary typing/navigation to the
existing view. Unsupported behavior is not simulated or counted as parity.
