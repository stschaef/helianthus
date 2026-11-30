// Compile a JSON input with helia.wasm under node and print the JSON output.
//   node run_wasm.mjs <helia.wasm> <input.json>
// Used by tests/parity.rs (wasm vs native). Mirrors demos/src/heliawasm.ts.
import { readFileSync } from "node:fs";

const [wasmPath, inputPath] = process.argv.slice(2);
const { instance } = await WebAssembly.instantiate(readFileSync(wasmPath), {});
const ex = instance.exports;
const bytes = new TextEncoder().encode(readFileSync(inputPath, "utf8"));
const p = ex.helia_alloc(bytes.length);
new Uint8Array(ex.memory.buffer, p, bytes.length).set(bytes);
const r = ex.helia_compile(p, bytes.length);
process.stdout.write(new TextDecoder().decode(new Uint8Array(ex.memory.buffer, r, ex.helia_result_len())));
