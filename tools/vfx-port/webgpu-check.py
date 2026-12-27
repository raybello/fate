#!/usr/bin/env python3
"""Stages every ported VFX shader for a WebGPU validation run (FATE-105).

    python3 tools/vfx-port/webgpu-check.py [out-dir]   # default /tmp/fate-wgsl
    cd /tmp/fate-wgsl && python3 -m http.server 8766 --bind 127.0.0.1

Then open http://127.0.0.1:8766/webgpu-check.html in a WebGPU browser
(Chrome, or Orca's browser): it compiles each WGSL file with
`createShaderModule` and shows Chrome's compilation errors. `window.RESULT`
holds them as JSON: {adapter, checked, errors: [{f, msgs, err}]}.
"""
import json
import os
import shutil
import sys

here = os.path.dirname(os.path.abspath(__file__))
root = os.path.join(here, "..", "..", "crates", "render", "src", "vfx")
out = sys.argv[1] if len(sys.argv) > 1 else "/tmp/fate-wgsl"
files = []
for top in ("ported", "ported_post"):
    for d, _, fs in os.walk(os.path.join(root, top)):
        for f in sorted(fs):
            if f.endswith(".wgsl"):
                src = os.path.join(d, f)
                rel = os.path.relpath(src, root)
                dst = os.path.join(out, rel)
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                shutil.copy(src, dst)
                files.append(rel)
files.sort()
json.dump(files, open(os.path.join(out, "files.json"), "w"))
shutil.copy(os.path.join(here, "webgpu-check.html"), os.path.join(out, "webgpu-check.html"))
print(f"staged {len(files)} shaders in {out}")
