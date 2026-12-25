# Third-party notices

Fe Code's first-party software is licensed under [Apache License 2.0](LICENSE).
The repository also contains separately licensed source, data, fonts, and
adaptations described below. Their original copyright, license, attribution,
and notice terms remain in force; the first-party license does not replace
them. The [branding assets](docs/branding.md) have a separate rights scope.

## Microsoft Code-OSS

Microsoft Corporation, [microsoft/vscode](https://github.com/microsoft/vscode),
pinned source revision
[`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`](https://github.com/microsoft/vscode/tree/37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d).

Fe Code includes selected MIT-licensed source/test reference files, declarative
language and theme data, and original native Rust adaptations of source
behavior. Keep the exact original [MIT license](docs/parity/CODE-OSS-LICENSE.txt)
and additional crate-level `LICENSE-Code-OSS.txt`,
`LICENSE-CODE-OSS.txt`, and `UPSTREAM-LICENSE.txt` files. See the
[source port map](docs/parity/port-map.md) for implementation references.
The unchanged line command reference source/tests in
[`tools/parity/editor/reference/`](tools/parity/editor/reference/)
have their own copy of the upstream license.

The declarative assets also retain their individual third-party terms:

- [TextMate grammars and language catalogs](crates/fe-textmate/upstream/):
  exact [Code-OSS MIT license](crates/fe-textmate/upstream/LICENSE.txt),
  [third-party notices](crates/fe-textmate/upstream/ThirdPartyNotices.txt),
  component registrations (`cgmanifest.json`), [license overrides](crates/fe-textmate/upstream/cglicenses.json),
  and special LaTeX license files
  ([C++ bailout](crates/fe-textmate/upstream/extensions/latex/cpp-bailout-license.txt),
  [Markdown + LaTeX](crates/fe-textmate/upstream/extensions/latex/markdown-latex-combined-license.txt)).
  MIT, Apache-2.0, BSD, and TextMate Bundle licensed contributions retain
  their original terms and attribution. [Source SHA-256 inventory](crates/fe-textmate/upstream/SHA256SUMS).
  The separate converted JavaScript regex grammar is documented in
  [the tokenizer README](crates/fe-textmate/README.md).
- [Built-in snippet catalogs](crates/fe-snippets/upstream/):
  original [MIT license](crates/fe-snippets/UPSTREAM-LICENSE.txt),
  [SHA-256 inventory](crates/fe-snippets/upstream/SHA256SUMS), and applicable
  TextMate third-party notices above.
- [Built-in color themes](crates/fe-theme/upstream/):
  original [MIT license](crates/fe-theme/UPSTREAM-LICENSE.txt) and
  [SHA-256 inventory](crates/fe-theme/upstream/SHA256SUMS).

The proprietary/non-MIT Copilot manifest and implementation are not included
as runtime material. Fe Code does not grant access to Microsoft proprietary
services, trademarks, or the Microsoft Marketplace.

## RSCode

Artur Rok, [rokartur/rscode](https://github.com/rokartur/rscode), pinned
[`dafea1fcdf7d9282d90fbd74d361bcbfd6827402`](https://github.com/rokartur/rscode/tree/dafea1fcdf7d9282d90fbd74d361bcbfd6827402).
Fe Code adapts selected workbench geometry, extension-editor presentation,
wrapped-row model, semantic-token behavior, and bounded wire protocol fixtures
to its own Rust/egui implementation. The relevant RSCode Apache-2.0 license
and its notice incorporating the Code-OSS MIT license are retained verbatim:
[LICENSE](docs/parity/rscode-reference/LICENSE.txt) and
[NOTICE](docs/parity/rscode-reference/NOTICE.txt).
Additional exact notices accompany
[`fe-viewport`](crates/fe-viewport/),
[`fe-lsp`](crates/fe-lsp/), and
[`fe-extensions`](crates/fe-extensions/).
The [reference and adaptation record](docs/parity/rscode-reference/README.md)
and source comments describe changes and reference scope.

## Fonts, icons, and terminal algorithms

- **Microsoft Codicons:** Microsoft Corporation,
  [microsoft/vscode-codicons](https://github.com/microsoft/vscode-codicons),
  package [@vscode/codicons@0.0.46-62](https://www.npmjs.com/package/@vscode/codicons/v/0.0.46-62).
  The unmodified `codicon.ttf` artwork/font is licensed under
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
  Code portions are MIT. Preserve [Codicons attribution](assets/codicons/NOTICE.md),
  [CC BY 4.0](assets/codicons/LICENSE-CC-BY-4.0.txt),
  [package MIT](assets/codicons/LICENSE-MIT.txt), and
  [Code-OSS MIT](assets/codicons/LICENSE-CODE-OSS-MIT.txt).
- **Seti UI:** Jesse Weed, copyright 2014,
  [jesseweed/seti-ui](https://github.com/jesseweed/seti-ui),
  MIT; Code-OSS adaptation also MIT. The exact Seti WOFF and icon theme are
  selected from the Code-OSS pin above; Fe Code additionally converts WOFF
  to a native-loadable TTF and generates native mappings.
  [Attribution and conversion](assets/seti/NOTICE.md),
  [Code-OSS MIT](assets/seti/LICENSE.txt), and
  [Seti third-party notice/MIT](assets/seti/ThirdPartyNotices.txt).
- **xterm.js:** [xterm.js authors](https://github.com/xtermjs/xterm.js),
  SourceLair Private Company, and Christopher Jeffrey, MIT.
  Fe Code adapts selected contrast/selection algorithms from the pinned
  `@xterm/xterm@6.1.0-beta.337` and
  `@xterm/addon-webgl@0.20.0-beta.330` packages, not their executable
  JavaScript. Preserve [reference and attribution](assets/xterm-reference/NOTICE.md),
  [xterm MIT](assets/xterm-reference/LICENSE-XTERM.txt), and
  [addon-webgl MIT](assets/xterm-reference/LICENSE-ADDON-WEBGL.txt).

## Native Rust rendering and optional native regex

- **epaint 0.29.1:** [emilk/egui](https://github.com/emilk/egui),
  source revision
  [`fe368bacc4a15697e347607e73a56c0299b3d42d`](https://github.com/emilk/egui/tree/fe368bacc4a15697e347607e73a56c0299b3d42d).
  The locally patched crate retains the original dual MIT OR Apache-2.0
  license terms. Fe Code adds exact native tab-advance overrides in two
  text layout source files.
  [MIT](crates/fe-epaint-port/LICENSE-MIT),
  [Apache-2.0](crates/fe-epaint-port/LICENSE-APACHE),
  [source and change provenance](crates/fe-epaint-port/UPSTREAM-LICENSE-PROVENANCE.txt).
- **Oniguruma:** K. Kosako and contributors,
  [kkos/oniguruma](https://github.com/kkos/oniguruma), BSD-style license.
  The optional native regex feature uses the public API of a separately
  installed Oniguruma library; no Oniguruma library binary is shipped in
  this source repository. Preserve the [6.9.10 notice](crates/fe-textmate/upstream/ONIGURUMA-6.9.10-COPYING.txt)
  for the tested version and verify the actual linked library's version
  and applicable notice when building/distributing another artifact.

## Other dependencies and distribution scope

[Cargo.lock](Cargo.lock) identifies the Rust dependency versions. Respect the
licenses and copyright notices supplied by the dependencies actually used.
The [dependency notice inventory](docs/dependencies/README.md) records a
historical target-specific audit, not comprehensive legal clearance of
every future build. Distribution of a compiled editor, static libraries,
native bundles, optional runtime providers or extension packages requires
a separate review of the exact shipped materials and their licenses.
The source-only repository is not a distribution of those executables.

Fe Code is independent of Microsoft, the RSCode project, and other upstream
projects. References and attribution do not imply endorsement or transfer
of third-party marks.
