"""Offline writer for fixed scenes. Runtime only reads the resulting JSON."""
import json
from tempfile import NamedTemporaryFile
from pathlib import Path


def save(name, columns, width, depth, camera, *, repeat=False, preview=False, origin=(0, 0)):
    palette, indices, grid = [], {}, []
    for z in range(depth):
        row = []
        for x in range(width):
            spans = tuple(columns(x, z))
            if spans not in indices:
                indices[spans] = len(palette)
                palette.append(spans)
            row.append(indices[spans])
        grid.append(row)
    scene = dict(version=1, origin=origin, repeat=repeat, preview=preview,
                 camera=camera, palette=palette, grid=grid)
    path = Path(__file__).resolve().parents[2] / "assets" / "scenes" / f"{name}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(mode="w", dir=path.parent, encoding="utf-8", delete=False) as tmp:
        json.dump(scene, tmp, separators=(",", ":"))
        tmp.write("\n")
    Path(tmp.name).replace(path)
