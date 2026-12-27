"""Split a generated pintle-mounted weapon into its moving parts (FATE-49).

    Blender -b --factory-startup --python tools/blender/split_weapon.py -- \
        IN.glb OUT_DIR --id mg_heavy --length 1.25 --pivot 0.36 \
        [--tris 7000] [--tex 512] [--preview]

IN is a GenCraft + TRELLIS.2 model (optimised or raw): one mesh of a gun on
a pintle, a flat base plate, a vertical post and the gun on top. TRELLIS
gives one mesh, so this cuts it by geometry into three nodes, each with its
pivot at the real hinge (owner rule, moving assets):

| Node | Moves | Pivot | Axis |
| --- | --- | --- | --- |
| `base` | fixed to the vehicle's weapon mount | the mount point (origin) | |
| `yoke` | yaws (the post) | the post's axis at the plate top | up (glTF +Y) |
| `gun` | pitches (everything above the hinge) | the post's axis at `--pivot` | right (glTF +X) |

The cut, by face centroid: below the plate's top is `base`; below the hinge
and within the post's radius (x 3) is `yoke`; the rest is `gun` (so an ammo
drum hanging beside the post stays with the gun). The plate top, the post's
axis and its radius are found from horizontal slices; `--pivot` (the hinge
height as a fraction of the model's height) is read off the side view.

The model is turned so the muzzle (the thinner end of the gun's long axis)
faces Fate's forward (-Z in glTF, +Y here), centred on the base plate, and
scaled so its length is `--length` m. Only the base-colour texture is kept
(fate_render::glb draws base colour only and decodes PNG only), resized to
`--tex` px.

Empties: `ANCHOR_mount` (base origin), `ANCHOR_yaw` (X up, the yoke's
hinge), `ANCHOR_pitch` (X right, the gun's hinge), `ANCHOR_muzzle` (the
barrel's tip, on the gun). Hulls: `COL_base`, `COL_yoke`, `COL_gun`, at most
64 vertices, each a child of its part.

Writes OUT_DIR/<id>.glb and OUT_DIR/<id>.ron (the manifest: nodes, pivots,
axes, limits, sizes), and with --preview OUT_DIR/<id>.preview.png.
"""
import math
import os
import sys

import bmesh
import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import gltf_axis, gltf_vec, make_hull, new_object, r3  # noqa: E402

HULL_VERTS = 64
# Pitch limits (data/weapons/mg.ron mounts), degrees.
PITCH_MIN, PITCH_MAX = -10.0, 45.0


def parse():
    a = c.script_args()
    opts = {"--tris": "7000", "--tex": "512", "--length": "1.2", "--pivot": "0.5", "--id": None}
    pos, flags = [], set()
    it = iter(a)
    for x in it:
        if x == "--preview":
            flags.add(x)
        elif x in opts:
            opts[x] = next(it)
        else:
            pos.append(x)
    if len(pos) != 2 or opts["--id"] is None:
        raise SystemExit(__doc__)
    return pos[0], pos[1], opts, flags


def joined_mesh():
    obs = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for o in obs:
        o.select_set(True)
    bpy.context.view_layer.objects.active = obs[0]
    if len(obs) > 1:
        bpy.ops.object.join()
    ob = bpy.context.view_layer.objects.active
    ob.parent = None
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    return ob


