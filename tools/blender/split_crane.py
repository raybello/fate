"""Split the K-51 mobile crane and the scrapyard magnet into a game-ready,
part-level glb (FATE-125).

    Blender -b --factory-startup --python tools/blender/split_crane.py -- \
        assets/source/k-51_mobile_crane.glb assets/source/scrapyard_magnet.glb \
        assets/vehicles/crane_k51

Both sources are CC-BY-4.0 (credits in assets/CREDITS and docs). The crane
already comes in named parts, so this maps source nodes to Fate parts by
name instead of cutting by geometry (split_vehicle.py):

| Fate part | Source nodes | Moves |
| --- | --- | --- |
| `frame` | chassis, cab, outriggers, interior | the vehicle body |
| `wheel_fl`, `wheel_fr` | Group001, Group002 (tyre + disc) | spin, steer |
| `wheel_rl`, `wheel_rr` | Group003, Group004 (dual tyres + disc) | spin |
| `crane_turntable` | slewing platform, operator cab | slews about the vertical |
| `crane_boom` | boom and its top cable | luffs about the boom pivot |
| `crane_hook` | hook + the magnet, hanging under the boom tip | swings (pendulum) |

The source faces glTF +Z, so the model turns 180 degrees about the vertical
to face Fate's forward (-Z). Every part is decimated to a triangle target and
the textures are resized to `TEX_PX`, so the glb fits the vehicle budget
(data/asset_budgets.ron). The hanging rope is not a mesh: the client draws it
from the boom tip to the hook each frame.

Writes <out>/crane_k51.glb and <out>/crane_k51.ron (the manifest).
"""
import math
import os
import sys

import bmesh
import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import anchor, gltf_axis, gltf_vec, make_hull, new_object, r3  # noqa: E402

ID = "crane_k51"
# Texture cap, px. The renderer decodes PNG only (fate_render::glb), and the
# 21 textures at 512 px came to 8.9 MB, over the 8 MB vehicle budget.
TEX_PX = 384
# Rope from the boom tip to the top of the hook, m (stowed boom: the magnet
# clears the ground).
ROPE_M = 1.2
# The magnet's scale: the source is 0.84 m across; this makes it about 1 m.
MAGNET_SCALE = 1.2
# How far the magnet's ring reaches up into the hook's bowl, m.
RING_IN_BOWL_M = 0.07

# Source node -> Fate part. Nodes not listed are dropped (pedals, the
# hanging cable, which the client draws).
PARTS = {
    "frame": ["Rama", "Cabina", "Upor", "Salon2", "Pribors", "Zapaska", "Stopi2",
              "Porog", "Vesy", "Trubki", "Windows", "DiscZ", "nomera", "engine", "cerveak"],
    "crane_turntable": ["povorotnaya_platforma", "Cran", "Reductor", "cran_windows",
                        "Salon2.02", "Object005", "Object002"],
    "crane_boom": ["Strela.001", "Tros1"],
    "crane_hook": ["gak2", "tros4"],
    # After the 180 degree turn the source's +x side is Fate's left.
    "wheel_fl": ["Group001"],
    "wheel_fr": ["Group002"],
    "wheel_rl": ["Group003"],
    "wheel_rr": ["Group004"],
}
# Triangle targets per part (budget 30,000).
TRIS = {"frame": 9000, "crane_turntable": 3000, "crane_boom": 1600, "crane_hook": 2200,
        "wheel_fl": 900, "wheel_fr": 900, "wheel_rl": 1700, "wheel_rr": 1700}

# Pivots measured on the source (Blender Z-up, before the turn), m.
SLEW_AXIS = Vector((-0.011, 2.569, 1.363))   # turntable bottom, on the frame
LUFF = Vector((-0.009, 1.565, 2.508))        # boom pivot
TIP = Vector((-0.01, -6.589, 4.092))         # boom tip (the rope's top)
HOOK_TOP = Vector((-0.048, -4.283, 2.012))   # where the rope meets the hook
FRONT_AXLE_Y, REAR_AXLE_Y = -2.29, 2.645


def to_vehicle(v):
    """Source (Blender, cab at -y) -> vehicle space (cab at +y, origin midway
    between the axles)."""
    mid = 0.5 * (FRONT_AXLE_Y + REAR_AXLE_Y)
    return Vector((-v.x, -(v.y - mid), v.z))


