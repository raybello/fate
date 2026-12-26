// FATE-105: dumps meteor-strike's scene graph for the hand port of its
// choreography: every object (with the runtime's property name for it), its
// rest transform, draws, constructor-time seed arrays, colours, and world
// matrices sampled with seek(t) as a test fixture. Run from a library clone.
const THREE = await import(process.cwd() + '/node_modules/three/build/three.module.js');
import fs from 'node:fs';
const rt = await import(process.cwd() + '/runtime/meteorStrike.js');
const VFX = rt.MeteorStrikeVFX || rt.default?.MeteorStrikeVFX;
const scene = new THREE.Scene();
const vfx = new VFX(scene, {});
vfx.root.updateMatrixWorld(true);
const propOf = new Map();
for (const [k, v] of Object.entries(vfx)) if (v && (v.isObject3D || v.isMaterial)) propOf.set(v.uuid, k);
const objects = [];
const draws = [];
function val(v) {
  if (v === null || v === undefined) return null;
  if (typeof v === 'number' || typeof v === 'boolean') return v;
  if (v.isColor) return { color: [v.r, v.g, v.b] };
  if (v.isVector2) return { vec2: [v.x, v.y] };
  if (v.isVector3) return { vec3: [v.x, v.y, v.z] };
  if (v.isVector4) return { vec4: [v.x, v.y, v.z, v.w] };
  if (v.isMatrix4) return { mat4: Array.from(v.elements) };
  if (v.isTexture) return { texture: v.name || 'texture' };
  return { other: String(v.constructor?.name) };
}
vfx.root.traverse(o => {
  const m = o.material;
  const d = { uuid: o.uuid, name: o.name, prop: propOf.get(o.uuid) || null, type: o.type, parent: o.parent?.uuid ?? null,
    position: o.position.toArray(), quaternion: o.quaternion.toArray(), scale: o.scale.toArray(), rotation: [o.rotation.x, o.rotation.y, o.rotation.z, o.rotation.order],
    visible: o.visible, renderOrder: o.renderOrder, frustumCulled: o.frustumCulled };
  if (o.isMesh) {
    d.material = { prop: propOf.get(m.uuid) || null, uuid: m.uuid };
    d.count = o.isInstancedMesh ? o.count : null;
    d.instanceMatrix = o.isInstancedMesh ? Array.from(o.instanceMatrix.array) : null;
    d.draw = draws.length;
    const g = o.geometry, attrs = {};
    for (const [k, a] of Object.entries(g.attributes)) attrs[k] = { itemSize: a.itemSize, count: a.count, instanced: !!a.isInstancedBufferAttribute, data: Array.from(a.array) };
    if (o.isInstancedMesh) attrs.instanceMatrix = { itemSize: 16, count: o.count, instanced: true, data: Array.from(o.instanceMatrix.array) };
    draws.push({ name: o.name || d.prop || '', type: o.type, renderOrder: o.renderOrder, matrix: Array.from(o.matrixWorld.elements),
      instanceCount: o.isInstancedMesh ? o.count : null, index: g.index ? Array.from(g.index.array) : null, attrs,
      material: { type: m.type, transparent: m.transparent, depthWrite: m.depthWrite, depthTest: m.depthTest, side: m.side, blending: m.blending,
        blendSrc: m.blendSrc, blendDst: m.blendDst, defines: { ...(m.defines || {}), ...(o.isInstancedMesh ? { USE_INSTANCING: 1 } : {}) },
        vertexShader: m.vertexShader, fragmentShader: m.fragmentShader,
        uniformValues: Object.fromEntries(Object.entries(m.uniforms || {}).map(([n, x]) => [n, val(x.value)])) } });
  }
  objects.push(d);
});
const seeds = {};
for (const [k, v] of Object.entries(vfx)) {
  if (Array.isArray(v) && v.length && typeof v[0] === 'object' && !v[0].isObject3D && !v[0].isMaterial && !v[0].isBufferGeometry) seeds[k] = v;
  else if (typeof v === 'number' || typeof v === 'boolean') seeds[k] = v;
  else if (v && v.isVector3) seeds[k] = v.toArray();
}
const colors = Object.fromEntries(Object.entries(vfx.uColors).map(([k, u]) => [k, [u.value.r, u.value.g, u.value.b]]));
vfx.root.updateMatrixWorld(true);
fs.writeFileSync('/tmp/fate-vfx-src/dump/meteor-strike.json', JSON.stringify({ id: 'meteor-strike', draws, samples: [] }));
const fixture = [];
for (const t of [0.3, 0.9, 1.05, 1.4, 2.2, 3.6]) {
  vfx.seek(t);
  vfx.root.updateMatrixWorld(true);
  const objs = {};
  vfx.root.traverse(o => { if (o.isMesh) objs[o.uuid] = { visible: o.visible, world: Array.from(o.matrixWorld.elements),
    first: o.isInstancedMesh ? Array.from(o.instanceMatrix.array.slice(0, 16)) : null };
  });
  const uni = {};
  for (const [k, v] of Object.entries(vfx)) if (v && v.isMaterial && v.uniforms) uni[k] = Object.fromEntries(Object.entries(v.uniforms).filter(([, x]) => typeof x.value === 'number').map(([n, x]) => [n, x.value]));
  fixture.push({ t, envDarkness: vfx.envDarkness, objects: objs, uniforms: uni });
}
fs.writeFileSync('/tmp/fate-vfx-src/dump/meteor-graph.json', JSON.stringify({ objects, seeds, colors, fixture }));
console.log('objects', objects.length, 'seed keys', Object.keys(seeds).join(','));
