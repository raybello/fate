"""Finish the Scrapyard Brawl props (FATE-62) for the game: name the nodes,
split the moving parts at their hinges, and add cover-sized collision.

    Blender -b --factory-startup --python tools/blender/split_yard.py -- \
        static|box|visual|fence|chainlink|container|crane|gantry ID IN.glb OUT.glb \
        [--fit L D H] [--preview OUT.png] [--frames DIR] [--turn DEG]

IN is the optimised Codex + TRELLIS.2 mesh (one mesh, from the asset-3d
skill's optimize_glb.py, base at the origin). `--turn` turns it about up
first, so its long side runs along x (container: doors at +x; crane: the
boom reaching toward +x); `--turn auto` (the default) only turns the long
side onto x.

- **static** (car shells, scrap piles, the weigh station): one node `ID`
  and `COL_ID`, a convex hull of at most 64 vertices, the cover a vehicle
  hides behind.
- `--fit L D H` scales the mesh to exactly that footprint (length along x,
  depth along y, height), its base at 0 and centred, so it matches the
  Brawl map's placeholders; a 0 keeps that side in proportion.
- **box** (roadside props): like static, but `COL_ID` is a box over the
  whole model.
- **visual** (small rocks): one node `ID`, no collision at all.
- **fence**: like static, with `ANCHOR_end_a` and `ANCHOR_end_b` at the two
  ends (flush, so panels join) and a box `COL_ID` over the whole panel.
- **chainlink**: a fence whose mesh is rebuilt: TRELLIS makes the wire
  an opaque sheet (and the renderer has no alpha cutout), so only its posts
  (the last `POST_W` m at each end) and top rail (the top `RAIL_FRAC` of the
  height) are kept, and the wire becomes diamond strips `WIRE_W` m wide,
  `CELL` m apart, two-sided, in a rusted steel material.
- **gantry**: like static, but three box hulls (`COL_leg_a`, `COL_leg_b`
  and `COL_beam`: the legs' footprints `LEG` m square at each end, the beam
  from `BEAM_FROM` of the height up), so the space under the beam stays
  clear; anything TRELLIS hung under the beam (a hoist) is cut away.
- **container**: the two end doors (the faces in the last `DOOR_DEPTH` m
  at +x, split at the centre line) are `door_l` and `door_r`, each hinged
  at its outer corner about up (0 to 270 degrees: they swing round flat
  against the sides). `COL_ID` is a box over the body, a hull per door.
- **crane**: the tracks (the lowest `TRACK_Z` of the height) set the base,
  the root (the model's origin at the base's ground centre); `cab` is the
  upper works above `CAB_FROM` of the height, slewing about the base's
  vertical axis; `boom` (a child of the cab) is every face above `BOOM_Z`
  of the height, hinged at its foot about the horizontal axis across it
  (luffing, -10 to +25 degrees);
  `magnet` is the faces below that, beyond the tracks' reach toward the
  boom, hung from the jib tip (pendulum, -15 to +15 degrees). `COL_*` per
  part, `ANCHOR_boom` and `ANCHOR_magnet` at the joints.

Pivots, axes and limits print as JSON lines (`PART {...}`, glTF axes) for
the PR. Blender space here: x right, y forward, z up (glTF x, z, -y).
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
from _split import anchor, gltf_vec, make_hull, new_object, part_mesh, r3  # noqa: E402

DOOR_DEPTH = 0.12
LEG = 1.2
BEAM_FROM = 0.79
BOOM_Z = 0.42
TRACK_Z = 0.08
MAGNET_FROM = 0.55
# The cab (the upper works) starts above the tracks, this share of the height.
CAB_FROM = 0.09
MAGNET_GAP = 1.5
# Everything of the crane below the boom fits inside this square, m.
CRANE_BASE = 5.0
POST_W = 0.25
RAIL_FRAC = 0.08
CELL = 0.3
WIRE_W = 0.018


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


def box_mesh(name, mn, mx):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    for v in bm.verts:
        v.co = Vector((
            mn.x + (v.co.x + 0.5) * (mx.x - mn.x),
            mn.y + (v.co.y + 0.5) * (mx.y - mn.y),
            mn.z + (v.co.z + 0.5) * (mx.z - mn.z),
        ))
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    return me


def centres(me):
    return [p.center.copy() for p in me.polygons]


def split_container(me, root):
    mn, mx = bounds(me)
    cy = (mn.y + mx.y) / 2
    end = mx.x - DOOR_DEPTH
    labels = [("door_l" if p.y > cy else "door_r") if p.x > end else root for p in centres(me)]
    zmid = (mn.z + mx.z) / 2
    # door_l is on the +y side. Each swings out (+x) about its outer
    # hinge: door_l about +z, door_r about -z.
    parts = [
        (root, None, Vector(((mn.x + mx.x) / 2, cy, 0.0)), None, None),
        ("door_l", root, Vector((mx.x, mx.y, zmid)), Vector((0.0, 0.0, 1.0)), [0.0, 270.0]),
        ("door_r", root, Vector((mx.x, mn.y, zmid)), Vector((0.0, 0.0, -1.0)), [0.0, 270.0]),
    ]
    return labels, parts


def split_crane(me, root):
    mn, mx = bounds(me)
    h = mx.z - mn.z
    cs = centres(me)
    # The tracks: the faces in the lowest `TRACK_Z` of the height. The
    # magnet hangs low too, but beyond the tracks' reach, so the tracks set
    # the base: its centre, and how far it reaches toward the boom (+x).
    tracks = [p for p in cs if p.z < mn.z + TRACK_Z * h]
    tx0 = min(p.x for p in tracks)
    tx1 = max(p.x for p in tracks)
    base = Vector(((tx0 + tx1) / 2, sum(p.y for p in tracks) / len(tracks), 0.0))
    # The boom: everything above `BOOM_Z` of the height, along the line
    # from its foot (its nearest face to the base) to its tip (its highest).
    high = [p for p in cs if p.z > mn.z + BOOM_Z * h]
    foot = min(high, key=lambda p: p.x)
    tip = max(high, key=lambda p: p.z)
    run = max(tip.x - foot.x, 1e-3)

    def line(x):
        return foot.z + (x - foot.x) * (tip.z - foot.z) / run

    labels = []
    for p in cs:
        # The magnet hangs well below the boom line, toward its tip.
        if p.x > foot.x + MAGNET_FROM * run and p.z < line(p.x) - MAGNET_GAP \
                and p.z > mn.z + TRACK_Z * h:
            labels.append("magnet")
        elif p.z > mn.z + BOOM_Z * h:
            labels.append("boom")
        elif p.z > mn.z + CAB_FROM * h:
            labels.append("cab")
        else:
            labels.append(root)
    mag = [p for p, lab in zip(cs, labels) if lab == "magnet"]
    # The magnet's cable hangs from the jib tip: its pivot.
    hang = Vector((tip.x, base.y, tip.z))
    cab_z = mn.z + CAB_FROM * h
    parts = [
        (root, None, base, None, None),
        # The upper works turn on the tracks about the base's vertical axis.
        ("cab", root, Vector((base.x, base.y, cab_z)), Vector((0.0, 0.0, 1.0)), [-180.0, 180.0]),
        ("boom", "cab", Vector((foot.x, base.y, foot.z)), Vector((0.0, -1.0, 0.0)), [-10.0, 25.0]),
        ("magnet", "boom", hang, Vector((0.0, 1.0, 0.0)), [-15.0, 15.0]),
    ]
    return labels, parts


def wire_material():
    m = bpy.data.materials.new("chain_wire")
    m.use_nodes = True
    bsdf = m.node_tree.nodes.get("Principled BSDF")
    col = (0.32, 0.24, 0.18, 1.0)
    bsdf.inputs["Base Color"].default_value = col
    bsdf.inputs["Metallic"].default_value = 0.6
    bsdf.inputs["Roughness"].default_value = 0.7
    m.diffuse_color = col
    # A flat 4x4 texture, so the part shader has a base colour to sample.
    img = bpy.data.images.new("chain_wire", 4, 4)
    img.pixels = list(col) * 16
    img.pack()
    tex = m.node_tree.nodes.new("ShaderNodeTexImage")
    tex.image = img
    m.node_tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
    return m


def chain_link(me):
    """Keeps the posts and the top rail of a fence mesh and replaces its wire
    sheet with diamond wire strips."""
    mn, mx = bounds(me)
    h = mx.z - mn.z
    bm = bmesh.new()
    bm.from_mesh(me)
    rail = mx.z - RAIL_FRAC * h
    drop = [f for f in bm.faces
            if mn.x + POST_W < f.calc_center_median().x < mx.x - POST_W
            and f.calc_center_median().z < rail]
    bmesh.ops.delete(bm, geom=drop, context="FACES")
    loose = [v for v in bm.verts if not v.link_faces]
    bmesh.ops.delete(bm, geom=loose, context="VERTS")
    uv = bm.loops.layers.uv.verify()
    mat_index = len(me.materials)
    y = (mn.y + mx.y) / 2
    x0, x1, z0, z1 = mn.x + POST_W, mx.x - POST_W, mn.z + 0.05, rail
    w = WIRE_W / 2

    def strip(a, b):
        # A thin quad from a to b in the fence plane, both faces.
        d = (b - a).normalized()
        n = Vector((-d.z, 0.0, d.x)) * w
        corners = (a + n, b + n, b - n, a - n)
        front = [bm.verts.new(c) for c in corners]
        back = [bm.verts.new(c) for c in reversed(corners)]
        for f in (bm.faces.new(front), bm.faces.new(back)):
            f.material_index = mat_index
            for loop in f.loops:
                loop[uv].uv = (0.5, 0.5)

    def clip(p, d):
        # The segment of the line p + t d inside the wire's rectangle.
        ts = []
        for t in ((x0 - p.x) / d.x, (x1 - p.x) / d.x, (z0 - p.z) / d.z, (z1 - p.z) / d.z):
            q = p + d * t
            if x0 - 1e-6 <= q.x <= x1 + 1e-6 and z0 - 1e-6 <= q.z <= z1 + 1e-6:
                ts.append(t)
        return (p + d * min(ts), p + d * max(ts)) if len(ts) >= 2 else None

    span = (x1 - x0) + (z1 - z0)
    n = int(span / CELL) + 2
    for sgn in (1.0, -1.0):
        d = Vector((1.0, 0.0, sgn)).normalized()
        for k in range(-n, n + 1):
            p = Vector((x0 + k * CELL * math.sqrt(2.0), y, z0 if sgn > 0 else z1))
            seg = clip(p, d)
            if seg and (seg[1] - seg[0]).length > 0.05:
                strip(*seg)
    # Barbed strand along the top.
    strip(Vector((x0, y, mx.z - 0.02)), Vector((x1, y, mx.z - 0.02)))
    out = bpy.data.meshes.new(me.name)
    bm.to_mesh(out)
    bm.free()
    for m in me.materials:
        out.materials.append(m)
    out.materials.append(wire_material())
    return out


def build(kind, ident, src, out, preview, frames, turn, fit, auto_turn):
    c.reset_scene()
    c.import_glb(src)
    me = baked_mesh(turn)
    if auto_turn:
        # Put the long side along x.
        mn, mx = bounds(me)
        if mx.y - mn.y > mx.x - mn.x:
            me.transform(Matrix.Rotation(math.radians(90.0), 4, "Z"))
    if fit:
        mn, mx = bounds(me)
        me.transform(Matrix.Translation((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z)))
        size = mx - mn
        # A 0 keeps that side in proportion to the height (the crane: its
        # boom overhangs the base, so only its height is fitted).
        sz = fit[2] / max(size.z, 1e-3)
        sx = fit[0] / max(size.x, 1e-3) if fit[0] > 0 else sz
        sy = fit[1] / max(size.y, 1e-3) if fit[1] > 0 else sz
        me.transform(Matrix.Diagonal((sx, sy, sz, 1.0)))
    if kind == "crane":
        # Everything below the boom (tracks, cab, counterweight) inside the
        # 5 m base: squeeze x and y, keep the height.
        mn, mx = bounds(me)
        hh = mx.z - mn.z
        track_x = max(v.co.x for v in me.vertices if v.co.z < mn.z + TRACK_Z * hh)
        # (The magnet hangs low too, beyond the tracks: leave it out.)
        low = [v.co for v in me.vertices
               if v.co.z < mn.z + BOOM_Z * hh and v.co.x <= track_x + 0.3]
        ex = max(v.x for v in low) - min(v.x for v in low)
        ey = max(v.y for v in low) - min(v.y for v in low)
        me.transform(Matrix.Diagonal((min(1.0, CRANE_BASE / ex), min(1.0, CRANE_BASE / ey), 1.0, 1.0)))
    length = bounds(me)[1].x - bounds(me)[0].x
    if kind == "gantry":
        # Keep the space under the beam clear: drop anything hanging there
        # (TRELLIS's hoist and chain).
        mn, mx = bounds(me)
        bm = bmesh.new()
        bm.from_mesh(me)
        cut = mn.z + BEAM_FROM * (mx.z - mn.z)
        drop = [f for f in bm.faces
                if mn.x + LEG < f.calc_center_median().x < mx.x - LEG
                and f.calc_center_median().z < cut]
        bmesh.ops.delete(bm, geom=drop, context="FACES")
        bmesh.ops.delete(bm, geom=[v for v in bm.verts if not v.link_faces], context="VERTS")
        bm.to_mesh(me)
        bm.free()
    if kind == "chainlink":
        me = chain_link(me)
        kind = "fence"
    if kind == "container":
        labels, parts = split_container(me, ident)
    elif kind == "crane":
        labels, parts = split_crane(me, ident)
    else:
        labels = [ident] * len(me.polygons)
        mn, mx = bounds(me)
        parts = [(ident, None, Vector(((mn.x + mx.x) / 2, (mn.y + mx.y) / 2, 0.0)), None, None)]
    # The root's pivot is the model's origin (ground centre of the
    # footprint or base): move everything so it is, so the root node sits
    # at the origin and every pivot and anchor shares one frame.
    shift = Vector((parts[0][2].x, parts[0][2].y, 0.0))
    me.transform(Matrix.Translation(-shift))
    parts = [(n, par, piv - shift, ax, lim) for n, par, piv, ax, lim in parts]
    objs = {}
    for name, parent, pivot, axis, limits in parts:
        pm = part_mesh(me, labels, name)
        pm.transform(Matrix.Translation(-pivot))
        par = objs.get(parent)
        par_pivot = next((p[2] for p in parts if p[0] == parent), Vector())
        loc = pivot - par_pivot if par else pivot
        o = new_object(name, pm, parent=par, location=r3(loc))
        objs[name] = o
        tris = sum(len(p.vertices) - 2 for p in pm.polygons)
        mn, mx = bounds(pm) if pm.vertices else (Vector(), Vector())
        entry = {"node": name, "parent": parent, "pivot": gltf_vec(r3(pivot)), "tris": tris,
                 "size": [round(x, 2) for x in gltf_vec(mx - mn)]}
        if axis is not None:
            entry.update(axis=[round(x, 4) for x in gltf_vec(axis)], limits=limits)
        print("PART " + json.dumps(entry))
        if not pm.vertices:
            continue
        if kind == "gantry":
            legs = [
                ("COL_leg_a", Vector((mn.x, mn.y, mn.z)), Vector((mn.x + LEG, mx.y, mx.z))),
                ("COL_leg_b", Vector((mx.x - LEG, mn.y, mn.z)), Vector((mx.x, mx.y, mx.z))),
                ("COL_beam", Vector((mn.x, mn.y, mn.z + BEAM_FROM * (mx.z - mn.z))), mx),
            ]
            for hn, a, b in legs:
                new_object(hn, box_mesh(hn, a, b), parent=o).hide_render = True
            continue
        if kind == "visual":
            continue
        if kind in ("fence", "container", "box") and parent is None:
            hull = new_object("COL_" + name, box_mesh("COL_" + name, mn, mx), parent=o)
        else:
            pts = [Vector(v.co) for v in pm.vertices]
            hull = new_object("COL_" + name, make_hull("COL_" + name, pts, 64), parent=o)
        hull.hide_render = True
        if parent is not None:
            anchor("ANCHOR_" + name, pivot, objs[parts[0][0]])
    if kind == "fence":
        root = objs[ident]
        anchor("ANCHOR_end_a", Vector((-length / 2, 0.0, 0.0)), root)
        anchor("ANCHOR_end_b", Vector((length / 2, 0.0, 0.0)), root)
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="JPEG", export_jpeg_quality=85, export_extras=False,
        use_selection=True,
    )
    print("SPLIT %s %s: %d parts, %d bytes" % (kind, ident, len(parts), os.path.getsize(out)))
    vis = list(objs.values())
    rest = {n: o.matrix_basis.copy() for n, o in objs.items()}

    def pose(t):
        for name, parent, pivot, axis, limits in parts:
            if axis is None:
                continue
            lo, hi = limits
            if kind == "container":
                ang = hi * t
            else:
                ang = lo + (hi - lo) * t
            objs[name].matrix_basis = rest[name] @ Matrix.Rotation(math.radians(ang), 4, axis)

    if preview:
        c.setup_render(1024, transparent=True)
        c.frame_camera(vis, direction=(1.0, -1.4, 0.9), up_axis="Z")
        c.render_to(preview)
    if frames and any(p[3] is not None for p in parts):
        os.makedirs(frames, exist_ok=True)
        c.setup_render(480, transparent=False)
        pose(1.0)
        c.frame_camera(vis, direction=(1.4, -1.0, 0.8), up_axis="Z")
        n = 32
        for k in range(n):
            t = k / (n - 1)
            pose(0.5 - 0.5 * math.cos(t * math.tau))
            c.render_to(os.path.join(frames, "f%03d.png" % k))
        pose(0.0)


def main():
    args = c.script_args()
    kind, ident, src, out = args[0], args[1], args[2], args[3]
    fit = None
    if "--fit" in args:
        i = args.index("--fit")
        fit = tuple(float(x) for x in args[i + 1:i + 4])
        args = args[:i] + args[i + 4:]
    opt = {args[i]: args[i + 1] for i in range(4, len(args) - 1, 2)}
    turn = opt.get("--turn", "auto")
    build(kind, ident, src, out, opt.get("--preview"), opt.get("--frames"),
          0.0 if turn == "auto" else float(turn), fit, turn == "auto")


main()
