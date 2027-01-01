"""Make a rusted, stripped wreck prop from a vehicle-pack model (FATE-128
landmarks: vehicle graveyards, pile-ups and the derailed train).

    Blender -b --factory-startup --python tools/blender/rust_shell.py -- \
        IN.glb OUT.glb ID [--strip a,b,...] [--roll DEG] [--sink M] \
        [--rust 0..1] [--no-turn] [--preview OUT.png]

IN is a vehicle from `assets/vehicles/` (forward +Y, up +Z in Blender), or
with `--no-turn` a prop already along +X (a fitted TRELLIS model: `--rust 0`
keeps its texture and only rolls it and makes it dielectric).
The script:

- deletes the wheels, hubs, tyres, anchors and collision hulls, and the
  parts named in `--strip` (`panel_hood,panel_door_fl`: a stripped shell);
- joins the rest into one mesh `ID`, turned so the vehicle's forward runs
  along +X (the props' convention), rolled `--roll` degrees about its long
  axis (a car on its side or roof, a derailed locomotive), with its lowest
  point at the ground and then sunk `--sink` metres;
- rusts its texture: desaturates it and blends it towards rust by
  `--rust`, darker and blotchier where a per-pixel noise says, and sets every
  material to dielectric (metallic 0.1, roughness 0.92), so the engine,
  which reads the scalar factors, never shows it as polished metal;
- adds a `COL_ID` box hull over the result and, with `--preview`, renders a
  transparent preview.

The origin is at ground level in the middle of the footprint.
"""
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

RUST = (0.42, 0.22, 0.12)
DARK = (0.12, 0.08, 0.06)


def args():
    a = sys.argv[sys.argv.index("--") + 1:]
    src, out, ident = a[0], a[1], a[2]
    opt = {"strip": [], "roll": 0.0, "sink": 0.0, "rust": 0.7, "preview": None, "turn": True}
    i = 3
    while i < len(a):
        k = a[i].lstrip("-")
        if k == "no-turn":
            opt["turn"] = False
            i += 1
            continue
        v = a[i + 1]
        if k == "strip":
            opt["strip"] = [s for s in v.split(",") if s]
        elif k in ("roll", "sink", "rust"):
            opt[k] = float(v)
        elif k == "preview":
            opt["preview"] = v
        i += 2
    return src, out, ident, opt


def rust_image(img, amount, seed):
    """Desaturate and rust an image in place (pixels are linear RGBA)."""
    import numpy as np

    w, h = img.size
    px = np.empty(w * h * 4, dtype=np.float32)
    img.pixels.foreach_get(px)
    px = px.reshape(h, w, 4)
    rgb = px[..., :3]
    # A coarse noise field (blotches of rust), bilinearly upsampled.
    rnd = np.random.default_rng(seed)
    g = rnd.random((25, 25)).astype(np.float32)
    ys = np.linspace(0, 24, h, dtype=np.float32)
    xs = np.linspace(0, 24, w, dtype=np.float32)
    y0 = np.minimum(ys.astype(int), 23)
    x0 = np.minimum(xs.astype(int), 23)
    fy = (ys - y0)[:, None]
    fx = (xs - x0)[None, :]
    a = g[y0][:, x0] * (1 - fx) + g[y0][:, x0 + 1] * fx
    b = g[y0 + 1][:, x0] * (1 - fx) + g[y0 + 1][:, x0 + 1] * fx
    n = a * (1 - fy) + b * fy
    lum = rgb @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    t = np.minimum(1.0, amount * (0.6 + 0.8 * n))[..., None]
    dark = (np.maximum(0.0, n - 0.55) * 1.5)[..., None]
    grey = lum[..., None] * 0.6 + rgb * 0.4
    rust = np.array(RUST, dtype=np.float32) * (0.35 + 0.6 * lum[..., None])
    out = grey * (1 - t) + rust * t
    out = out * (1 - dark) + np.array(DARK, dtype=np.float32) * dark
    px[..., :3] = out
    img.pixels.foreach_set(px.ravel())


