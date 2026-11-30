// Loader for helia.wasm (crates/helia-wasm): a C ABI with JSON strings in linear
// memory, no wasm-bindgen. Works in browsers and in node.
//
//   const helia = await loadHelia(urlOrBytes);
//   const out = helia.compile({ entries: { hello: "#helia.meta(title: [Hi])" } });
//
// A panic in the module traps (panic = "abort"); the loader reads the panic
// message from the old instance, re-instantiates the module, and reports an
// internal error diagnostic instead of throwing.

export interface HeliaDiagnostic {
  entry: string | null;
  code: string;
  severity: "error" | "warning" | "info";
  message: string;
  notes: string[];
  start: number | null;
  end: number | null;
  line: number | null;
  col: number | null;
  end_line: number | null;
  end_col: number | null;
  /** UTF-16 offsets (JavaScript string indices) of the span. */
  from: number | null;
  to: number | null;
}

export interface HeliaFact {
  relation: string;
  args: string[];
  text: string;
}

export interface HeliaOutput {
  pages: Record<string, string>;
  titles: Record<string, string>;
  kinds: Record<string, string>;
  widgets: Record<string, string[]>;
  diagnostics: HeliaDiagnostic[];
  facts: HeliaFact[];
  error?: string;
}

export interface HeliaInput {
  entries: Record<string, string>;
  paths?: Record<string, string>;
  today?: string;
  render?: string[];
  base?: Record<string, string>;
  assets?: Record<string, string>;
  config?: Record<string, unknown>;
  facts?: boolean;
}

export interface Helia {
  compile(input: HeliaInput): HeliaOutput;
  highlight(src: string): string;
  version(): string;
  /** Milliseconds the last compile took. */
  lastMs: number;
}

interface Exports {
  memory: WebAssembly.Memory;
  helia_alloc(n: number): number;
  helia_result_len(): number;
  helia_compile(p: number, n: number): number;
  helia_highlight(p: number, n: number): number;
  helia_version(): number;
  helia_panic_ptr(): number;
  helia_panic_len(): number;
}

const enc = new TextEncoder();
const dec = new TextDecoder();

async function toModule(src: string | URL | ArrayBuffer | Uint8Array | WebAssembly.Module): Promise<WebAssembly.Module> {
  if (src instanceof WebAssembly.Module) return src;
  if (src instanceof ArrayBuffer || ArrayBuffer.isView(src)) return WebAssembly.compile(src as BufferSource);
  const res = await fetch(String(src));
  if (!res.ok) throw new Error(`fetching ${src}: ${res.status}`);
  return WebAssembly.compile(await res.arrayBuffer());
}

export async function loadHelia(src: string | URL | ArrayBuffer | Uint8Array | WebAssembly.Module): Promise<Helia> {
  const module = await toModule(src);
  let ex = (await WebAssembly.instantiate(module, {})).exports as unknown as Exports;

  const call = (f: (p: number, n: number) => number, s: string): string => {
    const bytes = enc.encode(s);
    const p = ex.helia_alloc(bytes.length);
    new Uint8Array(ex.memory.buffer, p, bytes.length).set(bytes);
    const r = f(p, bytes.length);
    const n = ex.helia_result_len();
    return dec.decode(new Uint8Array(ex.memory.buffer, r, n));
  };

  const panicMessage = (): string => {
    try {
      const n = ex.helia_panic_len();
      return dec.decode(new Uint8Array(ex.memory.buffer, ex.helia_panic_ptr(), n));
    } catch {
      return "";
    }
  };

  const reset = async () => {
    ex = (await WebAssembly.instantiate(module, {})).exports as unknown as Exports;
  };
  // Synchronous re-instantiation for the (rare) trap path.
  const resetSync = () => {
    ex = new WebAssembly.Instance(module, {}).exports as unknown as Exports;
  };
  void reset;

  const helia: Helia = {
    lastMs: 0,
    compile(input: HeliaInput): HeliaOutput {
      const t0 = typeof performance !== "undefined" ? performance.now() : Date.now();
      let out: HeliaOutput;
      try {
        out = JSON.parse(call((p, n) => ex.helia_compile(p, n), JSON.stringify(input)));
      } catch (e) {
        const msg = panicMessage() || String(e);
        resetSync();
        out = {
          pages: {},
          titles: {},
          kinds: {},
          widgets: {},
          facts: [],
          diagnostics: [
            {
              entry: null,
              code: "E-RUNTIME",
              severity: "error",
              message: `internal error in the compiler (this is a bug): ${msg}`,
              notes: [],
              start: null,
              end: null,
              line: null,
              col: null,
              end_line: null,
              end_col: null,
              from: null,
              to: null,
            },
          ],
        };
      }
      helia.lastMs = (typeof performance !== "undefined" ? performance.now() : Date.now()) - t0;
      return out;
    },
    highlight(src: string): string {
      try {
        return call((p, n) => ex.helia_highlight(p, n), src);
      } catch {
        resetSync();
        return src.replace(/[&<>]/g, (c) => (c === "&" ? "&amp;" : c === "<" ? "&lt;" : "&gt;"));
      }
    },
    version(): string {
      const r = ex.helia_version();
      return dec.decode(new Uint8Array(ex.memory.buffer, r, ex.helia_result_len()));
    },
  };
  return helia;
}
