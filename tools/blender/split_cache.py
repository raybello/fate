"""Split the world loot caches into their moving parts (FATE-128).

    Blender -b --factory-startup --python tools/blender/split_cache.py -- \
        crate|wreck|supply IN.glb OUT.glb [--preview OUT.png] [--frames DIR] \
        [--turn DEG]

IN is the optimised Codex + TRELLIS.2 mesh (one mesh, from the asset-3d
skill's optimize_glb.py, base at the origin). TRELLIS makes one fused mesh,
so this cuts it by geometry. `--turn` first turns the mesh about up so its
front faces -y (the latch, the van's cab, the pod's front petals):

- **crate**: the lid is every face above `LID_FRAC` of the height. Nodes:
  `cache_crate` (the body) and `lid` under it, hinged along the back top
  edge (axis x); it opens up and back.
- **wreck**: the rear doors are the faces in the last `DOOR_DEPTH` m of the
  van, between `DOOR_Z` of its height, split at the centre line. Nodes:
  `cache_wreck` (the body), `door_l` and `door_r`, each hinged at its outer
  rear corner (axis up).
- **supply**: the petals are the faces beyond `PETAL_R` of the widest reach
  and above `PETAL_Z` of the height, one per diagonal quadrant. Nodes:
  `cache_supply` (the core) and `petal_fl`, `petal_fr`, `petal_bl`,
  `petal_br`, each hinged at its foot (axis: the horizontal tangent); they
  fall outward.

Every part's origin is on its hinge, so the game turns a part about its own
origin. Pivots, axes and limits print as JSON lines (`PART {...}`, glTF
axes) for data/world_areas.ron and the PR. `COL_<part>` hulls (at most 64
vertices) cover each part; `ANCHOR_<part>` empties mark the joins.

Blender space here: x right, y forward, z up (glTF x, z, -y).
"""
import json
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
import bmesh  # noqa: E402
from _split import anchor, gltf_vec, hub_material, make_hull, new_object, part_mesh, r3  # noqa: E402

LID_FRAC = 0.62
DOOR_DEPTH = 0.18
DOOR_Z = (0.22, 0.97)
PETAL_R = 0.70
PETAL_Z = 0.10
# Swing when open, degrees (positive: the right-hand turn about the axis).
OPEN = {"crate": 105.0, "wreck": 110.0, "supply": 80.0}


def baked_mesh(turn):
    ms = [o for o in bpy.data.objects if o.type == "MESH" and not o.name.startswith("COL_")]
    if len(ms) != 1:
        raise SystemExit("expected one mesh, found %d" % len(ms))
    me = ms[0].data.copy()
    me.transform(Matrix.Rotation(math.radians(turn), 4, "Z") @ ms[0].matrix_world)
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o)
    return me


def bounds(me):
    vs = [v.co for v in me.vertices]
    mn = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
    mx = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
    return mn, mx


def centres(me):
    return [p.center.copy() for p in me.polygons]


def crate(me, root):
    mn, mx = bounds(me)
    zc = mn.z + LID_FRAC * (mx.z - mn.z)
    labels = [("lid" if p.z > zc else root) for p in centres(me)]
    # The back is +y (the latch faces -y): the hinge runs along the back top
    # edge of the body. The lid swings up and back: about -x.
    pivot = Vector(((mn.x + mx.x) / 2, mx.y, zc))
    parts = [(root, None, Vector(((mn.x + mx.x) / 2, (mn.y + mx.y) / 2, 0.0)), None),
             ("lid", root, pivot, Vector((-1.0, 0.0, 0.0)))]
    return labels, parts


def wreck(me, root):
    mn, mx = bounds(me)
    h = mx.z - mn.z
    cx = (mn.x + mx.x) / 2
    # The cab faces -y; the rear doors are at +y.
    rear = mx.y - DOOR_DEPTH
    labels = []
    for p in centres(me):
        if p.y > rear and mn.z + DOOR_Z[0] * h < p.z < mn.z + DOOR_Z[1] * h:
            labels.append("door_l" if p.x < cx else "door_r")
        else:
            labels.append(root)
    zmid = mn.z + 0.5 * (DOOR_Z[0] + DOOR_Z[1]) * h
    xs_l = [p.x for p, lab in zip(centres(me), labels) if lab == "door_l"]
    xs_r = [p.x for p, lab in zip(centres(me), labels) if lab == "door_r"]
    left = Vector((min(xs_l) if xs_l else mn.x, mx.y, zmid))
    right = Vector((max(xs_r) if xs_r else mx.x, mx.y, zmid))
    # Each door swings out (+y) about its outer hinge: the left one about
    # +z, the right one about -z.
    parts = [(root, None, Vector((cx, (mn.y + mx.y) / 2, 0.0)), None),
             ("door_l", root, left, Vector((0.0, 0.0, 1.0))),
             ("door_r", root, right, Vector((0.0, 0.0, -1.0)))]
    return labels, parts


