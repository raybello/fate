# 0019: Local irradiance probes

- **Status:** Proposed
- **Plane:** FATE-128

Fate renders onto MSAA colour and depth targets on native and WebGPU, and
supports WebGL2. A screen-space approach would need sampleable scene depth,
a multisample depth strategy, and at least one more pass. It also loses
occluders outside the camera view, such as a tunnel roof. A local world-space
probe volume can reuse static physics geometry and shade through the existing
forward passes. It can see occluders outside the view and adds one filtered
texture lookup for fragments inside the volume.

Use the world-space approach with a configurable refresh budget.
Trace a fixed upward hemisphere from each selected probe. Weight rays by
their vertical component. Open rays estimate incident sky, while nearby
hits estimate a warm diffuse bounce proportional to the available sky.
The shader applies the sky term to ambient light and the bounce to diffuse
surfaces. It interpolates the volume in hardware and fades to legacy ambient
at the volume boundary. This approximates a single diffuse bounce and
ambient occlusion near static geometry. It does not trace direct or local
light bounces, or include transparent foliage without static colliders.

Edits become visible to the rays when the updated colliders arrive. A fully
sampled stationary grid revisits its cells in at most 63 frames on Low and
32 frames on High. New cells after camera movement get sampled nearest
first. The grid is client-local and the raycasts do not modify physics.

On WebGPU, Low held a 16.7 ms median and P95 in both Mission 1 and the
sandbox over three runs per scene. The optimized Metal runs averaged
8.58 ms and 10.34 ms with Low. This supports Low as the sandbox default on
those backends. It uses at most 10 static rays per frame. High is available
through a launch option. Other scenes and backends default to Off.

The [world rendering guide](../architecture/world-rendering.md#probe-captures-and-timings)
includes the measurement method, terrain-valley, tunnel and dusk comparisons.
The tree-cover comparison depends on the foliage assets.
