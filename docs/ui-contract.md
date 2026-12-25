# Fe Code visual and interaction reference contract

The target for the native workbench is the observable layout, typography,
controls and behavior of the user's local Code - OSS checkout, using **Fe Code**
branding. This is not permission to substitute visual similarity for functional
editor parity. The reference revision is
[microsoft/vscode@37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d](https://github.com/microsoft/vscode/tree/37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d).
All file paths below are in that commit. Actual settings, theme, zoom, OS
appearance and revision must match before comparing screenshots.

**Source-derived defaults, not screenshots:** this revision is newer than many
installed VS Code builds. Its dark default is **Dark 2026**, light default
**Light 2026**, default file icon theme **vs-seti**. The workbench's Modern UI
setting defaults true, with connected tabs, floating cards, and title-cased
view labels. A stable installed editor may instead use Dark Modern or have
Modern UI disabled. Do not average the two appearances. If reproducing an
existing user's screen, choose their actual theme and layout in both apps.
Sources: `src/vs/workbench/services/themes/common/workbenchThemeService.ts`
(ThemeSettingDefaults); `src/vs/workbench/browser/workbench.contribution.ts`
(LayoutSettings.MODERN_UI, _EDITOR_TAB_STYLE, _UPPERCASE_VIEW_HEADERS);
`extensions/theme-defaults/package.json`. Theme values may be extended by
product configuration or experiment state.

## Palette (Dark 2026)

Derived from `extensions/theme-defaults/themes/2026-dark.json`, which includes
`dark_modern.json` → `dark_plus.json` → `dark_vs.json`; inherited tokens
remain meaningful and the last matching declaration wins. Use separate tokens
for these surfaces, rather than a single generic gray card style.

| Surface or semantic token | Exact color |
|---|---|
| Sidebar, rail, title/status/panel base | #191A1B |
| Editor, active connected tab, breadcrumbs, editor gutter | #121314 |
| Recessed connected tab strip, Quick Input, popup/editor widget | #202122 |
| General foreground; sidebar text; active tab text | #BFBFBF |
| Editor body/caret and active line number | #BBBEBF |
| Inactive icons/text/breadcrumb/title/status | #8C8C8C |
| Ordinary line number | #858889 |
| Standard borders | #2A2B2C |
| Framed floating surfaces (surface.border; modernPanel.border alias) | #242526 |
| Accent / focused active border | #3994BC |
| Focus stroke including alpha | #3994BCB3 |
| List hover | #FFFFFF14 (blend on actual surface) |
| Activity selected fill | #313233 |
| Active selected list row | #FFFFFF22, foreground #EDEDED |
| Inactive selected list row | #2C2D2E, foreground #EDEDED |
| Input field / border / text | #191A1B / #333536 / #BFBFBF |
| Input placeholder | #8C8C8C |
| Editor selection / inactive selection | #276782DD / #27678260 |
| Current editor row | #242526 |
| Find match / other matches / outline | #27678290 / #27678280 / #3994BC |
| Indent guide / active guide | #8384854D / #838485 |
| Error text / warning text | #F48771 / #E5BA7D |

Do not assume all named color values apply in every Modern UI state: tab CSS
resolves Modern-specific tokens before classic values, and frame colors come
from surface tokens (`src/vs/workbench/common/theme.ts` and
`src/vs/workbench/contrib/modernUI/browser/media/connectedEditorTabs.css`).
For **classic Dark Modern** instead, named values in `dark_modern.json` are
editor #1F1F1F, bars/side/panel #181818, separator #2B2B2B, text #CCCCCC,
accent #0078D4, inactive icon #868686, quick input #222222, input #313131,
and input border #3C3C3C. Use that profile only when chosen, not as a substitute
for the pinned default.

Syntax highlighting must use the upstream TextMate scope semantics. In
Dark 2026, generic comment #8B949E, keyword/storage #FF7B72, literal string
#A5D6FF, constant/support #79C0FF, function name #D2A8FF, tag #7EE787,
entity.name #FFA657, variable.other #C9D1D9. More specific scope overrides and
semantic-token colors require a resolver; plain regex color mapping is
only a preliminary subset. Port grammar/state cases separately. Never
claim identical syntax highlighting based on these example colors alone.

## Geometry at 100% workbench zoom

All dimensions here are logical CSS pixels (equivalent to native logical points
for the target; multiply for HiDPI). Do not use device pixels as layout units.
Persist sash changes independently from these initial defaults.

| Region | Pinned reference sizing |
|---|---|
| Native macOS chrome / custom title bar | Custom title area 35 px with visible command center, else 30. Reserve native traffic lights; no redundant full app menu row. |
| Command center | 22 px high, center field width min(0.38 × window width, 600 px), 6 px external horizontal margins, search icon 14 px. Modern styling transparent at rest where the matching selector applies; active fill shown on hover/focus. |
| Default activity rail | 36 × 36 px action target, 24 px icon, 8 px spacing; floating grid allocation 48 px on left (36 + 4 outer + 8 lane). The card border is included in its allocated lane. Rail joins primary sidebar flush on attached side; one shared seam, not two rounded cards with a fake gap. Bottom account/settings actions anchored separately. |
| Compact activity rail | 28 px action/16 px icon, base width 28 with Modern; normal legacy rail 48 width and item height, legacy compact width36/height28. |
| Primary side bar | Initial 300 px grid size, min 170 px; left side by default. Draggable sash rather than fixed centered column. Actual optimal width can differ. |
| Explorer tree | 22 px per row, default nested indentation increment 8 px, indentation guides on hover. File icon theme vs-seti and product icons Codicon family, never letters or emoji in their place. |
| Main floating cluster | Outside gutter 4 px, resolved inter-card gap 4 px, trailing/inner margin 0. Stroke 1 logical px visually snapped to device grid. Semantic panel corner radius 8 px, compact density 0 gap/radius. Editor card uses one outer clip and no inset duplicate frame. |
| Editor connected tabs | Normal strip 29 px (28 + 1 separator); connected compact 25. Active cap joins #121314 document with curved shoulders, no double frame at an edge. Inactive labels in recessed strip #202122. Pill style normal 32 px (24 + 4 top + 4 bottom), compact28; legacy35 / compact22. |
| Breadcrumbs | Usual 22 px below tab strip; when the explicit combined header mode exists, header32/28. Show folder/file/symbol path and disclosure; keep horizontal overflow compact. |
| Editor text | macOS Menlo, Monaco, Courier New fallback; 12 px, normal weight, zero letter spacing, default computed line height 18 px (1.5 × 12). Windows Consolas/Courier New and Linux Droid Sans Mono; 14 px and default round(1.35 × 14)=19px. |
| Gutter | Visible glyph margin one line-height per lane, line-number width at least five measured digits, 10px decorations width (+16 where folding controls apply). Code origin accounts for all three; don't hard-code a single left indent for all line counts. |
| Bottom panel | Initially hidden in a fresh workspace. Default position bottom; initial grid size 300, minimum height77. Actual state can persist, allow resizing and toggling rather than showing fake terminal content. |
| Secondary sidebar | Initially hidden in a fresh workspace; 300 initial grid size when visible. Keep hide/show independent from primary sidebar. |
| Statusbar | Content 22 px, default Modern allocation 28 px (adds 6 px); compact26, legacy22. Status label fontsize12 and native small icons. Inline outer inset12 in default Modern, with smaller compact variants. Keep branch/problems left and document metadata right only when corresponding capabilities exist. |

Exact source anchors:
- `src/vs/platform/window/common/window.ts` DEFAULT_CUSTOM_TITLEBAR_HEIGHT;
  `src/vs/workbench/browser/parts/titlebar/titlebarPart.ts`;
  `src/vs/workbench/browser/parts/titlebar/media/titlebarpart.css`;
  `src/vs/workbench/contrib/modernUI/browser/media/commandCenter.css`.
- `src/vs/workbench/browser/parts/activitybar/activitybarPart.ts` constants
  and floatingHorizontalGutter; `src/vs/workbench/browser/parts/sidebar/sidebarPart.ts`.
- `src/vs/workbench/browser/layout.ts` LayoutStateKeys size/visibility;
  `src/vs/workbench/services/layout/browser/layoutService.ts`;
  `src/vs/workbench/browser/media/floatingPanels.css`.
- `src/vs/platform/theme/common/sizes/baseSizes.ts`,
  `src/vs/platform/theme/common/sizes/semanticSizes.ts`.
- `src/vs/workbench/browser/parts/editor/editorTabsControl.ts`,
  `src/vs/workbench/contrib/modernUI/browser/media/tabs.css`,
  `src/vs/workbench/contrib/modernUI/browser/media/connectedEditorTabs.css`,
  `src/vs/workbench/browser/parts/editor/breadcrumbsControl.ts`,
  `src/vs/workbench/browser/parts/editor/editorHeaderControl.ts`.
- `src/vs/editor/common/config/fontInfo.ts`,
  `src/vs/editor/common/config/editorOptions.ts` Editor layout calculation,
  `src/vs/workbench/contrib/files/browser/views/explorerViewer.ts`,
  `src/vs/platform/list/browser/listService.ts`.
- `src/vs/workbench/browser/parts/panel/panelPart.ts`;
  `src/vs/workbench/browser/parts/statusbar/statusbarPart.ts` and
  `src/vs/workbench/browser/parts/statusbar/media/statusbarpart.css`.

## Typography, controls, and quick input

Workbench macOS font is system UI (Apple system/BlinkMac fallback), not the
editor monospace font; Windows Segoe WPC/Segoe UI, Linux system-ui/Ubuntu/Droid
Sans. Modern UI type ramp 26/600 welcome, 18/600 heading, 13/600 subtitle,
13/400 body and editor tab label, 12/600 section labels, 11/400 secondary
metadata, 10/400 badges. Compact radius 4 on interactive elements, 6 inner
surfaces, 8 overlays and panel cards. Sashes are unobtrusive but have a usable
hit area and visible drag state. Source
`src/vs/workbench/browser/media/style.css`,
`src/vs/workbench/contrib/modernUI/browser/media/fontRamp.css`,
`roundedCorners.css` in the same media directory.

Quick Input is an overlay **inside the workbench**, positioned at title-bar
offset by default (not a standalone floating OS window or central modal).
Width min(62% of workbench, 600), centered horizontally, scrolling result list
max height 40% of workbench. Input header padding 6/6/4/6, popup radius8 Modern;
input has its own border/focus style, 4 radius via Modern controls. Optional
upstream motion is 250 ms scale+fade entrance and 150 ms exit; honor reduced
motion and reduced transparency, don't animate each search result. Match
keyboard behavior before effects: Cmd+P opens file quick-open, Shift+Cmd+P
command mode with > prefix, type filters, Up/Down moves active selection,
Enter accepts selection, Esc cancels, focus returns to editor. Right-align
keyboard hints; no giant explanatory title headings over input. Empty/no
results, partial async results and cancellations visibly distinct. The
upstream QuickInputController allows moving overlay from default alignment;
initial alignment and later persisted location should not be confused.
Sources: `src/vs/platform/quickinput/browser/quickInputController.ts`,
`src/vs/platform/quickinput/browser/media/quickInput.css`,
`src/vs/workbench/browser/parts/editor/media/editorquickaccess.css`.

### Interaction parity checklist

- Explorer activity toggles visibility and preserves selected root/UI focus.
  Activity icons, sidebar pane headers, chevrons, matching file icons, compact
  toolbar actions and row selection use the native equivalents of upstream
  states. Single click opens preview; double click/pin or editing promotes to
  normal tab; keyboard arrows expand/collapse and navigate. Only claim
  implemented behaviors. Do not display dead clickable actions as supported.
- Tab strip: single-selection state, title and dirty-dot (rest), close × on
  active or hover; preserve space if reserved, truncate long titles, horizontal
  scroll into view; active tab and caret focus indicators separate. Split,
  pinning and multi-editor behavior need actual input tests.
- Editor: line numbers aligned with native text metrics and scrolling, correct
  cursor/status line/column, current row, selection, native copy/paste and
  editing; syntax highlights must be real tokenization. Minimap/default editor
  markers need a real viewport mapping rather than decorative fake text.
- Find/replace is anchored in-editor, compact input/action row, Enter/Shift+Enter
  next/previous, real result count and selection, Esc returns focus. Project
  search lists real paths with line/column jump and expandable results.
- Panel: Command palette or Cmd+J toggles bottom panel visibility, if supported.
  Separate Problems/Output/Debug/Terminal features must render actual results
  when implemented. No mocked branch, fake status counts or terminal commands.
- Respect platform shortcut and window behavior. Cmd+B toggles primary sidebar;
  Cmd+F, Shift+Cmd+F search; Cmd+S save, undo/redo, Cmd+W close; user keybindings,
  accessibility focus, resize and keyboard navigation are testable separately.

## Side-by-side screenshot acceptance

No screenshot comparison has been performed by this source-contract lane. Use
the following as a reproducible UI gate, not a claim that it has passed:

1. Pick the exact reference build/theme/density (Dark 2026 Modern from the
   pinned source, or a deliberately matched existing Dark Modern profile).
   Record OS, actual display scaling, window content dimensions, font and zoom.
   Use a disposable sample folder, same tree expansion and same code fixture;
   turn off unrelated overlays/tutorials in both. Never inspect private editor
   tabs or ask the user to change their live checkout for test data.
2. Capture native screenshots of the reference and Fe at **1280×800 logical
   content**, then repeat at ~900×600 and a normal full-size laptop viewport.
   Crop to equivalent workbench content; distinguish OS titlebar from app-drawn
   chrome. Compare both side by side at 1:1 logical scale.
3. Capture baseline Explorer + two real tabs, dirty tab/selection, collapsed
   sidebar, bottom panel expanded (only if real), quick-open and command mode,
   search and narrow tab overflow. Include keyboard-focused states. Annotate
   unsupported areas rather than drawing placeholder UI that looks implemented.
4. Measure bar height, sidebar width, tab/breadcrumb/gutter origins, row spacing,
   padding, frame radii and color at representative solid pixel interiors;
   compare to matching reference configuration. Proposed first-pass tolerance
   is ±2 logical px for fixed boundaries and exact solid token colors; use
   font/anti-aliasing tolerant visual inspection for glyphs. Do not declare
   universal screenshot equality or hide a visible mismatch in an average.
5. Run matching keyboard and pointer walkthroughs for every captured state,
   including saving bytes to the disposable target, navigation, quick-open,
   focus restoration and resizing. Report screenshot appearance and workflow
   success separately. Mark mismatch/unsupported behavior in the compatibility
   ledger and do not label it production-grade until verified.

## Attribution and assets

Source-derived values and ported portions are from Microsoft Corporation's
MIT-licensed Code - OSS at the pinned revision. Copyright (c) 2015-present
Microsoft Corporation. Retain [the full original MIT notice](parity/CODE-OSS-LICENSE.txt)
with copies or substantial portions. Inventory and review specific icon/font/
grammar/binary licenses before copying or distributing assets. Codicon glyphs
and vs-seti file theme are separate assets, and provenance must accompany their
actual use; local system fonts need not be redistributed. Use only the supplied
Fe Code product identity for app icon/name; do not use the Microsoft/VS Code
product mark or imply official Microsoft endorsement. The proprietary
Visual Studio Marketplace and Microsoft-specific services are not granted by
the Code - OSS MIT license.
