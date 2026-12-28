"""Assemble the Mission 2 pump station from three optimised GenCraft +
TRELLIS.2 models into one glb with its moving parts (FATE-52).

    Blender -b --factory-startup --python tools/blender/assemble_pump_station.py -- \
        <body.glb> <wheel.glb> <lever.glb> assets/props/pump_station [frames-dir]

Blender space: x right, y forward (Fate -Z, the handwheel side), z up.

| Part | Node | Parent | Pivot | Axis | Limits (data/pump_station.ron) |
| --- | --- | --- | --- | --- | --- |
| Housing | `pump_station` | - | on the ground at its centre | - | fixed |
| Handwheel | `wheel` | `pump_station` | the tip of the axle stub | Fate +Z (the axle) | unlimited; `wheel_rad_s` while the pump runs |
| Lever | `lever` | `pump_station` | its pivot boss, on the housing's right side | +X | `lever_deg` (off, on), thrown over `lever_s` |

The housing is turned so its axle stub faces forward, scaled to `BODY_H_M`
tall, centred, on the ground. The axle
stub's tip is the centroid of the housing's front-most vertices; the
wheel (scaled to `WHEEL_D_M` across) sits just in front of it. The lever's
pivot is the centroid of its lowest vertices; it is scaled to `LEVER_M`
long and mounted beside the housing's right side at `LEVER_Z_FRAC` of its
height. `ANCHOR_wheel` and `ANCHOR_lever` mark the pivots; each part has
one `COL_*` convex hull. The script prints `wheel_at`, `lever_at` and the
housing's box for the data file (Fate axes). The glb rests with the lever
off.

With a frames directory it also renders the lever throwing on and the
wheel spinning, for the GIF.
"""
import math
import os
import re
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import make_hull, new_object  # noqa: E402

BODY_H_M = 1.1
WHEEL_D_M = 0.62
LEVER_M = 0.75
LEVER_Z_FRAC = 0.42
DATA = "data/pump_station.ron"


