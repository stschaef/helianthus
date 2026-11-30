// A small DOM shim for testing the scene and slide runtimes under node:
// elements (HTML and SVG), attributes, classList, style, events, compound
// selectors, DocumentFragment and a synchronous MutationObserver.

const observers = [];

export class MutationObserverShim {
  constructor(cb) {
    this.cb = cb;
    this.targets = [];
    observers.push(this);
  }
  observe(target, opts) {
    this.targets.push([target, opts || {}]);
  }
  disconnect() {
    this.targets = [];
  }
}

function notify(el, name) {
  for (const o of observers) {
    for (const [t, opts] of o.targets) {
      if (t === el && opts.attributes && (!opts.attributeFilter || opts.attributeFilter.includes(name))) {
        o.cb([{ type: "attributes", target: el, attributeName: name }], o);
      }
    }
  }
}

class ClassList {
  constructor(el) {
    this.el = el;
  }
  _get() {
    return (this.el.getAttribute("class") || "").split(/\s+/).filter(Boolean);
  }
  _set(v) {
    this.el.setAttribute("class", v.join(" "));
  }
  add(...cs) {
    const v = this._get();
    let changed = false;
    for (const c of cs)
      if (!v.includes(c)) {
        v.push(c);
        changed = true;
      }
    if (changed) this._set(v);
  }
  remove(...cs) {
    const v = this._get();
    const w = v.filter((c) => !cs.includes(c));
    if (w.length !== v.length) this._set(w);
  }
  contains(c) {
    return this._get().includes(c);
  }
  toggle(c, force) {
    const has = this.contains(c);
    const want = force === undefined ? !has : !!force;
    if (want && !has) this.add(c);
    if (!want && has) this.remove(c);
    return want;
  }
}

class Style {
  constructor() {
    this.props = {};
  }
  setProperty(k, v) {
    this.props[k] = v;
  }
  removeProperty(k) {
    delete this.props[k];
  }
  getPropertyValue(k) {
    return this.props[k] || "";
  }
}

