"""Rebuild the app icon set from mathcrab.svg.

Usage (needs rsvg-convert from librsvg):
    python3 draw_icon.py mathcrab.svg        # only if the drawing changed
    python3 build_icons.py

Writes PNGs (16-1024 px), mathcrab.ico (Windows) and mathcrab.icns (macOS)
next to this script. ICO and ICNS hold PNG-compressed entries, which every
supported OS version reads.
"""

import struct
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
SVG = HERE / "mathcrab.svg"
SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
# ICNS OSType per pixel size (PNG payload variants).
ICNS_TYPES = [
    (b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128),
    (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024),
    (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512),
]


def png(size: int) -> Path:
    return HERE / f"mathcrab-{size}.png"


def render() -> None:
    for size in SIZES:
        subprocess.run(
            ["rsvg-convert", "-w", str(size), "-h", str(size), str(SVG), "-o", str(png(size))],
            check=True,
        )


def write_ico() -> None:
    blobs = [png(s).read_bytes() for s in ICO_SIZES]
    header = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries = b""
    for size, blob in zip(ICO_SIZES, blobs):
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    (HERE / "mathcrab.ico").write_bytes(header + entries + b"".join(blobs))


def write_icns() -> None:
    body = b""
    for ostype, size in ICNS_TYPES:
        blob = png(size).read_bytes()
        body += ostype + struct.pack(">I", 8 + len(blob)) + blob
    (HERE / "mathcrab.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(body)) + body)


if __name__ == "__main__":
    render()
    write_ico()
    write_icns()
    # Only the sizes the app and packaging use are kept in git.
    for size in SIZES:
        if size not in (32, 64, 128, 256, 512):
            png(size).unlink()
