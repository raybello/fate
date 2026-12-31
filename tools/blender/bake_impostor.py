"""Bake a tree's impostor atlas (FATE-128): 8 views around the vertical axis.

    Blender -b --factory-startup --python tools/blender/bake_impostor.py -- \
        IN.glb OUT_DIR ID [--px 512] [--views 8]

Writes, next to the tree:

- `ID.impostor.png`: the colour atlas, RGBA, views in a 4 x 2 grid (view k
  at column k % 4, row k / 4, row 0 at the top), each `px` square. Unlit:
  the base colour only (no baked sun or shadow), so the game lights the card
  like the tree; alpha is the tree's silhouette, for the cutout.
- `ID.impostor_normal.png`: the normal atlas in the same layout: each
  pixel's surface normal in the view's camera frame (x right, y up, z toward
  the camera), stored as (n + 1) / 2 in RGB, alpha as the colour atlas.
- `ID.impostor.ron`: the layout, and where the trunk base and the top are.

View k looks at the tree from yaw k * 360 / views degrees about +Y (glTF
frame), starting from +Z (the tree's front), turning counter-clockwise seen
from above. Every view is an orthographic square of `view_m` metres, centred
horizontally on the model's origin (the trunk base), with the base
`base_v` of the way up from the bottom edge of the cell.

Blender space here: x right, y forward, z up (glTF x, z, -y).
"""
import math
import os
import sys

import bpy
from mathutils import Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402


def args():
    a = c.script_args()
    src, out_dir, ident = a[0], a[1], a[2]
    opt = {a[i]: a[i + 1] for i in range(3, len(a) - 1, 2)}
    return src, out_dir, ident, int(opt.get("--px", "512")), int(opt.get("--views", "8"))


def render_meshes():
    return [o for o in bpy.data.objects
            if o.type == "MESH" and not o.name.startswith(("COL_", "ANCHOR_"))]


def bounds(objs):
    pts = [o.matrix_world @ Vector(cn) for o in objs for cn in o.bound_box]
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def base_colour_input(mat):
    """The socket that feeds the base colour (a texture, or the value)."""
    if not mat or not mat.use_nodes:
        return None, (0.5, 0.5, 0.5, 1.0)
    for n in mat.node_tree.nodes:
        if n.type == "BSDF_PRINCIPLED":
            s = n.inputs["Base Color"]
            if s.is_linked:
                return s.links[0].from_socket, None
            return None, tuple(s.default_value)
    return None, (0.5, 0.5, 0.5, 1.0)


