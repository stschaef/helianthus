// helia-runner: the runtime widget of @base/runner.
//
// Props: { engine, runner, lang, code, autorun, stdin, timeout, label }.
// The slot holds the build artifact as an asset island
// (`.helia-island a[href]`), or its pending/error placeholder. The program
// runs in a Web Worker created from WORKER_SRC (helia-runner-worker.js,
// inlined when helia writes this bundle), so it has no DOM access; Stop and
// the time limit terminate the worker.
const WORKER_SRC = __HELIA_RUNNER_WORKER__;

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

export default function mount(root, props, slot) {
  const p = props || {};
  const timeout = Math.max(1, Number(p.timeout) || 10) * 1000;
  const island = slot && slot.querySelector ? slot.querySelector(".helia-island") : null;
  const link = island ? island.querySelector("a[href]") : null;
  const failed = island && island.classList.contains("helia-error");
  const pending = island && island.classList.contains("helia-pending");

  const box = el("div", "helia-runner");
  const bar = el("div", "helia-runner-bar");
  const run = el("button", "helia-runner-run", "▶ Run");
  const stop = el("button", "helia-runner-stop", "■ Stop");
  const clear = el("button", "helia-runner-clear", "Clear");
  const status = el("span", "helia-runner-status");
  const label = el("span", "helia-runner-label", [p.label, p.runner].filter(Boolean).join(" · "));
  run.type = stop.type = clear.type = "button";
  stop.disabled = true;
  bar.append(run, stop, clear, status, label);
  const stdinBox = el("details", "helia-runner-stdin");
  stdinBox.append(el("summary", null, "stdin"));
  const stdin = el("textarea");
  stdin.value = p.stdin || "";
  stdin.setAttribute("aria-label", "standard input");
  stdinBox.append(stdin);
  if (p.stdin) stdinBox.open = true;
  const output = el("pre", "helia-runner-out");
  output.setAttribute("aria-live", "polite");
  box.append(bar, stdinBox, output);
  root.append(box);

  const write = (text, cls) => {
    const s = el("span", cls, text);
    output.append(s);
    output.scrollTop = output.scrollHeight;
  };

  let artifact = null;
  if (p.code == null) {
    if (link) {
      artifact = new URL(link.getAttribute("href"), document.baseURI).href;
    } else {
      run.disabled = true;
      const msg = failed
        ? "build failed: " + (island.textContent || "").trim()
        : pending
          ? "the build step has not finished; rebuild or reload the page"
          : "no program to run";
      write(msg + "\n", failed ? "helia-runner-stderr" : "helia-runner-note");
    }
  }

  let worker = null;
  let timer = null;
  let started = 0;
  let blobUrl = null;

  const finish = (text) => {
    if (timer) clearTimeout(timer);
    timer = null;
    if (worker) worker.terminate();
    worker = null;
    run.disabled = false;
    stop.disabled = true;
    status.textContent = text;
  };

  const start = () => {
    if (worker) finish("restarted");
    output.textContent = "";
    if (!blobUrl) blobUrl = URL.createObjectURL(new Blob([WORKER_SRC], { type: "text/javascript" }));
    worker = new Worker(blobUrl);
    run.disabled = true;
    stop.disabled = false;
    status.textContent = "running…";
    started = performance.now();
    worker.onmessage = (ev) => {
      const m = ev.data || {};
      if (m.type === "stdout") write(m.data);
      else if (m.type === "stderr") write(m.data, "helia-runner-stderr");
      else if (m.type === "exit") {
        const ms = Math.round(performance.now() - started);
        finish("exit " + m.code + " · " + ms + " ms");
      }
    };
    worker.onerror = (ev) => {
      write((ev.message || "worker error") + "\n", "helia-runner-stderr");
      finish("failed");
    };
    timer = setTimeout(() => {
      write("\ntime limit of " + timeout / 1000 + " s exceeded\n", "helia-runner-stderr");
      finish("killed");
    }, timeout);
    worker.postMessage({ type: "run", engine: p.engine || "js", code: p.code, url: artifact, stdin: stdin.value });
  };

  run.addEventListener("click", start);
  stop.addEventListener("click", () => {
    write("\nstopped\n", "helia-runner-note");
    finish("stopped");
  });
  clear.addEventListener("click", () => {
    output.textContent = "";
    status.textContent = "";
  });
  if (p.autorun && !run.disabled) start();

  return () => {
    if (worker) worker.terminate();
    if (blobUrl) URL.revokeObjectURL(blobUrl);
  };
}
