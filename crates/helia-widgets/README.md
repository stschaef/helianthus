# helia-widgets

Widget bundling, page script tags, and the mount runtime (see
[Widgets](../../docs/manual/widgets.md)).

```rust
let bundler = helia_widgets::WidgetBundler::new(store.clone(), None);
let b = bundler.bundle("tetris", "tetris.tsx", &source_bytes)?; // Result<WidgetBundle, Diagnostic>
// write bundler.bundle_bytes(&b) to <output>/<b.file>   (widgets/tetris-1a2b3c4d.js)
// write helia_widgets::RUNTIME_JS to <output>/widgets/runtime.js (RUNTIME_FILE) once
let tags: Vec<String> = helia_widgets::page_scripts(&page_widgets, &bundles, "../");
```

## Built-in widgets

Widgets helia ships prebuilt under `base/widgets/` (`helia_widgets::builtin_bundle`), used when
a page mounts a widget that no entry declares (no `widget-source` fact); they
need no esbuild. A project can declare a widget of the same name, which wins.

- `helia-runner`: the runtime of `@base/runner` (docs/manual/literate.md): a
  console that runs a program in a Web Worker. `helia-runner.js` is the module;
  `helia-runner-worker.js` (JavaScript engine and a WASI preview 1 shim) is
  inlined into it as a string and started from a Blob URL. Tested under node
  by `tests/runner.rs` (`tests/runner_worker.mjs`).

## Bundling

- `esbuild` runs as a subprocess:
  `--bundle --format=esm --minify --platform=browser --target=es2020,safari15
  --charset=utf8 --legal-comments=none --external:https://* --external:http://*
  --loader=<js|jsx|ts|tsx> --sourcefile=<name>`, source on stdin, cwd in the
  store's `tmp/`, with a timeout (default 60 s, `with_timeout`).
- The binary is `WidgetBundler::new`'s argument, else `$HELIA_ESBUILD`, else
  `esbuild` on `PATH` (else a known nix store path on the dev machine).
- Results are cached in the store: namespace `"widget"`, key
  `blake3("fx-widget-bundle-v2" ‖ loader ‖ source)`. A cache hit never runs
  esbuild (`esbuild_runs()` counts runs). Output is deterministic.
- Errors (missing binary, unsupported extension, esbuild failure with its
  message, timeout) are `E-WIDGET` diagnostics.
- Sources should be self-contained: there is no `node_modules`. Imports of
  `https://` URLs (for example `https://esm.sh/react`) stay external and load
  in the browser. JSX uses esbuild's default (`React.createElement`) unless
  the source sets a `/** @jsx h */` pragma.

## Page contract

**Mount element** (emitted by helia-render for `helia.widget`):

```html
<div class="helia-widget" data-widget="tetris" data-props='{"size":12}'>
  ...optional slot content...
</div>
```

`<span>` in inline position. `data-props` is JSON (absent or empty means
`{}`). Props longer than `[widgets] inline-props-limit` are written by
helia-build to `widgets/data/<hash16>.json` and the element carries
`data-props-src="<url>"` (resolved like the manifest URLs) instead; the
runtime fetches it before mounting (a failed fetch is an inline error). The runtime sets `data-widget-state` to `loading`, `mounted` or
`error`; elements with that attribute are not mounted again.

**Script tags** (`page_scripts`, in `<head>` or at the end of `<body>`),
only on pages whose `uses-widget` facts name a widget:

```html
<script type="application/json" id="helia-widgets">{"tetris":"../widgets/tetris-1a2b3c4d.js"}</script>
<link rel="modulepreload" href="../widgets/tetris-1a2b3c4d.js">
<script type="module" src="../widgets/runtime.js"></script>
```

