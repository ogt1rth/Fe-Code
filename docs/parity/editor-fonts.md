# Native editor fonts

The registered, language-overridable `editor.fontFamily` and `editor.fontWeight` affect editor glyphs, line numbers and measurements, not workbench/terminal fonts. The native Settings row shows both the requested configuration and the actual installed face / numeric weight. Family changes invalidate the small editor syntax layout cache; virtual rows use the identical per-view selected face.

The pinned font defaults are platform-specific (Code OSS `src/vs/editor/common/config/fontInfo.ts`). Family names are a bounded ordered list, with optional single/double quotes; unavailable names fall through. No setting is used as a path, URL or executable. Weight accepts normal, bold or the 1–1000 range. A discrete font does not invent intermediate faces: eg 999 can select a real 700 weight. No synthetic emboldening or variable font axis equivalence is claimed.

* macOS: existing system Menlo / SF UI defaults, plus Monaco and Courier New if present.
* Windows: Consolas or Courier New from the fixed system catalog, if present.
* Linux: Droid Sans Mono, DejaVu Sans Mono and Liberation Mono from fixed distribution paths, if present.
* Built-in monospace remains the final fallback. Nondefault platform fonts load lazily, once per catalog entry, on bounded workers. FE does not scan private font directories, install fonts into the OS, or redistribute the system font files.

The native macOS gate checks actual shaped text in both small and virtual editors, inspects real font face metadata/index for Courier New and Menlo at different weights, verifies that the workbench mono registry is unchanged, and drives real Settings text inputs including an invalid path-like request. These tests are not cross-platform font certification.
