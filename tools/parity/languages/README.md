# Code-OSS language capability crosswalk

This is a release-gap audit, not a claim of language parity. It uses the exact
Code-OSS commit `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d` and its desktop
packaging rules (build/lib/extensions.ts, lines 361–381, 456–470). It reads
committed data; it never runs an extension, language server, program or
debug adapter. Requires Python 3.11+ and Git. From the Fe Code repository:

```sh
python3 -B tools/parity/languages/crosswalk.py --reference-git ../vscode \
  --fe-git . --fe-rev HEAD > /tmp/fe-language-crosswalk.json
(cd tools/parity/languages && python3 -B -m unittest -v test_crosswalk.py)
```

For a sparse checkout the reference comes from Git objects. Missing objects
fail closed; run against a populated clone. Captured commits are immutable:
worktree changes are ignored. Do not treat HEAD evidence as validation of a
different source revision or binary. For offline reference-only use,
`--reference-archive PATH --archive-sha256 DIGEST` supports the separately
verified pinned codeload archive (constant in script). No network calls.

## What's in the JSON

* 96 checked-in top-level extension manifests; 91 local desktop extensions
  after pinned build exclusions. 30 have main/browser entrypoints. There are
  also **3 separately versioned external desktop built-ins** in product.json.
  They are listed, never downloaded or represented as local implementations.
  Commercial VS Code and Marketplace-only add-ons are not silently included.
* 74 declared language IDs, 69 with a language configuration. Literal
  registered IDs, patterns, aliases, first-line rules, extension lists, and
  source paths are retained, not just counted. Plain Text is registered
  in core, separately from the 74.
* 72 IDs have direct TextMate grammars: 74 direct grammar contributions and
  15 additional unassigned/injection contributions share 84 distinct grammar
  file contents. `jsx-tags` and `juliamarkdown` are declared without direct
  grammars. An embedded scope is not treated as a supported language.
* 17 IDs declare snippets. Static definitions do not prove actual expansion,
  placeholder traversal, transforms, indentation or correct placeholder undo.
* Source-reviewed built-in service selectors for 18 IDs span TypeScript/JS,
  PHP, CSS-family, HTML/Handlebars, JSON-family and Markdown-family providers.
  These are linked to source paths, lines and immutable blobs. The 18 are a
  **lower bound on reviewed selectors**, not an exhaustive proof of semantic
  features in all extensions. HTML/JSON participation can be dynamic. An
  activation hint alone is never counted as IntelliSense; TypeScript's
  built-in service is not assumed to be an LSP server.
* Breakpoint declarations and debugger declarations are distinct. Three IDs
  have local breakpoint declarations, zero have explicit local
  `contributes.debuggers[*].languages`, and the real JS debugger is one of
  the product's external pins. Zero such declarations does **not** mean no
  debugger is available. Launch, stop, breakpoint, inspect and step must be
  tested with an actual adapter and a permitted target on each claimed OS.
* If `--fe-git` is omitted, `byte_identical_fe_paths:null` means not
  inspected; with an Fe commit, `[]` means **no byte-identical blob**
  found. A translated Rust implementation may behave identically without
  matching asset bytes. The opposite also holds: a byte-identical grammar,
  extension manifest, snippet, or config may never be used by the editor.
* `supplied_runtime_observations` defaults to empty arrays ("no supplied
  evidence", not "failed"). To annotate it, optionally pass trusted
  `--attestations FILE` with `fe_commit` and `observations[]`, each naming
  the language, capability (as in `LEVELS`), result (pass/fail/unsupported),
  test, evidence_path and its exact Git blob. The referenced file must exist
  in that exact Fe commit. The tool validates provenance, not the truth of
  arbitrary log prose. Review the test and its expected/actual behavior
  before accepting an observation; the tool never grants overall parity.
* Deliberate limits: no dynamically installed extensions, web/remote product
  profiles, theme quality, runtime evaluation of TS contributions, or
  rendered token comparisons. Include those in their own gates.

## Provenance and release plan

Pinned census `pinned-summary.json` records the immutable source commit,
Git tree, packaging exclusions, syntax/config/snippet/semantic IDs, external
built-in versions and measured totals. All 257 distinct evidence file paths
in the reference-only report were independently blob-checked against the
official recursive Git tree; no unresolved static asset paths in this pin.
A future pin requires explicit source/packaging review rather than silently
changing the denominator.

Next useful runtime gates:

1. Run actual file selection, configuration/auto-close/comment behavior,
   snippet insertion and marker/scope assertions through Fe on each declared
   ID; use a negative or alternate fixture per language for false positives.
2. Compare the same document at pinned reference and Fe entrypoints. Start
   with JS/TS completion/rename/go-to-definition and edits across two files;
   split syntax, diagnostics, navigation and edits into separate evidence.
   No server autostart on untrusted projects.
3. Establish extension host/adapter compatibility with controlled fixtures
   and real target tests; a protocol fixture or language count is not proof.
4. Record unknowns explicitly. This inventory covers language surfaces only,
   not extensions, UI, notebooks, tasks, terminals, operations or full IDE
   feature completeness. No release label follows from this report alone.