def import_one(path, name):
    before = set(bpy.data.objects)
    c.import_glb(path)
    new = [o for o in bpy.data.objects if o not in before]
    meshes = [o for o in new if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for o in meshes:
        o.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    if len(meshes) > 1:
        bpy.ops.object.join()
    o = bpy.context.view_layer.objects.active
    for e in new:
        if e is not o and e.name in bpy.data.objects:
            bpy.data.objects.remove(e, do_unlink=True)
    o.parent = None
    o.data.transform(o.matrix_world)
    o.matrix_world = Matrix.Identity(4)
    o.rotation_mode = "XYZ"
    o.name = o.data.name = name
    return o


def bounds(o):
    pts = [v.co for v in o.data.vertices]
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def centroid(pts):
    return sum(pts, Vector()) / len(pts)


def hull(name, part):
    h = new_object(name, make_hull(name, [v.co.copy() for v in part.data.vertices], 64), parent=part)
    h.hide_render = True


def joint(name, parent, pos):
    e = bpy.data.objects.new(name, None)
    e.empty_display_type = "ARROWS"
    e.empty_display_size = 0.15
    bpy.context.scene.collection.objects.link(e)
    e.parent = parent
    e.location = pos
    return e


def fate(v):
    return "(%.2f, %.2f, %.2f)" % (v.x, v.z, -v.y + 0.0)


def main():
    args = c.script_args()
    body_src, wheel_src, lever_src, out = args[:4]
    frames = args[4] if len(args) > 4 else None
    text = open(DATA).read() if os.path.exists(DATA) else ""
    m = re.search(r"lever_deg:\s*\((-?[0-9.]+),\s*(-?[0-9.]+)\)", text)
    lever_off, lever_on = (float(m.group(1)), float(m.group(2))) if m else (35.0, -35.0)
    c.reset_scene()
    body = import_one(body_src, "pump_station")
    wheel = import_one(wheel_src, "wheel")
    lever = import_one(lever_src, "lever")

    # The housing: its axle stub forward (the source has it at -Y), on the
    # ground, centred, BODY_H_M tall.
    body.data.transform(Matrix.Rotation(math.pi, 4, "Z"))
    lo, hi = bounds(body)
    body.data.transform(Matrix.Translation(-Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, lo.z))))
    body.data.transform(Matrix.Scale(BODY_H_M / (hi.z - lo.z), 4))
    lo, hi = bounds(body)
    front = [v.co.copy() for v in body.data.vertices if v.co.y > hi.y - 0.03 * (hi.y - lo.y)]
    stub = centroid(front)

    # The wheel: centred, WHEEL_D_M across, just in front of the stub.
    wlo, whi = bounds(wheel)
    wheel.data.transform(Matrix.Translation(-(wlo + whi) / 2))
    wheel.data.transform(Matrix.Scale(WHEEL_D_M / (whi.x - wlo.x), 4))
    wlo, whi = bounds(wheel)
    wheel_at = Vector((stub.x, stub.y + (whi.y - wlo.y) / 2, stub.z))

    # The lever: its boss at the origin, LEVER_M long, beside the right side.
    llo, lhi = bounds(lever)
    boss = centroid([v.co.copy() for v in lever.data.vertices if v.co.z < llo.z + 0.12 * (lhi.z - llo.z)])
    lever.data.transform(Matrix.Translation(-boss))
    lever.data.transform(Matrix.Scale(LEVER_M / (lhi.z - llo.z), 4))
    llo, lhi = bounds(lever)
    lever_at = Vector((hi.x - llo.x + 0.02, 0.0, LEVER_Z_FRAC * BODY_H_M))

    wheel.parent = body
    wheel.location = wheel_at
    lever.parent = body
    lever.location = lever_at
    lever.rotation_euler = (math.radians(lever_off), 0.0, 0.0)
    for part in (body, wheel, lever):
        hull("COL_" + part.name, part)
    joint("ANCHOR_wheel", body, wheel_at)
    joint("ANCHOR_lever", body, lever_at)
    lo, hi = bounds(body)
    print("DATA body: (half: (%.2f, %.2f, %.2f), centre: %s)" % (
        (hi.x - lo.x) / 2, (hi.z - lo.z) / 2, (hi.y - lo.y) / 2, fate((lo + hi) / 2)))
    print("DATA wheel_at: %s" % fate(wheel_at))
    print("DATA lever_at: %s" % fate(lever_at))
    tris = sum(c.tri_count(o) for o in (body, wheel, lever))
    print("TRIS", tris)

    os.makedirs(out, exist_ok=True)
    path = os.path.join(out, "pump_station.glb")
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )
    print("GLB", path, os.path.getsize(path))

    c.setup_render(1024, transparent=True)
    scene = bpy.context.scene
    for o in bpy.data.objects:
        if o.name.startswith("COL_") or o.type == "EMPTY":
            o.hide_render = True
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
    scene.collection.objects.link(cam)
    scene.camera = cam
    target = Vector((0.0, 0.0, 0.55))
    d = Vector((1.0, 1.1, 0.6)).normalized()
    cam.location = target + d * 4.2
    cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = 50
    scene.render.filepath = os.path.join(out, "pump_station.preview.png")
    bpy.ops.render.render(write_still=True)

    if frames:
        os.makedirs(frames, exist_ok=True)
        scene.render.resolution_x, scene.render.resolution_y = 480, 480
        scene.render.film_transparent = False
        n = 48
        for i in range(n):
            # The lever throws on over the first quarter, then the wheel spins.
            t = min(1.0, i / (n / 4))
            lever.rotation_euler = (math.radians(lever_off + (lever_on - lever_off) * t), 0.0, 0.0)
            spin = max(0.0, (i - n / 4) / (3 * n / 4)) * 2 * math.pi
            wheel.rotation_euler = (0.0, spin, 0.0)
            scene.render.filepath = os.path.join(frames, "f%03d.png" % i)
            bpy.ops.render.render(write_still=True)
        print("FRAMES", n)


main()
