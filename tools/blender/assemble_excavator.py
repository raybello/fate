"""Assemble the crawler excavator from five optimised GenCraft + TRELLIS.2
models into one rig (FATE-52).

    Blender -b --factory-startup --python tools/blender/assemble_excavator.py -- \
        <undercarriage.glb> <house.glb> <boom.glb> <stick.glb> <bucket.glb> \
        data/excavator.ron assets/props/excavator

Each source is one mesh. This places every part with its pivot at the node
origin, in Blender space (x right, y forward, z up), which the glTF export
turns into Fate's (x right, -z forward, y up):

| Part | Node | Parent | Pivot | Axis | Limits (data/excavator.ron) |
| --- | --- | --- | --- | --- | --- |
| Undercarriage | `excavator` | - | on the ground at its centre | - | drives on its tracks |
| Left track | `track_l` | `excavator` | its own centre | - | static (split for the tread) |
| Right track | `track_r` | `excavator` | its own centre | - | static (split for the tread) |
| House | `house` | `excavator` | the slew ring, `ring_height_m` up | +Y (up) | unlimited slew |
| Boom | `boom` | `house` | the boom foot, `boom_foot` | +X | `boom_deg` |
| Stick | `stick` | `boom` | the boom tip, `boom_m` along the boom | +X | `stick_deg` over a stroke |
| Bucket | `bucket` | `stick` | the stick tip, `stick_m` along the stick | +X | `bucket_deg` over a stroke |

The boom and the stick are fitted the same way: their long axis (by PCA)
points forward and their thinnest axis becomes the hinge axis, the wider end
is the pivot, and they are scaled so the centroids of their two end slices
are exactly the data's length apart. The bucket's pivot is the centroid of
its top slice and its teeth the centroid of the 2 % of vertices farthest
from it, scaled to `bucket_m`. The undercarriage is scaled to `UNDER_LENGTH_M` and split into
the frame and the two tracks by distance from the centre line; the house is
scaled to `HOUSE_LENGTH_M` and widened by `HOUSE_WIDEN`.

`ANCHOR_slew`, `ANCHOR_boom`, `ANCHOR_stick`, `ANCHOR_bucket` and
`ANCHOR_teeth` mark the joints (local X is the hinge axis; the slew anchor's
X points up). Each part gets one `COL_<part>` box: its bounds in its own
frame, which is also its collision box in data/excavator.ron. The script
prints the measured `ring_height_m`, `track_gauge_m`, `track_length_m` and
the boxes for the data file. The glb is posed at rest: boom at
`rest_boom_deg`, stroke open.

Writes <out>/excavator.glb and <out>/excavator.preview.png; with a third
output argument, also renders the joint motion frames (for the GIF) there.
"""
import math
import os
import re
import sys

import bpy
import numpy as np
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import make_hull, new_object  # noqa: E402

UNDER_LENGTH_M = 4.2
HOUSE_LENGTH_M = 3.2
HOUSE_WIDEN = 1.5
END_SLICE = 0.06


def num(text, key):
    m = re.search(r"\b" + key + r":\s*(-?[0-9.]+)", text)
    return float(m.group(1))


def pair(text, key):
    m = re.search(r"\b" + key + r":\s*\((-?[0-9.]+),\s*(-?[0-9.]+)(?:,\s*(-?[0-9.]+))?\)", text)
    return tuple(float(g) for g in m.groups() if g is not None)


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
        if e is not o and e.name in bpy.data.objects and e.type != "MESH":
            bpy.data.objects.remove(e, do_unlink=True)
    o.parent = None
    o.data.transform(o.matrix_world)
    o.matrix_world = Matrix.Identity(4)
    o.name = name
    o.data.name = name
    return o


def verts(o):
    return np.array([v.co[:] for v in o.data.vertices])


def apply(o, m):
    o.data.transform(m)


def fit_beam(o, length, hump_up):
    """Long axis -> +Y, thinnest -> X, wider end at the origin, the end
    slices `length` apart along +Y."""
    p = verts(o)
    centre = p.mean(axis=0)
    w, v = np.linalg.eigh(np.cov((p - centre).T))
    order = np.argsort(w)[::-1]
    long_ax, mid_ax, thin_ax = (Vector(v[:, i]) for i in order)
    # Rows: the new X, Y, Z axes in the old frame.
    rot = Matrix((thin_ax, long_ax, mid_ax)).to_4x4()
    if rot.determinant() < 0:
        rot = Matrix((-thin_ax, long_ax, mid_ax)).to_4x4()
    apply(o, rot @ Matrix.Translation(-Vector(centre)))
    p = verts(o)
    lo, hi = p[:, 1].min(), p[:, 1].max()
    span = hi - lo
    low = p[p[:, 1] < lo + END_SLICE * span]
    high = p[p[:, 1] > hi - END_SLICE * span]
    # The wider end (more spread across) is the pivot: put it at -Y.
    if np.ptp(high[:, 2]) > np.ptp(low[:, 2]):
        apply(o, Matrix.Rotation(math.pi, 4, "Z"))
    if hump_up is not None:
        p = verts(o)
        mid = p[np.abs(p[:, 1]) < 0.15 * span]
        ends = p[np.abs(p[:, 1]) > 0.4 * span]
        if (mid[:, 2].mean() < ends[:, 2].mean()) == hump_up:
            apply(o, Matrix.Rotation(math.pi, 4, "Y"))
    p = verts(o)
    lo, hi = p[:, 1].min(), p[:, 1].max()
    a = Vector(p[p[:, 1] < lo + END_SLICE * span].mean(axis=0))
    b = Vector(p[p[:, 1] > hi - END_SLICE * span].mean(axis=0))
    # Pivot to the origin, the far pivot onto +Y, then scale to `length`.
    apply(o, Matrix.Translation(-a))
    d = b - a
    tilt = math.atan2(d.z, d.y)
    apply(o, Matrix.Rotation(-tilt, 4, "X"))
    apply(o, Matrix.Scale(length / d.length, 4))


