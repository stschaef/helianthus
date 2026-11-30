// A small DOM for node tests of widgets and the runtime (no jsdom needed).
//
// Supported: elements, text nodes, fragments; attributes, `id`, `className`,
// `classList`, `dataset`, `hidden`, `style`, form properties (`value`,
// `checked`, `disabled`, `type`, `selectedIndex` on selects); tree
// operations (`appendChild`, `append`, `insertBefore`, `removeChild`,
// `remove`, `replaceChildren`, `replaceWith`, `textContent`,
// `contains`, `children`, siblings); events with bubbling
// (`addEventListener`, `dispatchEvent`, `click()`, `focus()`);
// `querySelector(All)`, `matches` and `closest` with compound selectors
// (tag, #id, .class, [attr], [attr="v"], [attr~="v"], [attr^="v"]),
// descendant and child (`>`) combinators, and comma lists. `serialize(node)`
// prints HTML for debugging. Widgets must create nodes through
// `element.ownerDocument`.

export class Event {
  constructor(type, init) {
    init = init || {};
    this.type = type;
    this.bubbles = init.bubbles !== false;
    this.key = init.key;
    this.detail = init.detail;
    this.target = null;
    this.currentTarget = null;
    this.defaultPrevented = false;
    this._stop = false;
    this.dataTransfer = init.dataTransfer || null;
  }
  preventDefault() {
    this.defaultPrevented = true;
  }
  stopPropagation() {
    this._stop = true;
  }
}

class Node {
  constructor(doc) {
    this.ownerDocument = doc;
    this.childNodes = [];
    this.parentNode = null;
    this._listeners = new Map();
  }
  get firstChild() {
    return this.childNodes[0] || null;
  }
  get lastChild() {
    return this.childNodes[this.childNodes.length - 1] || null;
  }
  get nextSibling() {
    if (!this.parentNode) return null;
    const s = this.parentNode.childNodes;
    return s[s.indexOf(this) + 1] || null;
  }
  get previousSibling() {
    if (!this.parentNode) return null;
    const s = this.parentNode.childNodes;
    return s[s.indexOf(this) - 1] || null;
  }
  get parentElement() {
    return this.parentNode instanceof Element ? this.parentNode : null;
  }
  get children() {
    return this.childNodes.filter((c) => c instanceof Element);
  }
  get firstElementChild() {
    return this.children[0] || null;
  }
  get isConnected() {
    let n = this;
    while (n.parentNode) n = n.parentNode;
    return n instanceof Document;
  }
  _adopt(n) {
    if (typeof n === "string") n = this.ownerDocument_().createTextNode(n);
    return n;
  }
  ownerDocument_() {
    return this.ownerDocument || this;
  }
  appendChild(n) {
    return this.insertBefore(n, null);
  }
  append(...ns) {
    for (const n of ns) this.appendChild(this._adopt(n));
  }
  prepend(...ns) {
    const first = this.firstChild;
    for (const n of ns) this.insertBefore(this._adopt(n), first);
  }
  insertBefore(n, ref) {
    n = this._adopt(n);
    if (n instanceof DocumentFragment) {
      for (const c of [...n.childNodes]) this.insertBefore(c, ref);
      return n;
    }
    if (n.parentNode) n.parentNode.removeChild(n);
    n.parentNode = this;
    const i = ref ? this.childNodes.indexOf(ref) : -1;
    if (i < 0) this.childNodes.push(n);
    else this.childNodes.splice(i, 0, n);
    return n;
  }
  removeChild(n) {
    const i = this.childNodes.indexOf(n);
    if (i < 0) throw new Error("not a child");
    this.childNodes.splice(i, 1);
    n.parentNode = null;
    return n;
  }
  replaceChildren(...ns) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    this.append(...ns);
  }
  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }
  replaceWith(...ns) {
    const p = this.parentNode;
    if (!p) return;
    const next = this.nextSibling;
    p.removeChild(this);
    for (const n of ns) p.insertBefore(this._adopt(n), next);
  }
  contains(n) {
    for (; n; n = n.parentNode) if (n === this) return true;
    return false;
  }
  get textContent() {
    return this.childNodes.map((c) => c.textContent).join("");
  }
  set textContent(v) {
    for (const c of this.childNodes) c.parentNode = null;
    this.childNodes = [];
    if (v !== "" && v != null) this.appendChild(this.ownerDocument_().createTextNode(String(v)));
  }
  addEventListener(type, fn) {
    if (!this._listeners.has(type)) this._listeners.set(type, []);
    this._listeners.get(type).push(fn);
  }
  removeEventListener(type, fn) {
    const l = this._listeners.get(type);
    if (l) this._listeners.set(type, l.filter((f) => f !== fn));
  }
  dispatchEvent(ev) {
    ev.target = ev.target || this;
    for (let n = this; n; n = n.parentNode) {
      ev.currentTarget = n;
      for (const fn of [...(n._listeners.get(ev.type) || [])]) {
        if (typeof fn === "function") fn.call(n, ev);
        else fn.handleEvent(ev);
      }
      if (ev._stop || !ev.bubbles) break;
    }
    return !ev.defaultPrevented;
  }
  *descendants() {
    for (const c of this.childNodes) {
      if (c instanceof Element) {
        yield c;
        yield* c.descendants();
      }
    }
  }
  querySelectorAll(sel) {
    const groups = parseSelector(sel);
    return [...this.descendants()].filter((e) => groups.some((g) => matchChain(e, g, this)));
  }
  querySelector(sel) {
    return this.querySelectorAll(sel)[0] || null;
  }
  getElementsByTagName(tag) {
    return this.querySelectorAll(tag);
  }
}

