"""Shared helpers for the vehicle split scripts (split_pickup.py, FATE-95,
and split_vehicle.py, FATE-108): piece finding, part meshes, generated hubs,
convex hulls, anchors and glTF coordinate conversion.
"""
import math

import bmesh
import bpy
from mathutils import Matrix, Vector

def r3(v):
    """Round to 0.1 mm so re-runs and platforms agree on positions."""
    return Vector(tuple(round(x, 4) for x in v))


# ---------------------------------------------------------------- source ----

def bake_source(node):
    """Copy `node`'s mesh with its world transform baked in, then drop every
    object so the scene holds only what the script builds."""
    src = bpy.data.objects[node]
    me = src.data.copy()
    me.name = "source_baked"
    me.transform(src.matrix_world)
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    return me


def components(bm):
    """Connected pieces as lists of faces, in stable face-index order."""
    parent = list(range(len(bm.verts)))

    def find(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for e in bm.edges:
        a, b = find(e.verts[0].index), find(e.verts[1].index)
        if a != b:
            parent[max(a, b)] = min(a, b)
    groups = {}
    for f in bm.faces:
        groups.setdefault(find(f.verts[0].index), []).append(f)
    return [groups[k] for k in sorted(groups)]


def piece_stats(faces):
    """Area-weighted centroid and mean normal, plus the bounds of the piece."""
    area = 0.0
    centroid = Vector()
    normal = Vector()
    for f in faces:
        a = f.calc_area()
        area += a
        centroid += f.calc_center_median() * a
        normal += f.normal * a
    vs = [v.co for f in faces for v in f.verts]
    mn = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
    mx = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
    if area <= 0.0:
        return (mn + mx) / 2, Vector(), mn, mx
    return centroid / area, normal / area, mn, mx


# ---------------------------------------------------------------- wheels ----

def part_mesh(full, labels, name):
    bm = bmesh.new()
    bm.from_mesh(full)
    bm.faces.ensure_lookup_table()
    drop = [f for f in bm.faces if labels[f.index] != name]
    bmesh.ops.delete(bm, geom=drop, context="FACES")
    loose = [v for v in bm.verts if not v.link_faces]
    bmesh.ops.delete(bm, geom=loose, context="VERTS")
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    for mat in full.materials:
        me.materials.append(mat)
    return me


def hub_material():
    m = bpy.data.materials.new("hub_metal")
    if not m.node_tree:
        m.use_nodes = True
    bsdf = m.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = (0.18, 0.18, 0.19, 1.0)
    bsdf.inputs["Metallic"].default_value = 0.7
    bsdf.inputs["Roughness"].default_value = 0.45
    m.diffuse_color = (0.18, 0.18, 0.19, 1.0)
    # A 4x4 flat texture so every material in the file is textured (the
    # renderer's part shader samples base colour from a texture).
    img = bpy.data.images.new("hub_metal", 4, 4)
    img.pixels = [0.18, 0.18, 0.19, 1.0] * 16
    img.pack()
    tex = m.node_tree.nodes.new("ShaderNodeTexImage")
    tex.image = img
    m.node_tree.links.new(tex.outputs["Color"], bsdf.inputs["Base Color"])
    return m


def hub_mesh(name, wheel, side_sign, hc, mat):
    """Brake disc + knuckle: a 16-sided disc just inboard of the wheel, in
    wheel-centred coordinates (spin axis X)."""
    bm = bmesh.new()
    r = wheel["radius"] * hc["radius_frac"]
    bm.loops.layers.uv.new("UVMap")
    bmesh.ops.create_cone(bm, cap_ends=True, segments=16, radius1=r, radius2=r,
                          depth=hc["depth_m"], calc_uvs=True)
    rot = Matrix.Rotation(math.radians(90.0), 4, "Y")
    offset = -side_sign * (wheel["half_width"] + hc["depth_m"] / 2 - hc["inset_m"])
    bmesh.ops.transform(bm, matrix=Matrix.Translation((offset, 0.0, 0.0)) @ rot, verts=bm.verts)
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    me.materials.append(mat)
    return me


def new_object(name, data, parent=None, location=(0.0, 0.0, 0.0)):
    o = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(o)
    o.location = location
    if parent is not None:
        o.parent = parent
    return o


def recentre(me, origin):
    me.transform(Matrix.Translation(-origin))


def pad_thin(points, min_extent=0.04):
    """A flat panel has a zero-volume hull; thicken it to min_extent."""
    if not points:
        return points
    out = list(points)
    for axis in range(3):
        lo = min(p[axis] for p in out)
        hi = max(p[axis] for p in out)
        if hi - lo < min_extent:
            pad = (min_extent - (hi - lo)) / 2
            grown = []
            for p in out:
                a, b = p.copy(), p.copy()
                a[axis] -= pad
                b[axis] += pad
                grown += [a, b]
            out = grown
    return out


def hull_bmesh(points):
    bm = bmesh.new()
    for p in points:
        bm.verts.new(p)
    res = bmesh.ops.convex_hull(bm, input=bm.verts, use_existing_faces=False)
    extra = list(dict.fromkeys(g for g in res["geom_interior"] + res["geom_unused"]
                               if isinstance(g, bmesh.types.BMVert)))
    bmesh.ops.delete(bm, geom=extra, context="VERTS")
    bmesh.ops.triangulate(bm, faces=bm.faces)
    return bm


def make_hull(name, points, max_verts):
    """Convex hull of `points`, decimated and re-hulled until <= max_verts."""
    bm = hull_bmesh(pad_thin(points))
    for _ in range(12):
        if len(bm.verts) <= max_verts:
            break
        me = bpy.data.meshes.new(name + "_tmp")
        bm.to_mesh(me)
        bm.free()
        tmp = new_object(name + "_tmp", me)
        mod = tmp.modifiers.new("dec", "DECIMATE")
        mod.decimate_type = "COLLAPSE"
        mod.ratio = max(0.05, 0.92 * max_verts / len(me.vertices))
        dg = bpy.context.evaluated_depsgraph_get()
        ev = tmp.evaluated_get(dg).to_mesh()
        pts = [v.co.copy() for v in ev.vertices]
        tmp.evaluated_get(dg).to_mesh_clear()
        bpy.data.objects.remove(tmp, do_unlink=True)
        bpy.data.meshes.remove(me)
        bm = hull_bmesh(pts)
    if len(bm.verts) > max_verts:
        raise SystemExit("%s: could not reduce hull to %d verts" % (name, max_verts))
    for v in bm.verts:
        v.co = r3(v.co)
    for f in bm.faces:
        f.smooth = True
    me = bpy.data.meshes.new(name)
    bm.to_mesh(me)
    bm.free()
    return me


def anchor(name, pos, root, x_up=False):
    e = bpy.data.objects.new(name, None)
    e.empty_display_type = "ARROWS"
    e.empty_display_size = 0.2
    bpy.context.scene.collection.objects.link(e)
    e.parent = root
    e.location = r3(pos)
    if x_up:
        # Local X (the hinge axis) points up: a yaw axis.
        e.rotation_euler = (0.0, math.radians(-90.0), 0.0)
    return e


def gltf_vec(v):
    """Blender vehicle space (x right, y forward, z up) -> glTF (x, z, -y)."""
    return (round(v.x, 4), round(v.z, 4), round(-v.y, 4) + 0.0)


def gltf_axis(e):
    x = e.matrix_world.to_3x3() @ Vector((1.0, 0.0, 0.0))
    return tuple(round(a, 4) + 0.0 for a in (x.x, x.z, -x.y))


# ------------------------------------------------------------------ main ----
