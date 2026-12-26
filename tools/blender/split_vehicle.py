"""Split one vehicle from the pack into a game-ready, part-level glb (FATE-108).

    Blender -b --factory-startup --python tools/blender/split_vehicle.py -- \
        assets/source/source_engine_vehicles.glb tools/blender/vehicles/sedan.toml \
        assets/vehicles/sedan

Writes <out>/<id>.glb (+Y up, forward -Z, textures packed) and <out>/<id>.ron,
the manifest that `fate-tools asset-check`, docs-gen and the sim loader read.
<id> is the config's `id`. Run from the repo root so the manifest's glb path
is repo-relative.

This is split_pickup.py (FATE-95) generalised: everything vehicle-specific
lives in the TOML config (see tools/blender/vehicles/README.md and
docs/specs/vehicle-assets.md). Node and anchor names follow FATE-95:
`frame`, `panel_*`, `wheel_<axle><side>`, `hub_*`, `COL_<part>[_n]` and
`ANCHOR_<joint>`.

Pipeline:
1. Bake the source node (and any `extra` nodes, which share the pack's
   space) into one mesh, in pack units, Z-up.
2. Find the wheels: per axle, connected pieces that lie wholly inside a
   cylinder around the axle's guess, on one side of the centre line.
3. Move to vehicle space: origin on the ground midway between the first and
   last axle, forward +Y (Blender), which the exporter turns into -Z (glTF),
   right +X, scaled to `length_m` (or by `scale`).
4. Label the other pieces with the config's rules (first match wins), or
   cluster them into `chunk_*` parts for wreck props.
5. Generate hubs for driven and towed vehicles, convex `COL_*` hulls and
   `ANCHOR_*` empties whose local X is the joint's hinge axis.
"""
import os
import sys
import tomllib

import bmesh
import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import (  # noqa: E402
    anchor, components, gltf_axis, gltf_vec, hub_material, hub_mesh, make_hull,
    new_object, part_mesh, piece_stats, r3, recentre,
)

KINDS = {"drivable": "Drivable", "towed": "Towed", "prop": "Prop"}
ROLES = {"Frame", "Panel", "Bed", "Body", "Armour", "Chunk"}
SLACK = 0.05
# Defaults match the pickup (tools/blender/pickup.json).
HUB_DEFAULT = {"radius_frac": 0.55, "depth_m": 0.06, "inset_m": 0.03}
SUSPENSION_DEFAULT = {"arm_pivot_inboard_m": 0.23, "arm_length_m": 0.5, "spring_rest_m": 0.45}


def bounds(pts):
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


# ---------------------------------------------------------------- source ----

def bake(node):
    src = bpy.data.objects[node]
    me = src.data.copy()
    me.name = node + "_baked"
    me.transform(src.matrix_world)
    return me


def wheel_owner(verts, axles, cx, tol):
    """The (axle index, side) whose cylinder holds every vertex, or None."""
    for ai, ax in enumerate(axles):
        r_max = ax["radius"] * tol
        inner = ax.get("inner", 0.0)
        outer = ax.get("outer", 1.0e9)
        side = None
        ok = True
        for co in verts:
            dx = co.x - cx
            if (co.y - ax["y"]) ** 2 + (co.z - ax["z"]) ** 2 > r_max * r_max \
                    or not inner <= abs(dx) <= outer:
                ok = False
                break
            s = "l" if dx < 0 else "r"
            if side is None:
                side = s
            elif side != s:
                ok = False
                break
        if ok and side is not None:
            return ai, side
    return None