def fit_bucket(o, length):
    p = verts(o)
    zlo, zhi = p[:, 2].min(), p[:, 2].max()
    pivot = Vector(p[p[:, 2] > zhi - 0.12 * (zhi - zlo)].mean(axis=0))
    # The teeth: the 2 % of vertices farthest from the pivot.
    dist = np.linalg.norm(p - np.array(pivot[:]), axis=1)
    teeth = Vector(p[dist >= np.quantile(dist, 0.98)].mean(axis=0))
    apply(o, Matrix.Translation(-pivot))
    d = teeth - pivot
    apply(o, Matrix.Rotation(-math.atan2(d.z, d.y), 4, "X"))
    apply(o, Matrix.Scale(length / d.length, 4))


def bounds(o):
    p = verts(o)
    return Vector(p.min(axis=0)), Vector(p.max(axis=0))


def split_tracks(under):
    """Moves the faces far from the centre line into track_l and track_r."""
    p = verts(under)
    half = max(abs(p[:, 0].min()), p[:, 0].max())
    cut = 0.62 * half
    parts = {}
    for name, sign in (("track_l", -1.0), ("track_r", 1.0)):
        bpy.ops.object.select_all(action="DESELECT")
        under.select_set(True)
        bpy.context.view_layer.objects.active = under
        bpy.ops.object.mode_set(mode="EDIT")
        bpy.ops.mesh.select_all(action="DESELECT")
        bpy.ops.object.mode_set(mode="OBJECT")
        for f in under.data.polygons:
            f.select = bool(sign * f.center.x > cut)
        bpy.ops.object.mode_set(mode="EDIT")
        bpy.ops.mesh.separate(type="SELECTED")
        bpy.ops.object.mode_set(mode="OBJECT")
        t = [o for o in bpy.context.selected_objects if o is not under][0]
        t.name = name
        t.data.name = name
        lo, hi = bounds(t)
        centre = (lo + hi) / 2
        apply(t, Matrix.Translation(-centre))
        t.parent = under
        t.location = centre
        parts[name] = (t, centre, hi - lo)
    return parts


def col_box(name, part, lo, hi):
    pts = [Vector((x, y, z)) for x in (lo.x, hi.x) for y in (lo.y, hi.y) for z in (lo.z, hi.z)]
    h = new_object(name, make_hull(name, pts, 64), parent=part)
    h.hide_render = True
    return h


def joint(name, parent, pos, up=False):
    e = bpy.data.objects.new(name, None)
    e.empty_display_type = "ARROWS"
    e.empty_display_size = 0.3
    bpy.context.scene.collection.objects.link(e)
    e.parent = parent
    e.location = pos
    if up:
        e.rotation_euler = (0.0, math.radians(-90.0), 0.0)
    return e


def fate_box(lo, hi):
    """A Blender-space box as data/excavator.ron's (half, centre), Fate axes."""
    ctr, half = (lo + hi) / 2, (hi - lo) / 2
    f = lambda v: "(%.2f, %.2f, %.2f)" % (v.x, v.z, -v.y + 0.0)  # noqa: E731
    return "(half: (%.2f, %.2f, %.2f), centre: %s)" % (half.x, half.z, half.y, f(ctr))


def pose(rig, data, slew, boom, stroke):
    s0, s1 = pair(data, "stick_deg")
    b0, b1 = pair(data, "bucket_deg")
    for o in rig.values():
        # The glTF importer leaves objects in quaternion mode.
        o.rotation_mode = "XYZ"
    rig["house"].rotation_euler = (0.0, 0.0, slew)
    rig["boom"].rotation_euler = (boom, 0.0, 0.0)
    rig["stick"].rotation_euler = (math.radians(s0 + (s1 - s0) * stroke), 0.0, 0.0)
    rig["bucket"].rotation_euler = (math.radians(b0 + (b1 - b0) * stroke), 0.0, 0.0)