export class Text extends Node {
  constructor(doc, data) {
    super(doc);
    this.data = String(data);
  }
  get textContent() {
    return this.data;
  }
  set textContent(v) {
    this.data = String(v);
  }
  get nodeType() {
    return 3;
  }
}

export class DocumentFragment extends Node {
  get nodeType() {
    return 11;
  }
}

const BOOL_PROPS = ["hidden", "disabled", "checked", "selected", "required", "open", "draggable"];

export class Element extends Node {
  constructor(doc, tag) {
    super(doc);
    this.tagName = tag.toUpperCase();
    this.localName = tag.toLowerCase();
    this.attrs = new Map();
    this.style = {};
    this._props = {};
  }
  get nodeType() {
    return 1;
  }
  getAttribute(n) {
    return this.attrs.has(n) ? this.attrs.get(n) : null;
  }
  setAttribute(n, v) {
    this.attrs.set(n, String(v));
  }
  removeAttribute(n) {
    this.attrs.delete(n);
  }
  hasAttribute(n) {
    return this.attrs.has(n);
  }
  toggleAttribute(n, force) {
    const on = force === undefined ? !this.attrs.has(n) : !!force;
    if (on) this.attrs.set(n, "");
    else this.attrs.delete(n);
    return on;
  }
  get id() {
    return this.getAttribute("id") || "";
  }
  set id(v) {
    this.setAttribute("id", v);
  }
  get className() {
    return this.getAttribute("class") || "";
  }
  set className(v) {
    this.setAttribute("class", v);
  }
  get classList() {
    const el = this;
    const get = () => el.className.split(/\s+/).filter(Boolean);
    const put = (l) => el.setAttribute("class", l.join(" "));
    return {
      add: (...cs) => put([...new Set([...get(), ...cs])]),
      remove: (...cs) => put(get().filter((c) => !cs.includes(c))),
      contains: (c) => get().includes(c),
      toggle: (c, force) => {
        const has = get().includes(c);
        const on = force === undefined ? !has : !!force;
        if (on && !has) put([...get(), c]);
        if (!on && has) put(get().filter((x) => x !== c));
        return on;
      },
      get length() {
        return get().length;
      },
      toString: () => el.className,
    };
  }
  get dataset() {
    const el = this;
    return new Proxy(
      {},
      {
        get(_, k) {
          if (typeof k !== "string") return undefined;
          const v = el.getAttribute("data-" + k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()));
          return v == null ? undefined : v;
        },
        set(_, k, v) {
          el.setAttribute("data-" + k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()), v);
          return true;
        },
      },
    );
  }
  get type() {
    return this.getAttribute("type") || (this.localName === "button" ? "submit" : this.localName === "input" ? "text" : "");
  }
  set type(v) {
    this.setAttribute("type", v);
  }
  get name() {
    return this.getAttribute("name") || "";
  }
  set name(v) {
    this.setAttribute("name", v);
  }
  get href() {
    return this.getAttribute("href") || "";
  }
  set href(v) {
    this.setAttribute("href", v);
  }
  get title() {
    return this.getAttribute("title") || "";
  }
  set title(v) {
    this.setAttribute("title", v);
  }
  get options() {
    return this.querySelectorAll("option");
  }
  get value() {
    if ("value" in this._props) return this._props.value;
    if (this.localName === "select") {
      const opts = this.options;
      const sel = opts.find((o) => o.hasAttribute("selected")) || opts[0];
      return sel ? sel.value : "";
    }
    if (this.localName === "textarea") return this.textContent;
    if (this.localName === "option") return this.hasAttribute("value") ? this.getAttribute("value") : this.textContent;
    return this.getAttribute("value") || "";
  }
  set value(v) {
    this._props.value = String(v);
  }
  get selectedIndex() {
    return this.options.findIndex((o) => o.value === this.value);
  }
  get checked() {
    return "checked" in this._props ? this._props.checked : this.hasAttribute("checked");
  }
  set checked(v) {
    this._props.checked = !!v;
  }
  matches(sel) {
    return parseSelector(sel).some((g) => matchChain(this, g, null));
  }
  closest(sel) {
    for (let n = this; n instanceof Element; n = n.parentNode) if (n.matches(sel)) return n;
    return null;
  }
  click() {
    if (this.disabled) return;
    if (this.localName === "input" && (this.type === "checkbox" || this.type === "radio")) this.checked = !this.checked;
    this.dispatchEvent(new Event("click"));
  }
  focus() {
    this.ownerDocument.activeElement = this;
    this.dispatchEvent(new Event("focus", { bubbles: false }));
  }
  blur() {
    if (this.ownerDocument.activeElement === this) this.ownerDocument.activeElement = this.ownerDocument.body;
  }
  getBoundingClientRect() {
    return { x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 };
  }
  scrollIntoView() {}
}
for (const p of BOOL_PROPS) {
  if (p === "checked") continue;
  Object.defineProperty(Element.prototype, p, {
    get() {
      return this.hasAttribute(p);
    },
    set(v) {
      this.toggleAttribute(p, !!v);
    },
  });
}