def merged_source(cfg):
    """The source node plus any `extra` nodes, as one mesh. An extra node with
    `wheels_only` contributes only the pieces that pass the wheel test (the
    city bus borrows its wheels from the bus chassis, which shares its space)."""
    nodes = [cfg["node"]] + [e["node"] for e in cfg.get("extra", [])]
    meshes = [bake(n) for n in nodes]
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    ws = cfg.get("wheel_search", {})
    tol = ws.get("tolerance", 1.12)
    axles = cfg.get("axle", [])
    bm = bmesh.new()
    mats = []
    for i, me in enumerate(meshes):
        part = bmesh.new()
        part.from_mesh(me)
        if i > 0 and cfg["extra"][i - 1].get("wheels_only", False):
            cx = ws["centre_x"]
            part.verts.ensure_lookup_table()
            drop = []
            for faces in components(part):
                verts = {v.co.copy().freeze() for f in faces for v in f.verts}
                if wheel_owner(verts, axles, cx, tol) is None:
                    drop += faces
            bmesh.ops.delete(part, geom=drop, context="FACES")
            loose = [v for v in part.verts if not v.link_faces]
            bmesh.ops.delete(part, geom=loose, context="VERTS")
        offset = len(mats)
        for f in part.faces:
            f.material_index += offset
        mats += list(me.materials)
        tmp = bpy.data.meshes.new("tmp")
        part.to_mesh(tmp)
        part.free()
        bm.from_mesh(tmp)
        bpy.data.meshes.remove(tmp)
    full = bpy.data.meshes.new("source_baked")
    bm.to_mesh(full)
    bm.free()
    for m in mats:
        full.materials.append(m)
    for me in meshes:
        bpy.data.meshes.remove(me)
    return full


# ---------------------------------------------------------------- wheels ----

def find_wheels(pieces, cfg):
    """Wheel pieces by owner, and the measured wheels keyed `<axle><side>`."""
    axles = cfg.get("axle", [])
    if not axles:
        return {}, {}
    ws = cfg["wheel_search"]
    tol = ws.get("tolerance", 1.12)
    owner = {}
    for pi, faces in enumerate(pieces):
        verts = {v.co.copy().freeze() for f in faces for v in f.verts}
        hit = wheel_owner(verts, axles, ws["centre_x"], tol)
        if hit is not None:
            owner[pi] = axles[hit[0]]["name"] + hit[1]
    wheels = {}
    for ax in axles:
        for side in "lr":
            k = ax["name"] + side
            vs = [v.co for pi, kk in owner.items() if kk == k for f in pieces[pi] for v in f.verts]
            if not vs:
                raise SystemExit("no wheel pieces for %s; check axle %s" % (k, ax["name"]))
            mn, mx = bounds(vs)
            wheels[k] = {
                "centre": (mn + mx) / 2,
                "radius": max(mx.y - mn.y, mx.z - mn.z) / 2,
                "half_width": (mx.x - mn.x) / 2,
                "ground": mn.z,
            }
    return owner, wheels


