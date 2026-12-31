"""Rebuild a small TRELLIS mesh as a closed low-poly mesh with its colour
baked on (FATE-128 small rocks).

    Blender -b --factory-startup --python tools/blender/bake_lowpoly.py -- \
        IN.glb OUT.glb ID --tris 600 --size 0.6 [--tex 512] [--preview OUT.png]

TRELLIS rock shells are layered and full of thin pieces, so decimating them
to a few hundred triangles tears holes. This voxel-remeshes the mesh into
one closed surface (`VOXELS` cells across its largest side), decimates that to
`--tris`, unwraps it, and bakes the original's base colour onto a
`--tex`-pixel texture (Cycles, selected to active). It scales the result so
its largest side is `--size` m, with the base at the origin, centred, as one
node `ID`, with no collision.

Blender space here: x right, y forward, z up (glTF x, z, -y).
"""
import os
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402

# Voxel cells across the largest side.
VOXELS = 48


def main():
    a = c.script_args()
    src, out, ident = a[0], a[1], a[2]
    opt = {a[i]: a[i + 1] for i in range(3, len(a) - 1, 2)}
    tris = int(opt.get("--tris", "600"))
    size = float(opt.get("--size", "0.6"))
    tex = int(opt.get("--tex", "512"))
    preview = opt.get("--preview")
    c.reset_scene()
    c.import_glb(src)
    ms = [o for o in bpy.data.objects if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for o in ms:
        o.select_set(True)
    bpy.context.view_layer.objects.active = ms[0]
    if len(ms) > 1:
        bpy.ops.object.join()
    hi = bpy.context.view_layer.objects.active
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    # Scale to the height, base at 0, centred.
    pts = [hi.matrix_world @ v.co for v in hi.data.vertices]
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    s = size / max(mx.x - mn.x, mx.y - mn.y, mx.z - mn.z, 1e-4)
    height = (mx.z - mn.z) * s
    hi.data.transform(Matrix.Translation((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z)))
    hi.data.transform(Matrix.Scale(s, 4))
    # The low mesh: remesh, decimate, unwrap.
    lo = hi.copy()
    lo.data = hi.data.copy()
    lo.name = ident
    bpy.context.scene.collection.objects.link(lo)
    rm = lo.modifiers.new("remesh", "REMESH")
    rm.mode = "VOXEL"
    rm.voxel_size = size / VOXELS
    bpy.context.view_layer.objects.active = lo
    bpy.ops.object.select_all(action="DESELECT")
    lo.select_set(True)
    bpy.ops.object.modifier_apply(modifier="remesh")
    faces = max(len(lo.data.polygons), 1)
    dec = lo.modifiers.new("decimate", "DECIMATE")
    dec.ratio = min(1.0, tris / (2.0 * faces))
    dec.use_collapse_triangulate = True
    bpy.ops.object.modifier_apply(modifier="decimate")
    tri = lo.modifiers.new("tri", "TRIANGULATE")
    bpy.ops.object.modifier_apply(modifier="tri")
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.smart_project(angle_limit=1.15, island_margin=0.02)
    bpy.ops.object.mode_set(mode="OBJECT")
    # A material with an empty image to bake into.
    img = bpy.data.images.new(ident, tex, tex)
    mat = bpy.data.materials.new(ident)
    mat.use_nodes = True
    nt = mat.node_tree
    bsdf = nt.nodes.get("Principled BSDF")
    bsdf.inputs["Roughness"].default_value = 0.9
    node = nt.nodes.new("ShaderNodeTexImage")
    node.image = img
    nt.links.new(node.outputs["Color"], bsdf.inputs["Base Color"])
    nt.nodes.active = node
    lo.data.materials.clear()
    lo.data.materials.append(mat)
    # Bake the high mesh's colour onto it.
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    sc.cycles.samples = 4
    sc.render.bake.use_selected_to_active = True
    sc.render.bake.cage_extrusion = size * 0.04
    sc.render.bake.margin = 4
    bpy.ops.object.select_all(action="DESELECT")
    hi.select_set(True)
    lo.select_set(True)
    bpy.context.view_layer.objects.active = lo
    bpy.ops.object.bake(type="DIFFUSE", pass_filter={"COLOR"})
    img.pack()
    bpy.data.objects.remove(hi)
    n = sum(len(p.vertices) - 2 for p in lo.data.polygons)
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out, export_format="GLB", export_yup=True, export_apply=False,
        export_image_format="JPEG", export_jpeg_quality=85, export_extras=False,
        use_selection=True,
    )
    print("LOWPOLY %s: %d tris, %d px, %d bytes" % (ident, n, tex, os.path.getsize(out)))
    if preview:
        c.setup_render(512, transparent=True)
        c.frame_camera([lo], direction=(1.0, -1.4, 0.9), up_axis="Z")
        c.render_to(preview)


main()