def orient(ob, length):
    """Base centred at the origin, muzzle along +Y, length along Y."""
    vs = [v.co.copy() for v in ob.data.vertices]
    lo_z = min(v.z for v in vs)
    h = max(v.z for v in vs) - lo_z
    base = [v for v in vs if v.z < lo_z + 0.15 * h]
    bc = Vector((sum(v.x for v in base) / len(base), sum(v.y for v in base) / len(base), lo_z))
    up = [v for v in vs if v.z > lo_z + 0.55 * h]
    cx = sum(v.x for v in up) / len(up)
    cy = sum(v.y for v in up) / len(up)
    sxx = sum((v.x - cx) ** 2 for v in up)
    syy = sum((v.y - cy) ** 2 for v in up)
    sxy = sum((v.x - cx) * (v.y - cy) for v in up)
    ang = 0.5 * math.atan2(2 * sxy, sxx - syy)
    axis = Vector((math.cos(ang), math.sin(ang), 0.0))
    perp = Vector((-axis.y, axis.x, 0.0))
    proj = [((v - Vector((cx, cy, 0))).dot(axis), v) for v in up]
    pmin = min(p for p, _ in proj)
    pmax = max(p for p, _ in proj)

    def spread(sel):
        ps = [v.dot(perp) for _, v in sel] + [0]
        zs = [v.z for _, v in sel] + [0]
        return (max(ps) - min(ps)) + (max(zs) - min(zs))

    lo_end = [x for x in proj if x[0] < pmin + 0.15 * (pmax - pmin)]
    hi_end = [x for x in proj if x[0] > pmax - 0.15 * (pmax - pmin)]
    muzzle = axis if spread(hi_end) < spread(lo_end) else -axis
    yaw = math.atan2(muzzle.x, muzzle.y)
    ob.data.transform(Matrix.Rotation(yaw, 4, "Z") @ Matrix.Translation(-bc))
    ys = [v.co.y for v in ob.data.vertices]
    k = length / (max(ys) - min(ys))
    ob.data.transform(Matrix.Scale(k, 4))
    ob.data.update()
    return k


def decimate(ob, tris):
    n = c.tri_count(ob)
    if n > tris:
        mod = ob.modifiers.new("dec", "DECIMATE")
        mod.decimate_type = "COLLAPSE"
        mod.ratio = tris / n
        mod.use_collapse_triangulate = True
        bpy.context.view_layer.objects.active = ob
        bpy.ops.object.modifier_apply(modifier=mod.name)
    tri = ob.modifiers.new("tri", "TRIANGULATE")
    bpy.context.view_layer.objects.active = ob
    bpy.ops.object.modifier_apply(modifier=tri.name)


def base_colour_only(ob, tex):
    """Keep the base-colour image (resized); drop metal/roughness and normals."""
    for slot in ob.material_slots:
        m = slot.material
        if m is None or not m.use_nodes:
            continue
        nt = m.node_tree
        bsdf = next((n for n in nt.nodes if n.type == "BSDF_PRINCIPLED"), None)
        if bsdf is None:
            continue
        keep = None
        link = bsdf.inputs["Base Color"].links
        if link and link[0].from_node.type == "TEX_IMAGE":
            keep = link[0].from_node
        # Node wrappers are not identity-stable: compare by name.
        keep_name = keep.name if keep is not None else None
        for n in list(nt.nodes):
            if n.type == "TEX_IMAGE" and n.name != keep_name:
                nt.nodes.remove(n)
            elif n.type in {"NORMAL_MAP", "SEPARATE_COLOR", "SEPARATE_RGB"}:
                nt.nodes.remove(n)
        bsdf.inputs["Metallic"].default_value = 0.6
        bsdf.inputs["Roughness"].default_value = 0.55
        if keep is not None and keep.image is not None:
            img = keep.image
            if max(img.size) > tex:
                img.scale(tex, tex)
            img.file_format = "PNG"


def slices(vs, z0, z1, dz=0.01):
    out = []
    z = z0
    while z < z1:
        sel = [v for v in vs if z <= v.z < z + dz]
        if len(sel) >= 6:
            w = max(max(v.x for v in sel) - min(v.x for v in sel),
                    max(v.y for v in sel) - min(v.y for v in sel))
            out.append((z, w, sel))
        z += dz
    return out