def vehicle_transform(bm, wheels, cfg):
    if cfg.get("forward", "+Y") != "+Y":
        raise SystemExit("only forward = \"+Y\" is implemented")
    if "origin_pack" in cfg:
        origin = Vector(cfg["origin_pack"])
    elif wheels:
        xs = [w["centre"].x for w in wheels.values()]
        ys = [w["centre"].y for w in wheels.values()]
        ground = min(w["ground"] for w in wheels.values())
        origin = Vector(((min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2, ground))
    else:
        mn, mx = bounds([v.co for v in bm.verts])
        origin = Vector(((mn.x + mx.x) / 2, (mn.y + mx.y) / 2, mn.z))
    if "scale" in cfg:
        scale = cfg["scale"]
    else:
        ys = [v.co.y for v in bm.verts]
        scale = cfg["length_m"] / (max(ys) - min(ys))
    return Matrix.Diagonal((scale, scale, scale, 1.0)) @ Matrix.Translation(-origin), scale


def symmetric_axles(wheels, cfg):
    """Make each axle symmetric: the pack's sides differ by a few cm."""
    for ax in cfg.get("axle", []):
        wa, wb = wheels[ax["name"] + "l"], wheels[ax["name"] + "r"]
        ax_ = (abs(wa["centre"].x) + abs(wb["centre"].x)) / 2
        y_ = (wa["centre"].y + wb["centre"].y) / 2
        z_ = (wa["centre"].z + wb["centre"].z) / 2
        r_ = max(wa["radius"], wb["radius"])
        hw = max(wa["half_width"], wb["half_width"])
        for w, sgn in ((wa, -1.0), (wb, 1.0)):
            w["centre"] = r3(Vector((sgn * ax_, y_, z_)))
            w["radius"] = round(r_, 4)
            w["half_width"] = round(hw, 4)


# ------------------------------------------------------------------ cuts ----

def apply_cuts(bm, pieces, owner, cfg):
    """Bisect the large pieces along the config's planes so that panel seams
    follow straight lines instead of the skin's long triangles. Returns the
    recomputed pieces and wheel owners (cuts never touch wheels)."""
    cuts = cfg.get("cut", [])
    if not cuts:
        return pieces, owner
    split_large = cfg.get("split_large_piece_m", 1.0e9)
    keys = sorted(set(owner.values()))
    wheel_of = {}
    large_faces = set()
    for pi, faces in enumerate(pieces):
        if pi in owner:
            for f in faces:
                wheel_of[f.index] = keys.index(owner[pi]) + 1
            continue
        vs = [v.co.y for f in faces for v in f.verts]
        if max(vs) - min(vs) > split_large:
            large_faces.update(f.index for f in faces)
    # Adding a layer invalidates face references, so tag by index afterwards.
    layer = bm.faces.layers.int.new("fate_wheel")
    layer_large = bm.faces.layers.int.new("fate_large")
    bm.faces.ensure_lookup_table()
    for i, k in wheel_of.items():
        bm.faces[i][layer] = k
    for i in large_faces:
        bm.faces[i][layer_large] = 1
    axis = {"x": Vector((1.0, 0.0, 0.0)), "y": Vector((0.0, 1.0, 0.0)), "z": Vector((0.0, 0.0, 1.0))}
    for cut in cuts:
        x0, x1, y0, y1, z0, z1 = cut.get("box", [-1e9, 1e9, -1e9, 1e9, -1e9, 1e9])
        for at in cut["at"]:
            faces = []
            for f in bm.faces:
                if not f[layer_large]:
                    continue
                cc = f.calc_center_median()
                x = abs(cc.x) if cut.get("mirror", False) else cc.x
                if x0 <= x <= x1 and y0 <= cc.y <= y1 and z0 <= cc.z <= z1:
                    faces.append(f)
            if not faces:
                continue
            edges = list({e for f in faces for e in f.edges})
            verts = list({v for f in faces for v in f.verts})
            no = axis[cut["axis"]]
            bmesh.ops.bisect_plane(bm, geom=faces + edges + verts, dist=1.0e-5,
                                   plane_co=no * at, plane_no=no)
    bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 4])
    bm.verts.index_update()
    bm.faces.index_update()
    bm.verts.ensure_lookup_table()
    bm.faces.ensure_lookup_table()
    wheel_of = {f.index: f[layer] for f in bm.faces if f[layer]}
    bm.faces.layers.int.remove(layer)
    bm.faces.layers.int.remove(layer_large)
    bm.faces.ensure_lookup_table()
    pieces = components(bm)
    owner = {pi: keys[wheel_of[faces[0].index] - 1] for pi, faces in enumerate(pieces)
             if faces[0].index in wheel_of}
    return pieces, owner


# ---------------------------------------------------------------- labels ----

def normal_ok(want, n):
    return {
        "any": True,
        "side": abs(n.x) > 0.5,
        "up": n.z > 0.5,
        "down": n.z < -0.5,
        "front": n.y > 0.5,
        "back": n.y < -0.5,
    }[want]


