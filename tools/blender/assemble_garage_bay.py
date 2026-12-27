"""Assemble the settlement garage bay and the parts shelf from their
optimised GenCraft + TRELLIS.2 models (FATE-98).

    Blender -b --factory-startup --python tools/blender/assemble_garage_bay.py -- \
        <bay.glb> <door.glb> <shelf.glb> assets/props

The bay and its door come from two separate TRELLIS.2 models: a one-car
workshop bay with an open front, and a ribbed steel door panel. The door is
fitted into the bay's opening as its own node, so it moves:

| Part | Node | Moves | Pivot (glTF, m) | Axis | Limits |
| --- | --- | --- | --- | --- | --- |
| Bay | `bay` | no | origin, on the ground at the centre | - | - |
| Door | `door` | up and over, about its top edge | the hinge at the top of the opening | +X | 0 (closed, upright) to 90 degrees (open, flat under the roof) |

`ANCHOR_door` marks the hinge (its local X is the hinge axis). Collision is
four `COL_bay_*` boxes (the two side walls, the back wall and the roof) and
`COL_door` on the door node, so the closed door blocks the opening and the
open door lies under the roof. The shelf is one static node with one hull.

Space: metres, +Y up, the bay's opening faces forward (-Z), origin on the
ground at the centre. Only the base colour texture is kept (the renderer
draws albedo only), resized to TEX_PX and written as PNG (the renderer
decodes PNG only).

Writes <out>/garage_bay/garage_bay.glb and <out>/parts_shelf/parts_shelf.glb,
each with a <id>.preview.png.
"""
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import anchor, make_hull, new_object  # noqa: E402

TEX_PX = 512
# The opening, measured on the optimised bay after the turn (Blender: x
# right, y forward, z up), m.
OPENING_HALF_W = 1.78
OPENING_TOP = 2.5
FRONT_Y = 1.56
# Wall and roof slabs for the hulls, m.
WALL = 0.12
DOOR_THICK = 0.08


def import_joined(path, name):
    before = set(bpy.data.objects)
    c.import_glb(path)
    new = [o for o in bpy.data.objects if o not in before]
    meshes = [o for o in new if o.type == "MESH"]
    for o in meshes:
        o.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    if len(meshes) > 1:
        bpy.ops.object.join()
    obj = bpy.context.view_layer.objects.active
    bpy.ops.object.select_all(action="DESELECT")
    # Unparent from the import's empties, keeping the world transform.
    mw = obj.matrix_world.copy()
    obj.parent = None
    obj.matrix_world = mw
    for o in new:
        if o is not obj:
            bpy.data.objects.remove(o, do_unlink=True)
    obj.name = name
    obj.data.name = name
    # Bake the transform into the mesh.
    obj.data.transform(obj.matrix_world)
    obj.matrix_world = Matrix.Identity(4)
    return obj


