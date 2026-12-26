// FATE-105: dumps impact-frame's post-process materials and its default
// sequence. Run from a clone of the library with three@0.187 installed.
const THREE = await import(process.cwd() + '/node_modules/three/build/three.module.js');
import fs from 'node:fs';
const made = [];
const orig = THREE.ShaderMaterial.prototype.setValues;
THREE.ShaderMaterial.prototype.setValues = function (v) {
  orig.call(this, v);
  if (v && v.fragmentShader) made.push(this);
};
const mod = await import(process.cwd() + '/effects/screen/impact-frame.js');
const pass = (mod.createImpactFramePass || mod.default)({});
const out = { defaults: mod.defaultOptions, materials: made.map(m => ({
  vertexShader: m.vertexShader, fragmentShader: m.fragmentShader, glslVersion: m.glslVersion,
  uniforms: Object.fromEntries(Object.entries(m.uniforms).map(([k, x]) => [k, x.value && x.value.isVector4 ? 'vec4' : Array.isArray(x.value) ? x.value.map(y => y && y.isVector4 ? [y.x, y.y, y.z, y.w] : y) : x.value && x.value.isVector2 ? [x.value.x, x.value.y] : x.value]))
})) };
// Sequence sampled at 60 fps after a trigger.
pass.trigger({ x: 0.5, y: 0.5 });
const samples = [];
for (let i = 0; i < 40; i++) { pass.update(1 / 60); samples.push({ t: (i + 1) / 60, active: pass.active, enabled: pass.enabled }); }
out.samples = samples;
fs.writeFileSync('/tmp/fate-vfx-src/dump/impact-frame.json', JSON.stringify(out));
console.log('materials', made.length, 'duration', pass.duration);
