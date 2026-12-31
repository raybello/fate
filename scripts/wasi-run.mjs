// Runs a wasm32-wasip1 binary under Node's WASI with the arguments after it,
// for CPU timings of Rust code in V8 (the browser's engine) without a page.
// Usage: node scripts/wasi-run.mjs <file.wasm> [args...]
import { readFile } from "node:fs/promises";
import { WASI } from "node:wasi";
import { argv } from "node:process";

const wasi = new WASI({ version: "preview1", args: argv.slice(2), env: {} });
const module = await WebAssembly.compile(await readFile(argv[2]));
const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
wasi.start(instance);