export class Document extends Node {
  constructor(url) {
    super(null);
    this.baseURI = url || "https://example.net/";
    this.URL = this.baseURI;
    this.readyState = "complete";
    this.documentElement = this.createElement("html");
    this.head = this.createElement("head");
    this.body = this.createElement("body");
    this.documentElement.appendChild(this.head);
    this.documentElement.appendChild(this.body);
    this.appendChild(this.documentElement);
    this.activeElement = this.body;
    this.defaultView = globalThis;
  }
  get nodeType() {
    return 9;
  }
  createElement(tag) {
    return new Element(this, tag);
  }
  createElementNS(_ns, tag) {
    return new Element(this, tag);
  }
  createTextNode(s) {
    return new Text(this, s);
  }
  createDocumentFragment() {
    return new DocumentFragment(this);
  }
  getElementById(id) {
    for (const e of this.descendants()) if (e.getAttribute("id") === id) return e;
    return null;
  }
}

// ---------------------------------------------------------------- selectors

function parseCompound(s) {
  const c = { tag: null, id: null, classes: [], attrs: [] };
  const re = /^([a-zA-Z][a-zA-Z0-9-]*|\*)|#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:([~^$*]?=)"?([^"\]]*)"?)?\]/y;
  let i = 0;
  while (i < s.length) {
    re.lastIndex = i;
    const m = re.exec(s);
    if (!m || m.index !== i) throw new Error("shim: unsupported selector " + JSON.stringify(s));
    if (m[1] && i === 0) c.tag = m[1] === "*" ? null : m[1].toLowerCase();
    else if (m[1]) throw new Error("shim: unsupported selector " + JSON.stringify(s));
    if (m[2]) c.id = m[2];
    if (m[3]) c.classes.push(m[3]);
    if (m[4]) c.attrs.push({ name: m[4], op: m[5] || null, value: m[6] });
    i = re.lastIndex;
  }
  return c;
}

function parseSelector(sel) {
  return sel.split(",").map((g) => {
    const toks = g.trim().replace(/\s*>\s*/g, " > ").split(/\s+/).filter(Boolean);
    const chain = [];
    let comb = " ";
    for (const t of toks) {
      if (t === ">") {
        comb = ">";
        continue;
      }
      chain.push({ comb, c: parseCompound(t) });
      comb = " ";
    }
    return chain;
  });
}

function matchCompound(e, c) {
  if (!(e instanceof Element)) return false;
  if (c.tag && e.localName !== c.tag) return false;
  if (c.id && e.getAttribute("id") !== c.id) return false;
  const cls = e.className.split(/\s+/);
  for (const k of c.classes) if (!cls.includes(k)) return false;
  for (const a of c.attrs) {
    const v = e.getAttribute(a.name);
    if (v == null) return false;
    if (a.op === "=" && v !== a.value) return false;
    if (a.op === "~=" && !v.split(/\s+/).includes(a.value)) return false;
    if (a.op === "^=" && !v.startsWith(a.value)) return false;
    if (a.op === "$=" && !v.endsWith(a.value)) return false;
    if (a.op === "*=" && !v.includes(a.value)) return false;
  }
  return true;
}

