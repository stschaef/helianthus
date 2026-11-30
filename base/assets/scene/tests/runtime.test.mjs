// Tests of the scene and slide runtimes under node, with a DOM shim.
//
//   node runtime.test.mjs DIR
//
// DIR holds `scene.mjs` and `slides.mjs` (esbuild bundles of scene.ts and
// slides.ts) and `scenes.json`, written by crates/helia-scene/tests/js.rs:
// compiled scenes with the attribute values and SVG transforms the Rust
// timeline computes at probe times, expressions with their Rust values,
// glyph layouts with the Rust matching plan, and a 500-object scene for
// timing. Run everything with `cargo test -p helia-scene --test js`.

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { Document, MutationObserverShim, h } from "./dom-shim.mjs";

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node runtime.test.mjs DIR (see the header)");
  process.exit(2);
}
globalThis.MutationObserver = MutationObserverShim;
const S = await import(pathToFileURL(path.join(dir, "scene.mjs")).href);
const D = await import(pathToFileURL(path.join(dir, "slides.mjs")).href);
const fixtures = JSON.parse(fs.readFileSync(path.join(dir, "scenes.json"), "utf8"));

let failures = 0;
let passed = 0;
async function test(name, f) {
  try {
    await f();
    passed++;
    console.log("ok   " + name);
  } catch (e) {
    failures++;
    console.log("FAIL " + name + "\n" + (e && e.stack ? e.stack : e));
  }
}

const close = (a, b, what) => {
  if (typeof a === "number" && typeof b === "number") {
    assert.ok(Math.abs(a - b) < 1e-6 * Math.max(1, Math.abs(b)), `${what}: ${a} vs ${b}`);
  } else if (Array.isArray(a) && Array.isArray(b)) {
    assert.equal(a.length, b.length, what + " (length)");
    a.forEach((x, i) => close(x, b[i], what + "[" + i + "]"));
  } else assert.deepEqual(a, b, what);
};

/** A deterministic clock and frame scheduler. */
function clock() {
  let now = 0;
  const queue = [];
  return {
    now: () => now,
    raf: (f) => queue.push(f),
    advance(ms) {
      now += ms;
      const fs = queue.splice(0);
      for (const f of fs) f(now);
    },
    run(ms, step = 16) {
      for (let t = 0; t < ms; t += step) this.advance(step);
    },
  };
}

function staticFrame(doc, data) {
  const md = h(doc, ["metadata", { class: "helia-scene-data" }]);
  md.textContent = JSON.stringify(data);
  const svg = h(doc, ["svg", { class: "helia-scene-svg" }]);
  svg.appendChild(md);
  const frag = doc.createDocumentFragment();
  frag.appendChild(svg);
  return frag;
}

function objIndex(data, id) {
  const i = data.objects.findIndex((o) => o.id === id);
  assert.ok(i >= 0, "no object " + id);
  return i;
}

// ------------------------------------------------------------------ expressions

await test("expressions evaluate as in Rust", () => {
  for (const c of fixtures.exprs) {
    const env = { params: c.params, vars: c.vars || {} };
    if (c.error) {
      assert.throws(() => S.evalExpr(c.e, env), undefined, JSON.stringify(c.e));
    } else {
      close(S.evalExpr(c.e, env), c.expect, JSON.stringify(c.e));
    }
  }
});

await test("easing functions match Rust", () => {
  for (const [name, t, v] of fixtures.easing) close(S.ease(name, t), v, name + "@" + t);
});

await test("glyph matching matches Rust", () => {
  for (const c of fixtures.matching) {
    const plan = S.matchLayouts(c.a, c.b);
    assert.deepEqual(plan, c.plan);
  }
});

// ------------------------------------------------------------------ timeline parity

await test("seeking gives the Rust attribute values", () => {
  let n = 0;
  for (const sc of fixtures.scenes) {
    for (const p of sc.probes) {
      const params = Object.assign({}, ...sc.data.params.map((q) => ({ [q.name]: q.value })), p.params || {});
      const r = S.resolve(sc.data, params);
      const vals = p.step !== null ? S.seekStep(r, p.step) : S.seek(r, p.t);
      for (const [id, attrs] of Object.entries(p.vals)) {
        const o = objIndex(sc.data, id);
        for (const [a, v] of Object.entries(attrs)) {
          close(vals[o][a], v, `${sc.name} ${id}.${a} at ${p.step !== null ? "step " + p.step : "t=" + p.t}`);
          n++;
        }
      }
    }
  }
  assert.ok(n > 50, "compared " + n + " values");
});

