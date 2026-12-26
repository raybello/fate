"""Shared helpers for the headless Blender scripts in tools/blender/.

Run every script as:
    Blender -b --factory-startup --python tools/blender/<script>.py -- <args>
"""
import math
import sys

import bpy
from mathutils import Vector


def script_args():
    """Arguments after the `--` separator."""
    argv = sys.argv
    return argv[argv.index("--") + 1:] if "--" in argv else []


def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def import_glb(path):
    bpy.ops.import_scene.gltf(filepath=path)


def world_bounds(objs):
    pts = [o.matrix_world @ Vector(c) for o in objs for c in o.bound_box]
    mn = Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
    mx = Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
    return mn, mx


def tri_count(obj):
    return sum(len(p.vertices) - 2 for p in obj.data.polygons)


def setup_render(res=1024, transparent=False):
    """Workbench, textured, deterministic: no sampling noise, so re-runs match."""
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_WORKBENCH"
    scene.render.resolution_x = res
    scene.render.resolution_y = res
    scene.render.resolution_percentage = 100
    scene.render.film_transparent = transparent
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGBA" if transparent else "RGB"
    scene.render.image_settings.compression = 100
    # No date/time/host stamps in the PNG metadata, so re-runs are byte-identical.
    scene.render.use_stamp = False
    for attr in dir(scene.render):
        if attr.startswith("use_stamp_"):
            try:
                setattr(scene.render, attr, False)
            except (AttributeError, TypeError):
                pass
    scene.view_settings.view_transform = "Standard"
    shading = scene.display.shading
    shading.light = "FLAT"
    shading.color_type = "TEXTURE"
    shading.show_shadows = False
    shading.show_cavity = True
    shading.cavity_type = "WORLD"
    shading.show_object_outline = True
    scene.display.render_aa = "16"
    if scene.world is None:
        scene.world = bpy.data.worlds.new("World")
    scene.world.color = (0.82, 0.84, 0.87)


def frame_camera(objs, direction=(1.0, -1.2, 0.7), up_axis="Y", margin=1.15, name="PreviewCam"):
    """Orthographic camera looking at the objects' bounds from `direction`."""
    mn, mx = world_bounds(objs)
    centre = (mn + mx) / 2
    radius = (mx - mn).length / 2
    cam_data = bpy.data.cameras.get(name) or bpy.data.cameras.new(name)
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = 2 * radius * margin
    cam = bpy.data.objects.get(name) or bpy.data.objects.new(name, cam_data)
    if cam.name not in bpy.context.scene.collection.objects:
        bpy.context.scene.collection.objects.link(cam)
    d = Vector(direction).normalized()
    cam.location = centre + d * (radius * 4 + 1)
    cam.rotation_euler = (-d).to_track_quat("-Z", up_axis).to_euler()
    cam_data.clip_end = radius * 10 + 10
    bpy.context.scene.camera = cam
    return cam


def render_to(path):
    bpy.context.scene.render.filepath = path
    bpy.ops.render.render(write_still=True)


def deg(x):
    return math.radians(x)
