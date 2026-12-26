// FATE-18 benchmark worker. The page starts one per build variant. The
// browser's main thread may not block on atomics, so the benchmark (and the
// rayon pool that wasm-bindgen-rayon starts from here) runs in a worker.
self.onmessage = async ({ data }) => {
  const { variant, threads, reps, simdPoints } = data;
  try {
    const m = await import(`./bench/${variant}/fate_client_web.js`);
    await m.default();
    // bench_info() asks rayon for its thread count, which creates rayon's
    // global pool, so start the worker pool first.
    if (JSON.parse(m.bench_build()).atomics) await m.initThreadPool(threads);
    const info = JSON.parse(m.bench_info());
    const single = JSON.parse(m.bench_mesh(false, reps));
    const pool = info.atomics ? JSON.parse(m.bench_mesh(true, reps)) : null;
    const simd = JSON.parse(m.bench_simd(simdPoints, reps));
    postMessage({ ok: true, variant, info, single, pool, simd });
  } catch (e) {
    postMessage({ ok: false, variant, error: String((e && e.stack) || e) });
  }
};
