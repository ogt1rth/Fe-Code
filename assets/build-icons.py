#!/usr/bin/env python3
"""Rebuild Fe Code's platform icons, using Python 3 and macOS sips/iconutil.

Run against the reviewed source in this directory. No network or third-party
packages. Intentional changes to the SVG require a source review and hash update.
"""
import hashlib
import pathlib
import shutil
import struct
import subprocess
import tempfile

ASSETS = pathlib.Path(__file__).resolve().parent
SRC = ASSETS / "Ferrous-Code-Logo.svg"
SOURCE_SHA256 = "fcaded164f68434c5d8d9e09c69ad5382bbfef58ff7c3ac608373a135698bc4d"
ICONS = (16, 32, 48, 64, 128, 256, 512, 1024)


def main():
    if hashlib.sha256(SRC.read_bytes()).hexdigest() != SOURCE_SHA256:
        raise SystemExit("Source differs from the reviewed SVG; review the input before rendering.")
    with tempfile.TemporaryDirectory(prefix="fe-code-icons-") as tmp:
        work = pathlib.Path(tmp)
        iconset = work / "FeCode.iconset"
        iconset.mkdir()
        for size in ICONS:
            path = work / f"{size}.png"
            subprocess.run(["/usr/bin/sips", "-s", "format", "png", "-z", str(size), str(size),
                            str(SRC), "--out", str(path)], check=True, stdout=subprocess.DEVNULL)
            data = path.read_bytes()
            if data[:8] != b"\x89PNG\r\n\x1a\n" or struct.unpack(">II", data[16:24]) != (size, size):
                raise RuntimeError(f"Invalid PNG: {size}")
            # PNG IHDR color type 6 is RGBA (transparent corners are intentional).
            if data[25] != 6:
                raise RuntimeError(f"Icon must retain RGBA transparency: {size}")
        for logical in (16, 32, 128, 256, 512):
            for scale, suffix in ((1, ""), (2, "@2x")):
                shutil.copyfile(work / f"{logical * scale}.png",
                                iconset / f"icon_{logical}x{logical}{suffix}.png")
        subprocess.run(["/usr/bin/iconutil", "-c", "icns", str(iconset),
                        "-o", str(work / "FeCode.icns")], check=True)
        # ICO entries can contain PNG since Windows Vista. 0 encodes dimension 256.
        sizes = (16, 32, 48, 64, 128, 256)
        offset = 6 + 16 * len(sizes)
        directory = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
        frames = bytearray()
        for size in sizes:
            data = (work / f"{size}.png").read_bytes()
            directory.extend(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32,
                                         len(data), offset))
            offset += len(data)
            frames.extend(data)
        (work / "FeCode.ico").write_bytes(directory + frames)
        for src, dst in (("256.png", "fe-code-256.png"), ("512.png", "fe-code-512.png"),
                         ("FeCode.icns", "FeCode.icns"), ("FeCode.ico", "FeCode.ico")):
            shutil.copyfile(work / src, ASSETS / dst)


if __name__ == "__main__":
    main()
