"""Replace a tracked machine's tread meshes with closed belts (FATE-135).

    Blender -b --factory-startup --python tools/blender/repair_treads.py -- \
        <in.glb> <out.glb> <tread node> [<tread node> ...]

The excavator's tracks were split from the undercarriage by distance from
the centre line (assemble_excavator.py), which left each `track_*` node a
shell of slivers rather than a belt. This rebuilds each named tread node's
mesh as a closed stadium band fitted to its old bounds, in the node's own
space (Blender: x right, y forward, z up):

- the loop lies in the y-z plane: end radius r = half the height, straight
  runs of half-length L = half the length minus r, about the bounds' centre;
- the band is THICKNESS_M thick inward from that outline, with its outer
  and inner faces and both edges, and as wide as the mean of the named
  nodes' widths (the old slivers differ side to side), centred on each;
- `u` runs along the loop in metres over its perimeter P = 4L + 2*pi*r
  (0 to 1), forward along the bottom run first, up the front, back along
  the top and down the rear: the same direction and units as the lit
  shader's loop coordinate s / P (crates/render/src/shaders/lit.wgsl,
  fs_tread), so a UV offset of scroll / P moves the texture with the
  procedural grooves. `v` runs across the width, 0 to 1.

Each band gets one material: a plain worn-steel texture generated here (the
links come from the shader's grooves at data's pitch). The nodes keep their
names, parents and transforms (the pivots), and every other node, ANCHOR_
empty and COL_ box is left as it was.

The split also left slivers of the old tread in the tread nodes' parent mesh
(the undercarriage frame), and the parent is what the game draws. Its faces
whose centre lies inside a tread's loop outline or within SLIVER_OUT_M
outside it, across the tread's width, are deleted: the old tread's slivers
and the generated model's own rollers and frame blocks there, which the
running gear below replaces. Thin flaps (faces whose longest edge is over
SHARD_ASPECT times their shortest) also stick out of the frame blocks' edges
anywhere on the parent farther than RING_KEEP_M from its origin; they go
too (the slew ring, whose segments are thin too, is kept).

Inside each loop goes the running gear (FATE-135 follow-up), sized from the
loop: end radius R, half run H and the belt's inner radius Ri = R - THICKNESS_M.

- A track frame: a side plate's chamfered profile, extruded across the
  middle of the belt, between the idler and the sprocket and between the
  road wheels and the top rollers. It does not move, so it is joined into
  the parent mesh.
- ROAD_WHEELS road wheels along the bottom run, an idler at the front, a
  toothed drive sprocket at the rear (a tooth every TOOTH_PITCH_M, the
  shoes' pitch in data/excavator.ron, around its pitch circle) and
  TOP_ROLLERS top rollers. Each is its own node, a child of the parent, with
  its origin on its axle (the tread's x axis): `wheel_<tread>_<k>` from the
  rear, `idler_<side>`, `sprocket_<side>`, `roller_<side>_<k>` from the
  rear, where <side> is the tread's name after its last `_`. Each wheel's
  rim touches the belt's inner face, so the client's spin, angle = track
  distance / the wheel's largest radius, rolls it with the shoes.

Their caps share a generated wheel face (rim, lightening holes, hub and
bolts), so a turning wheel reads as one.
"""
import math
import os
import sys

import bpy
import numpy as np
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402