await test("the renderer's transforms match the Rust SVG frame", () => {
  const doc = new Document();
  for (const sc of fixtures.scenes) {
    for (const p of sc.probes) {
      const params = Object.assign({}, ...sc.data.params.map((q) => ({ [q.name]: q.value })), p.params || {});
      const r = S.resolve(sc.data, params);
      const vals = p.step !== null ? S.seekStep(r, p.step) : S.seek(r, p.t);
      const model = { objects: sc.data.objects, layouts: sc.data.layouts, glyphs: sc.data.glyphs };
      const ren = new S.Renderer(doc, model, sc.data.w, sc.data.h, sc.data.unit, "t-");
      ren.render(vals);
      for (const [id, tr] of Object.entries(p.transforms)) {
        const g = ren.svg.querySelector(`g[data-id=${id}]`);
        assert.ok(g, "rendered " + id);
        assert.equal(g.getAttribute("transform"), tr, `${sc.name} ${id} transform at ${p.step !== null ? "step " + p.step : "t=" + p.t}`);
      }
    }
  }
});

// ------------------------------------------------------------------ runtime behaviour

const sample = fixtures.scenes.find((s) => s.name === "reactive").data;

await test("an input change recomputes reactive attributes", () => {
  const doc = new Document();
  const rt = new S.SceneRuntime(doc, sample, { reducedMotion: true });
  rt.seekStep(rt.nsteps);
  const c = objIndex(sample, "c");
  assert.equal(rt.frame()[c].r, 1);
  let seen = null;
  rt.on("input", (ps, name) => (seen = [name, ps.a]));
  rt.setParam("a", 4);
  assert.deepEqual(seen, ["a", 4]);
  const f = rt.frame();
  assert.equal(f[c].r, 2);
  assert.equal(f[c].x, 4);
  // The rendered path follows.
  const g = rt.renderer.svg.querySelector("g[data-id=c]");
  assert.equal(g.getAttribute("transform"), "matrix(1 0 0 1 4 -4)");
  // Values are clamped and snapped to the slider.
  rt.setParam("a", 9.7);
  assert.equal(rt.params.a, 5);
  rt.setParam("a", 2.4);
  assert.equal(rt.params.a, 2);
});

await test("reactive math switches to the pre-rendered layout", () => {
  const doc = new Document();
  const rt = new S.SceneRuntime(doc, sample, { reducedMotion: true });
  rt.seekStep(rt.nsteps);
  const slotKey = () => rt.renderer.slots[objIndex(sample, "t")].layoutKey;
  assert.equal(slotKey(), "$a = 2");
  rt.setParam("a", 3);
  assert.equal(slotKey(), "$a = 3");
  const uses = rt.renderer.svg.querySelector("g[data-id=t]").querySelectorAll("use");
  assert.ok(uses.length >= 3, "glyph uses: " + uses.length);
  assert.ok(uses[0].getAttribute("href").startsWith("#"));
});

await test("reduced motion jumps to end states", () => {
  const doc = new Document();
  const rt = new S.SceneRuntime(doc, sample, { reducedMotion: true });
  rt.seekStep(0);
  rt.play();
  assert.equal(rt.t, rt.duration);
  assert.equal(rt.playing, false);
  rt.seekStep(0);
  rt.next();
  assert.equal(rt.t, sample.steps[1]);
  assert.equal(rt.step, 1);
});

await test("playing advances with the clock and stops at step ends", () => {
  const doc = new Document();
  const c = clock();
  const rt = new S.SceneRuntime(doc, sample, { now: c.now, raf: c.raf });
  rt.seekStep(0);
  rt.next();
  assert.equal(rt.playing, true);
  c.run(300);
  assert.ok(rt.t > 0 && rt.t < sample.steps[1], "mid-step " + rt.t);
  c.run(2000);
  assert.equal(rt.playing, false);
  assert.equal(rt.t, sample.steps[1]);
  assert.equal(rt.step, 1);
  rt.prev();
  assert.equal(rt.step, 0);
  rt.speed = 2;
  rt.play();
  c.run(Math.ceil((rt.duration * 1000) / 2) + 50);
  assert.equal(rt.t, rt.duration);
});