def find_post(vs, pivot_z):
    """Plate top, post axis (x, y) and post radius, from horizontal slices."""
    sl = slices(vs, 0.0, pivot_z)
    narrow = min(w for _, w, _ in sl)
    plate_top = next(z for z, w, _ in sl if w <= 1.6 * narrow)
    band = [v for v in vs if plate_top + 0.01 <= v.z < plate_top + 0.05]
    ax = sum(v.x for v in band) / len(band)
    ay = sum(v.y for v in band) / len(band)
    r = max(math.hypot(v.x - ax, v.y - ay) for v in band)
    return plate_top, Vector((ax, ay, 0.0)), r


def part_object(src, keep_faces, name, origin):
    me = src.data.copy()
    me.name = name
    bm = bmesh.new()
    bm.from_mesh(me)
    bm.faces.ensure_lookup_table()
    drop = [f for f in bm.faces if f.index not in keep_faces]
    bmesh.ops.delete(bm, geom=drop, context="FACES")
    loose = [v for v in bm.verts if not v.link_faces]
    bmesh.ops.delete(bm, geom=loose, context="VERTS")
    bm.to_mesh(me)
    bm.free()
    me.transform(Matrix.Translation(-origin))
    return new_object(name, me, location=origin)


def parent_keep(child, parent):
    w = child.matrix_world.copy()
    child.parent = parent
    child.matrix_parent_inverse = parent.matrix_world.inverted()
    child.matrix_world = w


def empty(name, world_pos, parent, x_up=False):
    e = bpy.data.objects.new(name, None)
    e.empty_display_type = "ARROWS"
    e.empty_display_size = 0.1
    bpy.context.scene.collection.objects.link(e)
    e.location = r3(world_pos)
    if x_up:
        e.rotation_euler = (0.0, math.radians(-90.0), 0.0)
    bpy.context.view_layer.update()
    parent_keep(e, parent)
    return e


def hull_for(name, part, parent):
    pts = [part.matrix_world @ v.co for v in part.data.vertices]
    me = make_hull(name, pts, HULL_VERTS)
    o = new_object(name, me)
    bpy.context.view_layer.update()
    parent_keep(o, parent)
    return o, len(me.vertices)


