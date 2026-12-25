# Fe Code branding

**App name:** Fe Code. **Full name:** Ferrous Code.

The supplied folded cyan/blue **F** inside code chevrons on a navy tile is
the project's source mark. The current platform icon adapts the originally
supplied square artwork by making the outer corners transparent. The mark
and gradient design are retained.

| Asset | Use |
| --- | --- |
| `assets/Ferrous-Code-Logo-Original.svg` | Exact originally supplied 1254 × 1254 artwork, shown in the README; not a generated icon replacement. |
| `assets/Ferrous-Code-Logo.svg` | Current adapted editable 1254 × 1254 SVG master for application icons |
| `assets/fe-code-256.png` | Native window icon, 256 × 256 RGBA |
| `assets/fe-code-512.png` | Higher-resolution app launcher icon |
| `assets/FeCode.icns` | macOS bundle icon |
| `assets/FeCode.ico` | Windows icon |

## Provenance

The original supplied SVG was 3,735 bytes with SHA-256
`f73434a7292ea6f1de37d1839bf9732716548bdd745641bdca51e539e203ede3`.
The exact original local supplied SVG bytes are retained in
`assets/Ferrous-Code-Logo-Original.svg` and shown in the README. Its working
filename and length matched the supplied attachment metadata; the attachment
bytes were not independently compared. The derived production icon is unchanged.

The present, transparent-corner SVG master is 3,576 bytes with SHA-256
`fcaded164f68434c5d8d9e09c69ad5382bbfef58ff7c3ac608373a135698bc4d`.
The icon generation script checks this derived source hash before generating
platform derivatives. From the repository root on macOS, run
`python3 assets/build-icons.py` to regenerate the PNG, ICNS, and ICO files
with Apple's sips and iconutil. No external image download is required.

## Rights and attribution

The supplied artwork and derived Fe Code icons are authorized for public
redistribution with the Fe Code project. The artwork and branding/trademark
rights are separate from the first-party software's Apache-2.0 license;
this authorization does not itself grant unrestricted independent use of
the branding, trademark rights, or permission to imply endorsement. No
third-party ownership or formal trademark clearance is asserted here.

Fe Code's workbench glyphs and file icons are separately licensed Codicons
and Seti assets; see [third-party notices](../THIRD_PARTY_NOTICES.md) for
their actual upstream terms and attribution. The Fe Code application mark
is not the Microsoft Visual Studio Code or RSCode application logo.