await test("fragment markers drive the steps", () => {
  const doc = new Document();
  const c = clock();
  const group = h(doc, ["div", { class: "helia-scene" }]);
  const el = h(doc, ["div", { class: "helia-widget" }]);
  group.appendChild(el);
  const markers = [];
  for (let k = 1; k <= sample.steps.length - 1; k++) {
    const m = h(doc, ["div", { class: "helia-fragment fragment helia-scene-step", "data-step": String(k) }]);
    group.appendChild(m);
    markers.push(m);
  }
  doc.body.appendChild(group);
  const { runtime: rt } = S.mountScene(el, { fragments: true, rest: "start" }, staticFrame(doc, sample), { now: c.now, raf: c.raf, reducedMotion: false });
  assert.equal(rt.step, 0);
  markers[0].classList.add("visible");
  assert.equal(rt.playing, true, "showing a marker plays its step");
  c.run(3000);
  assert.equal(rt.step, 1);
  markers[1].classList.add("visible");
  c.run(3000);
  assert.equal(rt.step, 2);
  // Hiding goes back (instantly).
  markers[1].classList.remove("visible");
  assert.equal(rt.step, 1);
  assert.equal(rt.playing, false);
  // The fragments mode hides the player.
  assert.equal(el.querySelector(".helia-scene-controls"), null);
});

await test("the player UI steps, scrubs and reports", () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  const { runtime: rt, ui } = S.mountScene(el, { controls: true }, staticFrame(doc, sample), { reducedMotion: true });
  assert.equal(rt.step, rt.nsteps, "rest defaults to the end");
  ui.prev.dispatchEvent({ type: "click" });
  assert.equal(rt.step, rt.nsteps - 1);
  ui.scrub.value = "0";
  ui.scrub.dispatchEvent({ type: "input" });
  assert.equal(rt.t, 0);
  const label = el.querySelector(".helia-scene-step-label");
  assert.match(label.textContent, /^step 0\/\d+$/);
  const slider = ui["input:a"];
  slider.value = "3";
  slider.dispatchEvent({ type: "input" });
  assert.equal(rt.params.a, 3);
  // Keyboard.
  el.dispatchEvent({ type: "keydown", key: "End", preventDefault() {} });
  assert.equal(rt.step, rt.nsteps);
});

await test("handles are keyboard accessible", () => {
  const hs = fixtures.scenes.find((s) => s.name === "handle").data;
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  const { runtime: rt } = S.mountScene(el, {}, staticFrame(doc, hs), { reducedMotion: true });
  const handle = rt.renderer.svg.querySelector(".helia-scene-handle");
  assert.equal(handle.getAttribute("tabindex"), "0");
  assert.equal(handle.getAttribute("role"), "slider");
  rt.renderer.svg.dispatchEvent({ type: "keydown", key: "ArrowRight", target: handle, preventDefault() {}, stopPropagation() {} });
  assert.deepEqual(rt.params.P, [1.5, 1]);
  // Bounds clamp.
  rt.setParam("P", [99, -99]);
  assert.deepEqual(rt.params.P, [2, -2]);
});

await test("scripts get the imperative API", async () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  let api = null;
  const mod = {
    async scene(a) {
      api = a;
      const id = a.add(a.circle({ id: "s1", r: 0.5, fill: "red" }));
      const t = a.add(a.tree({ label: "E", children: [{ label: "T" }, { label: "+" }, { label: "E" }] }, { at: [0, 1] }));
      await a.play(() => a.moveTo(id, [2, 1], { duration: 0 }), [() => a.highlight(t, { duration: 0 })]);
    },
  };
  S.mountScene(el, { script: { url: "x.js" } }, staticFrame(doc, sample), { reducedMotion: true, importer: async () => mod });
  await new Promise((r) => setTimeout(r, 10));
  assert.ok(api, "scene(api) was called");
  const g = el.querySelector("g[data-id=s1]");
  assert.ok(g, "script object rendered");
  assert.equal(g.getAttribute("transform"), "matrix(1 0 0 1 2 -1)");
  assert.deepEqual(api.get("s1").x, 2);
  const pos = api.layoutTree({ label: "a", w: 1, h: 0.4, children: [{ w: 1, h: 0.4 }, { w: 1, h: 0.4 }] });
  assert.equal(pos.length, 3);
  assert.equal(pos[0].x, 0);
  assert.ok(pos[1].x < 0 && pos[2].x > 0 && pos[1].y < 0);
  assert.ok(api.hasTex("a = 2"));
});

