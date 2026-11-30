// Mount the widgets of a built page under the DOM shim, through the real
// runtime and bundles written by `helia build`, with `fetch` reading the output
// directory (so `data-props-src` sidecars are loaded as in a browser).
//
//   node sidecar_test.mjs <output dir> <page.html> <widget> <expected text>...
//
// Prints a JSON summary {state, text, props_src} and exits 0 when the widget
// mounted and its text contains every expected string.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL, fileURLToPath } from "node:url";
import { makeDocument, el, settle } from "../../../helia-widgets/tests/dom_shim.mjs";

const [outDir, pageName, widget, ...expected] = process.argv.slice(2);
const html = fs.readFileSync(path.join(outDir, pageName), "utf8");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "helia-sidecar-"));
const asModule = (file) => {
  const dst = path.join(tmp, path.basename(file).replace(/\.js$/, ".mjs"));
  fs.copyFileSync(file, dst);
  return pathToFileURL(dst).href;
};

globalThis.__HELIA_WIDGETS_NO_AUTO = true;
const runtime = await import(asModule(path.join(outDir, "widgets/runtime.js")));

const manifest = JSON.parse(/<script type="application\/json" id="helia-widgets">(.*?)<\/script>/.exec(html)[1]);
const re = new RegExp('<(div|span) class="helia-widget" data-widget="' + widget + '"([^>]*)>');
const m = re.exec(html);
if (!m) throw new Error("no mount element for " + widget);
const attrs = {};
for (const a of m[2].matchAll(/ ([a-z-]+)="([^"]*)"/g)) attrs[a[1]] = a[2].replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

const pageURL = pathToFileURL(path.join(outDir, pageName)).href;
const doc = makeDocument(pageURL);
doc.body.appendChild(el(doc, "script", { type: "application/json", id: "helia-widgets" }, JSON.stringify(manifest)));
const mount = el(doc, m[1], Object.assign({ "data-widget": widget }, attrs), "fallback");
doc.body.appendChild(mount);

const fetched = [];
const fetch = async (url) => {
  fetched.push(url);
  try {
    const text = fs.readFileSync(fileURLToPath(url), "utf8");
    return { ok: true, status: 200, json: async () => JSON.parse(text) };
  } catch (e) {
    return { ok: false, status: 404, json: async () => ({}) };
  }
};
const importer = async (url) => import(asModule(fileURLToPath(url)));
await runtime.mountAll(doc, { importer, fetch, env: {}, site: pathToFileURL(outDir + "/").href, panel: false });
await settle(20);
const text = mount.textContent;
console.log(JSON.stringify({ state: mount.getAttribute("data-widget-state"), props_src: attrs["data-props-src"] || null, fetched, text: text.slice(0, 400) }));
if (mount.getAttribute("data-widget-state") !== "mounted") process.exit(1);
for (const e of expected) if (!text.includes(e)) { console.error("missing text: " + e); process.exit(1); }