THICKNESS_M = 0.06
# Faces of the parent inside a loop's outline or within this outside it, m.
SLIVER_OUT_M = 0.15
# Faces this thin are the old tread's flaps.
SHARD_ASPECT = 6.0
RING_KEEP_M = 0.85
STRAIGHT_SEGMENTS = 40
ARC_SEGMENTS = 20
TEXTURE = (512, 64)
# The running gear, as fractions of the belt's inner radius Ri unless noted.
ROAD_WHEELS = 6
ROAD_WHEEL_R = 0.37
TOP_ROLLERS = 2
TOP_ROLLER_R = 0.19
# The idler and the sprocket's tooth tips sit this far inside, and past,
# the belt's inner face (the tips engage the shoes), m.
IDLER_GAP_M = 0.005
SPROCKET_TIP_M = 0.03
SPROCKET_ROOT = 0.74
# The shoes' pitch in data/excavator.ron (treads.pitch_m), m.
TOOTH_PITCH_M = 0.2
# Widths, as fractions of the belt's width.
FRAME_W = 0.5
ROAD_WHEEL_W = 0.72
IDLER_W = 0.55
SPROCKET_W = 0.4
TOP_ROLLER_W = 0.34
# The frame plate's bottom and top over Ri (it sits between the road wheels'
# tops and the top rollers' bottoms).
FRAME_Z = (-0.2, 0.58)
CLEAR_M = 0.02
WHEEL_SEGMENTS = 24
IDLER_SEGMENTS = 32
ROLLER_SEGMENTS = 16
WHEEL_FACE = 128


def loop_points(half_run, r):
    """Points (y, z, s) around the stadium: forward along the bottom run
    first (Blender +y is forward), up the front arc, back along the top,
    down the rear. s is the distance along the loop."""
    pts = []
    s = 0.0
    def add(y, z):
        nonlocal s
        if pts:
            py, pz, _ = pts[-1]
            s += math.hypot(y - py, z - pz)
        pts.append((y, z, s))
    for k in range(STRAIGHT_SEGMENTS):
        add(-half_run + 2.0 * half_run * k / STRAIGHT_SEGMENTS, -r)
    for k in range(ARC_SEGMENTS):
        th = -0.5 * math.pi + math.pi * k / ARC_SEGMENTS
        add(half_run + r * math.cos(th), r * math.sin(th))
    for k in range(STRAIGHT_SEGMENTS):
        add(half_run - 2.0 * half_run * k / STRAIGHT_SEGMENTS, r)
    for k in range(ARC_SEGMENTS):
        th = 0.5 * math.pi + math.pi * k / ARC_SEGMENTS
        add(-half_run + r * math.cos(th), r * math.sin(th))
    return pts


def steel_texture(name):
    """A worn-steel texture, deterministic: grey with fine grain and rust
    spots, and darker strips along both edges where the link chains run.
    The shoes themselves (joints and grouser ridges) are drawn by the lit
    shader at data's pitch."""
    w, h = TEXTURE
    rng = np.random.default_rng(135)
    grain = 0.30 + 0.035 * rng.standard_normal((h, w))
    rust = np.clip(rng.standard_normal((h, w)) * 0.5 - 0.8, 0.0, 1.0)
    v = (np.arange(h) + 0.5) / h
    edge = 1.0 - 0.35 * (np.clip(1.0 - np.minimum(v, 1.0 - v) / 0.12, 0.0, 1.0))[:, None]
    grey = np.clip(grain * edge, 0.0, 1.0)
    rgb = np.stack([grey + 0.20 * rust, grey + 0.06 * rust, grey - 0.04 * rust], axis=-1)
    rgba = np.concatenate([np.clip(rgb, 0.0, 1.0), np.ones((h, w, 1))], axis=-1)
    img = bpy.data.images.new(name, w, h)
    img.pixels = rgba.astype(np.float32).ravel()
    img.file_format = "JPEG"
    img.pack()
    return img


def belt_material(name):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    bsdf = m.node_tree.nodes["Principled BSDF"]
    tex = m.node_tree.nodes.new("ShaderNodeTexImage")
    tex.image = steel_texture(name + "_steel")
    m.node_tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
    bsdf.inputs["Roughness"].default_value = 0.8
    bsdf.inputs["Metallic"].default_value = 0.6
    return m