# The whole map: rotate about the midway point. (-x, -(y - mid))
FIX = Matrix.Rotation(math.pi, 4, "Z") @ Matrix.Translation((0.0, -0.5 * (FRONT_AXLE_Y + REAR_AXLE_Y), 0.0))


def meshes_under(name):
    root = bpy.data.objects[name]
    out = []
    stack = [root]
    while stack:
        o = stack.pop()
        if o.type == "MESH":
            out.append(o)
        stack.extend(o.children)
    return out


def join_part(part, objs, origin):
    """One object for the part: copies of `objs` baked into vehicle space,
    joined, decimated, with its origin at `origin` (vehicle space)."""
    bm_objs = []
    for o in objs:
        me = o.data.copy()
        me.transform(FIX @ o.matrix_world)
        dup = bpy.data.objects.new(part + "_piece", me)
        bpy.context.scene.collection.objects.link(dup)
        bm_objs.append(dup)
    bpy.ops.object.select_all(action="DESELECT")
    for o in bm_objs:
        o.select_set(True)
    bpy.context.view_layer.objects.active = bm_objs[0]
    if len(bm_objs) > 1:
        bpy.ops.object.join()
    obj = bpy.context.view_layer.objects.active
    obj.name = part
    obj.data.name = part
    # Decimate to the target.
    tris = sum(len(p.vertices) - 2 for p in obj.data.polygons)
    target = TRIS[part]
    if tris > target:
        mod = obj.modifiers.new("dec", "DECIMATE")
        mod.decimate_type = "COLLAPSE"
        mod.ratio = target / tris
        mod.use_collapse_triangulate = True
        bpy.ops.object.modifier_apply(modifier=mod.name)
    # Origin at the pivot.
    obj.data.transform(Matrix.Translation(-origin))
    obj.location = origin
    return obj


def world_points(obj):
    return [obj.matrix_world @ v.co for v in obj.data.vertices]


def box_points(x0, x1, y0, y1, z0, z1):
    return [Vector((x, y, z)) for x in (x0, x1) for y in (y0, y1) for z in (z0, z1)]


