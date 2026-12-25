# fe-ui-layout

Renderer-independent Rust adaptation of the non-floating Code-OSS workbench
part geometry and state. Input window dimensions are **logical pixels**; use
the actual content rectangle of the native window, not physical backing pixels.
If the OS draws its own title bar, set `title_visible=false` so it is not
counted again.

`LayoutState` stores the desired visibility, side, panel alignment, chrome
variants and dimensions. Reflow returns rectangles and interior sash overlays
without overwriting preferred dimensions. Persist the state via serde if needed;
the application owns reading/writing local settings. Hidden parts have one zero
dimension; use `rect.visible()` to skip them. `editor` includes tabs and
breadcrumbs; `content` is their remainder. Sashes carry the pane and growth
sign: multiply pointer movement on the given axis by that sign before
`LayoutState::resize`; pass incremental movement, not cumulative drag-to-date
distance. Renderers with their own split widget can use the constants only.

## Upstream source provenance

Read-only VS Code checkout commit `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`.
Source-derived portions retain Microsoft copyright and MIT notice
(`LICENSE-CODE-OSS.txt`).

| Code-OSS path under src/vs | Adaptation |
| --- | --- |
| workbench/browser/parts/activitybar/activitybarPart.ts | 48/36px normal/compact activity bar |
| workbench/browser/parts/sidebar/sidebarPart.ts; parts/auxiliarybar/auxiliaryBarPart.ts | 170px minimum sidebars |
| workbench/browser/parts/panel/panelPart.ts | 300px minimum side panel width, 77px minimum height |
| workbench/browser/parts/statusbar/statusbarPart.ts | 22px status bar |
| workbench/browser/parts/titlebar/titlebarPart.ts; platform/window/common/window.ts | 35px with command center, 30px otherwise |
| workbench/browser/parts/editor/editorTabsControl.ts | classic 35/22, modern 32/28, connected 29/25 tab rows |
| workbench/browser/parts/editor/breadcrumbsControl.ts; editor.ts | breadcrumb height 22, editor minimum 220×70 |
| workbench/browser/layout.ts | LayoutStateKeys, initialization dimensions, part order and horizontal panel alignment from arrangeMiddleSectionNodes |
| base/test/browser/ui/splitview/splitview.test.ts | resize/sibling-minimum expectations adapted to the editor-centered split |
| workbench/test/browser/layout.test.ts | visibility changes before first layout; sash edges after panel reposition/alignment |

The baseline geometry intentionally excludes chat, floating panels, native
window decorations/menu handling, multi-editor grids, zen mode, banners, view
zones, and maximized panel/secondary sidebar modes. Under impossible small
window dimensions the native helper prioritizes keeping the editor visible,
shrinks panes with a deterministic order, and marks `squeezed`; this is a
bounded Fe Code fallback rather than a claim about exact upstream behavior in
that case. Sashes have 4px overlay hit bands and don't allocate layout width.
No file or settings changes happen in this crate.

Tests cover standard and compact dimensions, reorder/alignment matrix, resizes,
state serialization, hide/show and narrow windows. Run `cargo test -p
fe-ui-layout` after adding it to the parent Cargo workspace. These are geometry
checks, not screenshots or end-to-end native rendering tests.
