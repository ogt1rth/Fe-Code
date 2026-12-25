# Fe Code keybinding resolver

Pure Rust, no dependencies and **no action execution**. Construct ordered
built-in/extension defaults and user overrides, then resolve a sequence of
normalized dispatch chords against current workbench context.

```rust
use fe_keybindings::{Binding, Context, Chord, ChordState, Resolver, Resolution};
let defaults = vec![
    Binding::new("cmd+k cmd+c", "editor.action.addCommentLine",
                 "editorTextFocus && !editorReadonly")?
];
let resolver = Resolver::new(defaults, vec![])?;
let mut state = ChordState::default();
let mut ctx = Context::default();
ctx.set_bool("editorTextFocus", true);
ctx.set_bool("editorReadonly", false);
assert!(matches!(state.feed(&resolver, &ctx, Chord::parse("cmd+k")?),
                 Resolution::MoreChords(_)));
assert!(matches!(state.feed(&resolver, &ctx, Chord::parse("cmd+c")?),
                 Resolution::Found(_)));
# Ok::<(), fe_keybindings::Error>(())
```

The adapter should reset pending state on timeout, focus change, cancellation,
or shortcut-set replacement; consume native input according to the result and
`bubble()`; check read-only restrictions again at dispatch; never forward an
empty command to a shell. Unknown/malformed context operators return an error
rather than falling back to always true.

Based on the pinned MIT Code-OSS implementation
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:
- `src/vs/platform/keybinding/common/keybindingResolver.ts` (handleRemovals,
  targeted removal, prefix resolution, reverse-order candidate matching,
  lookup shadowing)
- `src/vs/platform/keybinding/common/resolvedKeybindingItem.ts`
  (caret/bubble normalization)
- `src/vs/platform/contextkey/common/contextkey.ts` (boolean context semantics,
  negated equality, implication)
- `src/vs/platform/keybinding/test/common/keybindingResolver.test.ts`:
  resolve key, removals, #140884, #141638, #293802, #612 caret removal,
  #157751 quoting, #160604 true removal, context inclusion and multi-chord
  command/lookup fixtures adapted to canonical labels and opaque command IDs
  in tests/code_oss_parity.rs. Original MIT notice in LICENSE-Code-OSS.txt.

Resolution scans only the bucket for the first keypress, chooses the latest
matching binding, and returns MoreChords if that binding is longer than the
sequence entered. Later shorter bindings may supersede longer defaults and
vice versa. Removal rules with command prefix '-' target defaults (not
user rules) by matching key sequence prefix and a provable inclusion of the
default's conditions in the removal condition. Lookup excludes provably
shadowed bindings; runtime candidates remain available for other contexts.

The implemented context subset is bare keys, true/false, !, &&, ||, parentheses,
quoted/unquoted ==/!= and string list in/not in. Bool comparison to unquoted
true/false normalizes to truthiness/negated truthiness as in Code-OSS; stated
primitive comparisons are intentionally limited, not full JavaScript loose
coercion. Missing keys are falsey. Implication is a bounded, conservative
structural proof over normalized expressions, not a SAT solver or complete
Code-OSS DNF normalization.

Limits: up to 4096 rules, 256 candidates per first chord or removal command,
8 steps per sequence, bounded context size/depth/proof work. No keyboard
layout mapping/scan codes/IME composition, arbitrary JSON command arguments,
context regex/numeric inequality/general object memberships, declarative
extension command aliases, settings persistence, or system-wide shortcuts.
Platform modifier labels must come from the native adapter; `cmd`/`meta`
are distinguished from `ctrl`. This crate proves a resolver subset, not UI
binding integration or complete VS Code compatibility.

The native Extensions panel can explicitly opt into one local manifest navigation
shortcut for the session. Its separate app adapter allowlists existing parameterless
actions, refuses collisions with built-in chord prefixes, and narrows each
contributed condition with an independently parsed editor-focus guard.
`Binding::guarded_booleans` rejects context names that the adapter does not
supply, including negated unknowns. See
[the extension import guide](../fe-extensions/README.md#try-an-extension-navigation-shortcut).
This is not automatic activation, a user keybindings.json reader, or a general
mapping from extension commands to executable handlers.

The **Keyboard Shortcuts** editor is a central native workbench surface, not a
floating list of advertised labels. It derives rows from the same Resolver as
native dispatch, includes secondary bindings and known unassigned commands, and
shows actual key/chord labels, normalized when conditions, and the System or
explicit local extension source. Its 30px header, 24px row and column weights
adapt the pinned `keybindingsEditor.ts` and `keybindingsEditor.css`. Search across
command label/ID, platform binding, condition and source; the row context menu
copies the actual command ID or normalized key sequence. This view is read-only;
there is no general remap editor, persistent keybindings.json, or automatic
extension activation.
