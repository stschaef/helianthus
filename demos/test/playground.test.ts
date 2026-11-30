// Playground lessons against the real compiler (base/assets/helia.wasm): every
// solution meets every goal, every starter leaves some goal open, and the
// widget mounts and compiles in the DOM shim.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { loadHelia } from "../src/heliawasm";
import { LESSONS, runChecks } from "../src/playground/lessons";
import { typstMathToHtml } from "../src/common/typstmath";
import { installDom } from "./dom";

const root = process.env.HELIA_DEMOS_ROOT ?? join(process.cwd(), "..");
const wasmPath = join(root, "base/assets/helia.wasm");
const wasm = readFileSync(wasmPath);

test("helia.wasm compiles a tiny project", async () => {
  const helia = await loadHelia(wasm);
  assert.match(helia.version(), /^helia-wasm /);
  const out = helia.compile({
    entries: { a: "#helia.meta(title: [A], tags: (\"t\",))\nSee @b.", b: "#helia.meta(title: [B])\nHello." },
    today: "2026-09-24",
  });
  assert.equal(out.error, undefined);
  assert.deepEqual(Object.keys(out.pages).sort(), ["a", "b"]);
  assert.match(out.pages.a, /class="helia-entry-link" href="b.html" data-entry="b">B<\/a>/);
  assert.ok(out.facts.some((f) => f.text === 'link "a" "b"'));
  assert.equal(out.diagnostics.filter((d) => d.severity === "error").length, 0);
  // the editor highlighter keeps the text intact
  const src = "#let x = 1\n= Hi <l>\n$a^2$";
  const html = helia.highlight(src);
  assert.match(html, /hl-/);
  assert.equal(html.replace(/<[^>]+>/g, "").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&"), src);
});

test("diagnostics carry UTF-16 ranges and lines", async () => {
  const helia = await loadHelia(wasm);
  const src = "#helia.meta(title: [Ünïcode])\n\nText #nope here.";
  const out = helia.compile({ entries: { e: src } });
  const d = out.diagnostics.find((d) => d.code === "E-UNKNOWN-NAME")!;
  assert.ok(d);
  assert.equal(d.entry, "e");
  assert.equal(d.line, 3);
  assert.equal(src.slice(d.from!, d.to!), "nope");
});

test("a panic or overflow is reported, not thrown, and the module recovers", async () => {
  const helia = await loadHelia(wasm);
  const deep = "#let f(n) = if n == 0 { 0 } else {" + "(".repeat(60) + "f(n - 1) + 1" + ")".repeat(60) + "}\n#f(150)";
  const out = helia.compile({ entries: { deep } });
  assert.ok(out.diagnostics.some((d) => d.code === "E-STEP-LIMIT" || d.code === "E-RUNTIME"));
  const ok = helia.compile({ entries: { a: "#helia.meta(title: [A])" } });
  assert.equal(ok.diagnostics.filter((d) => d.severity === "error").length, 0);
});

for (const lesson of LESSONS) {
  test(`lesson ${lesson.id}: the solution meets every goal, the starter does not`, async () => {
    const helia = await loadHelia(wasm);
    const sol = helia.compile({ entries: lesson.solution, today: "2026-09-24", config: { "allow-html": false } });
    const res = runChecks(lesson, sol, lesson.solution);
    const failing = res.filter((r) => !r.ok).map((r) => r.label);
    assert.deepEqual(failing, [], `${lesson.id} solution; diagnostics: ${JSON.stringify(sol.diagnostics.map((d) => d.message))}`);
    const start = helia.compile({ entries: lesson.entries, today: "2026-09-24", config: { "allow-html": false } });
    const sres = runChecks(lesson, start, lesson.entries);
    assert.ok(sres.some((r) => !r.ok), `${lesson.id}: the starter should leave something to do`);
    assert.equal(
      start.diagnostics.filter((d) => d.severity === "error").length,
      0,
      `${lesson.id} starter compiles cleanly: ${JSON.stringify(start.diagnostics)}`,
    );
    assert.ok(lesson.focus in lesson.entries && lesson.focus in lesson.solution);
  });
}

test("math fallback renders common typst math", () => {
  assert.equal(typstMathToHtml("a^2 + b^2 = c^2"), "<i>a</i><sup>2</sup> + <i>b</i><sup>2</sup> = <i>c</i><sup>2</sup>");
  assert.match(typstMathToHtml("sum_(i=1)^n i"), /fxm-limits/);
  assert.match(typstMathToHtml("(n(n+1))/2"), /fxm-frac/);
  assert.match(typstMathToHtml("alpha -> beta"), /α → β/);
  assert.match(typstMathToHtml('x in RR "and" y'), /ℝ/);
  assert.equal(typstMathToHtml("pi approx 3.14"), "π ≈ 3.14");
});

test("playground widget mounts, compiles and runs lesson checks in the DOM shim", async () => {
  const doc = installDom();
  const g = globalThis as any;
  const store = new Map<string, string>();
  g.localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) };
  g.fetch = async () => ({ ok: true, arrayBuffer: async () => wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength) });
  g.confirm = () => true;
  const { default: mount } = await import("../src/playground/index");
  const el = doc.createElement("div");
  doc.body.appendChild(el);
  mount(el, { wasm: "helia.wasm", lesson: 1, today: "2026-09-24" });
  for (let i = 0; i < 50 && !/ms$/.test(el.querySelector(".fxpg-status")?.textContent ?? ""); i++) await new Promise((r) => setTimeout(r, 20));
  const status = el.querySelector(".fxpg-status").textContent;
  assert.match(status, /no errors · \d+ ms/);
  // the starter leaves goals open
  const checks = () => el.querySelectorAll(".fxpg-checks li").map((li: any) => li.className);
  assert.ok(checks().includes("fxpg-todo"));
  // type the solution into the editor: goals turn green
  const ta = el.querySelector("textarea");
  ta.value = LESSONS[0].solution.hello;
  ta.dispatchEvent(new g.Event("input"));
  await new Promise((r) => setTimeout(r, 400));
  assert.ok(!checks().includes("fxpg-todo"), JSON.stringify(checks()));
  assert.ok(checks().includes("fxpg-alldone"));
  // saved per lesson
  assert.ok([...store.keys()].some((k) => k === "fxpg:lesson:metadata"));
  // an error shows up in the tab and the problems view
  ta.value = "#helia.meta(title: [X])\n#oops";
  ta.dispatchEvent(new g.Event("input"));
  await new Promise((r) => setTimeout(r, 400));
  assert.match(el.querySelector(".fxpg-status").textContent, /1 error/);
  const problems = el.querySelectorAll("button").find((b: any) => b.textContent.startsWith("Problems"));
  problems.click();
  assert.match(el.querySelector(".fxpg-problems").textContent, /E-UNKNOWN-NAME/);
  // facts view
  el.querySelectorAll("button").find((b: any) => b.textContent === "Facts").click();
  assert.match(el.querySelector(".fxpg-out").textContent, /title "hello"/);
  // next lesson
  el.querySelectorAll("button").find((b: any) => b.textContent.startsWith("Next")).click();
  await new Promise((r) => setTimeout(r, 50));
  assert.match(el.querySelector(".fxpg-lessontitle").textContent, /Headings and lists/);
});
