# Fe Code: pinned Code-OSS workbench inventory

**What this proves:** that these declarations exist at specific lines in a specific open-source tree. It does not show every feature, that a registration is active at runtime, or that Fe behaves like VS Code. It does not measure speed. No project code is executed by the scanner. The explicitly supplied TypeScript 6.0.3 parser is trusted tooling; it is not shipped in Fe.

**Reference:** microsoft/vscode `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`, tree `e0f755e2aee336196145225f756bd031fcbe97b7`. No executable launch, installation, injection or change to the user's upstream clone.

## Run

From this tool's directory, with Node 24+ and a trusted local TypeScript 6.0.3 compiler JS file (resolve the actual installation path):

```sh
export FE_AUDIT_TYPESCRIPT=/absolute/path/to/typescript/lib/typescript.js
node --test inventory.test.mjs
node inventory.mjs --git /absolute/path/to/RSCode/vscode --typescript "$FE_AUDIT_TYPESCRIPT" --out inventory.json
node review.mjs inventory.json cases.json
```

The CLI reads Git objects at the pin, not HEAD, so sparse working trees and unrelated local edits are fine. It requires those objects already available locally. Source uses binary-safe Git blob verification on every input. The output file must be new; omitting `--out` writes standard output. A source export can be scanned instead with `--root <verified-export> --tree <GitHub-recursive-tree-JSON>`; every tree node is rebuilt to the pinned Git root, source blob bytes must match, and missing inputs fail. Some archive exporters transform line endings; restore canonical bytes and verify Git object identity first, rather than disabling verification. No network requests are made by the scanner.

## Scope and blind spots

- Non-test TypeScript source beneath `src/vs/{editor,workbench,platform}/` and direct `extensions/*/package.json` contributions. Excludes declaration files, fixture/test paths, core files outside the selected areas, and most files inside extensions. Bundled extension source does **not** imply that service access is licensed or available.
- Source forms: command/alias registry; inline action descriptors; keybinding registry; menu appends; view and view-container registration; configuration registration. Manifests: commands, menus, keybindings, settings, views and containers. All identified entries retain the registration form, path, Git blob, line and column. Some registry methods are recognized by method name, not type; these are candidates requiring inspection.
- Direct string literals count as *identified*, not “works.” Unresolved named classes, factories, computed IDs, spreads and imported descriptors are reported separately. Menu targets, chord bindings and settings each have different semantics. An ID can have several contexts/bindings. A single feature may span many sites. Source coverage by area is not product coverage by area.
- Candidate APIs outside the supported forms are listed with occurrence counts and first three static source sites. This is a lexical hint on actual AST call names, **not** exhaustive: custom wrappers, anonymous registrations, runtime activation, accessibility, rendering, OS integrations, dynamic extension events and third-party services need separate audits. Especially important: `workbench.action.splitEditor` can work and still not appear as a literal declaration in this first pass.
- Test the behavior with a **matched fixture** in Fe and the pinned Code-OSS baseline. Treat vendor-only services and extension-specific licensing as separate compatibility questions; no assumption about access or redistribution.

## Verified inventory baseline

7,050 source/manifests; 100,590,082 exact Git blob bytes. 640 files produced recognized rows. The ordered source-set hash (path, NUL, Git blob SHA, LF) is `722288de38c2288d9ce50e7d54a34a405d77a71e3678cae054ffd6160b04ad7e`.

| Surface | Literal occurrences | Distinct literal identities | Unresolved occurrences |
|---|---:|---:|---:|
| Commands | 1,259 | 1,254 | 1,806 |
| Keybinding target commands | 312 | 261 | 316 |
| Menu target commands/submenus | 1,266 | 796 | 883 |
| Views | 9 | 9 | 40 |
| View containers | 3 | 3 | 23 |
| Settings | 1,268 | 1,262 | 542 |

315 unclassified candidate call names / 1,180 call sites in this baseline, for example editor command and terminal action helper families. They are follow-up leads, not 1,180 missing features. No denominator here supports a product parity percentage.

## Acceptance ledger

`cases.json` seeds 11 **specific workflows**: Quick Open and staging have partial evidence; branch checkout, integrated trusted debugger launch, task execution and extension install/activation have known gaps at the cited Fe checkpoints; five other command/setting cases are untested. This does not declare every other command missing. Re-check on the authoritative Mac before upgrading any status.

`review.mjs` requires each case to resolve to one exact upstream source site plus file hash; a wrong blob/line, duplicate case, ambiguous declaration, or unsupported status fails. A matched case must name a full Fe revision and carry both product-side test evidence and a comparison. The verifier checks anchor identity and required fields, **not** the truth of a human-entered test reference. No case in this baseline claims full equivalence.

## Verification and provenance

14 synthetic tests cover source/manifest parsing, comment strings, overridden IDs, menu context, conditional/dynamic sites, stable results, complete tree verification including truncated/edited manifests, immutable Git vs dirty working copy, and rejection of unsupported behavior claims. Fresh scans of the same files should be byte-identical. The generated inventory is not a substitute for runtime comparison. No Mac workspace was modified during the cloud audit.

Upstream declarative identifiers, paths, snippets and source anchors from Microsoft Code-OSS are attributed under its included MIT notice (`upstream-LICENSE.txt`). The audit harness adds no shipping runtime dependency, private user data or external service.
