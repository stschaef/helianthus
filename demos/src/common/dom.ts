// Tiny DOM helpers shared by the demo widgets (no framework).

type Child = Node | string | number | null | undefined | false | Child[];

export type Attrs = Record<string, unknown> & {
  class?: string;
  style?: string;
  on?: Record<string, (e: any) => void>;
};

/** `h("div", { class: "x", on: { click } }, "text", child)` */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Attrs | null, ...kids: Child[]): HTMLElementTagNameMap[K];
export function h(tag: string, attrs?: Attrs | null, ...kids: Child[]): HTMLElement;
export function h(tag: string, attrs?: Attrs | null, ...kids: Child[]): HTMLElement {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === "on") {
        for (const [ev, fn] of Object.entries(v as Record<string, (e: Event) => void>)) el.addEventListener(ev, fn);
      } else if (k === "class") el.className = String(v);
      else if (k === "html") el.innerHTML = String(v);
      else if (k in el && typeof v !== "string") (el as any)[k] = v;
      else el.setAttribute(k, v === true ? "" : String(v));
    }
  }
  append(el, kids);
  return el;
}

export function append(el: Node, kids: Child[]) {
  for (const k of kids) {
    if (k === null || k === undefined || k === false) continue;
    if (Array.isArray(k)) append(el, k);
    else if (typeof k === "string" || typeof k === "number") el.appendChild(document.createTextNode(String(k)));
    else el.appendChild(k);
  }
}

/** SVG element. */
export function s(tag: string, attrs: Record<string, string | number> = {}, ...kids: (Node | string)[]): SVGElement {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  for (const k of kids) el.appendChild(typeof k === "string" ? document.createTextNode(k) : k);
  return el;
}

/** Inject a stylesheet once per document (keyed by id), and once into the
 * shadow root holding `host` when there is one: document styles do not cross
 * a shadow boundary, so a widget embedded in a shadow root would be unstyled. */
export function style(id: string, css: string, host?: Element) {
  if (typeof document === "undefined") return;
  if (!document.getElementById(id)) {
    const el = document.createElement("style");
    el.id = id;
    el.textContent = css;
    document.head.appendChild(el);
  }
  const root = host && typeof host.getRootNode === "function" ? (host.getRootNode() as ShadowRoot) : null;
  if (root && (root as unknown) !== document && root.host && !root.querySelector(`style[data-helia-style="${id}"]`)) {
    const el = document.createElement("style");
    el.setAttribute("data-helia-style", id);
    el.textContent = css;
    root.appendChild(el);
  }
}

export const esc = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

export function debounce<A extends unknown[]>(fn: (...a: A) => void, ms: number) {
  let t: ReturnType<typeof setTimeout> | undefined;
  const d = (...a: A) => {
    if (t) clearTimeout(t);
    t = setTimeout(() => fn(...a), ms);
  };
  d.cancel = () => t && clearTimeout(t);
  return d;
}

/** localStorage that never throws. */
export const store = {
  get(key: string): string | null {
    try {
      return globalThis.localStorage?.getItem(key) ?? null;
    } catch {
      return null;
    }
  },
  set(key: string, v: string) {
    try {
      globalThis.localStorage?.setItem(key, v);
    } catch {
      /* private mode */
    }
  },
  del(key: string) {
    try {
      globalThis.localStorage?.removeItem(key);
    } catch {
      /* ignore */
    }
  },
};

/** Shared visual language for the demos, on the helia theme's tokens. */
export const BASE_CSS = `
.fxd { --fxd-accent: var(--helia-accent, #1f5f8b); --fxd-border: var(--helia-border, #d8d8d8);
  --fxd-muted: var(--helia-muted, #666); --fxd-bg: var(--helia-bg, #fff); --fxd-fg: var(--helia-fg, #1d1d1d);
  --fxd-code: var(--helia-code-bg, #f5f5f5); --fxd-err: var(--helia-error-fg, #b00020); --fxd-errbg: var(--helia-error-bg, #fdecee);
  --fxd-ok: #2e7d32; --fxd-okbg: color-mix(in srgb, #2e7d32 12%, transparent);
  --fxd-hl: color-mix(in srgb, var(--fxd-accent) 18%, transparent);
  --fxd-mark: var(--helia-mark, #fff3a0);
  --fxd-mono: var(--helia-font-mono, ui-monospace, SFMono-Regular, Menlo, Consolas, monospace);
  --fxd-radius: var(--helia-radius, 6px);
  font-size: 0.95em; color: var(--fxd-fg); margin: 1.2em 0; }
.fxd *, .fxd *::before, .fxd *::after { box-sizing: border-box; }
.fxd-panel { border: 1px solid var(--fxd-border); border-radius: var(--fxd-radius); background: var(--fxd-bg); }
.fxd-bar { display: flex; flex-wrap: wrap; gap: 0.4em; align-items: center; padding: 0.4em 0.5em;
  border-bottom: 1px solid var(--fxd-border); }
.fxd-bar:last-child { border-bottom: 0; }
.fxd button, .fxd select { font: inherit; font-size: 0.88em; padding: 0.25em 0.75em; border-radius: 999px;
  border: 1px solid var(--fxd-border); background: var(--fxd-bg); color: var(--fxd-fg); cursor: pointer; }
.fxd button:hover:not(:disabled) { border-color: var(--fxd-accent); }
.fxd button:focus-visible, .fxd select:focus-visible, .fxd textarea:focus-visible, .fxd input:focus-visible {
  outline: 2px solid var(--fxd-accent); outline-offset: 1px; }
.fxd button.fxd-primary { background: var(--fxd-accent); border-color: var(--fxd-accent); color: var(--fxd-bg); font-weight: 600; }
.fxd button:disabled { opacity: 0.45; cursor: default; }
.fxd button[aria-pressed="true"] { background: var(--fxd-hl); border-color: var(--fxd-accent); }
.fxd-label { font-size: 0.78em; text-transform: uppercase; letter-spacing: 0.06em; color: var(--fxd-muted); font-weight: 600; }
.fxd-mono { font-family: var(--fxd-mono); }
.fxd-err { color: var(--fxd-err); }
.fxd-errbox { background: var(--fxd-errbg); color: var(--fxd-err); border-radius: var(--fxd-radius); padding: 0.5em 0.75em; }
.fxd-okbox { background: var(--fxd-okbg); color: var(--fxd-ok); border-radius: var(--fxd-radius); padding: 0.5em 0.75em; }
.fxd-spacer { flex: 1; }
.fxd-input { font-family: var(--fxd-mono); font-size: 0.95em; width: 100%; padding: 0.5em 0.6em; border: 1px solid var(--fxd-border);
  border-radius: var(--fxd-radius); background: var(--fxd-bg); color: var(--fxd-fg); }
.fxd-help { color: var(--fxd-muted); font-size: 0.88em; }
.fxd-kbd { font-family: var(--fxd-mono); font-size: 0.85em; border: 1px solid var(--fxd-border); border-bottom-width: 2px;
  border-radius: 4px; padding: 0 0.3em; }
@media (prefers-reduced-motion: reduce) { .fxd * { transition: none !important; animation: none !important; } }
`;

/** `replaceChildren` that skips null/false (the DOM would insert "null"). */
export function fill(el: Element, ...kids: (Node | string | null | undefined | false)[]) {
  el.replaceChildren(...(kids.filter((k) => k !== null && k !== undefined && k !== false) as (Node | string)[]));
}
