// The rehearsal worker (src/rehearse.rs starts it from a blob): runs the
// page's own compiled wasm module, so what it compiles the page need not.
onmessage = async ({ data }) => {
  const wasm = await import(data.glue);
  await wasm.default({ module_or_path: data.module });
  for (const [path, bytes] of data.models) wasm.rehearse_model(path, bytes);
  wasm.rehearse(data.scene, data.seed);
  postMessage("done");
  close();
};
