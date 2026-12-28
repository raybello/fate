"""Split the Hollow drones into their moving parts (FATE-50 part 2).

    Blender -b --factory-startup --python tools/blender/split_hollow.py -- \
        wasp|skitter IN.glb OUT.glb [--preview OUT.png] [--frames DIR]

IN is the optimised GenCraft + TRELLIS.2 mesh (one mesh, from the asset-3d
skill's optimize_glb.py). TRELLIS makes one fused mesh, so this cuts it by
geometry:

- **Wasp**: the core is everything within 28 % of the widest reach from the
  centre. The rest splits into four quadrants (the arms sit on the
  diagonals). In each, the duct is found from the outer quarter of the reach,
  and the faces inside 62 % of the duct radius are the rotor. Nodes: `core`,
  `arm_fl`, `arm_fr`, `arm_rl`, `arm_rr` (each arm with its duct), and
  `rotor_*` under each arm. The source mesh's rotors face the camera, so the
  model is turned to put their axes vertical; the eye then looks down, where
  the beam fires.
- **Skitter**: the body is everything within 42 % of the widest reach. The
  rest falls apart into connected pieces, one per leg (small pieces join the
  nearest leg by angle). Nodes: `body`, then `leg_l1` to `leg_l3` and `leg_r1`
  to `leg_r3`, front to back.

Every part's origin is at its hinge, so the game turns a part about its own
origin. Pivots, axes and limits are printed as JSON lines (`PART {...}`) for
the manifest and the PR. The root's origin is the drone's sim position: the
Wasp's core centre, and the Skitter's ball centre, 0.6 m above its feet.
`COL_core` is a convex hull of at most 64 vertices; `ANCHOR_*` empties mark
the joins, the Wasp's beam emitter and the Skitter's mandibles.

Blender space here: x right, y forward, z up (glTF x, z, -y).
"""
import json
import math
import os
import sys

import bmesh
import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import anchor, components, gltf_vec, make_hull, new_object, part_mesh, r3  # noqa: E402

# Sizes (m). The Wasp spans 1.3 m rotor to rotor; the Skitter stands 0.75 m
# tall, its ball centre 0.6 m above its feet (`radius_m` in hollow.ron).
WASP_SPAN = 1.3
SKITTER_HEIGHT = 0.75
SKITTER_CENTRE_Z = 0.6
WASP_CORE = 0.28
WASP_ROTOR = 0.62
SKITTER_BODY = 0.42


def baked_mesh():
    ms = [o for o in bpy.data.objects if o.type == "MESH" and not o.name.startswith("COL_")]
    if len(ms) != 1:
        raise SystemExit("expected one mesh, found %d" % len(ms))
    me = ms[0].data.copy()
    me.transform(ms[0].matrix_world)
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    return me


def rho(p, ctr):
    return math.hypot(p.x - ctr.x, p.y - ctr.y)


def bounds(me):
    vs = [v.co for v in me.vertices]
    mn = Vector([min(v[i] for v in vs) for i in range(3)])
    mx = Vector([max(v[i] for v in vs) for i in range(3)])
    return mn, mx


def face_centres(me):
    return [p.center.copy() for p in me.polygons]


def wasp(me):
    # The rotor axes and the eye face +y in the source: turn them so the
    # rotors point up and the eye looks down (-90 degrees about x).
    me.transform(Matrix.Rotation(math.radians(-90.0), 4, "X"))
    mn, mx = bounds(me)
    span = max(mx.x - mn.x, mx.y - mn.y)
    me.transform(Matrix.Scale(WASP_SPAN / span, 4))
    mn, mx = bounds(me)
    ctr = (mn + mx) / 2
    reach = max(rho(v.co, ctr) for v in me.vertices)
    core_pts = [v.co for v in me.vertices if rho(v.co, ctr) < WASP_CORE * reach]
    origin = sum(core_pts, Vector()) / len(core_pts)
    me.transform(Matrix.Translation(-origin))
    ctr = Vector((0.0, 0.0, 0.0))
    reach = max(rho(v.co, ctr) for v in me.vertices)

    def quad(p):
        return ("f" if p.y >= 0 else "r") + ("r" if p.x >= 0 else "l")

    ducts = {}
    for q in ("fl", "fr", "rl", "rr"):
        outer = [v.co for v in me.vertices
                 if rho(v.co, ctr) > 0.75 * reach and quad(v.co) == q]
        if not outer:
            raise SystemExit("wasp: no duct in quadrant " + q)
        dc = sum(outer, Vector()) / len(outer)
        # The duct's outer radius: from its centre out to the full reach.
        ducts[q] = (dc, reach - rho(dc, ctr))
    labels = []
    for f in face_centres(me):
        if rho(f, ctr) < WASP_CORE * reach:
            labels.append("core")
            continue
        q = quad(f)
        dc, rd = ducts[q]
        inner = math.hypot(f.x - dc.x, f.y - dc.y) < WASP_ROTOR * rd and abs(f.z - dc.z) < 0.5 * rd
        labels.append(("rotor_" if inner else "arm_") + q)
    parts = [("core", None, Vector(), "core: the body; fixed")]
    for q in ("fl", "fr", "rl", "rr"):
        dc, rd = ducts[q]
        out = Vector((dc.x, dc.y, 0.0)).normalized()
        root = out * (WASP_CORE * reach)
        root.z = dc.z
        parts.append(("arm_" + q, "core", root, "tilt"))
        parts.append(("rotor_" + q, "arm_" + q, dc.copy(), "spin"))
    lowest = min((v.co for v in me.vertices if rho(v.co, ctr) < WASP_CORE * reach), key=lambda p: p.z)
    anchors = {"ANCHOR_beam": Vector((0.0, 0.0, lowest.z))}
    return me, labels, parts, anchors, ducts


