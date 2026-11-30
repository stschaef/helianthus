// Unit test for base/widgets/runtime.js under a DOM: jsdom when installed,
// otherwise a tiny hand-written shim. Run by tests/runtime.rs:
//
//   node runtime_test.mjs <runtime.mjs> [<bundled widget .mjs>]
//
// Prints "all ok" and exits 0 on success.

import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const [runtimePath, bundlePath] = process.argv.slice(2);
const require = createRequire(import.meta.url);

// ------------------------------------------------------------------ DOM shim

class ShimNode {
  constructor(doc) {
    this.ownerDocument = doc;
    this.childNodes = [];
    this.parentNode = null;
  }
  get firstChild() {
    return this.childNodes[0] || null;
  }
  appendChild(n) {
    if (n instanceof ShimFragment) {
      for (const c of [...n.childNodes]) this.appendChild(c);
      return n;
    }
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    this.childNodes.push(n);
    return n;
  }
  removeChild(n) {
    const i = this.childNodes.indexOf(n);
    if (i < 0) throw new Error("not a child");
    this.childNodes.splice(i, 1);
    n.parentNode = null;
    return n;
  }
  get textContent() {
    return this.childNodes.map((c) => c.textContent).join("");
  }
  set textContent(v) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    if (v !== "" && v != null) this.appendChild(new ShimText(this.ownerDocument, String(v)));
  }
  *descendants() {
    for (const c of this.childNodes) {
      if (c instanceof ShimElement) {
        yield c;
        yield* c.descendants();
      }
    }
  }
  querySelectorAll(sel) {
    const m = /^\[([a-z-]+)\]$/.exec(sel);
    if (!m) throw new Error("shim supports only [attr] selectors, got " + sel);
    return [...this.descendants()].filter((e) => e.attrs.has(m[1]));
  }
}
class ShimText extends ShimNode {
  constructor(doc, data) {
    super(doc);
    this.data = data;
  }
  get textContent() {
    return this.data;
  }
  set textContent(v) {
    this.data = String(v);
  }
}
class ShimFragment extends ShimNode {}
class ShimElement extends ShimNode {
  constructor(doc, tag) {
    super(doc);
    this.tagName = tag.toUpperCase();
    this.attrs = new Map();
  }
  getAttribute(n) {
    return this.attrs.has(n) ? this.attrs.get(n) : null;
  }
  setAttribute(n, v) {
    this.attrs.set(n, String(v));
  }
  get dataset() {
    const out = {};
    for (const [k, v] of this.attrs) {
      if (k.startsWith("data-")) out[k.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())] = v;
    }
    return out;
  }
}
class ShimDocument extends ShimNode {
  constructor(baseURI) {
    super(null);
    this.ownerDocument = null;
    this.baseURI = baseURI;
    this.readyState = "complete";
    this.body = this.createElement("body");
    this.appendChild(this.body);
  }
  createElement(tag) {
    return new ShimElement(this, tag);
  }
  createTextNode(s) {
    return new ShimText(this, s);
  }
  createDocumentFragment() {
    return new ShimFragment(this);
  }
  getElementById(id) {
    return [...this.descendants()].find((e) => e.getAttribute("id") === id) || null;
  }
  addEventListener() {}
}

let makeDocument;
let domName;
try {
  const { JSDOM } = require(require.resolve("jsdom"));
  domName = "jsdom";
  makeDocument = (url) => new JSDOM("<!doctype html><html><body></body></html>", { url }).window.document;
} catch {
  domName = "shim";
  makeDocument = (url) => new ShimDocument(url);
}

// --------------------------------------------------------------------- tests

globalThis.__HELIA_WIDGETS_NO_AUTO = true;
const runtime = await import(pathToFileURL(runtimePath).href);
let passed = 0;
const ok = (name) => {
  passed++;
  console.log("ok " + passed + " " + name);
};

function el(doc, tag, attrs, ...children) {
  const e = doc.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
  for (const c of children) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
  return e;
}

function page(url, manifest) {
  const doc = makeDocument(url);
  if (manifest) doc.body.appendChild(el(doc, "script", { type: "application/json", id: "helia-widgets" }, JSON.stringify(manifest)));
  return doc;
}