def rule_name(rule, x):
    if not rule.get("mirror", False):
        return rule["part"]
    return rule["part"] + rule.get("suffix", "_") + ("l" if x < 0 else "r")


def label_piece(centroid, normal, mn, mx, rules):
    """First rule whose box holds the piece (wholly, or by centroid) and whose
    normal test passes; otherwise `frame`. A mirrored rule's x range is |x|."""
    for rule in rules:
        x0, x1, y0, y1, z0, z1 = rule["box"]
        if rule.get("whole", True):
            if rule.get("mirror", False):
                lo, hi = (mn.x, mx.x) if centroid.x >= 0 else (-mx.x, -mn.x)
                if lo < 0:
                    continue
            else:
                lo, hi = mn.x, mx.x
            inside = (x0 - SLACK <= lo and hi <= x1 + SLACK and y0 - SLACK <= mn.y
                      and mx.y <= y1 + SLACK and z0 - SLACK <= mn.z and mx.z <= z1 + SLACK)
        else:
            x = abs(centroid.x) if rule.get("mirror", False) else centroid.x
            inside = x0 <= x <= x1 and y0 <= centroid.y <= y1 and z0 <= centroid.z <= z1
        if inside and normal_ok(rule.get("normal", "any"), normal):
            return rule_name(rule, centroid.x)
    return "frame"


