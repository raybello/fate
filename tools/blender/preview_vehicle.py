"""Gallery previews of a split vehicle glb (FATE-108).

    Blender -b --factory-startup --python tools/blender/preview_vehicle.py -- \
        assets/vehicles/sedan/sedan.glb docs/assets/img/vehicles/sedan

Writes, at 640 px (Workbench, deterministic, no stamps), as JPEG (quality
88) to keep all 17 vehicles' renders under 1 MB:
- exploded.jpg  textured, parts pushed apart by role and position
- hulls.jpg     COL_* hulls coloured by part, ANCHOR_* as axes

The pickup's larger set of renders comes from preview_pickup.py (FATE-95).
"""
import os
import sys

import bpy
from mathutils import Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from preview_pickup import axis_markers, col_objects, colour_for, part_objects, set_visible  # noqa: E402

FRONT = (-1.0, 1.25, 0.7)  # front-left, above (Blender: forward +Y, left -X)
RES = 640


def explode_offset(o, mn, mx):
    """Blender vehicle space: x right, y forward, z up. Offsets grow with the
    vehicle's size so a bus explodes as legibly as a sedan."""
    name = o.name
    size = mx - mn
    k = max(0.8, min(2.5, 0.6 * size.x))
    p = o.location
    side = -1.0 if p.x < 0 else 1.0
    if name.startswith("wheel_"):
        return Vector((side * 0.8 * k, 0.0, 0.0))
    if name.startswith("hub_"):
        return Vector((side * 0.4 * k, 0.0, 0.0))
    if name.startswith("chunk_"):
        ctr = (mn + mx) / 2
        d = Vector((p.x - ctr.x, p.y - ctr.y, 0.0))
        if d.length < 1e-3:
            d = Vector((0.0, 1.0, 0.0))
        return d.normalized() * 0.4 * k + Vector((0.0, 0.0, 0.3 * k))
    if name in ("panel_roof", "panel_hood", "panel_trunk", "turret") or name.startswith("panel_hatch"):
        fwd = 0.6 * k if name == "panel_hood" else (-0.25 * k if name == "panel_trunk" else 0.0)
        return Vector((0.0, fwd, 0.9 * k))
    if name.startswith("panel_door_rear") or name.startswith("panel_tailgate"):
        return Vector((0.0, -0.8 * k, 0.0))
    if name.startswith("panel_fender"):
        return Vector((side * 0.55 * k, 0.15 * k, 0.25 * k))
    if name.startswith("panel_") or name.startswith("armour_"):
        if abs(p.x) > 0.3 * size.x / 2:
            return Vector((side * 0.65 * k, 0.0, 0.1 * k))
        fwd = 1.0 if p.y > 0 else -1.0
        return Vector((0.0, fwd * 0.6 * k, 0.2 * k))
    if name.startswith("bogie"):
        fwd = 1.0 if p.y > 0 else -1.0
        return Vector((0.0, fwd * 0.8 * k, -0.6 * k))
    if name in ("body", "bed") or name.startswith("body_"):
        return Vector((0.0, -0.3 * k, 0.9 * k)) if name != "bed" else Vector((0.0, -0.9 * k, 0.35 * k))
    return Vector((0.0, 0.0, 0.0))


def main():
    glb, out = c.script_args()[:2]
    os.makedirs(out, exist_ok=True)
    out = os.path.abspath(out)
    c.reset_scene()
    c.import_glb(glb)
    c.setup_render(RES)
    img = bpy.context.scene.render.image_settings
    img.file_format = "JPEG"
    img.color_mode = "RGB"
    img.quality = 88
    shading = bpy.context.scene.display.shading
    parts = sorted(part_objects(), key=lambda o: o.name)
    cols = sorted(col_objects(), key=lambda o: o.name)
    anchors = sorted((o for o in bpy.data.objects if o.type == "EMPTY" and o.name.startswith("ANCHOR_")),
                     key=lambda o: o.name)
    mn, mx = c.world_bounds(parts)
    size = max((mx - mn).x, (mx - mn).y, (mx - mn).z)

    # Hulls over a ghosted body, anchors as axes scaled to the vehicle.
    shading.color_type = "OBJECT"
    shading.light = "STUDIO"
    for i, o in enumerate(cols):
        o.display_type = "SOLID"
        part = o.parent.name if o.parent is not None else o.name
        o.color = colour_for(part, i)
    markers = axis_markers(anchors, size=max(0.18, size * 0.03))
    for o in markers:
        o.hide_render = False
    set_visible(cols + markers + anchors)
    shading.show_xray = True
    shading.xray_alpha = 0.55
    c.frame_camera(parts, direction=FRONT, margin=1.05)
    c.render_to(os.path.join(out, "hulls.jpg"))
    shading.show_xray = False

    shading.color_type = "TEXTURE"
    shading.light = "FLAT"
    for o in markers:
        o.hide_render = True
    set_visible(parts)
    for o in parts:
        o.location = o.location + explode_offset(o, mn, mx)
    bpy.context.view_layer.update()
    c.frame_camera(parts, direction=FRONT, margin=1.05)
    c.render_to(os.path.join(out, "exploded.jpg"))
    print("PREVIEW ok -> %s" % out)


main()
