// FATE-105: run from a clone of the 00GameDevs VFX Library with three@0.187
// installed: `node dump.mjs <id>...` writes /tmp/fate-vfx-src/dump/<id>.json.
// Dumps each effect's draw list: shaders, defines, uniforms, geometry, blend
// state, and uniform values sampled over its lifecycle.
const THREE = await import(process.cwd() + '/node_modules/three/build/three.module.js');
import fs from 'node:fs';
const ids = process.argv.slice(2);
const files = {
  'smoke-puff':'smoke/smoke-puff','smoke-column':'smoke/smoke-column','steam-jet':'smoke/steam-jet',
  'energy-burst':'explosions/energy-burst','fire-explosion':'explosions/fire-explosion','shockwave':'explosions/shockwave',
  'dust-devil':'vortices/dust-devil','astral-gate':'portals/astral-gate','energy-vortex':'vortices/energy-vortex',
  'soul-siphon':'beams/soul-siphon','meteor-strike':'area/meteor-strike','impact-frame':'screen/impact-frame',
  // Mission 1 (FATE-37): the seed's arrival and the valley fog.
  'astral-convergence':'explosions/astral-convergence','ground-fog':'smoke/ground-fog',
  // FATE-49: machine gun rounds (tracers).
  'plasma-bolt':'projectiles/plasma-bolt',
  // FATE-130: the Storm Host strike (Conduit), on its own runtime.
  'crimson-slash-hit':'explosions/crimson-slash-hit'};
// Options passed to the library before dumping. crimson-slash-hit is
// recoloured to Fate's resonance in the library itself, so its derived core,
// ink and smoke colours follow; it writes linear colour (Fate's HDR target),
// and is anchored at the hit point, not at a character's chest.
const options = {
  'crimson-slash-hit': {colorCrimson:'#7a3cff', colorGold:'#33e8ff', outputColorSpace:'linear', originHeight:0},
};
function val(v){
  if (v===null||v===undefined) return null;
  if (typeof v==='number'||typeof v==='boolean') return v;
  if (v.isColor) return {color:[v.r,v.g,v.b]};
  if (v.isVector2) return {vec2:[v.x,v.y]};
  if (v.isVector3) return {vec3:[v.x,v.y,v.z]};
  if (v.isVector4) return {vec4:[v.x,v.y,v.z,v.w]};
  if (v.isMatrix4) return {mat4:Array.from(v.elements)};
  if (v.isMatrix3) return {mat3:Array.from(v.elements)};
  if (v.isTexture) return {texture:v.name||v.uuid, w:v.image?.width, h:v.image?.height};
  if (Array.isArray(v)) return v.map(val);
  return {other:String(v.constructor?.name)};
}
for (const id of ids) {
  const mod = await import(process.cwd() + '/effects/'+files[id]+'.js');
  const fx = mod.default(options[id] || {});
  const out = {id, keys:Object.keys(fx), draws:[]};
  const root = fx.group || fx.scene || null;
  // Some runtimes (meteor-strike) build meshes on the first updates.
  if (process.env.WARM) for (let i = 0; i < Number(process.env.WARM); i++) fx.update(1/60);
  const mats = new Map();
  if (root) {
    root.updateMatrixWorld(true);
    root.traverse(o => {
      if (!o.isMesh && !o.isPoints && !o.isLine) return;
      const m = o.material, g = o.geometry;
      const attrs = {};
      for (const [k,a] of Object.entries(g.attributes)) attrs[k]={itemSize:a.itemSize,count:a.count,instanced:!!a.isInstancedBufferAttribute,data:Array.from(a.array)};
      const d = {name:o.name, type:o.type, renderOrder:o.renderOrder, visible:o.visible, matrix:Array.from(o.matrixWorld.elements),
        instanceCount:g.instanceCount===Infinity?null:g.instanceCount, index:g.index?Array.from(g.index.array):null, attrs,
        material:{type:m.type, uuid:m.uuid, transparent:m.transparent, depthWrite:m.depthWrite, depthTest:m.depthTest, side:m.side, blending:m.blending,
          blendSrc:m.blendSrc, blendDst:m.blendDst, blendEquation:m.blendEquation, defines:m.defines, vertexShader:m.vertexShader, fragmentShader:m.fragmentShader,
          uniformNames:Object.keys(m.uniforms||{}),
          uniformValues:Object.fromEntries(Object.entries(m.uniforms||{}).map(([n,x])=>[n,val(x.value)])), color:m.color?[m.color.r,m.color.g,m.color.b]:null, opacity:m.opacity}};
      out.draws.push(d); mats.set(m.uuid, m);
    });
  }
  // Sample uniforms over the lifecycle: start, then loop, then stop.
  const samples=[]; const dt=1/60;
  const dur = 6.0;
  for (let i=0;i<Math.round(dur/dt);i++){
    const t=i*dt;
    if (Math.abs(t-3.0)<dt/2 && fx.stop) fx.stop();
    fx.update(dt);
    if (i%6===0){ const u={}; for (const [k,m] of mats) { u[k]={}; for (const [n,x] of Object.entries(m.uniforms||{})) u[k][n]=val(x.value);} 
      const vis={}; root && root.traverse(o=>{ if(o.isMesh) vis[o.uuid]=[o.visible, Array.from(o.matrixWorld.elements), o.geometry.instanceCount===Infinity?null:o.geometry.instanceCount]; });
      samples.push({t:t+dt, phase:fx.phase, finished:fx.finished, uniforms:u, objects:vis}); }
    if (root) root.updateMatrixWorld(true);
  }
  out.samples=samples;
  fs.writeFileSync('/tmp/fate-vfx-src/dump/'+id+'.json', JSON.stringify(out));
  console.log(id, 'draws', out.draws.length, 'keys', out.keys.join(','));
}