// 1. Mounting through an injected importer.
{
  const doc = page("https://example.net/notes/page.html", {
    hello: "../widgets/hello-12345678.js",
    broken: "../widgets/broken-12345678.js",
    named: "/widgets/named-12345678.js",
    nomount: "/widgets/nomount-12345678.js",
  });
  const hello = el(doc, "div", { "data-widget": "hello", "data-props": '{"who":"world","n":3}' }, el(doc, "em", {}, "slot text"));
  const missing = el(doc, "div", { "data-widget": "missing" }, "fallback");
  const broken = el(doc, "div", { "data-widget": "broken", "data-props": "{}" }, "kept");
  const badProps = el(doc, "span", { "data-widget": "hello", "data-props": "{not json" });
  const named = el(doc, "div", { "data-widget": "named" });
  const nomount = el(doc, "div", { "data-widget": "nomount" });
  const plain = el(doc, "div", {}, "not a widget");
  for (const e of [hello, missing, broken, badProps, named, nomount, plain]) doc.body.appendChild(e);

  const imported = [];
  let helloArgs = null;
  const modules = {
    "https://example.net/widgets/hello-12345678.js": {
      default(element, props, slot) {
        helloArgs = [...arguments];
        assert.equal(element.firstChild, null, "element is emptied before mount");
        element.appendChild(element.ownerDocument.createTextNode("hello " + props.who + " x" + props.n + ": "));
        element.appendChild(slot);
        return () => {};
      },
    },
    "https://example.net/widgets/broken-12345678.js": {
      default() {
        throw new Error("boom");
      },
    },
    "https://example.net/widgets/named-12345678.js": {
      mount(element) {
        element.textContent = "named export";
      },
    },
    "https://example.net/widgets/nomount-12345678.js": { something: 1 },
  };
  const importer = async (url) => {
    imported.push(url);
    if (!(url in modules)) throw new Error("no module " + url);
    return modules[url];
  };

  await runtime.mountAll(doc, { importer });

  assert.equal(hello.getAttribute("data-widget-state"), "mounted");
  assert.equal(hello.textContent, "hello world x3: slot text");
  assert.equal(helloArgs.length, 4, "mount receives (element, props, slot, api)");
  assert.equal(helloArgs[3].version, 1);
  assert.equal(helloArgs[3].widget, "hello");
  assert.equal(typeof helloArgs[3].local.get, "function");
  assert.equal(typeof helloArgs[3].propose, "function");
  assert.equal(helloArgs[0], hello);
  assert.deepEqual(helloArgs[1], { who: "world", n: 3 });
  assert.equal(typeof hello.heliaUnmount, "function");
  ok("mounts with parsed props and the slot content");

  assert.ok(imported.includes("https://example.net/widgets/hello-12345678.js"));
  assert.ok(imported.includes("https://example.net/widgets/named-12345678.js"));
  ok("bundle URLs resolve against the document base URL");

  assert.equal(missing.getAttribute("data-widget-state"), "error");
  assert.match(missing.textContent, /missing.*no bundle/);
  assert.match(missing.textContent, /fallback$/);
  ok("unknown widget shows an inline error and keeps the slot");

  assert.equal(broken.getAttribute("data-widget-state"), "error");
  assert.match(broken.textContent, /broken.*boom/);
  assert.match(broken.textContent, /kept$/);
  const box = broken.firstChild;
  assert.equal(box.getAttribute("class"), "helia-widget-error");
  assert.equal(box.getAttribute("role"), "alert");
  ok("a throwing mount is caught and shown inline");

  assert.equal(badProps.getAttribute("data-widget-state"), "error");
  assert.match(badProps.textContent, /hello.*failed/);
  ok("invalid data-props is an inline error");

  assert.equal(named.textContent, "named export");
  assert.equal(nomount.getAttribute("data-widget-state"), "error");
  assert.match(nomount.textContent, /no default-exported mount/);
  ok("named `mount` export is accepted; a bundle without mount is an error");

  assert.equal(plain.textContent, "not a widget");
  assert.equal(plain.getAttribute("data-widget-state"), null);
  const count = imported.length;
  await runtime.mountAll(doc, { importer });
  assert.equal(imported.length, count, "mountAll does not remount");
  ok("non-widget elements are untouched; mountAll is idempotent");
}

// 2. Manifest reading.
{
  assert.deepEqual(runtime.readManifest(page("https://example.net/", null)), {});
  const bad = makeDocument("https://example.net/");
  bad.body.appendChild(el(bad, "script", { type: "application/json", id: "helia-widgets" }, "{oops"));
  assert.deepEqual(runtime.readManifest(bad), {});
  assert.deepEqual(runtime.readManifest(page("https://example.net/", { a: "x.js" })), { a: "x.js" });
  ok("manifest: missing or malformed manifest is empty");
}

// 3. Automatic mounting on load, with the real dynamic import of a bundle.
if (bundlePath) {
  const bundleURL = pathToFileURL(bundlePath);
  const doc = page(new URL("./page.html", bundleURL).href, { counter: bundleURL.pathname.split("/").pop() });
  const mountEl = el(doc, "div", { "data-widget": "counter", "data-props": '{"start":41,"label":"clicks"}' }, el(doc, "p", {}, "slot"));
  doc.body.appendChild(mountEl);
  globalThis.__HELIA_WIDGETS_NO_AUTO = false;
  globalThis.document = doc;
  const auto = await import(pathToFileURL(runtimePath).href + "?auto");
  assert.equal(typeof globalThis.heliaWidgets.mountAll, "function");
  // The auto-run is not awaited by the module; wait for it.
  for (let i = 0; i < 200 && mountEl.getAttribute("data-widget-state") !== "mounted"; i++) {
    if (mountEl.getAttribute("data-widget-state") === "error") break;
    await new Promise((r) => setTimeout(r, 5));
  }
  assert.equal(mountEl.getAttribute("data-widget-state"), "mounted", mountEl.textContent);
  assert.equal(mountEl.textContent, "clicks: 41slot");
  assert.ok(auto.mountAll);
  ok("esbuild bundle mounts via real dynamic import on page load");
}

console.log("all ok (" + passed + " checks, dom: " + domName + ")");