export class Node {
  constructor(doc) {
    this.ownerDocument = doc;
    this.childNodes = [];
    this.parentNode = null;
    this.listeners = {};
  }
  get parentElement() {
    return this.parentNode && this.parentNode.nodeType === 1 ? this.parentNode : null;
  }
  get firstChild() {
    return this.childNodes[0] || null;
  }
  get children() {
    return this.childNodes.filter((c) => c.nodeType === 1);
  }
  appendChild(c) {
    if (c.nodeType === 11) {
      for (const k of c.childNodes.slice()) this.appendChild(k);
      return c;
    }
    if (c.parentNode) c.parentNode.removeChild(c);
    this.childNodes.push(c);
    c.parentNode = this;
    return c;
  }
  insertBefore(c, ref) {
    if (!ref) return this.appendChild(c);
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = this.childNodes.indexOf(ref);
    this.childNodes.splice(i < 0 ? this.childNodes.length : i, 0, c);
    c.parentNode = this;
    return c;
  }
  replaceChild(n, old) {
    const i = this.childNodes.indexOf(old);
    if (i < 0) return old;
    if (n.parentNode) n.parentNode.removeChild(n);
    this.childNodes[i] = n;
    n.parentNode = this;
    old.parentNode = null;
    return old;
  }
  removeChild(c) {
    const i = this.childNodes.indexOf(c);
    if (i >= 0) this.childNodes.splice(i, 1);
    c.parentNode = null;
    return c;
  }
  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }
  addEventListener(t, f) {
    (this.listeners[t] = this.listeners[t] || []).push(f);
  }
  removeEventListener(t, f) {
    this.listeners[t] = (this.listeners[t] || []).filter((g) => g !== f);
  }
  dispatchEvent(e) {
    e.target = e.target || this;
    for (const f of this.listeners[e.type] || []) f(e);
    return true;
  }
  get textContent() {
    return this.childNodes.map((c) => c.textContent).join("");
  }
  set textContent(v) {
    this.childNodes = [];
    if (v !== "" && v !== null && v !== undefined) this.appendChild(this.ownerDocument.createTextNode(String(v)));
  }
  querySelectorAll(sel) {
    const out = [];
    const alts = sel.split(",").map((s) => parseSel(s.trim()));
    const walk = (n) => {
      for (const c of n.children) {
        if (alts.some((a) => matches(c, a))) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
  querySelector(sel) {
    return this.querySelectorAll(sel)[0] || null;
  }
}

function parseSel(s) {
  // Compound selectors only: tag.class.class[attr][attr=value]
  const m = { tag: null, classes: [], attrs: [] };
  const re = /([a-zA-Z][\w-]*)|\.([\w-]+)|\[([\w-]+)(?:=["']?([^\]"']*)["']?)?\]|#([\w-]+)/g;
  let x;
  while ((x = re.exec(s))) {
    if (x[1] && x.index === 0) m.tag = x[1].toLowerCase();
    else if (x[2]) m.classes.push(x[2]);
    else if (x[3]) m.attrs.push([x[3], x[4]]);
    else if (x[5]) m.attrs.push(["id", x[5]]);
  }
  return m;
}

function matches(el, m) {
  if (m.tag && el.tagName.toLowerCase() !== m.tag) return false;
  for (const c of m.classes) if (!el.classList.contains(c)) return false;
  for (const [a, v] of m.attrs) {
    if (!el.hasAttribute(a)) return false;
    if (v !== undefined && el.getAttribute(a) !== v) return false;
  }
  return true;
}

export class Element extends Node {
  constructor(doc, tag, ns) {
    super(doc);
    this.nodeType = 1;
    this.namespaceURI = ns || "http://www.w3.org/1999/xhtml";
    this.tagName = ns ? tag : tag.toUpperCase();
    this.attrs = new Map();
    this.classList = new ClassList(this);
    this.style = new Style();
  }
  setAttribute(k, v) {
    this.attrs.set(k, String(v));
    notify(this, k);
  }
  getAttribute(k) {
    return this.attrs.has(k) ? this.attrs.get(k) : null;
  }
  getAttributeNames() {
    return [...this.attrs.keys()];
  }
  hasAttribute(k) {
    return this.attrs.has(k);
  }
  removeAttribute(k) {
    if (this.attrs.delete(k)) notify(this, k);
  }
  get className() {
    return this.getAttribute("class") || "";
  }
  set className(v) {
    this.setAttribute("class", v);
  }
  get id() {
    return this.getAttribute("id") || "";
  }
  set id(v) {
    this.setAttribute("id", v);
  }
  set innerHTML(v) {
    this.textContent = String(v).replace(/<[^>]*>/g, "");
  }
  get innerHTML() {
    return this.textContent;
  }
  focus() {
    this.ownerDocument.activeElement = this;
  }
  cloneNode(deep) {
    const c = new Element(this.ownerDocument, this.tagName.toLowerCase(), this.namespaceURI === "http://www.w3.org/1999/xhtml" ? null : this.namespaceURI);
    if (this.namespaceURI === "http://www.w3.org/1999/xhtml") c.tagName = this.tagName;
    for (const [k, v] of this.attrs) c.attrs.set(k, v);
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  closest(sel) {
    const m = parseSel(sel);
    let n = this;
    while (n && n.nodeType === 1) {
      if (matches(n, m)) return n;
      n = n.parentNode;
    }
    return null;
  }
}

class Text extends Node {
  constructor(doc, s) {
    super(doc);
    this.nodeType = 3;
    this.data = s;
  }
  get textContent() {
    return this.data;
  }
  set textContent(v) {
    this.data = String(v);
  }
  cloneNode() {
    return new Text(this.ownerDocument, this.data);
  }
}

class Fragment extends Node {
  constructor(doc) {
    super(doc);
    this.nodeType = 11;
  }
}

export class Document extends Node {
  constructor() {
    super(null);
    this.ownerDocument = this;
    this.nodeType = 9;
    this.documentElement = new Element(this, "html");
    this.appendChild(this.documentElement);
    this.head = new Element(this, "head");
    this.body = new Element(this, "body");
    this.documentElement.appendChild(this.head);
    this.documentElement.appendChild(this.body);
    this.baseURI = "https://example.net/page.html";
    this.defaultView = { MutationObserver: MutationObserverShim, location: { hash: "", search: "" }, history: { replaceState: (a, b, h) => (this.defaultView.location.hash = h) } };
  }
  createElement(t) {
    return new Element(this, t);
  }
  createElementNS(ns, t) {
    return new Element(this, t, ns);
  }
  createTextNode(s) {
    return new Text(this, s);
  }
  createDocumentFragment() {
    return new Fragment(this);
  }
  getElementById(id) {
    return this.querySelector("#" + id);
  }
}

/** Build elements from a tiny spec: [tag, {attrs}, ...children | "text"]. */
export function h(doc, spec) {
  if (typeof spec === "string") return doc.createTextNode(spec);
  const [tag, attrs, ...kids] = spec;
  const svg = ["svg", "g", "metadata", "path", "circle", "use", "defs"].includes(tag);
  const el = svg ? doc.createElementNS("http://www.w3.org/2000/svg", tag) : doc.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) el.setAttribute(k, v);
  for (const k of kids) el.appendChild(h(doc, k));
  return el;
}