def supply(me, root):
    mn, mx = bounds(me)
    h = mx.z - mn.z
    ctr = Vector(((mn.x + mx.x) / 2, (mn.y + mx.y) / 2, 0.0))
    cs = centres(me)
    reach = max(math.hypot(p.x - ctr.x, p.y - ctr.y) for p in cs)
    labels = []
    for p in cs:
        r = math.hypot(p.x - ctr.x, p.y - ctr.y)
        if r > PETAL_R * reach and p.z > mn.z + PETAL_Z * h:
            fb = "f" if p.y < ctr.y else "b"
            lr = "l" if p.x < ctr.x else "r"
            labels.append("petal_" + fb + lr)
        else:
            labels.append(root)
    parts = [(root, None, ctr, None)]
    for name in ("petal_fl", "petal_fr", "petal_bl", "petal_br"):
        pts = [p for p, lab in zip(cs, labels) if lab == name]
        if not pts:
            continue
        foot = min(p.z for p in pts)
        mid = sum(pts, Vector()) / len(pts)
        radial = Vector((mid.x - ctr.x, mid.y - ctr.y, 0.0)).normalized()
        pivot = ctr + radial * (PETAL_R * reach) + Vector((0.0, 0.0, foot))
        # Falls outward (its top moves along `radial`): a turn about
        # up x radial.
        axis = Vector((0.0, 0.0, 1.0)).cross(radial)
        parts.append((name, root, pivot, axis))
    return labels, parts


def cap(me, z, inset, mat):
    """A flat dark plate across the part's footprint at height `z` (part
    space), `inset` m inside its bounds: TRELLIS meshes are hollow shells,
    so the open crate shows a floor and the lid an underside."""
    xs = [v.co.x for v in me.vertices]
    ys = [v.co.y for v in me.vertices]
    x0, x1 = min(xs) + inset, max(xs) - inset
    y0, y1 = min(ys) + inset, max(ys) - inset
    bm = bmesh.new()
    bm.from_mesh(me)
    uv = bm.loops.layers.uv.verify()
    vs = [bm.verts.new((x, y, z)) for x, y in ((x0, y0), (x1, y0), (x1, y1), (x0, y1))]
    for f in (bm.faces.new(vs), bm.faces.new(list(reversed([bm.verts.new(v.co) for v in vs])))):
        f.material_index = len(me.materials)
        for loop in f.loops:
            loop[uv].uv = (0.5, 0.5)
    bm.to_mesh(me)
    bm.free()
    me.materials.append(mat)


def build(kind, src, out, preview, frames, turn):
    c.reset_scene()
    c.import_glb(src)
    me = baked_mesh(turn)
    root = "cache_" + kind
    labels, parts = {"crate": crate, "wreck": wreck, "supply": supply}[kind](me, root)
    dark = hub_material()
    dark.name = "cache_inside"
    objs = {}
    for name, parent, pivot, axis in parts:
        pm = part_mesh(me, labels, name)
        pm.transform(Matrix.Translation(-pivot))
        if kind == "crate":
            # The cut is at the pivot's height: the body's floor plate sits
            # just below it, the lid's underside just above.
            zs = [v.co.z for v in pm.vertices]
            if name == "lid":
                cap(pm, min(zs) + 0.02, 0.05, dark)
            else:
                cap(pm, max(zs) - 0.06, 0.05, dark)
        par = objs.get(parent)
        par_pivot = next((p[2] for p in parts if p[0] == parent), Vector())
        loc = pivot - par_pivot if par else pivot
        o = new_object(name, pm, parent=par, location=r3(loc))
        objs[name] = o
        tris = sum(len(p.vertices) - 2 for p in pm.polygons)
        entry = {"node": name, "parent": parent, "pivot": gltf_vec(r3(pivot)), "tris": tris}
        if axis is not None:
            entry.update(axis=[round(x, 4) for x in gltf_vec(axis)], limits=[0.0, OPEN[kind]])
        print("PART " + json.dumps(entry))
        pts = [Vector(v.co) for v in pm.vertices]
        if pts:
            hull = new_object("COL_" + name, make_hull("COL_" + name, pts, 64), parent=o)
            hull.hide_render = True
        if parent is not None:
            anchor("ANCHOR_" + name, pivot, objs[root])
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="JPEG", export_jpeg_quality=85, export_extras=False,
        use_selection=True,
    )
    print("SPLIT %s: %d parts, %d bytes" % (kind, len(parts), os.path.getsize(out)))
    vis = list(objs.values())
    rest = {n: o.matrix_basis.copy() for n, o in objs.items()}

    def pose(t):
        for name, parent, pivot, axis in parts:
            if axis is not None:
                objs[name].matrix_basis = rest[name] @ Matrix.Rotation(
                    math.radians(OPEN[kind]) * t, 4, axis)

    if preview:
        c.setup_render(1024, transparent=True)
        c.frame_camera(vis, direction=(1.0, -1.4, 0.9), up_axis="Z")
        c.render_to(preview)
    if frames:
        os.makedirs(frames, exist_ok=True)
        c.setup_render(480, transparent=False)
        # Frame the open pose so nothing leaves the picture.
        pose(1.0)
        direction = (1.0, 1.4, 0.9) if kind == "wreck" else (1.0, -1.4, 0.9)
        c.frame_camera(vis, direction=direction, up_axis="Z")
        n = 32
        for k in range(n):
            t = k / (n - 1)
            pose(0.5 - 0.5 * math.cos(t * math.tau))
            c.render_to(os.path.join(frames, "f%03d.png" % k))
        pose(0.0)


def main():
    args = c.script_args()
    kind, src, out = args[0], args[1], args[2]
    opt = {args[i]: args[i + 1] for i in range(3, len(args) - 1, 2)}
    build(kind, src, out, opt.get("--preview"), opt.get("--frames"), float(opt.get("--turn", "0")))


main()
