# Native Welcome / Getting Started surface

Ported behavior and native layout from pinned Microsoft Code OSS commit
`37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`:

- `src/vs/workbench/contrib/welcomeGettingStarted/browser/gettingStarted.ts`
  (category grid, Start commands, Recent name/parent/close controls).
- `src/vs/workbench/contrib/welcomeGettingStarted/browser/media/gettingStarted.css`
  (1200px max, 25% header track, 1:6:1:6:1 columns, <=400px stacked,
  <=600px height-constrained header; 13px body, 2.7em heading,
  2em subtitle, 1.5em section headers, 24px action rows).
- `src/vs/workbench/contrib/welcomeGettingStarted/common/gettingStartedContent.ts`
  (Start labels and Codicons).
- `extensions/theme-defaults/themes/2026-dark.json` (foreground,
  secondary text and link colors).

These MIT-licensed source behaviors are adapted to Rust in
`crates/fe-app/src/welcome.rs`; preserve the original Code OSS MIT license
included with the project/upstream parity notices. The native glyphs are
from the separately attributed open Codicons font. The app mark is the
user-supplied Fe Code logo, not an upstream application icon.

## Current scope

The native Welcome surface uses Fe Code's installed command IDs to create an
untitled text file, open a local file or folder, access filename search when a
folder is open, open the command palette, and view keyboard shortcuts. Recent
folders are only those successfully opened in this session; opening or
forgetting a recent entry is a real local operation, not mock data. No
persistent history, startup checkbox, remote connections, clone, marketplace,
AI agent banner, sign-in, or interactive walkthrough has been implemented here.

For the narrow/short view, links and section headings remain accessible via a
scrollable surface while the large header is omitted, as in upstream.
Recent names and parent paths elide visually without changing actual paths.
The unit fixtures check responsive grid geometry, display sanitization, and
command presence. Foreground visual verification is not part of this pass.
