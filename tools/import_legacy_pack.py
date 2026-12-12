"""One-time conversion of a numeric materials.json pack to MC PBR v2 (requires Pillow for PNGs)."""
import argparse
import json
from pathlib import Path

FACES = ("right", "left", "top", "bottom", "front", "back")
BLOCKS = {"stone": [0]*6, "dirt": [1]*6, "grass": [3, 3, 2, 1, 3, 3],
          "jungle_log": [4, 4, 5, 5, 4, 4], "oak_leaves": [6]*6}
COLORS = [(131,135,140), (128,85,58), (131,175,82), (126,139,75),
          (102,75,51), (180,145,96), (70,123,66)]
DEFAULTS = dict(opacity=255, normal_xy=[128,128], ao=255, height=128,
                smoothness=75, metallic=0, f0=10, emissive=0)


def convert(source, dest, fallback=False):
    mapping = {} if source is None else json.loads((source / "materials.json").read_text(encoding="utf8"))["materials"]
    dest.mkdir(parents=True, exist_ok=True)
    blocks, sets, exports = [], {}, []
    for block, ids in BLOCKS.items():
        faces = {}
        for face, idx in zip(FACES, ids):
            key = f"tile_{idx}"
            path = source / mapping[str(idx)] if str(idx) in mapping else None
            if path is not None and not path.resolve().is_relative_to(source.resolve()):
                raise ValueError(f"texture outside pack: {path}")
            textured = path is not None and path.is_file()
            if not textured and not fallback:
                continue
            faces[face] = key
            if key in sets:
                continue
            data = {k: dict(state="default", value=v) for k, v in DEFAULTS.items()}
            data["color"] = dict(state="constant", value=COLORS[idx])
            files = {}
            if textured:
                from PIL import Image
                with Image.open(path) as original:
                    tile = original.convert("RGBA").resize((16,16), Image.Resampling.LANCZOS)
                files["color"] = f"{key}_color.png"
                tile.save(dest / files["color"])
                data["color"] = dict(state="texture")
                if tile.getchannel("A").getextrema() != (255,255):
                    data["opacity"] = dict(state="texture")
            sets[key] = dict(name=key, resolution=16, channel_data=data, sample_files=list(files))
            exports.append(dict(file=key, files=files))
        if faces:
            bindings = faces
            blocks.append(dict(name=block, resolution=16, faces=bindings, face_exports=bindings))
    for filename, body in [("blocks",dict(blocks=blocks)), ("manifest",dict(texture_sets=list(sets.values()), exports=exports))]:
        (dest / f"{filename}.json").write_text(json.dumps(dict(format_version=2, **body), indent=2)+"\n", encoding="utf8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    convert(args.source, args.destination)
