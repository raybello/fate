"""Name the settlement camp's static props and give each a collision hull
(FATE-52).

    Blender -b --factory-startup --python tools/blender/name_camp_props.py -- \
        assets/props workbench camp_tent crystal_seed grid_pylon smelter

Each prop is one optimised GenCraft + TRELLIS.2 mesh (none of them move).
This renames that mesh to the prop's id, so the game can name the node it
draws (`structure::StructureModel`), and adds one `COL_<id>` convex hull
of at most 64 vertices under it, from the mesh's own vertices. The model,
its JPEG texture and its preview are otherwise unchanged. The file is
rewritten in place. Running it again on a named file is a no-op apart from
rebuilding the hull.
"""
import os
import sys

import bpy

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import make_hull, new_object  # noqa: E402


def main():
    args = c.script_args()
    root, ids = args[0], args[1:]
    for pid in ids:
        path = os.path.join(root, pid, pid + ".glb")
        c.reset_scene()
        c.import_glb(path)
        meshes = [o for o in bpy.data.objects if o.type == "MESH" and not o.name.startswith("COL_")]
        for o in [o for o in bpy.data.objects if o.name.startswith("COL_")]:
            bpy.data.objects.remove(o, do_unlink=True)
        if len(meshes) != 1:
            raise SystemExit("%s: expected one render mesh, found %d" % (pid, len(meshes)))
        prop = meshes[0]
        prop.name = pid
        prop.data.name = pid
        pts = [prop.matrix_world @ v.co for v in prop.data.vertices]
        me = make_hull("COL_" + pid, [p - prop.matrix_world.translation for p in pts], 64)
        hull = new_object("COL_" + pid, me, parent=prop)
        hull.hide_render = True
        bpy.ops.object.select_all(action="DESELECT")
        prop.select_set(True)
        hull.select_set(True)
        bpy.ops.export_scene.gltf(
            filepath=path, export_format="GLB", export_yup=True, export_apply=True,
            export_image_format="AUTO", export_extras=False, use_selection=True,
        )
        print("PROP %s: %d tris, hull %d verts, %d bytes" % (
            pid, c.tri_count(prop), len(me.vertices), os.path.getsize(path)))


main()
