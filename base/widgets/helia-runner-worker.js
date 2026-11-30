// helia-runner-worker.js: the Web Worker half of the helia-runner widget.
//
// Runs one program per message and reports its output:
//
//   in:  { type: "run", engine: "js" | "script" | "wasi",
//          code?: string, url?: string, bytes?: ArrayBuffer,
//          stdin?: string, args?: string[] }
//   out: { type: "stdout" | "stderr", data: string } ... { type: "exit", code: number }
//
// Engines:
//   js, script  JavaScript run as the body of an async function with
//               `console`, `process` (stdout/stderr.write, exit, argv, env),
//               `readline()` and `prompt()` (next stdin line, or null) and
//               `input` (all of stdin) in scope.
//   wasi        a WebAssembly module targeting WASI preview 1, started at
//               `_start`, with the shim below: fd_write (stdout/stderr),
//               fd_read (stdin), args, environ (empty), clocks, random,
//               proc_exit; every other WASI call fails with ENOSYS / EBADF.
//
// The widget (helia-runner.js) enforces the time limit and the stop button by
// terminating the worker. Before user code runs, network and storage APIs
// are removed from the worker's global scope. This file is plain script so
// the same code runs under node in the tests (with `self` provided).
"use strict";
(function (scope) {
  const post = (m) => scope.postMessage(m);
  const out = (s) => post({ type: "stdout", data: s });
  const err = (s) => post({ type: "stderr", data: s });

  class Exit {
    constructor(code) {
      this.code = code;
    }
  }

  function show(v) {
    if (typeof v === "string") return v;
    if (v instanceof Error) return v.stack || String(v);
    if (typeof v === "bigint") return v.toString() + "n";
    if (typeof v === "function") return "[Function " + (v.name || "anonymous") + "]";
    try {
      const s = JSON.stringify(v, (k, x) => (typeof x === "bigint" ? x.toString() + "n" : x));
      return s === undefined ? String(v) : s;
    } catch (e) {
      return String(v);
    }
  }

  function lockDown() {
    for (const k of ["fetch", "XMLHttpRequest", "WebSocket", "EventSource", "importScripts", "indexedDB", "caches"]) {
      try {
        if (typeof WorkerGlobalScope !== "undefined" && scope instanceof WorkerGlobalScope) scope[k] = undefined;
      } catch (e) {
        /* read-only property */
      }
    }
  }

  async function runJs(code, stdin) {
    const lines = stdin.length ? stdin.replace(/\n$/, "").split("\n") : [];
    let li = 0;
    const readline = () => (li < lines.length ? lines[li++] : null);
    const fmt = (a) => a.map(show).join(" ") + "\n";
    const con = {
      log: (...a) => out(fmt(a)),
      info: (...a) => out(fmt(a)),
      debug: (...a) => out(fmt(a)),
      warn: (...a) => err(fmt(a)),
      error: (...a) => err(fmt(a)),
      table: (...a) => out(fmt(a)),
    };
    const proc = {
      stdout: { write: (s) => (out(String(s)), true) },
      stderr: { write: (s) => (err(String(s)), true) },
      exit: (c) => {
        throw new Exit(c === undefined ? 0 : c | 0);
      },
      argv: ["helia-runner"],
      env: {},
      platform: "browser",
    };
    const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
    let f;
    try {
      f = new AsyncFunction("console", "process", "readline", "prompt", "input", code);
    } catch (e) {
      err(String(e) + "\n");
      return 1;
    }
    try {
      await f(con, proc, readline, readline, stdin);
      return 0;
    } catch (e) {
      if (e instanceof Exit) return e.code;
      err(show(e) + "\n");
      return 1;
    }
  }

  // ---------------------------------------------------------------- WASI

  const ESUCCESS = 0,
    EBADF = 8,
    EINVAL = 28,
    ENOSYS = 52,
    ESPIPE = 70;

  async function runWasi(bytes, stdin, args) {
    const mod = await WebAssembly.compile(bytes);
    let memory = null;
    const view = () => new DataView(memory.buffer);
    const mem = () => new Uint8Array(memory.buffer);
    const input = new TextEncoder().encode(stdin || "");
    let inPos = 0;
    const dec = { 1: new TextDecoder(), 2: new TextDecoder() };
    const argv = ["main"].concat(args || []).map((a) => new TextEncoder().encode(a + "\0"));
    const emit = (fd, chunk, final) => {
      const s = dec[fd].decode(chunk, { stream: !final });
      if (s) (fd === 1 ? out : err)(s);
    };
    const now = (id) => {
      if (id === 0) return BigInt(Date.now()) * 1000000n;
      const t = typeof performance !== "undefined" ? performance.now() : Date.now();
      return BigInt(Math.round(t * 1e6));
    };
    const wasi = {
      fd_write(fd, iovs, n, nwritten) {
        if (fd !== 1 && fd !== 2) return EBADF;
        const v = view();
        let total = 0;
        for (let i = 0; i < n; i++) {
          const ptr = v.getUint32(iovs + i * 8, true);
          const len = v.getUint32(iovs + i * 8 + 4, true);
          emit(fd, mem().slice(ptr, ptr + len), false);
          total += len;
        }
        v.setUint32(nwritten, total, true);
        return ESUCCESS;
      },
      fd_read(fd, iovs, n, nread) {
        if (fd !== 0) return EBADF;
        const v = view();
        let total = 0;
        for (let i = 0; i < n; i++) {
          const ptr = v.getUint32(iovs + i * 8, true);
          const len = v.getUint32(iovs + i * 8 + 4, true);
          const k = Math.min(len, input.length - inPos);
          mem().set(input.subarray(inPos, inPos + k), ptr);
          inPos += k;
          total += k;
          if (k < len) break;
        }
        v.setUint32(nread, total, true);
        return ESUCCESS;
      },
      fd_close: (fd) => (fd <= 2 ? ESUCCESS : EBADF),
      fd_seek: (fd) => (fd <= 2 ? ESPIPE : EBADF),
      fd_tell: (fd) => (fd <= 2 ? ESPIPE : EBADF),
      fd_sync: () => ESUCCESS,
      fd_datasync: () => ESUCCESS,
      fd_fdstat_get(fd, ptr) {
        if (fd > 2) return EBADF;
        const v = view();
        v.setUint8(ptr, 2); // character device
        v.setUint16(ptr + 2, 0, true);
        v.setBigUint64(ptr + 8, 0xffffffffffffffffn, true);
        v.setBigUint64(ptr + 16, 0xffffffffffffffffn, true);
        return ESUCCESS;
      },
      fd_fdstat_set_flags: () => ESUCCESS,
      fd_filestat_get: () => EBADF,
      fd_prestat_get: () => EBADF,
      fd_prestat_dir_name: () => EBADF,
      environ_sizes_get(count, size) {
        view().setUint32(count, 0, true);
        view().setUint32(size, 0, true);
        return ESUCCESS;
      },
      environ_get: () => ESUCCESS,
      args_sizes_get(count, size) {
        view().setUint32(count, argv.length, true);
        view().setUint32(size, argv.reduce((s, a) => s + a.length, 0), true);
        return ESUCCESS;
      },
      args_get(ptrs, buf) {
        const v = view();
        let off = buf;
        argv.forEach((a, i) => {
          v.setUint32(ptrs + i * 4, off, true);
          mem().set(a, off);
          off += a.length;
        });
        return ESUCCESS;
      },
      clock_time_get(id, _precision, outp) {
        view().setBigUint64(outp, now(id), true);
        return ESUCCESS;
      },
      clock_res_get(_id, outp) {
        view().setBigUint64(outp, 1000n, true);
        return ESUCCESS;
      },
      random_get(buf, len) {
        for (let off = 0; off < len; off += 65536) {
          const n = Math.min(65536, len - off);
          const tmp = new Uint8Array(n);
          crypto.getRandomValues(tmp);
          mem().set(tmp, buf + off);
        }
        return ESUCCESS;
      },
      proc_exit(code) {
        throw new Exit(code);
      },
      proc_raise: () => ENOSYS,
      sched_yield: () => ESUCCESS,
      poll_oneoff: () => ENOSYS,
    };
    const imports = {};
    for (const imp of WebAssembly.Module.imports(mod)) {
      if (imp.kind !== "function") continue;
      const ns = (imports[imp.module] = imports[imp.module] || {});
      if (imp.module.startsWith("wasi") && wasi[imp.name]) {
        ns[imp.name] = wasi[imp.name];
      } else if (imp.module.startsWith("wasi")) {
        ns[imp.name] = () => ENOSYS;
      } else {
        const what = imp.module + "." + imp.name;
        ns[imp.name] = () => {
          throw new Error("unsupported import " + what);
        };
      }
    }
    const inst = await WebAssembly.instantiate(mod, imports);
    memory = inst.exports.memory;
    const start = inst.exports._start;
    if (typeof start !== "function") {
      err("the module has no _start export (not a WASI command)\n");
      return 1;
    }
    try {
      start();
      return 0;
    } catch (e) {
      if (e instanceof Exit) return e.code;
      err(show(e) + "\n");
      return 1;
    } finally {
      emit(1, new Uint8Array(0), true);
      emit(2, new Uint8Array(0), true);
    }
  }

  async function run(m) {
    let code = m.code;
    let bytes = m.bytes;
    if (m.url) {
      const r = await fetch(m.url);
      if (!r.ok) throw new Error("cannot load " + m.url + ": HTTP " + r.status);
      if (m.engine === "wasi") bytes = await r.arrayBuffer();
      else code = await r.text();
    }
    lockDown();
    if (m.engine === "wasi") return runWasi(bytes, m.stdin || "", m.args || []);
    if (m.engine === "js" || m.engine === "script") return runJs(code || "", m.stdin || "");
    throw new Error("unknown engine " + m.engine);
  }

  scope.onmessage = (ev) => {
    const m = ev.data;
    if (!m || m.type !== "run") return;
    run(m).then(
      (code) => post({ type: "exit", code }),
      (e) => {
        err(show(e) + "\n");
        post({ type: "exit", code: 1 });
      },
    );
  };

  scope.heliaRunnerWorker = { run, runJs, runWasi, Exit };
})(typeof self !== "undefined" ? self : globalThis);
