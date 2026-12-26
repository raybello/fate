"""Split one vehicle from the pack into a game-ready, part-level glb.

    Blender -b --factory-startup --python tools/blender/split_pickup.py -- \
        assets/source/source_engine_vehicles.glb tools/blender/pickup.json \
        assets/vehicles/pickup

Writes <out>/<name>.glb (+Y up, textures packed) and <out>/<name>.ron, the
asset manifest that `fate-tools asset-check` and the sim loader read. <name>
is the config file's name (pickup.json -> pickup). Run from the repo root so
the manifest's glb path is repo-relative.

Pipeline (see docs/specs/asset-pipeline.md):
1. Bake the source node's world transform into its mesh (pack units, Z-up).
2. Find the four wheels: connected pieces that lie wholly inside a cylinder
   around each wheel guess from the config. Refine centres from their bounds.
3. Move to vehicle space: origin on the ground midway between the axles,
   forward +Y (Blender) which the exporter turns into -Z (glTF), right +X,
   scaled to `length_m`.
4. Label every remaining connected piece by its centroid and mean normal
   (hood, roof, doors, front fenders, bed, else frame).
5. Generate a hub (brake disc and knuckle) for each wheel; the pack has none.
6. Build COL_* convex hulls (<= hull_max_verts each, <= hull_max_count total)
   and ANCHOR_* empties whose local X is the joint's hinge axis.

The source mesh is a polygon soup (hundreds of loose pieces), so panels are
split at piece boundaries; nothing is cut.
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

CORNERS = ("fl", "fr", "rl", "rr")


def r3(v):
    """Round to 0.1 mm so re-runs and platforms agree on positions."""
    return Vector(tuple(round(x, 4) for x in v))


# ---------------------------------------------------------------- source ----

def bake_source(cfg):
    src = bpy.data.objects[cfg["source_node"]]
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

def find_wheels(bm, pieces, cfg):
    ws = cfg["wheel_search"]
    r_max = ws["radius"] * ws["tolerance"]
    guesses = {}
    for i, corner in enumerate(CORNERS):
        y = ws["axle_y"][0 if i < 2 else 1]
        x = ws["side_x"][i % 2]
        guesses[corner] = Vector((x, y, ws["centre_z"]))
    owner = {}
    for pi, faces in enumerate(pieces):
        verts = {v for f in faces for v in f.verts}
        for corner, g in guesses.items():
            ok = all(
                (v.co.y - g.y) ** 2 + (v.co.z - g.z) ** 2 <= r_max ** 2
                and abs(v.co.x - g.x) <= ws["half_width"] * ws["tolerance"] + 0.02
                for v in verts
            )
            if ok:
                owner[pi] = corner
                break
    wheels = {}
    for corner in CORNERS:
        vs = [v.co for pi, k in owner.items() if k == corner
              for f in pieces[pi] for v in f.verts]
        if not vs:
            raise SystemExit("no wheel pieces found for %s; check wheel_search" % corner)
        mn = Vector((min(v.x for v in vs), min(v.y for v in vs), min(v.z for v in vs)))
        mx = Vector((max(v.x for v in vs), max(v.y for v in vs), max(v.z for v in vs)))
        centre = (mn + mx) / 2
        wheels[corner] = {
            "centre": centre,
            "radius": max(mx.y - mn.y, mx.z - mn.z) / 2,
            "half_width": (mx.x - mn.x) / 2,
            "ground": mn.z,
        }
    return owner, wheels


def vehicle_transform(bm, wheels, cfg):
    xs = [w["centre"].x for w in wheels.values()]
    ys = [w["centre"].y for w in wheels.values()]
    ground = min(w["ground"] for w in wheels.values())
    origin = Vector(((min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2, ground))
    if cfg["source_forward"] != "+Y":
        raise SystemExit("only source_forward +Y is implemented")
    ymin = min(v.co.y for v in bm.verts)
    ymax = max(v.co.y for v in bm.verts)
    scale = cfg["length_m"] / (ymax - ymin)
    return Matrix.Diagonal((scale, scale, scale, 1.0)) @ Matrix.Translation(-origin), scale


# ---------------------------------------------------------------- labels ----

def label_piece(centroid, normal, mn, mx, rg):
    """Panel pieces must lie wholly inside their region (a long trim strip that
    runs from the bed to the nose stays on the frame); the rest is frame."""
    x, y, z = centroid
    ax = abs(x)
    side = "l" if x < 0 else "r"
    slack = 0.05
    if ax > rg["mirror_min_abs_x"]:
        return "frame"
    if y < rg["cab_back_y"]:
        return "bed" if mx.y < rg["cab_back_y"] + rg["bed_front_wall_depth"] else "frame"
    if y > rg["cab_front_y"]:
        if mn.y < rg["cab_front_y"] - slack:
            return "frame"
        if ax > rg["fender_min_abs_x"] and z > rg["fender_min_z"] and abs(normal.x) > 0.4:
            return "panel_fender_f" + side
        if normal.z > 0.5 and z > rg["hood_min_z"]:
            return "panel_hood"
        return "frame"
    if z > rg["roof_min_z"] and normal.z > 0.5 and mn.y > rg["cab_back_y"] - slack \
            and mx.y < rg["roof_max_y"]:
        return "panel_roof"
    dy, dz = rg["door_y"], rg["door_z"]
    if (dy[0] - slack < mn.y and mx.y < dy[1] + slack and dz[0] - slack < mn.z
            and mx.z < dz[1] + slack and ax > rg["side_min_abs_x"] and abs(normal.x) > 0.5):
        return "panel_door_" + side
    return "frame"


# ----------------------------------------------------------------- build ----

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

def main():
    src, cfg_path, out_dir = c.script_args()[:3]
    with open(cfg_path) as f:
        cfg = json.load(f)
    rg = cfg["regions"]
    vehicle = os.path.splitext(os.path.basename(cfg_path))[0]
    os.makedirs(out_dir, exist_ok=True)

    c.reset_scene()
    c.import_glb(src)
    full = bake_source(cfg)

    bm = bmesh.new()
    bm.from_mesh(full)
    bm.verts.ensure_lookup_table()
    bm.faces.ensure_lookup_table()
    pieces = components(bm)
    owner, wheels = find_wheels(bm, pieces, cfg)
    xf, scale = vehicle_transform(bm, wheels, cfg)
    bm.transform(xf)
    for w in wheels.values():
        w["centre"] = xf @ w["centre"]
        w["radius"] *= scale
        w["half_width"] *= scale
        w["ground"] = 0.0
    # The pack's left and right wheels differ by a few cm; make each axle
    # symmetric so the track is centred and both wheels share one radius.
    for a, b in (("fl", "fr"), ("rl", "rr")):
        wa, wb = wheels[a], wheels[b]
        ax_ = (abs(wa["centre"].x) + abs(wb["centre"].x)) / 2
        y_ = (wa["centre"].y + wb["centre"].y) / 2
        z_ = (wa["centre"].z + wb["centre"].z) / 2
        r_ = max(wa["radius"], wb["radius"])
        hw = max(wa["half_width"], wb["half_width"])
        for w, sgn in ((wa, -1.0), (wb, 1.0)):
            w["centre"] = r3(Vector((sgn * ax_, y_, z_)))
            w["radius"] = round(r_, 4)
            w["half_width"] = round(hw, 4)
    bm.to_mesh(full)

    labels = [None] * len(bm.faces)
    for pi, faces in enumerate(pieces):
        if pi in owner:
            name = "wheel_" + owner[pi]
        else:
            centroid, normal, mn, mx = piece_stats(faces)
            name = label_piece(centroid, normal, mn, mx, rg)
            if name == "frame" and mx.y - mn.y > rg["split_large_piece_m"]:
                # One skin running the whole side (the pack is not symmetric):
                # label its faces one by one instead.
                for fc in faces:
                    fcen, fn, fmn, fmx = piece_stats([fc])
                    labels[fc.index] = label_piece(fcen, fn, fmn, fmx, rg)
                continue
            if os.environ.get("FATE_SPLIT_DEBUG") and name == "frame" and abs(centroid.x) > 0.8:
                print("DBG frame piece c=(%.2f %.2f %.2f) n=(%.2f %.2f %.2f) y[%.2f %.2f] z[%.2f %.2f] f=%d"
                      % (tuple(centroid) + tuple(normal) + (mn.y, mx.y, mn.z, mx.z, len(faces))))
        for fc in faces:
            labels[fc.index] = name

    # Bed floor height: area-weighted median of upward faces in the tub centre.
    floor = sorted((fc.calc_center_median().z, fc.calc_area()) for fc in bm.faces
                   if labels[fc.index] == "bed" and fc.normal.z > 0.9
                   and abs(fc.calc_center_median().x) < rg["bed_box_inner_abs_x"] - 0.1)
    half = sum(a for _, a in floor) / 2
    acc, floor_z = 0.0, floor[0][0]
    for z, a in floor:
        acc += a
        if acc >= half:
            floor_z = z
            break
    bm.free()

    root = bpy.data.objects.new(vehicle, None)
    bpy.context.scene.collection.objects.link(root)

    names = ["frame", "panel_hood", "panel_roof", "panel_door_l", "panel_door_r",
             "panel_fender_fl", "panel_fender_fr", "bed"] + ["wheel_" + k for k in CORNERS]
    parts = {}
    part_points = {}
    for name in names:
        me = part_mesh(full, labels, name)
        if not me.polygons:
            raise SystemExit("part %s is empty; adjust regions" % name)
        pts = [v.co.copy() for v in me.vertices]
        part_points[name] = pts
        if name.startswith("wheel_"):
            origin = wheels[name[6:]]["centre"]
        else:
            mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
            mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
            origin = r3((mn + mx) / 2)
        recentre(me, origin)
        parts[name] = new_object(name, me, root, origin)

    mat = hub_material()
    for k in CORNERS:
        w = wheels[k]
        side = -1.0 if k.endswith("l") else 1.0
        me = hub_mesh("hub_" + k, w, side, cfg["hub"], mat)
        parts["hub_" + k] = new_object("hub_" + k, me, root, w["centre"])

    # ---- hulls (vehicle-space point sets, stored part-local) ----
    fp = part_points["frame"]
    bp = part_points["bed"]
    bed_ymin = min(p.y for p in bp)
    bed_ymax = max(p.y for p in bp)
    inner = rg["bed_box_inner_abs_x"]
    hull_sets = [
        ("frame", "COL_frame_0", [p for p in fp if rg["cab_back_y"] <= p.y <= rg["cab_front_y"]
                                  and abs(p.x) < rg["mirror_min_abs_x"]]),
        ("frame", "COL_frame_1", [p for p in fp if p.y > rg["cab_front_y"]
                                  and abs(p.x) < rg["mirror_min_abs_x"]]),
        ("bed", "COL_bed_0", [p for p in bp if abs(p.x) < inner and p.z <= floor_z + 0.03
                              and bed_ymin + rg["bed_tailgate_depth"] <= p.y
                              <= bed_ymax - rg["bed_front_wall_depth"]]),
        ("bed", "COL_bed_1", [p for p in bp if p.x <= -inner]),
        ("bed", "COL_bed_2", [p for p in bp if p.x >= inner]),
        ("bed", "COL_bed_3", [p for p in bp if abs(p.x) < inner and p.y < bed_ymin + rg["bed_tailgate_depth"]]),
    ]
    for name in ("panel_hood", "panel_roof", "panel_door_l", "panel_door_r",
                 "panel_fender_fl", "panel_fender_fr"):
        hull_sets.append((name, "COL_" + name, part_points[name]))
    if len(hull_sets) > cfg["hull_max_count"]:
        raise SystemExit("too many hulls: %d" % len(hull_sets))
    hulls = {}
    for part, hname, pts in hull_sets:
        if len(pts) < 4:
            raise SystemExit("%s has only %d points" % (hname, len(pts)))
        origin = parts[part].location.copy()
        me = make_hull(hname, [p - origin for p in pts], cfg["hull_max_verts"])
        o = new_object(hname, me, parts[part])
        o.display_type = "WIRE"
        hulls.setdefault(part, []).append((hname, len(me.vertices)))

    # ---- anchors (vehicle space) ----
    sus = cfg["suspension"]
    anchors = []
    for k in CORNERS:
        w = wheels[k]["centre"]
        side = -1.0 if k.endswith("l") else 1.0
        arm_x = side * (abs(w.x) - sus["arm_pivot_inboard_m"])
        towards_centre = -1.0 if w.y > 0 else 1.0
        anchors.append(anchor("ANCHOR_wheel_" + k, w, root))
        anchors.append(anchor("ANCHOR_susp_" + k,
                              Vector((arm_x, w.y + towards_centre * sus["arm_length_m"], w.z)), root))
        anchors.append(anchor("ANCHOR_spring_" + k,
                              Vector((arm_x, w.y, w.z + sus["spring_rest_m"])), root))
        # Hub end of the arm: the hub mounts here and the spring's lower end attaches.
        anchors.append(anchor("ANCHOR_hub_" + k, Vector((arm_x, w.y, w.z)), root))
        if k.startswith("f"):
            anchors.append(anchor("ANCHOR_steer_" + k, Vector((arm_x, w.y, w.z)), root, x_up=True))
    front_y = wheels["fl"]["centre"].y
    rear_y = wheels["rl"]["centre"].y
    axle_z = wheels["fl"]["centre"].z
    internals = cfg["internals"]
    anchors.append(anchor("ANCHOR_engine", Vector(internals["engine"]), root))
    anchors.append(anchor("ANCHOR_trans", Vector(internals["trans"]), root))
    anchors.append(anchor("ANCHOR_battery", Vector(internals["battery"]), root))
    anchors.append(anchor("ANCHOR_chip", Vector(internals["chip"]), root))
    # Fixed mounts for the panels, at each panel's node origin.
    for name in ("panel_hood", "panel_roof", "panel_door_l", "panel_door_r",
                 "panel_fender_fl", "panel_fender_fr"):
        anchors.append(anchor("ANCHOR_" + name[6:], parts[name].location.copy(), root))
    anchors.append(anchor("ANCHOR_diff_f", Vector((0.0, front_y, axle_z)), root))
    anchors.append(anchor("ANCHOR_diff_r", Vector((0.0, rear_y, axle_z)), root))
    bed_y = (bed_ymin + bed_ymax) / 2
    anchors.append(anchor("ANCHOR_bed", Vector((0.0, bed_y, floor_z - 0.08)), root))
    anchors.append(anchor("ANCHOR_mount_bed", Vector((0.0, bed_y, floor_z)), root, x_up=True))
    hood = parts["panel_hood"]
    hood_top = max(p.z for p in part_points["panel_hood"])
    anchors.append(anchor("ANCHOR_mount_hood", Vector((0.0, hood.location.y, hood_top)), root, x_up=True))
    anchors.append(anchor("ANCHOR_seat", Vector(internals["seat"]), root))

    bpy.context.view_layer.update()

    # Drop helper data so the export is only what we built.
    bpy.data.meshes.remove(full)

    glb = os.path.join(out_dir, vehicle + ".glb")
    bpy.ops.export_scene.gltf(
        filepath=os.path.abspath(glb),
        export_format="GLB",
        export_yup=True,
        export_apply=False,
        export_extras=False,
        export_cameras=False,
        export_lights=False,
        export_animations=False,
        export_skins=False,
        export_morph=False,
        export_image_format="AUTO",
    )

    # ---- manifest ----
    tri = {n: sum(len(p.vertices) - 2 for p in o.data.polygons) for n, o in parts.items()}
    role = {"frame": "Frame", "bed": "Bed"}
    lines = [
        "// Generated by tools/blender/split_pickup.py from tools/blender/%s.json. Do not edit." % vehicle,
        "// Positions and axes are glTF vehicle space: metres, +Y up, forward -Z, right +X,",
        "// origin on the ground midway between the axles.",
        "(",
        "    version: 1,",
        '    source: "assets/source/source_engine_vehicles.glb#%s",' % cfg["source_node"],
        '    glb: "%s",' % os.path.relpath(glb).replace(os.sep, "/"),
        "    length_m: %.3f," % cfg["length_m"],
        "    scale_from_source: %.4f," % scale,
        "    triangles: %d," % sum(tri.values()),
        "    bed_floor_y: %.4f," % floor_z,
        "    parts: [",
    ]
    for n in list(names) + ["hub_" + k for k in CORNERS]:
        r = role.get(n) or ("Panel" if n.startswith("panel_") else
                            "Wheel" if n.startswith("wheel_") else "Hub")
        hl = ", ".join('"%s"' % h for h, _ in hulls.get(n, []))
        lines.append('        (node: "%s", role: %s, origin: (%s, %s, %s), triangles: %d, hulls: [%s]),'
                     % ((n, r) + gltf_vec(parts[n].location) + (tri[n], hl)))
    lines.append("    ],")
    lines.append("    wheels: [")
    for k in CORNERS:
        w = wheels[k]
        lines.append('        (node: "wheel_%s", centre: (%s, %s, %s), radius_m: %.4f, half_width_m: %.4f),'
                     % ((k,) + gltf_vec(w["centre"]) + (w["radius"], w["half_width"])))
    lines.append("    ],")
    lines.append("    hulls: [")
    for part, hname, _ in hull_sets:
        nv = dict(hulls[part])[hname]
        lines.append('        (node: "%s", part: "%s", verts: %d),' % (hname, part, nv))
    lines.append("    ],")
    lines.append("    anchors: [")
    for e in anchors:
        lines.append('        (node: "%s", pos: (%s, %s, %s), hinge: (%s, %s, %s)),'
                     % ((e.name,) + gltf_vec(e.matrix_world.translation) + gltf_axis(e)))
    lines.append("    ],")
    lines.append(")")
    with open(os.path.join(out_dir, vehicle + ".ron"), "w") as f:
        f.write("\n".join(lines) + "\n")
    print("SPLIT ok: %d parts, %d hulls, %d anchors, %d tris, scale %.4f, floor %.3f"
          % (len(parts), len(hull_sets), len(anchors), sum(tri.values()), scale, floor_z))


main()