def main():
    crane_path, magnet_path, out_dir = c.script_args()[:3]
    c.reset_scene()
    c.import_glb(magnet_path)
    magnet_src = [o for o in bpy.data.objects if o.type == "MESH"]
    for o in magnet_src:
        o.name = "MAGNET_" + o.name
    c.import_glb(crane_path)

    root = new_object(ID, None)
    parts = {}

    slew = to_vehicle(SLEW_AXIS)
    luff = to_vehicle(LUFF)
    tip = to_vehicle(TIP)

    origins = {"frame": Vector((0.0, 0.0, 0.0)), "crane_turntable": slew, "crane_boom": luff}
    for part, names in PARTS.items():
        objs = [m for n in names for m in meshes_under(n)]
        if part.startswith("wheel_"):
            pts = [FIX @ o.matrix_world @ Vector(b) for o in objs for b in o.bound_box]
            mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
            mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
            origins[part] = (mn + mx) / 2
            origins[part + "_size"] = mx - mn
        if part == "crane_hook":
            # Hang the hook under the boom tip on the rope.
            hook_top = to_vehicle(HOOK_TOP)
            shift = Vector((tip.x, tip.y, tip.z - ROPE_M)) - hook_top
            for o in objs:
                o.matrix_world = FIX.inverted() @ Matrix.Translation(shift) @ FIX @ o.matrix_world
            origins[part] = Vector((tip.x, tip.y, tip.z - ROPE_M))
            # Stand the hook up: the source stows it leaning. Its long axis
            # (block to bowl, the vertices' major axis) turns to vertical
            # about the rope point.
            pivot = origins[part]
            pts = [FIX @ o.matrix_world @ v.co for o in objs for v in o.data.vertices]
            mean = sum(pts, Vector()) / len(pts)
            cov = Matrix(((0.0,) * 3,) * 3)
            for q in pts:
                d = q - mean
                for a in range(3):
                    for b in range(3):
                        cov[a][b] += d[a] * d[b]
            axis = Vector((0.0, 0.0, 1.0))
            for _ in range(50):
                axis = (cov @ axis).normalized()
            if axis.z > 0:
                axis = -axis
            stand = (
                Matrix.Translation(pivot)
                @ axis.rotation_difference(Vector((0.0, 0.0, -1.0))).to_matrix().to_4x4()
                @ Matrix.Translation(-pivot)
            )
            for o in objs:
                o.matrix_world = FIX.inverted() @ stand @ FIX @ o.matrix_world
            # Plumb under the rope: the hook's bowl (its lowest few
            # centimetres; the J's shank sits to one side) on the rope's
            # line...
            # (the hook mesh alone: the rope piece `tros4` hangs lower)
            hook_pts = [
                FIX @ o.matrix_world @ v.co
                for o in objs
                if o.name.startswith("gak2")
                for v in o.data.vertices
            ]
            bottom = min(p.z for p in hook_pts)
            bowl = [p for p in hook_pts if p.z < bottom + 0.06]
            bx = sum(p.x for p in bowl) / len(bowl)
            by = sum(p.y for p in bowl) / len(bowl)
            plumb = Matrix.Translation((tip.x - bx, tip.y - by, 0.0))
            for o in objs:
                o.matrix_world = FIX.inverted() @ plumb @ FIX @ o.matrix_world
            # ...and the magnet centred under it, its ring (the top of its
            # bounds) hung through the bowl.
            for m in magnet_src:
                m.matrix_world = Matrix.Scale(MAGNET_SCALE, 4) @ m.matrix_world
            mag_pts = [FIX @ m.matrix_world @ v.co for m in magnet_src for v in m.data.vertices]
            cx = (min(p.x for p in mag_pts) + max(p.x for p in mag_pts)) / 2
            cy = (min(p.y for p in mag_pts) + max(p.y for p in mag_pts)) / 2
            top = max(p.z for p in mag_pts)
            hang = Matrix.Translation((tip.x - cx, tip.y - cy, bottom + RING_IN_BOWL_M - top))
            for m in magnet_src:
                m.matrix_world = FIX.inverted() @ hang @ FIX @ m.matrix_world
            objs = objs + magnet_src
        parts[part] = join_part(part, objs, origins[part])
        parts[part].parent = root

    # Drop everything else from the source.
    keep = set(parts.values()) | {root}
    for o in list(bpy.data.objects):
        if o not in keep:
            bpy.data.objects.remove(o, do_unlink=True)

    # Textures: resize to TEX_PX.
    for img in bpy.data.images:
        if img.size[0] > TEX_PX or img.size[1] > TEX_PX:
            s = TEX_PX / max(img.size[0], img.size[1])
            img.scale(max(1, int(img.size[0] * s)), max(1, int(img.size[1] * s)))

    # Collision hulls.
    hulls = []

    def hull(name, part, points):
        me = make_hull(name, [p - parts[part].location for p in points], 64)
        o = new_object(name, me, parent=parts[part])
        o.hide_render = True
        hulls.append((name, part, len(me.vertices)))

    fz0, fz1 = 0.42, 1.22
    hull("COL_frame_0", "frame", box_points(-1.25, 1.25, -3.55, 0.3, fz0, fz1))
    hull("COL_frame_cab", "frame", box_points(-1.28, 1.28, 0.35, 3.45, 0.6, 2.66))
    hull("COL_frame_rear", "frame", box_points(-1.25, 1.25, -4.1, -3.55, 0.4, 1.6))
    hull("COL_crane_turntable", "crane_turntable", world_points(parts["crane_turntable"]))
    hull("COL_crane_boom", "crane_boom", world_points(parts["crane_boom"]))
    hull("COL_crane_hook", "crane_hook", world_points(parts["crane_hook"]))

    # Anchors (local X is the hinge axis).
    anchors = []

    def add(name, pos, x_up=False):
        e = anchor(name, pos, root, x_up=x_up)
        anchors.append(e)

    wheels = []
    for k in ("fl", "fr", "rl", "rr"):
        w = origins["wheel_" + k]
        size = origins["wheel_" + k + "_size"]
        side = -1.0 if k[1] == "l" else 1.0
        fore = 1.0 if k[0] == "f" else -1.0
        inb = Vector((-side * 0.32, 0.0, 0.0))
        add("ANCHOR_wheel_" + k, w)
        add("ANCHOR_susp_" + k, w + inb + Vector((0.0, -fore * 0.7, 0.0)))
        add("ANCHOR_spring_" + k, w + inb + Vector((0.0, 0.0, 0.55)))
        add("ANCHOR_hub_" + k, w + inb)
        if k[0] == "f":
            add("ANCHOR_steer_" + k, w + inb, x_up=True)
        wheels.append((k, w, size.z / 2.0, size.x / 2.0))
    add("ANCHOR_diff_r", Vector((0.0, -2.47, 0.62)))
    add("ANCHOR_engine", Vector((0.0, 2.0, 1.1)))
    add("ANCHOR_trans", Vector((0.0, 1.0, 0.85)))
    add("ANCHOR_battery", Vector((0.7, 0.4, 0.9)))
    add("ANCHOR_chip", Vector((0.0, 0.6, 1.4)))
    add("ANCHOR_seat", Vector((-0.45, 1.6, 1.55)))
    add("ANCHOR_crane_turntable", slew, x_up=True)
    add("ANCHOR_crane_boom", luff)
    add("ANCHOR_crane_hook", tip)

    # Export, +Y up, forward -Z.
    os.makedirs(out_dir, exist_ok=True)
    glb = os.path.join(out_dir, ID + ".glb")
    bpy.ops.object.select_all(action="DESELECT")
    bpy.ops.export_scene.gltf(
        filepath=glb, export_format="GLB", export_yup=True, export_apply=True,
        export_image_format="AUTO", export_extras=False,
    )

    # Manifest.
    total = sum(c.tri_count(o) for o in parts.values())
    lines = [
        "// Generated by tools/blender/split_crane.py. Do not edit.",
        "// Positions and axes are glTF vehicle space: metres, +Y up, forward -Z, right +X,",
        "// origin on the ground midway between the first and last axle.",
        "// Sources (CC-BY-4.0): K-51 mobile crane by Randonavt, scrapyard magnet by C.U.V (Sketchfab).",
        "(",
        "    version: 1,",
        "    kind: Drivable,",
        '    source: "assets/source/k-51_mobile_crane.glb",',
        '    glb: "assets/vehicles/%s/%s.glb",' % (ID, ID),
        "    length_m: %.3f," % 8.0,
        "    scale_from_source: 1.0000,",
        "    triangles: %d," % total,
        "    parts: [",
    ]
    role = {"frame": "Frame"}
    for name, o in parts.items():
        r = role.get(name, "Wheel" if name.startswith("wheel_") else "Body")
        hs = ", ".join('"%s"' % h[0] for h in hulls if h[1] == name)
        lines.append('        (node: "%s", role: %s, origin: %s, triangles: %d, hulls: [%s]),'
                     % (name, r, gltf_vec(o.location), c.tri_count(o), hs))
    lines.append("    ],")
    lines.append("    wheels: [")
    for k, w, rad, hw in wheels:
        lines.append('        (node: "wheel_%s", centre: %s, radius_m: %.4f, half_width_m: %.4f),'
                     % (k, gltf_vec(w), rad, hw))
    lines.append("    ],")
    lines.append("    axles: [")
    lines.append('        (name: "f", wheels: ["wheel_fl", "wheel_fr"], steer: true, drive: false, dual: false),')
    lines.append('        (name: "r", wheels: ["wheel_rl", "wheel_rr"], steer: false, drive: true, dual: true),')
    lines.append("    ],")
    lines.append("    hulls: [")
    for n, p, v in hulls:
        lines.append('        (node: "%s", part: "%s", verts: %d),' % (n, p, v))
    lines.append("    ],")
    lines.append("    anchors: [")
    for e in anchors:
        lines.append('        (node: "%s", pos: %s, hinge: %s),'
                     % (e.name, gltf_vec(e.matrix_world.translation), gltf_axis(e)))
    lines.append("    ],")
    lines.append(")")
    with open(os.path.join(out_dir, ID + ".ron"), "w") as f:
        f.write("\n".join(lines) + "\n")
    print("crane: %d triangles, glb %.2f MB" % (total, os.path.getsize(glb) / 1048576))


main()
