#!/usr/bin/env python3
"""Brightens a GLB's base colour texture, in linear light.

    python3 tools/blender/lift_base_colour.py model.glb --gain 4

TRELLIS.2 bakes some models far darker than their concept, so painted steel
draws nearly black in shade (FATE-62: the shipping container's base colour
had a mean luminance of 0.039; faded paint is about 0.15). This multiplies
the base colour by `--gain`, rolling off towards white so that pale scratches
keep their detail. Meshes, normals, roughness and metal are untouched. It
needs Pillow, not Blender. Run it once: a second run brightens again.
"""

import argparse
import io
import json
import struct

from PIL import Image


def to_linear(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def to_srgb(c):
    return 12.92 * c if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def lift(c, gain):
    """`gain` times `c` in the darks, approaching 1 for the lights."""
    return gain * c / (1 + (gain - 1) * c)


def luminance(im):
    small = im.resize((64, 64), Image.BOX)
    raw = small.tobytes()
    lit = [raw[i : i + 3] for i in range(0, len(raw), 3) if sum(raw[i : i + 3]) > 12]
    weights = (0.2126, 0.7152, 0.0722)
    return sum(
        w * to_linear(v / 255) for p in lit for w, v in zip(weights, p)
    ) / max(1, len(lit))


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("glb")
    ap.add_argument("--gain", type=float, required=True)
    ap.add_argument("--quality", type=int, default=88)
    a = ap.parse_args()

    raw = open(a.glb, "rb").read()
    n = struct.unpack_from("<I", raw, 12)[0]
    doc = json.loads(raw[20 : 20 + n])
    body = raw[28 + n :]
    views = doc["bufferViews"]
    data = [
        body[v.get("byteOffset", 0) :][: v["byteLength"]] for v in views
    ]
    table = [round(255 * to_srgb(lift(to_linear(i / 255), a.gain))) for i in range(256)]
    images = {
        doc["textures"][m["pbrMetallicRoughness"]["baseColorTexture"]["index"]]["source"]
        for m in doc["materials"]
        if "baseColorTexture" in m.get("pbrMetallicRoughness", {})
    }
    for i in sorted(images):
        view = doc["images"][i]["bufferView"]
        old = Image.open(io.BytesIO(data[view])).convert("RGB")
        new = old.point(table * 3)
        out = io.BytesIO()
        new.save(out, "JPEG", quality=a.quality)
        doc["images"][i]["mimeType"] = "image/jpeg"
        data[view] = out.getvalue()
        print(f"image {i}: luminance {luminance(old):.3f} -> {luminance(new):.3f}")

    packed = bytearray()
    for v, d in zip(views, data):
        packed += b"\0" * (-len(packed) % 4)
        v["byteOffset"], v["byteLength"] = len(packed), len(d)
        packed += d
    packed += b"\0" * (-len(packed) % 4)
    doc["buffers"][0]["byteLength"] = len(packed)
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    with open(a.glb, "wb") as f:
        f.write(struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(packed)))
        f.write(struct.pack("<I4s", len(text), b"JSON") + text)
        f.write(struct.pack("<I4s", len(packed), b"BIN\0") + packed)


if __name__ == "__main__":
    main()
