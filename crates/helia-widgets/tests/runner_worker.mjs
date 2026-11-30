// Runs base/widgets/helia-runner-worker.js under node with a `self` shim and
// checks the JS engine, the WASI shim (real zig-compiled modules), and the
// Agda JS script engine. Usage:
//
//   node runner_worker.mjs WORKER.js [js|wasi-hello|wasi-echo|script|wasi-file] [ARG...]
//
// Prints one JSON line {stdout, stderr, code} per case; exits nonzero on a
// failed expectation.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const [workerPath, mode, ...rest] = process.argv.slice(2);
const src = readFileSync(workerPath, "utf8");

// A fresh worker global per run, like a real Worker.
function spawn() {
  const events = [];
  const self = {
    postMessage: (m) => events.push(m),
    WebAssembly,
    TextEncoder,
    TextDecoder,
    crypto: globalThis.crypto,
    performance,
    console,
    fetch: async (url) => {
      const b = readFileSync(new URL(url));
      return { ok: true, status: 200, text: async () => b.toString("utf8"), arrayBuffer: async () => b.buffer.slice(b.byteOffset, b.byteOffset + b.length) };
    },
  };
  self.self = self;
  vm.createContext(self);
  vm.runInContext(src, self, { filename: "helia-runner-worker.js" });
  const run = (msg) =>
    new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("timeout")), 20000);
      const check = () => {
        const exit = events.find((e) => e.type === "exit");
        if (!exit) return setTimeout(check, 5);
        clearTimeout(t);
        const text = (k) => events.filter((e) => e.type === k).map((e) => e.data).join("");
        resolve({ stdout: text("stdout"), stderr: text("stderr"), code: exit.code });
      };
      self.onmessage({ data: msg });
      check();
    });
  return { self, run };
}

let failed = false;
function expect(name, got, want) {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) {
    failed = true;
    console.error(`FAIL ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  }
}

const cases = {
  async js() {
    const w = spawn();
    let r = await w.run({
      type: "run",
      engine: "js",
      code: 'console.log("hi", 6 * 7, {a: [1]}); const l = readline(); process.stdout.write("got " + l + "\\n"); console.error("oops"); await Promise.resolve(); console.log(input.length)',
      stdin: "first\nsecond\n",
    });
    expect("js", r, { stdout: 'hi 42 {"a":[1]}\ngot first\n13\n', stderr: "oops\n", code: 0 });
    r = await spawn().run({ type: "run", engine: "js", code: "process.exit(4)" });
    expect("js exit", r.code, 4);
    r = await spawn().run({ type: "run", engine: "js", code: "throw new TypeError('bad')" });
    expect("js throw code", r.code, 1);
    expect("js throw msg", r.stderr.startsWith("TypeError: bad"), true);
    r = await spawn().run({ type: "run", engine: "js", code: "this is not js" });
    expect("js syntax", [r.code, r.stderr.includes("SyntaxError")], [1, true]);
    // No DOM in a worker.
    r = await spawn().run({ type: "run", engine: "js", code: "console.log(typeof document)" });
    expect("js no dom", r.stdout, "undefined\n");
    return r;
  },
  async "wasi-hello"() {
    const [wasm] = rest;
    const r = await spawn().run({ type: "run", engine: "wasi", bytes: readFileSync(wasm), args: ["x", "y"] });
    expect("wasi hello", r, { stdout: "hello from C via WASI (argc=3)\n", stderr: "a line on stderr\n", code: 3 });
    return r;
  },
  async "wasi-echo"() {
    const [wasm] = rest;
    const r = await spawn().run({ type: "run", engine: "wasi", bytes: readFileSync(wasm), stdin: "abc\nλx\n" });
    expect("wasi echo", r, { stdout: "ABC\nλX\n2 lines\n", stderr: "", code: 0 });
    // Loading through a URL (as the widget does).
    const r2 = await spawn().run({ type: "run", engine: "wasi", url: "file://" + wasm, stdin: "q\n" });
    expect("wasi echo url", r2.stdout, "Q\n1 lines\n");
    return r;
  },
  async "wasi-file"() {
    // Run an arbitrary WASI module; print its result (no expectation).
    const [wasm, stdin] = rest;
    return spawn().run({ type: "run", engine: "wasi", bytes: readFileSync(wasm), stdin: stdin || "" });
  },
  async script() {
    // A script artifact loaded by URL (e.g. agda-to-js output).
    const [file] = rest;
    return spawn().run({ type: "run", engine: "script", url: "file://" + file });
  },
};

const r = await cases[mode]();
console.log(JSON.stringify(r));
process.exit(failed ? 1 : 0);