def skitter(me):
    mn, mx = bounds(me)
    me.transform(Matrix.Scale(SKITTER_HEIGHT / (mx.z - mn.z), 4))
    mn, mx = bounds(me)
    ctr = (mn + mx) / 2
    reach = max(rho(v.co, ctr) for v in me.vertices)
    body_pts = [v.co for v in me.vertices if rho(v.co, ctr) < SKITTER_BODY * reach]
    bc = sum(body_pts, Vector()) / len(body_pts)
    me.transform(Matrix.Translation(Vector((-bc.x, -bc.y, -mn.z - SKITTER_CENTRE_Z))))
    ctr = Vector((0.0, 0.0, 0.0))
    reach = max(rho(v.co, ctr) for v in me.vertices)
    bm = bmesh.new()
    bm.from_mesh(me)
    bm.faces.ensure_lookup_table()
    bm.verts.ensure_lookup_table()
    body = {f.index for f in bm.faces if rho(f.calc_center_median(), ctr) < SKITTER_BODY * reach}
    rest = [f for f in bm.faces if f.index not in body]
    # The legs join through the body's skirt, so cluster by angle: k-means
    # on the circle, seeded from the six strongest peaks of a 5-degree
    # histogram of the faces beyond 55 % of the reach (at least 25 degrees
    # apart).
    def ang(f):
        p = f.calc_center_median()
        return math.atan2(p.y, p.x)

    far = [f for f in rest if rho(f.calc_center_median(), ctr) > 0.55 * reach]
    hist = [0.0] * 72
    for f in far:
        hist[int((math.degrees(ang(f)) % 360.0) // 5) % 72] += f.calc_area()
    seeds = []
    for i in sorted(range(72), key=lambda i: -hist[i]):
        a = math.radians(i * 5 + 2.5)
        if all(abs(math.remainder(a - b, math.tau)) > math.radians(25) for b in seeds):
            seeds.append(a)
        if len(seeds) == 6:
            break
    centres = seeds
    for _ in range(20):
        sums = [[0.0, 0.0] for _ in centres]
        for f in far:
            a = ang(f)
            k = min(range(len(centres)), key=lambda i: abs(math.remainder(a - centres[i], math.tau)))
            sums[k][0] += math.cos(a)
            sums[k][1] += math.sin(a)
        centres = [math.atan2(sy, sx) for sx, sy in sums]
    legs = [[] for _ in centres]
    for f in rest:
        a = ang(f)
        k = min(range(len(centres)), key=lambda i: abs(math.remainder(a - centres[i], math.tau)))
        legs[k].append(f)
    # Name: left (x < 0) or right, then front (+y) to back.
    named = []
    for fs in legs:
        s = sum((f.calc_center_median() for f in fs), Vector()) / len(fs)
        named.append((s, fs))
    left = sorted([n for n in named if n[0].x < 0], key=lambda n: -n[0].y)
    right = sorted([n for n in named if n[0].x >= 0], key=lambda n: -n[0].y)
    labels = ["body"] * len(bm.faces)
    parts = [("body", None, Vector(), "body")]
    for side, group in (("l", left), ("r", right)):
        for i, (_, fs) in enumerate(group):
            name = "leg_%s%d" % (side, i + 1)
            for f in fs:
                labels[f.index] = name
            # The hip: the upper half of the leg's band nearest the body
            # (the lower half is the body's skirt).
            near = sorted(fs, key=lambda f: rho(f.calc_center_median(), ctr))
            band = near[: max(2, len(near) // 8)]
            band = sorted(band, key=lambda f: -f.calc_center_median().z)[: max(1, len(band) // 2)]
            hip = sum((f.calc_center_median() for f in band), Vector()) / len(band)
            parts.append((name, "body", hip, "leg"))
    bm.free()
    front = max((v.co for v in me.vertices if rho(v.co, ctr) < SKITTER_BODY * reach), key=lambda p: p.y - p.z)
    anchors = {"ANCHOR_mandible": front.copy()}
    return me, labels, parts, anchors, None


def build(kind, src, out, preview, frames):
    c.reset_scene()
    c.import_glb(src)
    me = baked_mesh()
    me, labels, parts, anchors, ducts = (wasp if kind == "wasp" else skitter)(me)
    objs = {}
    manifest = []
    for name, parent, pivot, motion in parts:
        pm = part_mesh(me, labels, name)
        pm.transform(Matrix.Translation(-pivot))
        par = objs.get(parent)
        par_pivot = next((p[2] for p in parts if p[0] == parent), Vector())
        loc = pivot - par_pivot if par else pivot
        o = new_object(name, pm, parent=par, location=r3(loc))
        objs[name] = o
        tris = sum(len(p.vertices) - 2 for p in pm.polygons)
        entry = {"node": name, "parent": parent, "pivot": gltf_vec(r3(pivot)), "tris": tris}
        if motion == "spin":
            entry.update(axis=[0.0, 1.0, 0.0], limits="continuous", rpm=2400)
        elif motion == "tilt":
            out_dir = Vector((pivot.x, pivot.y, 0.0)).normalized()
            entry.update(axis=list(gltf_vec(out_dir)), limits=[-25.0, 25.0])
        elif motion == "leg":
            tangent = Vector((0.0, 0.0, 1.0)).cross(Vector((pivot.x, pivot.y, 0.0)).normalized())
            entry.update(axis=[0.0, 1.0, 0.0], limits=[-20.0, 20.0],
                         lift_axis=list(gltf_vec(tangent)), lift_limits=[0.0, 15.0])
        manifest.append(entry)
        print("PART " + json.dumps(entry))
    root = objs[parts[0][0]]
    core_pts = [Vector(v.co) for v in root.data.vertices]
    hull = new_object("COL_core", make_hull("COL_core", core_pts, 64), parent=root)
    hull.hide_render = True
    for name, _, pivot, _ in parts[1:]:
        if name.startswith(("arm_", "leg_")):
            anchor("ANCHOR_" + name, pivot, root)
    for name, p in anchors.items():
        anchor(name, p, root)
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="JPEG", export_jpeg_quality=85, export_extras=False,
        use_selection=True,
    )
    print("SPLIT %s: %d parts, hull %d verts, %d bytes" % (
        kind, len(parts), len(hull.data.vertices), os.path.getsize(out)))
    vis = [o for o in objs.values()]
    if preview:
        c.setup_render(1024, transparent=True)
        c.frame_camera(vis, direction=(1.0, -1.4, 0.9), up_axis="Z")
        c.render_to(preview)
    if frames:
        os.makedirs(frames, exist_ok=True)
        c.setup_render(480, transparent=False)
        c.frame_camera(vis, direction=(1.0, -1.4, 0.9), up_axis="Z")
        rest = {n: o.matrix_basis.copy() for n, o in objs.items()}
        n = 36
        for k in range(n):
            t = k / n
            for name, _, pivot, motion in parts:
                o = objs[name]
                if motion == "spin":
                    o.matrix_basis = rest[name] @ Matrix.Rotation(t * math.tau * 3, 4, "Z")
                elif motion == "tilt":
                    axis = Vector((pivot.x, pivot.y, 0.0)).normalized()
                    o.matrix_basis = rest[name] @ Matrix.Rotation(
                        math.radians(25.0) * math.sin(t * math.tau), 4, axis)
                elif motion == "leg":
                    side = 1.0 if name[4] == "l" else -1.0
                    phase = (int(name[5]) % 2) * math.pi + (0.0 if side > 0 else math.pi)
                    s = math.sin(t * math.tau * 2 + phase)
                    tangent = Vector((0.0, 0.0, 1.0)).cross(Vector((pivot.x, pivot.y, 0.0)).normalized())
                    o.matrix_basis = rest[name] @ Matrix.Rotation(math.radians(20.0) * s, 4, "Z") \
                        @ Matrix.Rotation(math.radians(15.0) * max(0.0, s), 4, tangent)
            c.render_to(os.path.join(frames, "f%03d.png" % k))
    return manifest


def main():
    args = c.script_args()
    kind, src, out = args[0], args[1], args[2]
    opt = {args[i]: args[i + 1] for i in range(3, len(args) - 1, 2)}
    build(kind, src, out, opt.get("--preview"), opt.get("--frames"))


main()