def make_unlit(mat):
    """An emission-only copy: the base colour, no lighting."""
    sock, value = base_colour_input(mat)
    m = mat.copy() if mat else bpy.data.materials.new("unlit")
    m.use_nodes = True
    nt = m.node_tree
    out = next((n for n in nt.nodes if n.type == "OUTPUT_MATERIAL"), None) or nt.nodes.new(
        "ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    if sock is not None:
        # The copied tree holds the same texture node; find its twin by name.
        src = nt.nodes.get(sock.node.name)
        nt.links.new(src.outputs[sock.name], em.inputs["Color"])
    else:
        em.inputs["Color"].default_value = value
    nt.links.new(em.outputs["Emission"], out.inputs["Surface"])
    return m


def make_normal():
    """Emission of the camera-space normal as (n + 1) / 2."""
    m = bpy.data.materials.new("impostor_normal")
    m.use_nodes = True
    nt = m.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    geo = nt.nodes.new("ShaderNodeNewGeometry")
    vt = nt.nodes.new("ShaderNodeVectorTransform")
    vt.vector_type = "NORMAL"
    vt.convert_from = "WORLD"
    vt.convert_to = "CAMERA"
    # Blender's camera frame looks down -Z with +Y up: flip z so +z points
    # toward the camera, as the atlas stores it.
    flip = nt.nodes.new("ShaderNodeVectorMath")
    flip.operation = "MULTIPLY"
    flip.inputs[1].default_value = (1.0, 1.0, -1.0)
    half = nt.nodes.new("ShaderNodeVectorMath")
    half.operation = "MULTIPLY_ADD"
    half.inputs[1].default_value = (0.5, 0.5, 0.5)
    half.inputs[2].default_value = (0.5, 0.5, 0.5)
    em = nt.nodes.new("ShaderNodeEmission")
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    nt.links.new(geo.outputs["Normal"], vt.inputs["Vector"])
    nt.links.new(vt.outputs["Vector"], flip.inputs[0])
    nt.links.new(flip.outputs["Vector"], half.inputs[0])
    nt.links.new(half.outputs["Vector"], em.inputs["Color"])
    nt.links.new(em.outputs["Emission"], out.inputs["Surface"])
    return m


def setup(px):
    sc = bpy.context.scene
    engines = [e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items]
    sc.render.engine = "BLENDER_EEVEE" if "BLENDER_EEVEE" in engines else "BLENDER_EEVEE_NEXT"
    sc.render.resolution_x = px
    sc.render.resolution_y = px
    sc.render.film_transparent = True
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.view_settings.view_transform = "Standard"
    sc.view_settings.look = "None"
    w = bpy.data.worlds.new("black")
    w.color = (0.0, 0.0, 0.0)
    sc.world = w
    cam = bpy.data.objects.new("ImpostorCam", bpy.data.cameras.new("ImpostorCam"))
    sc.collection.objects.link(cam)
    sc.camera = cam
    cam.data.type = "ORTHO"
    return sc, cam


def render_views(sc, cam, views, view_m, centre_z, dist, px, tmp, tag):
    files = []
    for k in range(views):
        yaw = 2.0 * math.pi * k / views
        # glTF +Z (front) is Blender -Y; turn about Blender +Z.
        d = Vector((-math.sin(yaw), -math.cos(yaw), 0.0))
        cam.location = Vector((0.0, 0.0, centre_z)) + d * dist
        cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
        cam.data.ortho_scale = view_m
        cam.data.clip_end = dist * 4.0
        sc.render.filepath = os.path.join(tmp, "%s_%d.png" % (tag, k))
        bpy.ops.render.render(write_still=True)
        files.append(sc.render.filepath)
    return files


def atlas(files, px, cols, rows, path):
    import numpy as np
    out = np.zeros((rows * px, cols * px, 4), dtype=np.float32)
    for k, f in enumerate(files):
        img = bpy.data.images.load(f)
        a = np.array(img.pixels[:], dtype=np.float32).reshape(px, px, 4)
        bpy.data.images.remove(img)
        col, row = k % cols, k // cols
        # Blender pixels run bottom-up; atlas row 0 is the top.
        y0 = (rows - 1 - row) * px
        out[y0:y0 + px, col * px:(col + 1) * px] = a
    im = bpy.data.images.new("atlas", cols * px, rows * px, alpha=True)
    im.pixels = out.ravel().tolist()
    im.filepath_raw = path
    im.file_format = "PNG"
    im.save()


def main():
    src, out_dir, ident, px, views = args()
    c.reset_scene()
    c.import_glb(src)
    for o in bpy.data.objects:
        if o.name.startswith(("COL_", "ANCHOR_")):
            o.hide_render = True
    objs = render_meshes()
    mn, mx = bounds(objs)
    height = mx.z - max(mn.z, 0.0)
    reach = max(abs(mn.x), abs(mx.x), abs(mn.y), abs(mx.y))
    # One square for every view: as tall as the tree, as wide as its widest
    # reach either side of the trunk.
    view_m = max(mx.z - mn.z, 2.0 * reach) * 1.04
    base_v = (0.0 - (mn.z + (mx.z - mn.z) / 2.0 - view_m / 2.0)) / view_m
    centre_z = mn.z + (mx.z - mn.z) / 2.0
    dist = view_m * 2.0
    sc, cam = setup(px)
    tmp = os.path.join(out_dir, ".impostor_tmp")
    os.makedirs(tmp, exist_ok=True)
    cols, rows = 4, (views + 3) // 4
    originals = {o.name: [s.material for s in o.material_slots] for o in objs}
    for o in objs:
        for s in o.material_slots:
            s.material = make_unlit(s.material)
    colour = render_views(sc, cam, views, view_m, centre_z, dist, px, tmp, "c")
    normal_mat = make_normal()
    for o in objs:
        for s in o.material_slots:
            s.material = normal_mat
    normal = render_views(sc, cam, views, view_m, centre_z, dist, px, tmp, "n")
    atlas(colour, px, cols, rows, os.path.join(out_dir, ident + ".impostor.png"))
    atlas(normal, px, cols, rows, os.path.join(out_dir, ident + ".impostor_normal.png"))
    for f in colour + normal:
        os.remove(f)
    os.rmdir(tmp)
    del originals
    with open(os.path.join(out_dir, ident + ".impostor.ron"), "w") as f:
        f.write(
            "// Impostor atlas of %s (FATE-128), baked by tools/blender/bake_impostor.py\n"
            "// from %s.glb: %d views around +Y, view k at yaw k * %g degrees from the\n"
            "// front (+Z), counter-clockwise seen from above, in a %d x %d grid (row 0 at the\n"
            "// top). Each view is an orthographic square of view_m metres centred on\n"
            "// the trunk; the trunk base is base_v of the way up a cell, the top\n"
            "// height_m above it. Colour is unlit base colour with alpha; the normal\n"
            "// atlas holds camera-frame normals as (n + 1) / 2.\n"
            "(\n"
            "    version: 1,\n"
            "    colour: \"%s.impostor.png\",\n"
            "    normal: Some(\"%s.impostor_normal.png\"),\n"
            "    views: %d,\n"
            "    grid: (%d, %d),\n"
            "    view_px: %d,\n"
            "    view_m: %.3f,\n"
            "    base_v: %.4f,\n"
            "    height_m: %.3f,\n"
            "    radius_m: %.3f,\n"
            ")\n" % (ident, ident, views, 360.0 / views, cols, rows, ident, ident, views,
                     cols, rows, px, view_m, base_v, height, reach))
    print("IMPOSTOR %s: %d views, view %.2f m, height %.2f m, base_v %.3f" % (
        ident, views, view_m, height, base_v))


main()