await test("the gallery's parse-tree script redraws on input", async () => {
  // fixtures/slides/assets/parse-tree.js, as mounted by fixtures/slides sld-0004.
  const here = path.dirname(new URL(import.meta.url).pathname);
  const script = path.resolve(here, "../../../../fixtures/slides/assets/parse-tree.js");
  const mod = await import(pathToFileURL(script).href);
  const data = Object.assign({}, sample, { params: [...(sample.params || []), { name: "src", kind: "text", value: "1 + 2 * (x - 3)" }] });
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  let api = null;
  const wrapped = { scene: (a) => ((api = a), mod.scene(a)) };
  S.mountScene(el, { script: { url: "parse-tree.js" } }, staticFrame(doc, data), { reducedMotion: true, importer: async () => wrapped });
  await new Promise((r) => setTimeout(r, 20));
  assert.ok(api, "scene(api) was called");
  const labels = () =>
    el
      .querySelectorAll("text")
      .map((t) => t.textContent)
      .filter((s) => s && s.trim());
  const first = labels();
  for (const tok of ["+", "*", "-", "1", "2", "x", "3"]) assert.ok(first.includes(tok), "label " + tok + " in " + JSON.stringify(first));
  api.setParam("src", "a * b");
  await new Promise((r) => setTimeout(r, 20));
  const second = labels();
  assert.ok(second.includes("a") && second.includes("b") && second.includes("*"), JSON.stringify(second));
  assert.ok(!second.includes("+"), "the old tree was removed: " + JSON.stringify(second));
});

// ------------------------------------------------------------------ slides

function deckDom(doc) {
  const sec = (attrs, ...kids) => ["section", attrs, ...kids];
  const reveal = h(doc, [
    "div",
    { class: "helia-reveal reveal" },
    [
      "div",
      { class: "helia-slides slides" },
      sec({ class: "helia-slide title-slide" }, ["h2", {}, "Title"]),
      sec(
        { class: "helia-slide stack" },
        sec({ class: "helia-slide" }, ["h2", {}, "One"], ["p", {}, "a"], ["div", { class: "helia-fragment fragment fade-in" }, "b"], ["div", { class: "helia-fragment fragment fade-up" }, "c"], ["aside", { class: "helia-notes notes" }, "Say one."]),
        sec({ class: "helia-slide" }, ["h2", {}, "One, below"]),
      ),
      sec({ class: "helia-slide" }, ["h2", {}, "Two"], ["div", { class: "helia-scene" }, ["div", { class: "helia-fragment fragment helia-scene-step" }]]),
    ],
  ]);
  const frag = doc.createDocumentFragment();
  frag.appendChild(reveal);
  return frag;
}