def cluster_chunks(pieces, gap):
    """Group pieces whose bounds come within `gap` of each other."""
    boxes = [bounds([v.co for f in faces for v in f.verts]) for faces in pieces]
    parent = list(range(len(pieces)))

    def find(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    for i in range(len(pieces)):
        for j in range(i + 1, len(pieces)):
            a, b = boxes[i], boxes[j]
            if all(a[0][k] - gap <= b[1][k] and b[0][k] - gap <= a[1][k] for k in range(3)):
                ri, rj = find(i), find(j)
                if ri != rj:
                    parent[max(ri, rj)] = min(ri, rj)
    groups = {}
    for i in range(len(pieces)):
        groups.setdefault(find(i), []).append(i)

    # Name chunks front to back, then left to right.
    def key(g):
        mn = Vector((min(boxes[i][0].x for i in g), min(boxes[i][0].y for i in g), 0))
        mx = Vector((max(boxes[i][1].x for i in g), max(boxes[i][1].y for i in g), 0))
        ctr = (mn + mx) / 2
        return (-round(ctr.y, 3), round(ctr.x, 3))

    return sorted(groups.values(), key=key)


# ------------------------------------------------------------------ main ----

def main():
    src, cfg_path, out_dir = c.script_args()[:3]
    with open(cfg_path, "rb") as f:
        cfg = tomllib.load(f)
    vid = cfg["id"]
    kind = cfg["kind"]
    if kind not in KINDS:
        raise SystemExit("kind must be one of %s" % sorted(KINDS))
    os.makedirs(out_dir, exist_ok=True)

    c.reset_scene()
    c.import_glb(src)
    full = merged_source(cfg)

    bm = bmesh.new()
    bm.from_mesh(full)
    bm.verts.ensure_lookup_table()
    bm.faces.ensure_lookup_table()
    pieces = components(bm)
    owner, wheels = find_wheels(pieces, cfg)
    xf, scale = vehicle_transform(bm, wheels, cfg)
    origin_pack = xf.inverted() @ Vector((0.0, 0.0, 0.0))
    bm.transform(xf)
    for w in wheels.values():
        w["centre"] = xf @ w["centre"]
        w["radius"] *= scale
        w["half_width"] *= scale
        w["ground"] = 0.0
    symmetric_axles(wheels, cfg)
    pieces, owner = apply_cuts(bm, pieces, owner, cfg)
    bm.to_mesh(full)
    ys = [v.co.y for v in bm.verts]
    length = max(ys) - min(ys)

    # ---- labels ----
    rules = cfg.get("rule", [])
    for r in rules:
        if r.get("role", "Panel") not in ROLES:
            raise SystemExit("rule %s: unknown role %s" % (r["part"], r.get("role")))
    roles = {"frame": "Frame"}
    split_large = cfg.get("split_large_piece_m", 1.0e9)
    labels = [None] * len(bm.faces)
    if cfg.get("chunks"):
        rest = [pi for pi in range(len(pieces)) if pi not in owner]
        for ci, group in enumerate(cluster_chunks([pieces[pi] for pi in rest], cfg["chunk_gap_m"])):
            name = "chunk_%d" % ci
            roles[name] = "Chunk"
            for gi in group:
                for fc in pieces[rest[gi]]:
                    labels[fc.index] = name
    for pi, faces in enumerate(pieces):
        if pi in owner:
            name = "wheel_" + owner[pi]
        elif labels[faces[0].index] is not None:
            continue
        else:
            centroid, normal, mn, mx = piece_stats(faces)
            name = label_piece(centroid, normal, mn, mx, rules)
            if name == "frame" and mx.y - mn.y > split_large:
                for fc in faces:
                    fcen, fn, fmn, fmx = piece_stats([fc])
                    labels[fc.index] = label_piece(fcen, fn, fmn, fmx, rules)
                continue
        for fc in faces:
            labels[fc.index] = name
    bm.free()

    # Part order: frame, rule parts in rule order (l before r), chunks, wheels.
    order = ["frame"]
    for r in rules:
        names = [rule_name(r, -1.0), rule_name(r, 1.0)] if r.get("mirror") else [r["part"]]
        for n in names:
            roles[n] = r.get("role", "Panel")
            if n not in order:
                order.append(n)
    order += sorted((n for n, ro in roles.items() if ro == "Chunk"), key=lambda s: int(s[6:]))
    present = set(labels)
    if "frame" not in present and not cfg.get("chunks"):
        raise SystemExit("frame is empty")
    order = [n for n in order if n in present]
    for n in sorted(present - set(order)):
        if not n.startswith("wheel_"):
            raise SystemExit("unexpected label %s" % n)
    wheel_keys = [ax["name"] + s for ax in cfg.get("axle", []) for s in "lr"]
    names = order + ["wheel_" + k for k in wheel_keys]

    root = bpy.data.objects.new(vid, None)
    bpy.context.scene.collection.objects.link(root)
    parts = {}
    part_points = {}
    part_edges = {}
    for name in names:
        me = part_mesh(full, labels, name)
        if not me.polygons:
            raise SystemExit("part %s is empty" % name)
        pts = [v.co.copy() for v in me.vertices]
        part_points[name] = pts
        part_edges[name] = [tuple(e.vertices) for e in me.edges]
        if name.startswith("wheel_"):
            origin = wheels[name[6:]]["centre"]
        else:
            mn, mx = bounds(pts)
            origin = r3((mn + mx) / 2)
        recentre(me, origin)
        parts[name] = new_object(name, me, root, origin)

    hubs = []
    if kind in ("drivable", "towed") and wheel_keys:
        mat = hub_material()
        for k in wheel_keys:
            w = wheels[k]
            side = -1.0 if k.endswith("l") else 1.0
            me = hub_mesh("hub_" + k, w, side, cfg.get("hub", HUB_DEFAULT), mat)
            parts["hub_" + k] = new_object("hub_" + k, me, root, w["centre"])
            hubs.append("hub_" + k)

    # ---- hulls ----
    hc = cfg.get("hulls", {})
    slices = {"frame": 2}
    slices.update(hc.get("slices", {}))
    abs_x = hc.get("frame_abs_x", 1.0e9)
    hull_sets = []
    min_z = hc.get("frame_min_z", -1.0e9)

    def keep(name, p):
        return name != "frame" or (abs(p.x) <= abs_x and p.z >= min_z)

    for name in order:
        allp = part_points[name]
        pts = [p for p in allp if keep(name, p)]
        n = slices.get(name, 1)
        if n <= 1:
            hull_sets.append((name, "COL_" + name, pts))
            continue
        y0 = min(p.y for p in pts)
        y1 = max(p.y for p in pts)
        step = (y1 - y0) / n
        for i in range(n):
            lo, hi = y0 + i * step, y0 + (i + 1) * step
            sl = [p for p in pts if lo - 1e-6 <= p.y <= hi + 1e-6]
            # Close the slab: a long low-poly box has vertices only at its
            # ends, so add where its edges cross the slab's two planes.
            for a, b in part_edges[name]:
                pa, pb = allp[a], allp[b]
                for plane in (lo, hi):
                    if (pa.y - plane) * (pb.y - plane) < 0.0:
                        q = pa.lerp(pb, (plane - pa.y) / (pb.y - pa.y))
                        if keep(name, q):
                            sl.append(r3(q))
            hull_sets.append((name, "COL_%s_%d" % (name, i), sl))
    # Generated boxes for collision the mesh lacks (the cab truck has no
    # chassis rails between its axles).
    for hb in cfg.get("hull_box", []):
        x0, x1, y0, y1, z0, z1 = hb["box"]
        corners = [Vector((x, y, z)) for x in (x0, x1) for y in (y0, y1) for z in (z0, z1)]
        hull_sets.append((hb.get("part", "frame"), "COL_" + hb["name"], corners))
    hull_sets = [h for h in hull_sets if len(h[2]) >= 4]
    max_count = hc.get("max_count", 16)
    if len(hull_sets) > max_count:
        raise SystemExit("too many hulls: %d > %d" % (len(hull_sets), max_count))
    hulls = {}
    for part, hname, pts in hull_sets:
        origin = parts[part].location.copy()
        me = make_hull(hname, [p - origin for p in pts], hc.get("max_verts", 64))
        o = new_object(hname, me, parts[part])
        o.display_type = "WIRE"
        hulls.setdefault(part, []).append((hname, len(me.vertices)))

    # ---- anchors (vehicle space) ----
    anchors = []
    sus = cfg.get("suspension", SUSPENSION_DEFAULT)
    for ax in cfg.get("axle", []):
        for s in "lr":
            k = ax["name"] + s
            w = wheels[k]["centre"]
            anchors.append(anchor("ANCHOR_wheel_" + k, w, root))
            if kind == "prop":
                continue
            side = -1.0 if s == "l" else 1.0
            arm_x = side * (abs(w.x) - sus["arm_pivot_inboard_m"])
            towards_centre = -1.0 if w.y > 0 else 1.0
            anchors.append(anchor("ANCHOR_susp_" + k,
                                  Vector((arm_x, w.y + towards_centre * sus["arm_length_m"], w.z)), root))
            anchors.append(anchor("ANCHOR_spring_" + k,
                                  Vector((arm_x, w.y, w.z + sus["spring_rest_m"])), root))
            anchors.append(anchor("ANCHOR_hub_" + k, Vector((arm_x, w.y, w.z)), root))
            if ax.get("steer", False):
                anchors.append(anchor("ANCHOR_steer_" + k, Vector((arm_x, w.y, w.z)), root, x_up=True))
    if kind == "drivable" and "internals" not in cfg and os.environ.get("FATE_SPLIT_DRAFT"):
        cfg["internals"] = {k: [0.0, 0.0, 0.5] for k in ("engine", "trans", "battery", "chip", "seat")}
    if kind == "drivable":
        internals = cfg["internals"]
        for k in ("engine", "trans", "battery", "chip"):
            anchors.append(anchor("ANCHOR_" + k, Vector(internals[k]), root))
    for name in order:
        if roles[name] in ("Panel", "Body", "Armour", "Bed"):
            short = name[6:] if name.startswith("panel_") else name
            anchors.append(anchor("ANCHOR_" + short, parts[name].location.copy(), root))
    if kind == "drivable":
        for ax in cfg["axle"]:
            if ax.get("drive", False):
                w = wheels[ax["name"] + "l"]["centre"]
                anchors.append(anchor("ANCHOR_diff_" + ax["name"], Vector((0.0, w.y, w.z)), root))
    for m in cfg.get("mount", []):
        anchors.append(anchor("ANCHOR_" + m["name"], Vector(m["pos"]), root, x_up=m.get("yaw", True)))
    if kind == "drivable":
        anchors.append(anchor("ANCHOR_seat", Vector(cfg["internals"]["seat"]), root))
    seen = set()
    for e in anchors:
        if e.name in seen or not e.name.startswith("ANCHOR_"):
            raise SystemExit("duplicate anchor %s" % e.name)
        seen.add(e.name)

    bpy.context.view_layer.update()
    bpy.data.meshes.remove(full)

    glb = os.path.join(out_dir, vid + ".glb")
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
    source = "assets/source/source_engine_vehicles.glb#" + cfg["node"]
    for e in cfg.get("extra", []):
        source += "+" + e["node"]
    lines = [
        "// Generated by tools/blender/split_vehicle.py from tools/blender/vehicles/%s.toml. Do not edit."
        % vid,
        "// Positions and axes are glTF vehicle space: metres, +Y up, forward -Z, right +X,",
        "// origin on the ground midway between the first and last axle (props without",
        "// wheels: under the centre of their bounds).",
        "(",
        "    version: 1,",
        "    kind: %s," % KINDS[kind],
        '    source: "%s",' % source,
        '    glb: "%s",' % os.path.relpath(glb).replace(os.sep, "/"),
        "    length_m: %.3f," % length,
        "    scale_from_source: %.4f," % scale,
        "    triangles: %d," % sum(tri.values()),
        "    parts: [",
    ]
    for n in names + hubs:
        r = roles.get(n) or ("Wheel" if n.startswith("wheel_") else "Hub")
        hl = ", ".join('"%s"' % h for h, _ in hulls.get(n, []))
        lines.append('        (node: "%s", role: %s, origin: (%s, %s, %s), triangles: %d, hulls: [%s]),'
                     % ((n, r) + gltf_vec(parts[n].location) + (tri[n], hl)))
    lines.append("    ],")
    lines.append("    wheels: [")
    for k in wheel_keys:
        w = wheels[k]
        lines.append('        (node: "wheel_%s", centre: (%s, %s, %s), radius_m: %.4f, half_width_m: %.4f),'
                     % ((k,) + gltf_vec(w["centre"]) + (w["radius"], w["half_width"])))
    lines.append("    ],")
    lines.append("    axles: [")
    for ax in cfg.get("axle", []):
        lines.append('        (name: "%s", wheels: ["wheel_%sl", "wheel_%sr"], steer: %s, drive: %s, dual: %s),'
                     % (ax["name"], ax["name"], ax["name"], str(ax.get("steer", False)).lower(),
                        str(ax.get("drive", False)).lower(), str(ax.get("dual", False)).lower()))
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
    with open(os.path.join(out_dir, vid + ".ron"), "w") as f:
        f.write("\n".join(lines) + "\n")
    print("SPLIT %s ok: %d parts, %d hulls, %d anchors, %d tris, scale %.4f, length %.2f m, origin_pack (%.4f, %.4f, %.4f)"
          % ((vid, len(parts), len(hull_sets), len(anchors), sum(tri.values()), scale, length) + tuple(origin_pack)))
    for n in names:
        mn, mx = bounds(part_points[n])
        print("  %-18s %5d tris  x[%6.2f %6.2f] y[%6.2f %6.2f] z[%5.2f %5.2f]"
              % (n, tri[n], mn.x, mx.x, mn.y, mx.y, mn.z, mx.z))


main()
