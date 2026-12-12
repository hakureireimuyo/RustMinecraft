"""Offline writer for fixed scenes. Runtime only reads the resulting binary .scene files."""
import struct
from pathlib import Path
from tempfile import NamedTemporaryFile

MAGIC = b"MCSN"
VERSION = 1
FLAG_REPEAT = 1
FLAG_PREVIEW = 2
MAX_PALETTE = 255


def _spans(columns, x, z):
    return tuple(tuple(span) for span in columns(x, z))


def save(name, columns, width, depth, camera, *, repeat=False, preview=False, origin=(0, 0)):
    """Write assets/scenes/<name>.scene in the runtime's binary layout."""
    if width <= 0 or depth <= 0:
        raise ValueError("scene width and depth must be positive")
    palette, indices, grid = [], {}, []
    for z in range(depth):
        row = []
        for x in range(width):
            spans = _spans(columns, x, z)
            if spans not in indices:
                if len(palette) >= MAX_PALETTE:
                    raise ValueError("scene palette exceeds 255 columns")
                indices[spans] = len(palette)
                palette.append(spans)
            row.append(indices[spans])
        grid.append(row)

    flags = (FLAG_REPEAT if repeat else 0) | (FLAG_PREVIEW if preview else 0)
    out = bytearray(MAGIC)
    out += struct.pack("<HHHiiB5fH", VERSION, width, depth, origin[0], origin[1],
                       flags, *camera, len(palette))
    for spans in palette:
        out += struct.pack("<H", len(spans))
        for start, end, block in spans:
            encoded = block.encode("utf-8")
            if not encoded or len(encoded) > 255:
                raise ValueError(f"invalid block name: {block!r}")
            out += struct.pack("<HHB", start, end, len(encoded)) + encoded
    for row in grid:
        out += bytes(row)

    path = Path(__file__).resolve().parents[2] / "assets" / "scenes" / f"{name}.scene"
    path.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(out)
    Path(tmp.name).replace(path)