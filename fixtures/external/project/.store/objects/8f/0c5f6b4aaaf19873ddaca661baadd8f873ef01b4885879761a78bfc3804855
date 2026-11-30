// base-counter: a per-device counter that can commit its value to your notes.
//
// Props: { start?: number (the value committed to your notes; default 0),
//          entry?: string (entry whose field is set; default api.entry),
//          field?: string (default "count"), label?: string (default "count") }
//
// The count lives in `api.local` (this device only). "Commit to notes"
// proposes {op: "set", id: entry, field, value: n, expected: start}.

const STYLE_ID = "helia-counter-style";
const CSS = `
.helia-counter { color: var(--helia-fg, #1a1a1a); border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .5rem .7rem; }
.helia-counter-row { display: flex; flex-wrap: wrap; gap: .5rem; align-items: center; }
.helia-counter-value { font-family: var(--helia-font-mono, monospace); font-size: 1.15em; min-width: 6ch; margin-right: .5rem; }
.helia-counter button { font: inherit; font-size: .9em; color: inherit; background: var(--helia-bg, #fff); border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .25em .6em; cursor: pointer; }
.helia-counter button:hover:not([disabled]) { background: var(--helia-hover-strong, rgba(0,100,255,.1)); }
.helia-counter button[disabled] { opacity: .55; cursor: not-allowed; }
.helia-counter :focus-visible { outline: 2px solid var(--helia-accent, #1f5f8b); outline-offset: 1px; }
.helia-counter-note { font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .4rem 0 0; }
.helia-counter-status { min-height: 1.4em; font-size: .9em; color: var(--helia-muted, #5c5c5c); margin: .35rem 0 0; }
.helia-counter-status[data-kind="error"] { color: var(--helia-error-fg, #fff); background: var(--helia-error-bg, #c62828); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
.helia-counter-status[data-kind="queued"] { color: var(--helia-pending-fg, #6b6b6b); background: var(--helia-pending-bg, rgba(0,100,100,.06)); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
`;

let mounts = 0;

// Styles go into the document head and, when the element lives in a shadow
// root (an embedding page), into that root too: document styles do not
// cross the shadow boundary.
function injectStyle(doc, el) {
  if (doc.head && !doc.getElementById(STYLE_ID)) {
    const s = doc.createElement("style");
    s.setAttribute("id", STYLE_ID);
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
  const root = el && el.getRootNode ? el.getRootNode() : null;
  if (root && root !== doc && root.host && root.querySelector && !root.querySelector('style[data-helia-style="' + STYLE_ID + '"]')) {
    const s = doc.createElement("style");
    s.setAttribute("data-helia-style", STYLE_ID);
    s.textContent = CSS;
    root.appendChild(s);
  }
}

function memoryStore() {
  const m = new Map();
  return {
    get: async (k, d) => (m.has(k) ? m.get(k) : d),
    set: async (k, v) => void m.set(k, v),
    delete: async (k) => void m.delete(k),
    keys: async () => [...m.keys()].sort(),
  };
}

export default function mount(element, props, slot, api) {
  const doc = element.ownerDocument;
  props = props && typeof props === "object" ? props : {};
  injectStyle(doc, element);
  element.classList.add("helia-counter");
  const uid = "helia-counter-" + ++mounts;
  const start = typeof props.start === "number" && Number.isFinite(props.start) ? props.start : Number(props.start) || 0;
  const field = typeof props.field === "string" && props.field ? props.field : "count";
  const label = typeof props.label === "string" && props.label ? props.label : "count";
  const entry = typeof props.entry === "string" && props.entry ? props.entry : api && api.entry ? String(api.entry) : "";
  const canPropose = !!(api && typeof api.propose === "function" && entry);
  const local = api && api.local ? api.local : memoryStore();
  let n = start;
  let dead = false;

  const h = (tag, attrs, ...kids) => {
    const e = doc.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) if (v != null && v !== false) e.setAttribute(k, v === true ? "" : v);
    for (const c of kids) if (c != null) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
    return e;
  };

  const out = h("output", { class: "helia-counter-value", id: uid + "-value", "aria-live": "polite" });
  const inc = h("button", { type: "button", "data-action": "increment", "aria-describedby": uid + "-value", disabled: true }, "Increment");
  const reset = h("button", { type: "button", "data-action": "reset", disabled: true }, "Reset");
  const commit = h("button", { type: "button", "data-action": "commit", disabled: true }, "Commit to notes");
  const status = h("div", { class: "helia-counter-status", role: "status", "aria-live": "polite" });
  const announce = (text, kind) => {
    status.textContent = text;
    status.setAttribute("data-kind", kind || "info");
  };
  const show = () => {
    out.textContent = label + ": " + n;
  };

  const kids = [
    h("div", { class: "helia-counter-row" }, out, inc, reset, commit),
    h("p", { class: "helia-counter-note" }, "Counted on this device only: a static site has no server, so there is no global count. Commit to write it into your notes."),
  ];
  if (!canPropose) kids.push(h("p", { class: "helia-counter-note" }, "Committing is unavailable here (no edit API on this page)."));
  kids.push(status);
  element.replaceChildren(...kids);
  show();

  const save = () => Promise.resolve(local.set("count", n)).catch(() => {});

  inc.addEventListener("click", () => {
    n += 1;
    show();
    save();
  });
  reset.addEventListener("click", () => {
    n = start;
    show();
    Promise.resolve(local.delete("count")).catch(() => {});
    announce("Reset to " + start);
  });
  commit.addEventListener("click", async () => {
    if (!canPropose) {
      announce("Committing is unavailable on this page.", "error");
      return;
    }
    const value = n;
    let res;
    try {
      res = (await api.propose({ op: "set", id: entry, field, value, expected: start })) || { status: "rejected", error: "no result" };
    } catch (err) {
      res = { status: "rejected", error: (err && err.message) || String(err) };
    }
    if (dead) return;
    if (res.status === "applied") announce("Saved to your notes", "ok");
    else if (res.status === "queued") {
      const p = res.pending;
      const count = typeof p === "number" ? p + " pending edit" + (p === 1 ? "" : "s") + "; " : "";
      announce("Queued: " + field + " = " + value + " (" + count + "apply with helia apply)", "queued");
    } else announce("Rejected: " + (res.error || "edit refused"), "error");
  });

  const ready = () => {
    if (dead) return;
    inc.disabled = false;
    reset.disabled = false;
    commit.disabled = !canPropose;
    show();
  };
  Promise.resolve(local.get("count", start))
    .then((v) => {
      if (typeof v === "number" && Number.isFinite(v)) n = v;
      ready();
    })
    .catch(ready);

  return () => {
    dead = true;
    element.replaceChildren();
    element.classList.remove("helia-counter");
  };
}