def belt_mesh(name, lo, hi, width):
    """The closed band fitted to the local bounds lo..hi, `width` across."""
    size = hi - lo
    centre = (lo + hi) * 0.5
    r = 0.5 * size.z
    half_run = max(0.5 * size.y - r, 0.0)
    pts = loop_points(half_run, r)
    perimeter = pts[-1][2] + math.hypot(pts[0][0] - pts[-1][0], pts[0][1] - pts[-1][1])
    half_w = 0.5 * width
    n = len(pts)
    verts, faces, uvs = [], [], []
    # Rings of four vertices per loop point: outer left, outer right,
    # inner right, inner left.
    for y, z, _ in pts:
        # The outline's outward normal: up or down on the straight runs,
        # away from the arc's centre on the ends.
        if abs(y) <= half_run + 1e-6:
            ny, nz = 0.0, math.copysign(1.0, z)
        else:
            cy = math.copysign(half_run, y)
            ny, nz = (y - cy) / r, z / r
        for x, inset in ((-half_w, 0.0), (half_w, 0.0), (half_w, THICKNESS_M), (-half_w, THICKNESS_M)):
            verts.append(Vector((centre.x + x, centre.y + y - ny * inset, centre.z + z - nz * inset)))
    for k in range(n):
        a, b = 4 * k, 4 * ((k + 1) % n)
        # Outer, right edge, inner, left edge.
        for (i, j) in ((0, 1), (1, 2), (2, 3), (3, 0)):
            faces.append((a + i, b + i, b + j, a + j))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata([tuple(v) for v in verts], [], faces)
    mesh.update()
    uv = mesh.uv_layers.new(name="UVMap")
    for poly, f in zip(mesh.polygons, faces):
        for li, vi in zip(poly.loop_indices, f):
            k = vi // 4
            corner = vi % 4
            s = pts[k][2]
            # The closing segment ends at the perimeter, not at 0.
            if k == 0 and any(v // 4 == n - 1 for v in f):
                s = perimeter
            v = {0: 0.0, 1: 1.0, 2: 1.0, 3: 0.0}[corner]
            uv.data[li].uv = (s / perimeter, v)
    return mesh, perimeter, r, half_run


def outline_distance(y, z, half_run, r):
    """Signed distance from (y, z) to the stadium outline (> 0 outside)."""
    dy = max(abs(y) - half_run, 0.0)
    return math.hypot(dy, z) - r


def strip_slivers(parent, treads):
    """Deletes `parent`'s faces near or inside any tread's loop outline,
    across its width, and its thin flaps elsewhere."""
    import bmesh
    bm = bmesh.new()
    bm.from_mesh(parent.data)
    doomed = []
    for f in bm.faces:
        cw = parent.matrix_world @ f.calc_center_median()
        local = f.calc_center_median()
        edges = [e.calc_length() for e in f.edges]
        thin = max(edges) > SHARD_ASPECT * max(min(edges), 1e-5)
        if thin and math.hypot(local.x, local.y) > RING_KEEP_M:
            doomed.append(f)
            continue
        for obj, lo, hi in treads:
            p = obj.matrix_world.inverted() @ cw
            centre = (lo + hi) * 0.5
            size = hi - lo
            r = 0.5 * size.z
            half_run = max(0.5 * size.y - r, 0.0)
            if abs(p.x - centre.x) > 0.5 * size.x + 0.05:
                continue
            d = outline_distance(p.y - centre.y, p.z - centre.z, half_run, r)
            if d <= SLIVER_OUT_M:
                doomed.append(f)
                break
    n = len(doomed)
    bmesh.ops.delete(bm, geom=doomed, context="FACES")
    bm.to_mesh(parent.data)
    bm.free()
    parent.data.update()
    return n


def wheel_face_texture():
    """A road wheel's face, deterministic, in the cap's planar UVs (the
    centre at 0.5, 0.5, the rim at the edge): a dark tyre-steel rim, a disc
    with five lightening holes, a raised hub and its bolts."""
    n = WHEEL_FACE
    yy, xx = np.mgrid[0:n, 0:n]
    x = (xx + 0.5) / n * 2.0 - 1.0
    y = (yy + 0.5) / n * 2.0 - 1.0
    rr = np.hypot(x, y)
    th = np.arctan2(y, x)
    rng = np.random.default_rng(1351)
    g = 0.34 + 0.03 * rng.standard_normal((n, n))
    g = np.where(rr > 0.86, 0.16, g)
    g = np.where((rr > 0.80) & (rr <= 0.86), 0.24, g)
    for k in range(5):
        a = 2.0 * math.pi * k / 5
        hx, hy = 0.52 * math.cos(a), 0.52 * math.sin(a)
        g = np.where(np.hypot(x - hx, y - hy) < 0.15, 0.06, g)
    g = np.where(rr < 0.30, 0.46, g)
    g = np.where((rr >= 0.30) & (rr < 0.34), 0.20, g)
    for k in range(6):
        a = 2.0 * math.pi * k / 6 + 0.3
        g = np.where(np.hypot(x - 0.2 * math.cos(a), y - 0.2 * math.sin(a)) < 0.04, 0.12, g)
    g = np.clip(g, 0.0, 1.0)
    rgb = np.stack([g * 1.02, g, g * 0.96], axis=-1)
    rgba = np.concatenate([np.clip(rgb, 0.0, 1.0), np.ones((n, n, 1))], axis=-1)
    img = bpy.data.images.new("wheel_face", n, n)
    img.pixels = rgba.astype(np.float32).ravel()
    img.file_format = "JPEG"
    img.pack()
    del th
    return img


def plain_material(name, rgb, roughness, metallic, image=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    bsdf = m.node_tree.nodes["Principled BSDF"]
    bsdf.inputs["Base Color"].default_value = (rgb[0], rgb[1], rgb[2], 1.0)
    if image is not None:
        tex = m.node_tree.nodes.new("ShaderNodeTexImage")
        tex.image = image
        m.node_tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
    bsdf.inputs["Roughness"].default_value = roughness
    bsdf.inputs["Metallic"].default_value = metallic
    return m


def prism_mesh(name, outline, half_w, uv_radius):
    """`outline` (y, z) points, counter-clockwise and star-shaped about the
    origin, extruded from x = -half_w to half_w: the sides, and both caps
    fanned from the centre. The caps' UVs are planar, (y, z) / uv_radius
    about the centre; the sides' run along the outline."""
    n = len(outline)
    verts = [(x, y, z) for x in (-half_w, half_w) for y, z in outline]
    verts += [(-half_w, 0.0, 0.0), (half_w, 0.0, 0.0)]
    c0, c1 = 2 * n, 2 * n + 1
    faces, uvs = [], []
    lengths = [0.0]
    for k in range(n):
        (ay, az), (by, bz) = outline[k], outline[(k + 1) % n]
        lengths.append(lengths[-1] + math.hypot(by - ay, bz - az))
    total = lengths[-1]
    for k in range(n):
        j = (k + 1) % n
        faces.append((k, j, n + j, n + k))
        u0, u1 = lengths[k] / total, lengths[k + 1] / total
        uvs.append(((u0, 0.0), (u1, 0.0), (u1, 1.0), (u0, 1.0)))
    def cap_uv(i):
        y, z = outline[i % n]
        return (0.5 + 0.5 * y / uv_radius, 0.5 + 0.5 * z / uv_radius)
    for k in range(n):
        j = (k + 1) % n
        # -x cap faces -x, +x cap faces +x.
        faces.append((c0, j, k))
        uvs.append(((0.5, 0.5), cap_uv(j), cap_uv(k)))
        faces.append((c1, n + k, n + j))
        uvs.append(((0.5, 0.5), cap_uv(k), cap_uv(j)))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    layer = mesh.uv_layers.new(name="UVMap")
    for poly, uv in zip(mesh.polygons, uvs):
        for li, t in zip(poly.loop_indices, uv):
            layer.data[li].uv = t
    for poly in mesh.polygons:
        poly.use_smooth = False
    return mesh


def disc(r, segments):
    return [(r * math.cos(2.0 * math.pi * k / segments), r * math.sin(2.0 * math.pi * k / segments))
            for k in range(segments)]


def toothed(tip, root, teeth):
    """A sprocket's outline: per tooth, root, flank up, tip, flank down."""
    pts = []
    for k in range(teeth):
        a = 2.0 * math.pi * k / teeth
        step = 2.0 * math.pi / teeth
        for f, r in ((0.0, root), (0.22, root), (0.36, tip), (0.64, tip), (0.78, root)):
            pts.append((r * math.cos(a + f * step), r * math.sin(a + f * step)))
    return pts


def running_gear(obj, lo, hi, width, mats):
    """The frame (one mesh in the tread's space, to join into the parent)
    and the wheel nodes for one tread; returns the frame's objects (the
    plate and the top rollers' brackets) and a list of (node, largest
    radius, triangles)."""
    parent = obj.parent
    side = obj.name.rsplit("_", 1)[-1]
    size = hi - lo
    centre = (lo + hi) * 0.5
    r = 0.5 * size.z
    half_run = max(0.5 * size.y - r, 0.0)
    ri = r - THICKNESS_M
    to_parent = parent.matrix_world.inverted() @ obj.matrix_world
    made = []

    def node(name, outline, w, mat, y, z):
        rad = max(math.hypot(a, b) for a, b in outline)
        mesh = prism_mesh(name, outline, 0.5 * w * width, rad)
        mesh.materials.append(mat)
        o = bpy.data.objects.new(name, mesh)
        bpy.context.scene.collection.objects.link(o)
        o.parent = parent
        o.matrix_parent_inverse.identity()
        o.matrix_basis = to_parent @ Matrix.Translation(Vector((centre.x, centre.y + y, centre.z + z)))
        made.append((o, rad, c.tri_count(o)))

    # Road wheels, rear to front, clear of the sprocket and the idler.
    rw = ROAD_WHEEL_R * ri
    wz = -ri + rw + IDLER_GAP_M
    reach = ri + rw + CLEAR_M
    span = half_run - math.sqrt(max(reach * reach - wz * wz, 0.0))
    for k in range(ROAD_WHEELS):
        y = -span + 2.0 * span * k / max(ROAD_WHEELS - 1, 1)
        node("wheel_%s_%d" % (obj.name, k), disc(rw, WHEEL_SEGMENTS), ROAD_WHEEL_W, mats["wheel"], y, wz)
    # The idler at the front, the sprocket at the rear.
    node("idler_%s" % side, disc(ri - IDLER_GAP_M, IDLER_SEGMENTS), IDLER_W, mats["wheel"], half_run, 0.0)
    tip = ri + SPROCKET_TIP_M
    teeth = max(round(2.0 * math.pi * tip / TOOTH_PITCH_M), 6)
    node("sprocket_%s" % side, toothed(tip, SPROCKET_ROOT * ri, teeth), SPROCKET_W, mats["wheel"],
         -half_run, 0.0)
    # Top rollers, rear to front, over the frame.
    tr = TOP_ROLLER_R * ri
    tz = ri - tr - IDLER_GAP_M
    for k in range(TOP_ROLLERS):
        y = (-0.35 + 0.7 * k / max(TOP_ROLLERS - 1, 1)) * half_run
        node("roller_%s_%d" % (side, k), disc(tr, ROLLER_SEGMENTS), TOP_ROLLER_W, mats["wheel"], y, tz)

    # The frame: a side plate, chamfered below, from the sprocket to the
    # idler, between the road wheels' tops and the rollers' bottoms.
    end = half_run - ri - CLEAR_M
    zb = max(FRAME_Z[0] * ri, wz + rw + CLEAR_M)
    zt = min(FRAME_Z[1] * ri, tz - tr - CLEAR_M)
    ch = 0.5 * (zt - zb)
    outline = [(-end, zb + ch), (-end + ch, zb), (end - ch, zb), (end, zb + ch), (end, zt), (-end, zt)]
    mesh = prism_mesh("track_frame_" + side, outline, 0.5 * FRAME_W * width, max(end, zt))
    mesh.materials.append(mats["frame"])
    frame = bpy.data.objects.new("track_frame_" + side, mesh)
    bpy.context.scene.collection.objects.link(frame)
    frame.matrix_world = obj.matrix_world @ Matrix.Translation(centre)
    statics = [frame]
    # Each top roller's bracket: a post either side of it, from the plate's
    # top up to its axle.
    fw = 0.5 * FRAME_W * width
    rw_half = 0.5 * TOP_ROLLER_W * width
    post_w = 0.5 * (fw - rw_half - CLEAR_M)
    for o, _, _ in made:
        if not o.name.startswith("roller_"):
            continue
        local = to_parent.inverted() @ o.matrix_basis.translation - centre
        for sx in (-1.0, 1.0):
            outline = [(-0.6 * tr, zt), (0.6 * tr, zt), (0.6 * tr, tz), (-0.6 * tr, tz)]
            # About the post's own middle, so the cap fan is star-shaped.
            zm = 0.5 * (zt + tz)
            outline = [(y, z - zm) for y, z in outline]
            post = bpy.data.objects.new("bracket", prism_mesh("bracket", outline, post_w, tr))
            post.data.materials.append(mats["frame"])
            bpy.context.scene.collection.objects.link(post)
            x = sx * (rw_half + CLEAR_M + post_w)
            post.matrix_world = obj.matrix_world @ Matrix.Translation(centre + Vector((x, local.y, zm)))
            statics.append(post)
    return statics, made, (r, half_run, ri, teeth)


def join_into(parent, objs):
    with bpy.context.temp_override(active_object=parent, object=parent,
                                   selected_objects=[parent] + objs,
                                   selected_editable_objects=[parent] + objs):
        bpy.ops.object.join()


def main():
    args = c.script_args()
    src, dst, nodes = args[0], args[1], args[2:]
    c.reset_scene()
    c.import_glb(src)
    bounds = {}
    for name in nodes:
        obj = bpy.data.objects.get(name)
        if obj is None or obj.type != "MESH":
            raise SystemExit("no mesh node %s" % name)
        lo = Vector([min(v.co[i] for v in obj.data.vertices) for i in range(3)])
        hi = Vector([max(v.co[i] for v in obj.data.vertices) for i in range(3)])
        bounds[name] = (obj, lo, hi)
    width = sum((hi.x - lo.x) for _, lo, hi in bounds.values()) / len(bounds)
    parents = {obj.parent for obj, _, _ in bounds.values() if obj.parent is not None}
    for parent in parents:
        if parent.type == "MESH":
            before = c.tri_count(parent)
            n = strip_slivers(parent, list(bounds.values()))
            print("SLIVERS %s: %d faces deleted, %d -> %d tris" % (parent.name, n, before, c.tri_count(parent)))
    for name in nodes:
        obj, lo, hi = bounds[name]
        old = obj.data
        mesh, perimeter, r, half_run = belt_mesh(name, lo, hi, width)
        mesh.materials.append(belt_material(name + "_belt"))
        obj.data = mesh
        bpy.data.meshes.remove(old)
        mesh.name = name
        print("BELT %s: %d tris, perimeter %.3f m, end radius %.3f m, half run %.3f m, width %.3f m"
              % (name, c.tri_count(obj), perimeter, r, half_run, width))
    mats = {
        "wheel": plain_material("running_gear_steel", (0.3, 0.3, 0.3), 0.7, 0.6, wheel_face_texture()),
        "frame": plain_material("track_frame_paint", (0.38, 0.27, 0.05), 0.75, 0.2),
    }
    frames = {}
    for name in nodes:
        obj, lo, hi = bounds[name]
        statics, made, (r, half_run, ri, teeth) = running_gear(obj, lo, hi, width, mats)
        frames.setdefault(obj.parent, []).extend(statics)
        bpy.context.view_layer.update()
        print("FRAME %s: %d tris with its roller brackets; belt inner radius %.3f m, %d sprocket teeth"
              % (statics[0].name, sum(c.tri_count(o) for o in statics), ri, teeth))
        for o, rad, t in made:
            p = o.matrix_world.translation
            print("WHEEL %s: radius %.3f m, %d tris, axle (%.3f, %.3f, %.3f)" % (o.name, rad, t, p.x, p.y, p.z))
    for parent, objs in frames.items():
        join_into(parent, objs)
        print("PARENT %s: %d tris with the frames" % (parent.name, c.tri_count(parent)))
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=dst, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )
    print("GLB", dst, os.path.getsize(dst))


main()