def main():
    src, out, ident, opt = args()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=src)
    drop = ("wheel", "hub", "tire", "tyre", "COL_")
    meshes = []
    for o in list(bpy.context.scene.objects):
        if o.type == "MESH" and not o.name.startswith(drop) and o.name not in opt["strip"]:
            meshes.append(o)
    # Bake world transforms into the meshes, then drop everything else.
    for o in meshes:
        mw = o.matrix_world.copy()
        o.parent = None
        o.matrix_world = mw
    for o in list(bpy.context.scene.objects):
        if o not in meshes:
            bpy.data.objects.remove(o, do_unlink=True)
    bpy.ops.object.select_all(action="DESELECT")
    for o in meshes:
        o.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    bpy.ops.object.join()
    obj = bpy.context.view_layer.objects.active
    obj.name = ident
    obj.data.name = ident
    # Forward +Y onto +X, then roll about the long axis (+X).
    turn = Matrix.Rotation(math.radians(-90.0 if opt["turn"] else 0.0), 4, "Z")
    roll = Matrix.Rotation(math.radians(opt["roll"]), 4, "X")
    obj.data.transform(roll @ turn)
    # Centre the footprint on the origin, base at the ground, then sink.
    vs = [v.co for v in obj.data.vertices]
    lo = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
    hi = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
    shift = Vector((-(lo.x + hi.x) / 2, -(lo.y + hi.y) / 2, -lo.z - opt["sink"]))
    obj.data.transform(Matrix.Translation(shift))
    # Rust every image once, and make every material dielectric.
    seen = set()
    for m in obj.data.materials:
        if not m or not m.use_nodes:
            continue
        bsdf = m.node_tree.nodes.get("Principled BSDF")
        for n in list(m.node_tree.nodes):
            if n.type == "TEX_IMAGE" and n.image:
                linked = [l.to_socket.name for l in n.outputs["Color"].links]
                if "Base Color" in linked and n.image.name not in seen and opt["rust"] > 0.0:
                    seen.add(n.image.name)
                    rust_image(n.image, opt["rust"], hash(ident + n.image.name) & 0xFFFF)
                    n.image.pack()
                elif "Base Color" not in linked:
                    # Metallic-roughness (or other) maps: gone.
                    m.node_tree.nodes.remove(n)
        if bsdf:
            bsdf.inputs["Metallic"].default_value = 0.1
            bsdf.inputs["Roughness"].default_value = 0.92
            if not bsdf.inputs["Base Color"].is_linked:
                c = bsdf.inputs["Base Color"].default_value
                lum = 0.3 * c[0] + 0.6 * c[1] + 0.1 * c[2]
                bsdf.inputs["Base Color"].default_value = (
                    RUST[0] * (0.5 + lum), RUST[1] * (0.5 + lum), RUST[2] * (0.5 + lum), 1.0)
    # The COL_ box over the whole model.
    vs = [v.co for v in obj.data.vertices]
    lo = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
    hi = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
    bpy.ops.mesh.primitive_cube_add(size=1.0)
    col = bpy.context.active_object
    col.name = "COL_" + ident
    col.data.name = "COL_" + ident
    col.scale = hi - lo
    col.location = (lo + hi) / 2
    bpy.ops.object.transform_apply(location=True, rotation=False, scale=True)
    col.parent = obj
    size = hi - lo
    tris = sum(len(p.vertices) - 2 for p in obj.data.polygons)
    print(f"SHELL {ident}: size ({size.x:.2f}, {size.y:.2f}, {size.z:.2f}) m, {tris} tris, "
          f"box half ({size.x/2:.2f}, {size.z/2:.2f}, {size.y/2:.2f}) centre {(lo.z+hi.z)/2:.2f}")
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    col.select_set(True)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=out, use_selection=True, export_format="GLB", export_yup=True,
        export_image_format="JPEG", export_jpeg_quality=85, export_apply=True)
    if opt["preview"]:
        col.hide_render = True
        cam_data = bpy.data.cameras.new("cam")
        cam = bpy.data.objects.new("cam", cam_data)
        bpy.context.scene.collection.objects.link(cam)
        r = max(size) * 1.25
        cam.location = (r * 0.8, -r * 0.9, r * 0.6 + size.z * 0.3)
        d = Vector((0, 0, size.z * 0.4)) - cam.location
        cam.rotation_euler = d.to_track_quat("-Z", "Y").to_euler()
        bpy.context.scene.camera = cam
        sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", "SUN"))
        sun.data.energy = 3.0
        sun.rotation_euler = (math.radians(40), 0, math.radians(30))
        bpy.context.scene.collection.objects.link(sun)
        world = bpy.data.worlds.new("w")
        world.color = (0.6, 0.6, 0.6)
        bpy.context.scene.world = world
        sc = bpy.context.scene
        sc.render.engine = "BLENDER_EEVEE_NEXT" if "BLENDER_EEVEE_NEXT" in [
            e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items
        ] else "BLENDER_EEVEE"
        sc.render.film_transparent = True
        sc.render.resolution_x = sc.render.resolution_y = 1024
        sc.render.filepath = opt["preview"]
        bpy.ops.render.render(write_still=True)


main()