await test("deck navigation: fragments, vertical stacks, events", () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  const { deck } = D.mountDeck(el, { mode: "inline", transition: "fade" }, deckDom(doc));
  assert.equal(deck.stacks.length, 3);
  assert.equal(deck.total, 4);
  assert.ok(deck.slide.classList.contains("present"));
  const events = [];
  el.querySelector(".reveal").addEventListener("fragmentshown", (e) => events.push(["shown", e.fragment.textContent]));
  el.querySelector(".reveal").addEventListener("slidechanged", (e) => events.push(["slide", e.indexh, e.indexv]));
  deck.next(); // to slide One
  assert.deepEqual([deck.pos.h, deck.pos.v, deck.pos.f], [1, 0, -1]);
  deck.next();
  deck.next();
  assert.equal(deck.pos.f, 1);
  const frags = deck.fragments;
  assert.ok(frags[0].classList.contains("visible") && frags[1].classList.contains("current-fragment"));
  deck.next(); // down the stack
  assert.deepEqual([deck.pos.h, deck.pos.v], [1, 1]);
  deck.next(); // Two
  assert.deepEqual([deck.pos.h, deck.pos.v], [2, 0]);
  assert.equal(deck.fragments.length, 1, "scene step markers are fragments");
  deck.prev();
  deck.prev();
  assert.deepEqual([deck.pos.h, deck.pos.v, deck.pos.f], [1, 0, 1], "back shows the fragments of the previous slide");
  assert.deepEqual(events.slice(0, 3), [["slide", 1, 0], ["shown", "b"], ["shown", "c"]]);
  assert.equal(deck.notes(), "Say one.");
  // left/right skip the vertical stack.
  deck.go(1, 0, 1);
  deck.right();
  assert.deepEqual([deck.pos.h, deck.pos.v], [2, 0]);
  // Slide number and progress.
  assert.equal(el.querySelector(".helia-deck-number").textContent, "4 / 4");
  assert.ok(el.classList.contains("helia-deck-inline") && el.classList.contains("helia-tr-fade"));
});

await test("a transclusion (<section>) inside a slide is content, not a sub-slide", () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  const reveal = h(doc, [
    "div",
    { class: "helia-reveal reveal" },
    [
      "div",
      { class: "helia-slides slides" },
      ["section", { class: "helia-slide" }, ["h2", {}, "A"], ["section", { class: "helia-transclusion", "data-entry": "x-1" }, ["p", {}, "body"], ["div", { class: "fragment" }, "f1"], ["div", { class: "fragment" }, "f2"]]],
      ["section", { class: "helia-slide stack" }, ["section", { class: "helia-slide" }, ["h2", {}, "B"], ["section", { class: "helia-transclusion" }, ["div", { class: "fragment" }, "g"]]], ["section", { class: "helia-slide" }, ["h2", {}, "B2"]]],
    ],
  ]);
  const frag = doc.createDocumentFragment();
  frag.appendChild(reveal);
  const { deck } = D.mountDeck(el, { mode: "inline" }, frag);
  assert.equal(deck.stacks.length, 2);
  assert.equal(deck.total, 3, "the transclusions are not slides");
  assert.equal(deck.fragments.length, 2, "fragments inside the transclusion are the slide's steps");
  const t = el.querySelector("div.helia-transclusion");
  assert.ok(t && t.getAttribute("data-entry") === "x-1", "the transclusion keeps its attributes");
  assert.equal(el.querySelectorAll("section.helia-slide").length, 4, "slides: A, the stack, B, B2");
  deck.go(1, 0);
  assert.equal(deck.fragments.length, 1);
});

await test("deck keyboard and URL hash", () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  doc.defaultView.location.hash = "#/1/0/0";
  const { deck } = D.mountDeck(el, { mode: "page" }, deckDom(doc));
  assert.deepEqual([deck.pos.h, deck.pos.v, deck.pos.f], [1, 0, 0], "starts at the hash");
  const key = (k) => doc.dispatchEvent({ type: "keydown", key: k, target: el, preventDefault() {} });
  key("ArrowRight");
  assert.equal(deck.pos.f, 1);
  key("ArrowDown");
  assert.deepEqual([deck.pos.h, deck.pos.v], [1, 1]);
  assert.equal(doc.defaultView.location.hash, "#/1/1/-1".replace("/-1", ""));
  key("Home");
  assert.deepEqual([deck.pos.h, deck.pos.v], [0, 0]);
  key("o");
  assert.ok(el.classList.contains("helia-overview"));
  key("Escape");
  assert.ok(!el.classList.contains("helia-overview"));
  assert.deepEqual(D.parseHash("#/3/2/1"), { h: 3, v: 2, f: 1 });
  assert.equal(D.formatHash({ h: 3, v: 0, f: -1 }), "#/3");
  assert.equal(D.formatHash({ h: 3, v: 2, f: 0 }), "#/3/2/0");
});

