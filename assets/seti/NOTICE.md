# Seti file icon theme

The font and theme definitions are from `extensions/theme-seti` at the Code-OSS
revision `37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d`. Seti UI is copyright
2014 Jesse Weed (MIT). The Code-OSS adaptation is copyright Microsoft Corporation
(MIT). The original upstream notices and Code-OSS license accompany these files.

`seti.woff` and `vs-seti-icon-theme.json` are exact pinned inputs.
`python3 assets/seti/generate.py` deterministically unpacks the font into the
SFNT container egui can load, checks table lengths and checksums, and generates
native filename, compound-extension, language, and dark/light icon mapping
tables. Language detection uses the bundled declarative language index; no
extension code or workspace files execute to choose an icon. Custom file icon
themes, user-manifest language associations, and image-backed icon themes are
not implemented by this port.