def main():
    src, out_dir, o, flags = parse()
    wid = o["--id"]
    length = float(o["--length"])
    pivot_frac = float(o["--pivot"])
    c.reset_scene()
    c.import_glb(src)
    ob = joined_mesh()
    orient(ob, length)
    decimate(ob, int(o["--tris"]))
    base_colour_only(ob, int(o["--tex"]))
    vs = [v.co.copy() for v in ob.data.vertices]
    height = max(v.z for v in vs)
    pivot_z = pivot_frac * height
    plate_top, axis, r = find_post(vs, pivot_z)
    yoke_r = max(3.0 * r, 0.04)
    labels = {"base": set(), "yoke": set(), "gun": set()}
    for f in ob.data.polygons:
        cen = f.center
        radial = math.hypot(cen.x - axis.x, cen.y - axis.y)
        if cen.z < plate_top:
            labels["base"].add(f.index)
        elif cen.z < pivot_z and radial <= yoke_r:
            labels["yoke"].add(f.index)
        else:
            labels["gun"].add(f.index)
    yaw_at = Vector((axis.x, axis.y, plate_top))
    pitch_at = Vector((axis.x, axis.y, pivot_z))
    base = part_object(ob, labels["base"], "base", Vector((0.0, 0.0, 0.0)))
    yoke = part_object(ob, labels["yoke"], "yoke", yaw_at)
    gun = part_object(ob, labels["gun"], "gun", pitch_at)
    bpy.data.objects.remove(ob, do_unlink=True)
    bpy.context.view_layer.update()
    parent_keep(yoke, base)
    parent_keep(gun, yoke)
    # The muzzle: the centre of the gun's front 2 cm.
    gv = [gun.matrix_world @ v.co for v in gun.data.vertices]
    ymax = max(v.y for v in gv)
    tip = [v for v in gv if v.y > ymax - 0.02]
    muzzle = Vector((sum(v.x for v in tip) / len(tip), ymax, sum(v.z for v in tip) / len(tip)))
    a_mount = empty("ANCHOR_mount", Vector((0.0, 0.0, 0.0)), base)
    a_yaw = empty("ANCHOR_yaw", yaw_at, base, x_up=True)
    a_pitch = empty("ANCHOR_pitch", pitch_at, yoke)
    a_muzzle = empty("ANCHOR_muzzle", muzzle, gun)
    hulls = []
    for name, part in [("COL_base", base), ("COL_yoke", yoke), ("COL_gun", gun)]:
        h, n = hull_for(name, part, part)
        hulls.append((name, part.name, n))
    bpy.context.view_layer.update()

    os.makedirs(out_dir, exist_ok=True)
    glb = os.path.join(out_dir, wid + ".glb")
    bpy.ops.export_scene.gltf(
        filepath=glb,
        export_format="GLB",
        export_yup=True,
        export_apply=True,
        export_image_format="AUTO",
        export_animations=False,
        export_extras=False,
    )
    tris = {p.name: c.tri_count(p) for p in (base, yoke, gun)}
    size = os.path.getsize(glb)
    rel = lambda e: gltf_vec(e.matrix_world.translation)  # noqa: E731
    lines = [
        "// Generated by tools/blender/split_weapon.py. Do not edit.",
        "// Positions and axes are glTF weapon space: metres, +Y up, the muzzle",
        "// towards -Z, origin at the mount point on the base plate's underside.",
        "// Source: generated (GenCraft + TRELLIS.2); see %s.prompt.md." % wid,
        "(",
        "    version: 1,",
        '    id: "%s",' % wid,
        '    glb: "assets/weapons/%s/%s.glb",' % (wid, wid),
        "    length_m: %.3f," % length,
        "    height_m: %.3f," % height,
        "    triangles: %d," % sum(tris.values()),
        "    bytes: %d," % size,
        "    parts: [",
        '        (node: "base", parent: None, pivot: %s, axis: None, limits_deg: None, triangles: %d),'
        % (gltf_vec(base.matrix_world.translation), tris["base"]),
        '        (node: "yoke", parent: Some("base"), pivot: %s, axis: Some(%s), limits_deg: None, triangles: %d),'
        % (gltf_vec(yaw_at), gltf_axis(a_yaw), tris["yoke"]),
        '        (node: "gun", parent: Some("yoke"), pivot: %s, axis: Some(%s), limits_deg: Some((%.1f, %.1f)), triangles: %d),'
        % (gltf_vec(pitch_at), gltf_axis(a_pitch), PITCH_MIN, PITCH_MAX, tris["gun"]),
        "    ],",
        "    anchors: [",
    ]
    for e in (a_mount, a_yaw, a_pitch, a_muzzle):
        lines.append('        (node: "%s", parent: "%s", pos: %s, x_axis: %s),'
                     % (e.name, e.parent.name, rel(e), gltf_axis(e)))
    lines.append("    ],")
    lines.append("    hulls: [")
    for name, part, n in hulls:
        lines.append('        (node: "%s", part: "%s", verts: %d),' % (name, part, n))
    lines += ["    ],", ")", ""]
    with open(os.path.join(out_dir, wid + ".ron"), "w") as f:
        f.write("\n".join(lines))
    print("SPLIT %s tris %s plate_top %.3f post r %.3f pivot %.3f muzzle %s size %.0f KB"
          % (wid, tris, plate_top, r, pivot_z, tuple(round(x, 3) for x in muzzle), size / 1024))

    if "--preview" in flags:
        for h in [x for x in bpy.data.objects if x.name.startswith("COL_") or x.name.startswith("ANCHOR_")]:
            h.hide_render = True
        c.setup_render(1024, transparent=True)
        meshes = [base, yoke, gun]
        c.frame_camera(meshes, direction=(1.0, 1.1, 0.6))
        c.render_to(os.path.join(out_dir, wid + ".preview.png"))


main()
