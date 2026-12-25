# Fe Code TextMate language compatibility (native Rust tokenizer)

This crate reads the **actual** built-in Code OSS TextMate grammars and
language associations from pinned source revision
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. It does not launch an
extension host, inspect user profiles, run a grammar script, use the network,
or read editor workspace files. It is an original Rust implementation of
the line-oriented grammar tokenizer; it is not a full VS Code engine port
or full TextMate compatibility claim.

## Source and redistribution provenance

- `tools/export.py /path/to/pinned/vscode` uses Git object reads only.
- `upstream/` preserves 194 exact pinned source blobs: 54 MIT language
  extension manifests, 84 distinct grammar assets, the exact Code OSS
  MIT LICENSE, complete ThirdPartyNotices, root + extension component
  registrations, cglicenses overrides, and both special LaTeX licenses.
  `upstream/SHA256SUMS` verifies the copied blobs. 58 per-extension
  component registrations each have an inline license detail or a
  corresponding name/URL in the original third-party notices.
- The XML plist JavaScript regular-expression grammar is preserved verbatim
  and additionally converted with Python plistlib to generated JSON; its
  generated digest is in `upstream/index.json`. All other grammar source
  assets are unchanged. The embedded index is generated metadata, not
  original source. The excluded Copilot manifest is non-MIT and not used.
- Association logic follows pinned
  `src/vs/editor/common/services/languagesAssociations.ts` (exact basename,
  longest filename pattern, longest extension; last registration wins ties;
  first-line fallback). Core plaintext registration comes from
  `src/vs/editor/common/languages/modesRegistry.ts` (.txt, Plain Text).
  Glob expressions are a subset of the upstream glob parser; no settings
  override/file-association profile loading here.
- Every third-party grammar contributor and license must accompany binary
  and source redistribution using `upstream/ThirdPartyNotices.txt`,
  `upstream/LICENSE.txt`, relevant cgmanifest and specialty license files.
  Exact upstream notices have been preserved rather than replaced with
  a blanket assertion that every asset is MIT. Some components use BSD,
  Apache-2.0 or TextMate Bundle licenses. This is not legal release signoff.

## Engine API and resource boundaries

- `Engine::bundled()` creates the immutable association/catalog index.
  Grammars and their cross-scope include dependencies are loaded lazily
  in the calling worker; there is no runtime file access.
- `.languages()`, `.language_for(path, first_line)`, `.grammar_count()`
  and `.loaded_grammar_count()` expose real association metadata.
  There are 74 extension-declared IDs plus core plaintext. Of those,
  72 have standalone grammar contributions; jsx-tags and juliamarkdown
  are contributed IDs without a separate standalone TextMate grammar.
