"""Lay an upright panel down flat (FATE-128 world dressing): a car door
meshed standing on its bottom edge is turned a quarter about x (Blender
space), so it lies on its face, then its base is put at z = 0 and it is
centred, ready for split_yard.py.

    Blender -b --factory-startup --python tools/blender/lay_flat.py -- IN.glb OUT.glb
"""
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402


def main():
    src, out = c.script_args()[:2]
    c.reset_scene()
    c.import_glb(src)
    meshes = [o for o in bpy.context.scene.objects if o.type == "MESH"]
    turn = Matrix.Rotation(math.radians(-90.0), 4, "X")
    for o in meshes:
        o.matrix_world = turn @ o.matrix_world
    bpy.context.view_layer.update()
    mn, mx = c.world_bounds(meshes)
    off = Vector((-(mn.x + mx.x) / 2, -(mn.y + mx.y) / 2, -mn.z))
    for o in meshes:
        o.matrix_world = Matrix.Translation(off) @ o.matrix_world
    bpy.context.view_layer.update()
    mn, mx = c.world_bounds(meshes)
    print("LAID dims", [round(x, 3) for x in (mx - mn)])
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out, export_format="GLB", export_yup=True, export_apply=True,
        export_image_format="JPEG", export_extras=False, use_selection=True,
    )


main()