The manifest maps widget name to bundle URL (output-relative path plus the
page's `url_prefix`); URLs are resolved against `document.baseURI`. `<`, `>`
and `&` are `\u` escaped in the JSON. A used widget with no bundle is left
out, and its mount elements show an inline error.

**Widget module contract.** The bundle default-exports (or exports as
`mount`):

```ts
export default function mount(element: HTMLElement, props: any, slot: DocumentFragment, api: WidgetApi):
  void | (() => void) | Promise<void | (() => void)>
```

- `element` is the mount element, emptied before the call; the widget owns it.
- `props` is the parsed `data-props`.
- `slot` is a `DocumentFragment` holding the element's original children
  (the slot content rendered by helia), moved out of the element. Append it
  wherever the widget wants, or drop it.
- `api` is the persistent-data API (docs/manual/widgets.md, "Persistent
  data"; the header of `base/widgets/runtime.js` lists every member):
  `version`, `widget`, `entry`, `site`, `instance`, `href(id)`, `url(path)`,
  `local` / `shared` (async `get`/`set`/`delete`/`keys`, namespaced by
  site + entry + widget + element id, resp. site + widget; IndexedDB
  database `helia-widgets` store `kv`, else `localStorage`, else memory),
  `storage` (promise of the backend name), `canEdit`, `propose(edit)` and
  `outbox` (`list`, `count`, `clear`, `remove`, `subscribe`), `served`,
  `call(method, params)` (daemon `/api`, pages served by `helia serve`) and
  `action(name, params, {dryRun})` (docs/manual/actions.md). Three-argument
  widgets ignore it.
- A returned function is stored as `element.heliaUnmount`.
- A thrown error (or rejected promise, failed import, bad props) is caught:
  the element shows `<div class="helia-widget-error" role="alert">` with the
  message, followed by the slot content as a fallback.

The runtime mounts automatically when loaded and exposes
`window.heliaWidgets.mountAll(root)` for content inserted later.

## Edit outbox

`api.propose(edit)` (`{op:"set", id, field, value, expected?}` or
`{op:"create", kind, title?, fields?}`): when the page has
`<meta name="helia-api" content="edit">` (injected by `helia serve
--allow-edit`), POST `{"jsonrpc":"2.0","method":"edits.apply","params":{"edits":[edit]}}`
to the same-origin `/api` → `{status:"applied"}` / `{status:"rejected"}`
(result `ok: false` or an RPC error); a refused (-32001) or failed request
falls back to the outbox. Without the marker the edit is appended to the
outbox (IndexedDB key `["helia-outbox", site]`) → `{status:"queued",
pending}`, merged per `(id, field)`. The floating panel
(`<aside class="helia-outbox" role="region">`, styles injected once as
`#helia-outbox-style`) lists pending edits and offers copy-as-`helia`-commands,
download `helia-edits.json` (`{"helia-edits":1, site, edits}`, applied by `helia
apply`) and clear.

## Security (T16)

The runtime passes widgets only `(element, props, slot, api)`: no daemon handle,
token, or socket; `api.propose` only ever POSTs to the page's own origin, and only when the edit marker is present. Widgets cannot reach the daemon from a static build. When
a page is served by `helia serve`, it is same-origin with the daemon's `/api`
(loopback only, mutations refused without `--allow-edit`), which is how live
views work; that is the only route.

## Tests

`cargo test -p helia-widgets`: cache keyed by source hash (second call does not
run esbuild; a bundler pointing at a nonexistent esbuild still hits the
cache), determinism, `E-WIDGET` for esbuild errors, missing binary,
unsupported extension and timeout, `page_scripts` presence/absence, and
`tests/runtime_test.mjs`, `tests/data_test.mjs` (storage namespacing and
backends with a fake IndexedDB, outbox persistence and panel, `propose`
POST vs outbox, `data-props-src`) and `tests/widgets_test.mjs` (the
`@base/library`, `@base/agenda` and `@base/counter` widgets, via
`tests/showcase.rs`) run under node (jsdom if installed, otherwise a
small DOM shim), including mounting a real esbuild bundle via dynamic
import. Tests needing esbuild or node skip when they are unavailable.
