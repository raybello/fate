"""Fit the Mission 2 pipe section to its cargo shape (FATE-52).

    Blender -b --factory-startup --python tools/blender/fit_pipe_section.py -- \
        <optimised.glb> assets/props/pipe_section

The source is one optimised GenCraft + TRELLIS.2 mesh of a long flanged
pipe. A lying cargo cylinder (`data/cargo/pipe_section.ron`) runs along the
bed (Fate Z, Blender Y) and is centred on the item's origin, so this turns
the pipe's long axis onto Blender Y, centres it, and scales it to
`LENGTH_M` long and `DIAMETER_M` across its flanges: the length shrinks
more than the width (the source is slender), which keeps the flanges round.
It names the mesh `pipe_section` and adds one `COL_pipe_section` convex
hull of at most 64 vertices. Nothing moves.

Writes <out>/pipe_section.glb and <out>/pipe_section.preview.png.
"""
import math
import os
import sys

import bpy
from mathutils import Matrix, Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _common as c  # noqa: E402
from _split import make_hull, new_object  # noqa: E402

LENGTH_M = 1.6
DIAMETER_M = 0.34


def bounds(o):
    # From the vertices: the object's cached bound box goes stale after a
    # mesh transform.
    pts = [v.co for v in o.data.vertices]
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def main():
    src, out = c.script_args()[:2]
    c.reset_scene()
    c.import_glb(src)
    meshes = [o for o in bpy.data.objects if o.type == "MESH"]
    bpy.ops.object.select_all(action="DESELECT")
    for o in meshes:
        o.select_set(True)
    bpy.context.view_layer.objects.active = meshes[0]
    if len(meshes) > 1:
        bpy.ops.object.join()
    pipe = bpy.context.view_layer.objects.active
    pipe.parent = None
    pipe.data.transform(pipe.matrix_world)
    pipe.matrix_world = Matrix.Identity(4)
    for o in list(bpy.data.objects):
        if o is not pipe:
            bpy.data.objects.remove(o, do_unlink=True)
    pipe.name = pipe.data.name = "pipe_section"
    mn, mx = bounds(pipe)
    size = mx - mn
    # The long axis onto Y.
    if size.x > size.y:
        pipe.data.transform(Matrix.Rotation(math.pi / 2, 4, "Z"))
    mn, mx = bounds(pipe)
    pipe.data.transform(Matrix.Translation(-(mn + mx) / 2))
    mn, mx = bounds(pipe)
    size = mx - mn
    across = max(size.x, size.z)
    pipe.data.transform(Matrix.Diagonal((DIAMETER_M / across, LENGTH_M / size.y, DIAMETER_M / across, 1.0)))
    hull = new_object(
        "COL_pipe_section",
        make_hull("COL_pipe_section", [v.co.copy() for v in pipe.data.vertices], 64),
        parent=pipe,
    )
    hull.hide_render = True
    mn, mx = bounds(pipe)
    print("PIPE size", tuple(round(v, 3) for v in (mx - mn)), "tris", c.tri_count(pipe), "hull", len(hull.data.vertices))

    os.makedirs(out, exist_ok=True)
    path = os.path.join(out, "pipe_section.glb")
    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLB", export_yup=True, export_apply=True,
        export_image_format="AUTO", export_extras=False, use_selection=True,
    )
    print("GLB", path, os.path.getsize(path))

    c.setup_render(1024, transparent=True)
    scene = bpy.context.scene
    cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
    scene.collection.objects.link(cam)
    scene.camera = cam
    d = Vector((1.0, 0.6, 0.55)).normalized()
    cam.location = d * 2.6
    cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
    cam.data.lens = 50
    scene.render.filepath = os.path.join(out, "pipe_section.preview.png")
    bpy.ops.render.render(write_still=True)


main()
