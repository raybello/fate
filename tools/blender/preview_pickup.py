"""Preview renders of a split vehicle glb.

    Blender -b --factory-startup --python tools/blender/preview_pickup.py -- \
        assets/vehicles/pickup/pickup.glb docs/assets/img/fate-95

Writes, at 1024 px (Workbench, deterministic):
- assembled.png  textured, three-quarter view
- exploded.png   textured, parts pushed apart along their roles
- parts.png      one flat colour per part node
- hulls.png      COL_* hulls in colour over a ghosted body, ANCHOR_* as axes
- side.png       textured side view
"""
import colorsys
import os
import sys

import bpy
from mathutils import Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402

FRONT = (-1.0, 1.25, 0.7)  # front-left, above (Blender: forward +Y, left -X)
REAR = (-1.0, -1.25, 0.75)  # rear-left, above


def explode_offset(name):
    """Blender vehicle space: x right, y forward, z up."""
    if name.startswith("wheel_") or name.startswith("hub_"):
        side = -1.0 if name[-1] == "l" else 1.0
        return Vector((side * (0.75 if name.startswith("wheel_") else 0.35), 0.0, 0.0))
    table = {
        "panel_hood": (0.0, 0.35, 0.75),
        "panel_roof": (0.0, 0.0, 0.8),
        "panel_door_l": (-0.7, 0.0, 0.1),
        "panel_door_r": (0.7, 0.0, 0.1),
        "panel_fender_fl": (-0.6, 0.2, 0.3),
        "panel_fender_fr": (0.6, 0.2, 0.3),
        "bed": (0.0, -1.0, 0.35),
    }
    return Vector(table.get(name, (0.0, 0.0, 0.0)))


def part_objects():
    return [o for o in bpy.data.objects if o.type == "MESH" and not o.name.startswith("COL_")]


def col_objects():
    return [o for o in bpy.data.objects if o.type == "MESH" and o.name.startswith("COL_")]


def set_visible(objs):
    keep = set(objs)
    for o in bpy.data.objects:
        if o.type in {"MESH", "EMPTY"}:
            o.hide_render = o not in keep


PART_COLOURS = {
    "frame": (0.62, 0.66, 0.72),
    "bed": (0.93, 0.55, 0.45),
    "panel_hood": (0.98, 0.82, 0.35),
    "panel_roof": (0.72, 0.52, 0.90),
    "panel_door_l": (0.35, 0.72, 0.95),
    "panel_door_r": (0.35, 0.72, 0.95),
    "panel_fender_fl": (0.95, 0.45, 0.70),
    "panel_fender_fr": (0.95, 0.45, 0.70),
}


def colour_for(name, i):
    if name in PART_COLOURS:
        return PART_COLOURS[name] + (1.0,)
    if name.startswith("wheel_"):
        return (0.25, 0.25, 0.27, 1.0)
    if name.startswith("hub_"):
        return (0.45, 0.85, 0.55, 1.0)
    r, g, b = colorsys.hsv_to_rgb((i * 0.618034) % 1.0, 0.55, 0.95)
    return (r, g, b, 1.0)


def axis_markers(empties, size=0.18):
    """Empties do not render; draw each ANCHOR_ as three thin boxes (X red, Y green, Z blue)."""
    made = []
    mats = {}
    for axis, rgb in (("X", (0.9, 0.1, 0.1)), ("Y", (0.1, 0.75, 0.1)), ("Z", (0.15, 0.3, 0.95))):
        m = bpy.data.materials.new("axis_" + axis)
        m.diffuse_color = rgb + (1.0,)
        mats[axis] = m
    for e in empties:
        for axis, idx in (("X", 0), ("Y", 1), ("Z", 2)):
            bpy.ops.mesh.primitive_cube_add(size=1.0)
            box = bpy.context.active_object
            dims = [0.015, 0.015, 0.015]
            dims[idx] = size * (1.6 if axis == "X" else 1.0)
            box.scale = dims
            off = Vector((0.0, 0.0, 0.0))
            off[idx] = dims[idx] / 2
            box.location = off
            box.parent = e
            box.data.materials.append(mats[axis])
            box.color = mats[axis].diffuse_color
            made.append(box)
    return made


def main():
    glb, out = c.script_args()[:2]
    os.makedirs(out, exist_ok=True)
    out = os.path.abspath(out)
    c.reset_scene()
    c.import_glb(glb)
    c.setup_render(1024)
    shading = bpy.context.scene.display.shading
    parts = sorted(part_objects(), key=lambda o: o.name)
    cols = sorted(col_objects(), key=lambda o: o.name)
    anchors = sorted((o for o in bpy.data.objects if o.type == "EMPTY" and o.name.startswith("ANCHOR_")),
                     key=lambda o: o.name)

    set_visible(parts)
    c.frame_camera(parts, direction=FRONT, margin=1.05)
    c.render_to(os.path.join(out, "assembled.png"))
    c.frame_camera(parts, direction=(-1.0, 0.0, 0.0), margin=1.02)
    c.render_to(os.path.join(out, "side.png"))

    shading.color_type = "OBJECT"
    shading.light = "STUDIO"
    for i, o in enumerate(parts):
        o.color = colour_for(o.name, i)
    c.frame_camera(parts, direction=FRONT, margin=1.05)
    c.render_to(os.path.join(out, "parts.png"))

    shading.color_type = "OBJECT"
    for i, o in enumerate(cols):
        o.display_type = "SOLID"
        part = o.parent.name if o.parent is not None else o.name
        o.color = colour_for(part, i)
    markers = axis_markers(anchors)
    for o in markers:
        o.hide_render = False
    for o in parts:
        o.color = (0.85, 0.85, 0.85, 1.0)
    set_visible(cols + markers + anchors)
    c.frame_camera(parts, direction=FRONT, margin=1.05)
    c.render_to(os.path.join(out, "hulls.png"))

    shading.color_type = "TEXTURE"
    shading.light = "FLAT"
    for o in markers:
        o.hide_render = True
    set_visible(parts)
    for o in parts:
        o.location = o.location + explode_offset(o.name)
    bpy.context.view_layer.update()
    c.frame_camera(parts, direction=REAR, margin=1.05)
    c.render_to(os.path.join(out, "exploded.png"))
    print("PREVIEW ok -> %s" % out)


if __name__ == "__main__":
    main()
