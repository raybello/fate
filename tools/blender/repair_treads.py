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
whose centre lies within SLIVER_BAND of a tread's loop outline, across the
tread's width, are deleted; the rollers and frame sit well inside the loop.
Farther in, to SHARD_DEPTH_M, only shards go: thin faces whose longest edge
is over SHARD_ASPECT times their shortest. The same thin flaps also stick out
of the frame blocks' edges anywhere on the parent farther than RING_KEEP_M
from its origin (the slew ring, whose segments are thin too, is kept).
"""
import math
import os
import sys

import bpy
import numpy as np
from mathutils import Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402

THICKNESS_M = 0.06
# Faces of the parent within this of a loop's outline, inside then outside, m.
SLIVER_BAND = (0.2, 0.15)
# Deeper inside the loop, faces this thin are shards of the old tread too.
SHARD_DEPTH_M = 0.45
SHARD_ASPECT = 6.0
RING_KEEP_M = 0.85
STRAIGHT_SEGMENTS = 40
ARC_SEGMENTS = 20
TEXTURE = (512, 64)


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
    """Deletes `parent`'s faces near any tread's loop outline."""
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
            if -SLIVER_BAND[0] <= d <= SLIVER_BAND[1] or (thin and -SHARD_DEPTH_M <= d < 0.0):
                doomed.append(f)
                break
    n = len(doomed)
    bmesh.ops.delete(bm, geom=doomed, context="FACES")
    bm.to_mesh(parent.data)
    bm.free()
    parent.data.update()
    return n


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
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=dst, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )
    print("GLB", dst, os.path.getsize(dst))


main()