await test("vim keys", () => {
  const doc = new Document();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  doc.defaultView.location.hash = "";
  const { deck } = D.mountDeck(el, { mode: "page" }, deckDom(doc));
  const key = (k) => doc.dispatchEvent({ type: "keydown", key: k, target: el, preventDefault() {} });
  key("j");
  assert.deepEqual([deck.pos.h, deck.pos.v, deck.pos.f], [1, 0, -1], "j moves to the next slide");
  key("l");
  assert.equal(deck.pos.f, 0, "l reveals the next step");
  key("h");
  assert.equal(deck.pos.f, -1, "h hides it again");
  key("j");
  assert.deepEqual([deck.pos.h, deck.pos.v], [1, 1], "j goes down the stack first");
  key("j");
  assert.deepEqual([deck.pos.h, deck.pos.v], [2, 0], "then on to the next slide");
  key("k");
  assert.deepEqual([deck.pos.h, deck.pos.v], [1, 0], "k goes back a slide, to its top");
  key("G");
  assert.equal(deck.pos.h, deck.stacks.length - 1, "G is the last slide");
  key("g");
  key("g");
  assert.deepEqual([deck.pos.h, deck.pos.v], [0, 0], "gg is the first");
});

await test("a scene inside a deck follows its slide's fragments", () => {
  const doc = new Document();
  const c = clock();
  const el = h(doc, ["div", {}]);
  doc.body.appendChild(el);
  // Deck markup with a scene bound to fragments on slide 2.
  const reveal = h(doc, ["div", { class: "helia-reveal reveal" }, ["div", { class: "helia-slides slides" }, ["section", { class: "helia-slide" }, ["h2", {}, "A"]], ["section", { class: "helia-slide" }, ["div", { class: "helia-scene" }]]]]);
  const group = reveal.querySelector("div.helia-scene");
  const widget = h(doc, ["div", { class: "helia-widget" }]);
  group.appendChild(widget);
  for (let k = 1; k < sample.steps.length; k++) group.appendChild(h(doc, ["div", { class: "helia-fragment fragment helia-scene-step" }]));
  const frag = doc.createDocumentFragment();
  frag.appendChild(reveal);
  const { deck } = D.mountDeck(el, { mode: "inline" }, frag);
  const { runtime: rt } = S.mountScene(widget, { fragments: true, rest: "start" }, staticFrame(doc, sample), { now: c.now, raf: c.raf, reducedMotion: false });
  deck.next();
  assert.equal(deck.pos.h, 1);
  assert.equal(rt.step, 0);
  deck.next();
  c.run(3000);
  assert.equal(rt.step, 1, "the first fragment played step 1");
  deck.prev();
  assert.equal(rt.step, 0, "going back rewinds");
});

// ------------------------------------------------------------------ performance

await test("perf: a 500-object scene seeks at 60 fps", () => {
  const data = fixtures.perf.data;
  assert.ok(data.objects.length >= 500, "objects: " + data.objects.length);
  const doc = new Document();
  const rt = new S.SceneRuntime(doc, data, { reducedMotion: true });
  const N = 300;
  // Warm up.
  for (let i = 0; i < 20; i++) rt.seekTo((i / 20) * rt.duration);
  let t0 = performance.now();
  for (let i = 0; i < N; i++) S.seek(rt.resolved, ((i * 7919) % 1000) / 1000 * rt.duration);
  const seekMs = (performance.now() - t0) / N;
  t0 = performance.now();
  for (let i = 0; i < N; i++) rt.seekTo(((i * 7919) % 1000) / 1000 * rt.duration);
  const frameMs = (performance.now() - t0) / N;
  t0 = performance.now();
  for (let i = 0; i < 50; i++) rt.setParam("k", i % 2 ? 1 : 2);
  const inputMs = (performance.now() - t0) / 50;
  console.log(
    `PERF objects=${data.objects.length} tracks=${data.tracks.length} seek=${seekMs.toFixed(3)}ms ` +
      `seek+render=${frameMs.toFixed(3)}ms (${(1000 / frameMs).toFixed(0)} fps) input-change=${inputMs.toFixed(3)}ms`,
  );
  assert.ok(frameMs < 1000 / 60, "seek+render within a 60 fps frame budget: " + frameMs + " ms");
});

console.log(`\n${passed} passed, ${failures} failed`);
process.exit(failures ? 1 : 0);
