// Runs a wasm32-wasip1 build of the vehicles30 runner under Node's WASI, for the
// FATE-13 wasm determinism check. Usage:
//   node run_wasi.mjs <vehicles30.wasm> <out dir> -- <runner args...>
// The out dir is preopened as /out, so pass `--out /out/report.json`.
import { readFile } from 'node:fs/promises';
import { WASI } from 'node:wasi';
import { argv } from 'node:process';

const [wasmPath, outDir, sep, ...args] = argv.slice(2);
if (!wasmPath || !outDir || sep !== '--') {
  console.error('usage: node run_wasi.mjs <wasm> <out dir> -- <args...>');
  process.exit(2);
}
const wasi = new WASI({ version: 'preview1', args: ['vehicles30', ...args], preopens: { '/out': outDir } });
const mod = await WebAssembly.compile(await readFile(wasmPath));
const inst = await WebAssembly.instantiate(mod, wasi.getImportObject());
process.exitCode = wasi.start(inst);