- `.highlight(language, text)` yields byte-aligned ranges covering all
  input bytes, original nested scope stacks, warnings and a limit reason
  if stopped. TextMate patterns and repository includes (local/inherited,
  external and scope#rule, self/base), begin/end and begin/while frame
  states, case modifiers in scope capture names, plain captures and bounded
  nested capture subgrammar retokenization, closing backreference
  interpolation, end-priority and scope-based inline/cross-grammar
  injections are implemented. For a capture with its own patterns, parse
  its child rules under the lexical repository, scan only the captured
  span while keeping the original line prefix available for lookbehind,
  and discard its temporary grammar frames at the end of that span.
  Scope order is outer to inner. A retokenizing outer capture owns its
  emitted bytes; already covered original inner captures do not overwrite
  those scopes. Crossing retokenizing captures are diagnosed and the
  later conflicting subgrammar is not run.
- `.highlight_with_timeout(language, text, duration)` adds a cooperative
  elapsed-time budget checked between bounded regex operations; a single
  grammar load/regex compile/search is not preemptible. The UI worker
  owns one Engine per process, requests only the latest debounced
  revision/path/theme, resolves scope styles outside the UI thread,
  validates UTF-8 ranges, and rejects stale results by edit epoch and
  exact retained source prefix. No claim of incremental TextMate
  parsing across arbitrary positions beyond the bounded source prefix.
- Maximum input prefix 64 KiB; individual lines 8192 bytes; 2048 lines;
  32768 styled spans; 96 nested frames; 150000 regex searches; 1024
  cached regexes; 512 cached flattened include contexts; expression size
  and engine stack/backtracking/retry budgets. Captures additionally
  cap nested retokenization depth to 8, at most 2048 subgrammar runs, 1 MiB
  cumulative scanned capture bytes and 65536 emitted capture spans
  retained across the run. The actual regex capture re-query is charged
  against the same search budget as candidate searches. Exactly bounded
  styled spans: even one capture batch cannot overshoot the cap; one final
  base-scope span covers the unhighlighted tail. UI timeout is 1500 ms,
  cooperative; a single bounded regex call/compile cannot be preempted.
  Handle all warnings/limits as partial output.

## Regex backend choices

Plain `cargo test --offline` uses portable pure-Rust fancy-regex. It
supports many patterns but not all Oniguruma dialect features (notably
variable-size lookbehind, subroutine calls and some Unicode escapes).
Unsupported expressions are diagnosed, not silently interpreted as
equivalent regexes. To prevent false syntax error colors, invalid scope
labels from skipped-expression runs are suppressed. In particular, the
portable default does not guarantee accurate YAML/Compose mapping rules.

`cargo test --offline --features native-onig` enables the narrow optional
native regex adapter, using public Oniguruma 6.9.10+ API
found by pkg-config (no hard-coded library path, runtime library scanning,
or automatic dependency installation). Rust continues to own parsing,
scope state, bounded tokenization and exact text ranges. This feature is
**not all-Rust regex matching**. The Rust handle has no asserted Send/Sync;
all native state is worker-local. The adapter sets per-search stack, match
retry and search retry limits; Rust validates every returned range.

`cargo test --offline --features native-onig-static` additionally requires
a static archive discovered by pkg-config. On the tested Intel Mac,
Oniguruma 6.9.10 via Homebrew supplied the archive; `otool -L` on the actual
statically-featured test executable listed only /usr/lib/libSystem.B.dylib,
with no Oniguruma dylib dependency. This verifies only the local build;
check every platform's release artifact and link inventory independently.
The exact local 6.9.10 BSD-style license is preserved at
`upstream/ONIGURUMA-6.9.10-COPYING.txt` (SHA-256
`70ba5469ea0bab6e18a32d7009068f996503168d27be57747e08da34337ff26f`).
For a different installed version, verify that version's corresponding
license at packaging time. No Oniguruma binary is redistributed in this
source crate.

## Verification and known limitations

The native-static suite tests all 72 contributed IDs on independently
authored source samples, each matching an exact marker and expected
scope, including the seven initially missing scopes (prompt, instructions,
skill, chatagent, dotenv, git-rebase, PHP). Native YAML and Compose test
real mapping keys and values, no invalid scopes and no warnings; this
fixes the false-invalid-key behavior of the portable regex backend.
Tests also verify full UTF-8 byte coverage, multiline captures, official
filename/extension association behavior, lazy loading and bounded input.

### Capture retokenization verification

Before this port, 50/72 native fixture languages produced no diagnostics
and 19 emitted an unimplemented capture subgrammar warning. With bounded
capture subgrammar execution, **67/72** now have no diagnostics. All 19
formerly warned fixtures execute capture subgrammars (49 total calls
across the 72 fixtures; at most 6 in one fixture). In Markdown, chatagent,
instructions, prompt and skill-level headings now split the leading #
punctuation from title text with `entity.name.section.markdown`; nested
bold text in a heading receives its actual bold scope. In dotenv, the
key receives `variable.key.dotenv`, rather than remaining uncolored.
All 72 exact content+scope regressions still pass. Four previous tests
which expected an entire heading to be one token initially failed after
correct nested scoping split it; their expected marker is now the title
text with its more-specific pinned grammar scope. Synthetic fixture
regressions verify exact UTF-8 boundaries, lexical repository includes,
outer/nested scope ordering, begin/end/while captures, and bounded
recursive and crossing captures. The native-static run had 13 passing
tests (6 unit, 7 integration). Its 72-language baseline exercised
22,491 regex operations, max 907 per fixture, now including every charged
capture re-query. The earlier baseline counted only candidate searches
(20,843), so the two totals are not directly comparable performance
benchmarks. Full native integration test process elapsed 3.64s in the
local debug run, not a controlled performance claim.

The portable default rerun also passed all 11 tests (6 unit, 5
integration), including all 72 baseline source fixtures and the synthetic
nested/while/crossing/UTF-8/bounds tests. It performed 35 capture-subgrammar
scans across 16 fixture IDs; 43/72 fixture IDs were warning-free (39/72
before). No fixture hit the document/regex budget. Portable YAML remains
explicitly partial because fancy-regex does not support several required
Oniguruma expressions; false-invalid colors stay suppressed while the
underlying diagnostics remain visible. The 49.54s local debug integration
test duration was not a controlled performance benchmark.

Five genuine native fixture warnings remain: missing includes
`text.html.javadoc` (Groovy), `#at-viewport` (Less),
`#implicit-expression-extension` (Razor), and `#arithmetic_dollar`
(shellscript); one embedded C++ native regex search hit the configured
stack/work limit. These warnings are exposed to the UI, not suppressed or
converted into unsupported success claims. The native tokenizer still
does not implement every dynamic scope-name template, injection selector,
anchor/state edge case, or every recursive and capture-conditional
construct. Captured subgrammars that exceed bounds or have unsupported
crossing spans explicitly warn. Grammars are not language servers,
semantic tokens, compiler support, debugging adapters, or extension API
parity. Keep existing tested Tree-sitter grammar behavior for the
previously supported languages until equivalence is verified.

Test and source SHA checks are read-only against upstream, use synthetic
inputs, and run without opening a desktop window.