def albedo_only(objs):
    """Unlink every texture but base colour, and resize the images."""
    for o in objs:
        for slot in o.material_slots:
            mat = slot.material
            if mat is None or not mat.use_nodes:
                continue
            bsdf = next((n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
            if bsdf is None:
                continue
            for name in ("Metallic", "Roughness", "Normal"):
                for link in list(bsdf.inputs[name].links):
                    mat.node_tree.links.remove(link)
            # Remove the image and helper nodes that no longer feed the
            # shader, so their images drop out of the file.
            base = {l.from_node for l in bsdf.inputs["Base Color"].links}
            for n in list(mat.node_tree.nodes):
                if n.type in ("TEX_IMAGE", "NORMAL_MAP", "SEPARATE_COLOR", "SEPRGB") and n not in base:
                    mat.node_tree.nodes.remove(n)
    for img in bpy.data.images:
        if img.size[0] > TEX_PX or img.size[1] > TEX_PX:
            s = TEX_PX / max(img.size[0], img.size[1])
            img.scale(max(1, int(img.size[0] * s)), max(1, int(img.size[1] * s)))
    # Drop images nothing uses any more.
    for img in list(bpy.data.images):
        if img.users == 0:
            bpy.data.images.remove(img)


def box(x0, x1, y0, y1, z0, z1):
    return [Vector((x, y, z)) for x in (x0, x1) for y in (y0, y1) for z in (z0, z1)]


def hull(name, parent, points):
    me = make_hull(name, [p - parent.matrix_world.translation for p in points], 64)
    o = new_object(name, me, parent=parent)
    o.hide_render = True
    return o


def preview(path, objs):
    """A 1024 px preview with a transparent background, three-quarter from
    the front, hulls and anchors hidden."""
    c.setup_render(1024, transparent=True)
    scene = bpy.context.scene
    for o in bpy.data.objects:
        if o.name.startswith("COL_") or o.type == "EMPTY":
            o.hide_render = True
    mn, mx = c.world_bounds(objs)
    centre = (mn + mx) / 2
    size = max(mx - mn)
    cam = bpy.data.objects.new("preview_cam", bpy.data.cameras.new("preview_cam"))
    scene.collection.objects.link(cam)
    scene.camera = cam
    d = Vector((0.85, 1.25, 0.65)).normalized()
    cam.location = centre + d * size * 2.2
    cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = 50
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True)
    bpy.data.objects.remove(cam, do_unlink=True)


def export(path, objs):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    bpy.ops.object.select_all(action="DESELECT")
    for o in objs:
        o.select_set(True)
        for ch in o.children_recursive:
            ch.select_set(True)
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLB", export_yup=True, export_apply=True,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )


def main():
    bay_src, door_src, shelf_src, out = c.script_args()[:4]
    c.reset_scene()

    # The bay: its opening faces -Y in the source, so turn it to face +Y
    # (Fate forward).
    bay = import_joined(bay_src, "bay")
    bay.data.transform(Matrix.Rotation(math.pi, 4, "Z"))
    mn, mx = c.world_bounds([bay])
    print("BAY bounds", tuple(round(v, 3) for v in mn), tuple(round(v, 3) for v in mx))

    # The door: scaled to fill the opening, its origin moved to the hinge
    # (its top edge, at the front of the bay).
    door = import_joined(door_src, "door")
    dmn, dmx = c.world_bounds([door])
    sx = (2.0 * OPENING_HALF_W) / (dmx.x - dmn.x)
    sz = OPENING_TOP / (dmx.z - dmn.z)
    sy = DOOR_THICK / (dmx.y - dmn.y)
    door.data.transform(Matrix.Translation(-Vector(((dmn.x + dmx.x) / 2, (dmn.y + dmx.y) / 2, dmx.z))))
    door.data.transform(Matrix.Diagonal((sx, sy, sz, 1.0)))
    hinge = Vector((0.0, FRONT_Y, OPENING_TOP))
    door.location = hinge
    door.parent = bay

    # Collision.
    hw = (mx.x - mn.x) / 2
    hull("COL_bay_left", bay, box(mn.x, mn.x + WALL, mn.y, mx.y, 0.0, mx.z - 0.3))
    hull("COL_bay_right", bay, box(mx.x - WALL, mx.x, mn.y, mx.y, 0.0, mx.z - 0.3))
    hull("COL_bay_back", bay, box(mn.x, mx.x, mn.y, mn.y + WALL, 0.0, mx.z - 0.3))
    hull("COL_bay_roof", bay, box(mn.x, mx.x, mn.y, mx.y, mx.z - 0.3, mx.z))
    # The door's hull, in door space (the door hangs below the hinge).
    me = make_hull(
        "COL_door",
        box(-OPENING_HALF_W, OPENING_HALF_W, -DOOR_THICK / 2, DOOR_THICK / 2, -OPENING_TOP, 0.0),
        64,
    )
    hd = new_object("COL_door", me, parent=door)
    hd.hide_render = True
    # The hinge: local X along the bay's width.
    anchor("ANCHOR_door", hinge, bay)

    albedo_only([bay, door])
    tris = c.tri_count(bay) + c.tri_count(door)
    print("BAY width %.2f m, opening %.2f x %.2f m, %d tris" % (2 * hw, 2 * OPENING_HALF_W, OPENING_TOP, tris))
    export(os.path.join(out, "garage_bay", "garage_bay.glb"), [bay])
    preview(os.path.join(out, "garage_bay", "garage_bay.preview.png"), [bay, door])

    # The shelf: static, one hull round it.
    for o in list(bpy.data.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    shelf = import_joined(shelf_src, "shelf")
    smn, smx = c.world_bounds([shelf])
    hull("COL_shelf", shelf, box(smn.x, smx.x, smn.y, smx.y, smn.z, smx.z))
    albedo_only([shelf])
    print("SHELF %d tris, %.2f x %.2f x %.2f m" % (c.tri_count(shelf), smx.x - smn.x, smx.y - smn.y, smx.z - smn.z))
    export(os.path.join(out, "parts_shelf", "parts_shelf.glb"), [shelf])
    preview(os.path.join(out, "parts_shelf", "parts_shelf.preview.png"), [shelf])


main()