def main():
    args = c.script_args()
    srcs, data_path, out = args[:5], args[5], args[6]
    frames = args[7] if len(args) > 7 else None
    data = open(data_path).read()
    c.reset_scene()
    under, house, boom, stick, bucket = (
        import_one(p, n) for p, n in zip(srcs, ("excavator", "house", "boom", "stick", "bucket"))
    )

    # The undercarriage: tracks along +Y, on the ground, centred.
    apply(under, Matrix.Rotation(math.pi / 2, 4, "Z"))
    lo, hi = bounds(under)
    apply(under, Matrix.Translation(-Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, lo.z))))
    apply(under, Matrix.Scale(UNDER_LENGTH_M / (hi.y - lo.y), 4))
    lo, hi = bounds(under)
    ring = hi.z
    tracks = split_tracks(under)
    gauge = tracks["track_r"][1].x - tracks["track_l"][1].x
    track_len = tracks["track_l"][2].y

    # The house: cab forward (+Y), widened, its floor at the origin.
    apply(house, Matrix.Rotation(math.pi, 4, "Z"))
    lo, hi = bounds(house)
    apply(house, Matrix.Translation(-Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, lo.z))))
    s = HOUSE_LENGTH_M / (hi.y - lo.y)
    apply(house, Matrix.Diagonal((s * HOUSE_WIDEN, s, s, 1.0)))

    fit_beam(boom, num(data, "boom_m"), hump_up=True)
    fit_beam(stick, num(data, "stick_m"), hump_up=None)
    fit_bucket(bucket, num(data, "bucket_m"))

    # The hierarchy, in data/excavator.ron's geometry (Fate -> Blender:
    # (x, y, z) -> (x, -z, y)).
    foot = pair(data, "boom_foot")
    house.parent = under
    house.location = (0.0, 0.0, ring)
    boom.parent = house
    boom.location = (foot[0], -foot[2], foot[1])
    stick.parent = boom
    stick.location = (0.0, num(data, "boom_m"), 0.0)
    bucket.parent = stick
    bucket.location = (0.0, num(data, "stick_m"), 0.0)
    joint("ANCHOR_slew", under, (0.0, 0.0, ring), up=True)
    joint("ANCHOR_boom", house, boom.location.copy())
    joint("ANCHOR_stick", boom, stick.location.copy())
    joint("ANCHOR_bucket", stick, bucket.location.copy())
    joint("ANCHOR_teeth", bucket, (0.0, num(data, "bucket_m"), 0.0))

    print("DATA ring_height_m: %.2f, track_gauge_m: %.2f, track_length_m: %.2f" % (ring, gauge, track_len))
    print("DATA hulls: (")
    for name, part in (("base", under), ("house", house), ("boom", boom), ("stick", stick), ("bucket", bucket)):
        lo, hi = bounds(part)
        if name == "base":
            # The frame and both tracks.
            for t, ctr, size in tracks.values():
                lo = Vector(np.minimum(lo, ctr - size / 2))
                hi = Vector(np.maximum(hi, ctr + size / 2))
        col_box("COL_" + part.name, part, lo, hi)
        print("DATA     %s: %s," % (name, fate_box(lo, hi)))
    print("DATA ),")

    rig = {"house": house, "boom": boom, "stick": stick, "bucket": bucket}
    pose(rig, data, 0.0, math.radians(num(data, "rest_boom_deg")), 0.0)
    tris = sum(c.tri_count(o) for o in bpy.data.objects if o.type == "MESH" and not o.name.startswith("COL_"))
    print("TRIS", tris)

    os.makedirs(out, exist_ok=True)
    path = os.path.join(out, "excavator.glb")
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )
    print("GLB", path, os.path.getsize(path))

    # The preview, three-quarter from the front right.
    c.setup_render(1024, transparent=True)
    scene = bpy.context.scene
    for o in bpy.data.objects:
        if o.name.startswith("COL_") or o.type == "EMPTY":
            o.hide_render = True
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
    scene.collection.objects.link(cam)
    scene.camera = cam
    target = Vector((0.0, 3.6, 1.4))
    d = Vector((1.0, 0.3, 0.38)).normalized()
    cam.location = target + d * 19.0
    cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = 45
    scene.render.filepath = os.path.join(out, "excavator.preview.png")
    bpy.ops.render.render(write_still=True)

    if frames:
        # The joints in turn: slew, boom, a dig stroke.
        os.makedirs(frames, exist_ok=True)
        scene.render.resolution_x, scene.render.resolution_y = 640, 480
        scene.render.film_transparent = False
        rest = math.radians(num(data, "rest_boom_deg"))
        b_lo, b_hi = (math.radians(a) for a in pair(data, "boom_deg"))
        seq = []
        for k in range(24):
            seq.append((math.sin(k / 24 * 2 * math.pi) * 0.9, rest, 0.0))
        for k in range(24):
            t = 0.5 - 0.5 * math.cos(k / 24 * 2 * math.pi)
            seq.append((0.0, rest + (b_lo * 0.6 - rest) * t, 0.0))
        for k in range(24):
            t = 0.5 - 0.5 * math.cos(k / 24 * 2 * math.pi)
            seq.append((0.0, rest + (math.radians(8.0) - rest) * min(1.0, 2 * t), t))
        for i, (sl, bo, st) in enumerate(seq):
            pose(rig, data, sl, bo, st)
            scene.render.filepath = os.path.join(frames, "f%03d.png" % i)
            bpy.ops.render.render(write_still=True)
        print("FRAMES", len(seq))


main()