function matchChain(e, chain, scope) {
  let i = chain.length - 1;
  if (!matchCompound(e, chain[i].c)) return false;
  let cur = e;
  while (i > 0) {
    const comb = chain[i].comb;
    i--;
    if (comb === ">") {
      cur = cur.parentNode;
      if (!cur || cur === scope || !matchCompound(cur, chain[i].c)) return false;
    } else {
      cur = cur.parentNode;
      while (cur && cur !== scope && !matchCompound(cur, chain[i].c)) cur = cur.parentNode;
      if (!cur || cur === scope) return false;
    }
  }
  return true;
}

// -------------------------------------------------------------- utilities

const VOID = new Set(["br", "hr", "img", "input", "meta", "link"]);

/** HTML of a node (debugging and assertions). */
export function serialize(n) {
  if (n instanceof Text) return n.data.replace(/&/g, "&amp;").replace(/</g, "&lt;");
  if (n instanceof Element) {
    let s = "<" + n.localName;
    for (const [k, v] of n.attrs) s += " " + k + '="' + v.replace(/&/g, "&amp;").replace(/"/g, "&quot;") + '"';
    s += ">";
    if (VOID.has(n.localName)) return s;
    return s + n.childNodes.map(serialize).join("") + "</" + n.localName + ">";
  }
  return n.childNodes.map(serialize).join("");
}

/** A new document at `url`. */
export function makeDocument(url) {
  return new Document(url);
}

/** Element helper: el(doc, "div", {class: "x"}, "text", child). */
export function el(doc, tag, attrs, ...children) {
  const e = doc.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
  for (const c of children) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
  return e;
}

/** Set a form control's value and fire `input` and `change`. */
export function typeInto(control, value) {
  control.value = value;
  control.dispatchEvent(new Event("input"));
  control.dispatchEvent(new Event("change"));
}

/** Fire a keydown with `key` on a node. */
export function press(node, key) {
  const ev = new Event("keydown", { key });
  node.dispatchEvent(ev);
  return ev;
}

/** Wait for pending promise callbacks (a few macrotask turns). */
export async function settle(n) {
  for (let i = 0; i < (n || 5); i++) await new Promise((r) => setTimeout(r, 0));
}

/** A tiny in-memory `Storage` (localStorage) implementation. */
export class MemoryStorage {
  constructor() {
    this.m = new Map();
  }
  get length() {
    return this.m.size;
  }
  key(i) {
    return [...this.m.keys()][i] ?? null;
  }
  getItem(k) {
    return this.m.has(k) ? this.m.get(k) : null;
  }
  setItem(k, v) {
    this.m.set(String(k), String(v));
  }
  removeItem(k) {
    this.m.delete(k);
  }
  clear() {
    this.m.clear();
  }
}

/**
 * A minimal fake IndexedDB: `open(name, version)` with `onupgradeneeded`,
 * one or more object stores with out-of-line keys, `get`, `put`, `delete`,
 * `getAllKeys`. Databases live in `fake.databases` (so a second `open`
 * sees the data, like a page reload).
 */
export function fakeIndexedDB() {
  const databases = new Map();
  const req = (fn) => {
    const r = { result: undefined, error: null, onsuccess: null, onerror: null };
    setTimeout(() => {
      try {
        r.result = fn();
        r.onsuccess && r.onsuccess({ target: r });
      } catch (e) {
        r.error = e;
        r.onerror && r.onerror({ target: r });
      }
    }, 0);
    return r;
  };
  return {
    databases,
    open(name) {
      const r = { result: undefined, error: null, onsuccess: null, onerror: null, onupgradeneeded: null };
      setTimeout(() => {
        let stores = databases.get(name);
        const fresh = !stores;
        if (fresh) {
          stores = new Map();
          databases.set(name, stores);
        }
        const db = {
          objectStoreNames: { contains: (n) => stores.has(n) },
          createObjectStore: (n) => {
            stores.set(n, new Map());
          },
          transaction: (n) => ({
            objectStore: () => {
              const s = stores.get(n);
              if (!s) throw new Error("no object store " + n);
              return {
                get: (k) => req(() => (s.has(k) ? structuredClone(s.get(k)) : undefined)),
                put: (v, k) => req(() => (s.set(k, structuredClone(v)), k)),
                delete: (k) => req(() => void s.delete(k)),
                getAllKeys: () => req(() => [...s.keys()].sort()),
              };
            },
          }),
        };
        r.result = db;
        if (fresh && r.onupgradeneeded) r.onupgradeneeded({ target: r });
        r.onsuccess && r.onsuccess({ target: r });
      }, 0);
      return r;
    },
  };
}
