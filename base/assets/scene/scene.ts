// helia scene runtime: plays scenes compiled by crates/helia-scene.
//
// Widget contract (crates/helia-widgets/README.md): the default export is
// `mount(element, props, slot)`. The slot holds the static SVG frame that
// the build rendered; its `<metadata class="helia-scene-data">` carries the
// compiled scene as JSON (objects, inputs, tracks, glyph layouts). The
// runtime replaces the static frame by a live SVG with the same geometry,
// adds a player (play/pause, step back/forward, scrubber, speed, loop) and
// input controls, and makes handles draggable.
//
// Semantics are shared with the Rust side (crates/helia-scene): expression
// evaluation (`evalExpr`), easing (`ease`), timeline seeking (`seek`),
// geometry (`objMatrix`, `localBBox`) and glyph matching (`matchLayouts`)
// must agree, and tests check both against the same scenes.
//
// Everything here is self-contained (no imports): esbuild bundles this
// single file as the `helia-scene` widget.

/* eslint-disable @typescript-eslint/no-explicit-any */

// ------------------------------------------------------------------ types

export type V = number | string | boolean | V[];
export type Expr = any;
export type Attr = V | { e: Expr };

export interface ParamData {
  name: string;
  kind: string;
  value: V;
  min?: number;
  max?: number;
  step?: number;
  options?: V[];
  label?: string;
  snap?: number;
  bounds?: [number, number, number, number];
}

export interface ObjData {
  id: string;
  k: string;
  a: Record<string, Attr>;
  p?: number;
  c?: number[];
  d?: string;
  plot?: { f: Expr; domain: [number, number]; samples: number; map: number[] };
  param?: string;
  morph?: { a: number; b: number; plan: Plan | null };
  head?: number;
  bend?: number;
  role?: string;
  /** Removed by a script (its slot is gone; the index stays reserved). */
  gone?: boolean;
}

export type TrackData = [number, string, number, number, Attr, Attr, string, number];

export interface Layout {
  w: number;
  h: number;
  b: number;
  i: any[];
}

export interface Plan {
  pairs: [number, number][];
  gone: number[];
  new: number[];
}

export interface SceneData {
  v: number;
  w: number;
  h: number;
  unit: number;
  bg: string | null;
  title: string | null;
  params: ParamData[];
  objects: ObjData[];
  tracks: TrackData[];
  steps: number[];
  layouts: Record<string, Layout>;
  glyphs: Record<string, string>;
  warnings?: string[];
}

export type Vals = Record<string, V>;

// ------------------------------------------------------------------ expressions

/** `str(x)` for numbers, as in crates/helia-scene `fmt_num`. */
export function fmtNum(n: number): string {
  if (Number.isNaN(n)) return "NaN";
  if (!Number.isFinite(n)) return n > 0 ? "inf" : "-inf";
  if (Number.isInteger(n) && Math.abs(n) < 1e15) return String(n);
  return String(n);
}

function roundDigits(x: number, d: number): number {
  if (d <= 0) return roundHalfAway(x);
  const m = Math.pow(10, d);
  return roundHalfAway(x * m) / m;
}

function roundHalfAway(x: number): number {
  return x < 0 ? -Math.round(-x) : Math.round(x);
}

export interface Env {
  params: Record<string, V>;
  vars?: Record<string, V>;
}

function num(v: V, what: string): number {
  if (typeof v !== "number") throw new Error(what + " needs a number");
  return v;
}

function veq(a: V, b: V): boolean {
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => veq(x, b[i]));
  return a === b;
}

/** Evaluate a compiled reactive expression (see crates/helia-scene/src/expr.rs). */
export function evalExpr(e: Expr, env: Env): V {
  if (typeof e === "number" || typeof e === "boolean") return e;
  if (!Array.isArray(e)) throw new Error("bad expression");
  const op = e[0];
  switch (op) {
    case "s":
      return e[1];
    case "list":
      return e.slice(1).map((x: Expr) => evalExpr(x, env));
    case "p": {
      if (!(e[1] in env.params)) throw new Error("unknown parameter " + e[1]);
      return env.params[e[1]];
    }
    case "v": {
      const vs = env.vars || {};
      if (!(e[1] in vs)) throw new Error("unbound variable " + e[1]);
      return vs[e[1]];
    }
    case "neg": {
      const x = evalExpr(e[1], env);
      if (Array.isArray(x)) return x.map((y) => -num(y, "negation"));
      return -num(x, "negation");
    }
    case "not": {
      const x = evalExpr(e[1], env);
      if (typeof x !== "boolean") throw new Error("`not` needs a boolean");
      return !x;
    }
    case "and": {
      const a = evalExpr(e[1], env);
      if (a === false) return false;
      const b = evalExpr(e[2], env);
      if (typeof a !== "boolean" || typeof b !== "boolean") throw new Error("`and` needs booleans");
      return b;
    }
    case "or": {
      const a = evalExpr(e[1], env);
      if (a === true) return true;
      const b = evalExpr(e[2], env);
      if (typeof a !== "boolean" || typeof b !== "boolean") throw new Error("`or` needs booleans");
      return b;
    }
    case "if": {
      const c = evalExpr(e[1], env);
      if (typeof c !== "boolean") throw new Error("`if` needs a boolean");
      return c ? evalExpr(e[2], env) : evalExpr(e[3], env);
    }
    case "at": {
      const l = evalExpr(e[1], env);
      const i = num(evalExpr(e[2], env), "index");
      if (Array.isArray(l)) {
        let k = Math.trunc(i);
        if (k < 0) k += l.length;
        if (k < 0 || k >= l.length) throw new Error("index out of bounds");
        return l[k];
      }
      if (typeof l === "string") {
        const cs = Array.from(l);
        const k = Math.trunc(i);
        if (k < 0 || k >= cs.length) throw new Error("index out of bounds");
        return cs[k];
      }
      throw new Error("`at` needs an array");
    }
    case "call":
      return call(e[1], e.slice(2).map((x: Expr) => evalExpr(x, env)));
    default:
      return binop(op, evalExpr(e[1], env), evalExpr(e[2], env));
  }
}

function binop(op: string, a: V, b: V): V {
  const na = typeof a === "number";
  const nb = typeof b === "number";
  switch (op) {
    case "+":
      if (na && nb) return (a as number) + (b as number);
      if (typeof a === "string" && typeof b === "string") return a + b;
      if (Array.isArray(a) && Array.isArray(b)) return a.concat(b);
      break;
    case "-":
      if (na && nb) return (a as number) - (b as number);
      break;
    case "*":
      if (na && nb) return (a as number) * (b as number);
      if (na && Array.isArray(b)) return b.map((x) => num(x, "scaling") * (a as number));
      if (nb && Array.isArray(a)) return a.map((x) => num(x, "scaling") * (b as number));
      break;
    case "/":
      if (na && nb) {
        if (b === 0) throw new Error("division by zero");
        return (a as number) / (b as number);
      }
      if (nb && Array.isArray(a)) return a.map((x) => num(x, "division") / (b as number));
      break;
    case "==":
      return veq(a, b);
    case "!=":
      return !veq(a, b);
    case "<":
    case "<=":
    case ">":
    case ">=":
      if ((na && nb) || (typeof a === "string" && typeof b === "string")) {
        if (op === "<") return a < b;
        if (op === "<=") return a <= b;
        if (op === ">") return a > b;
        return a >= b;
      }
      break;
  }
  throw new Error("cannot apply `" + op + "`");
}

function call(f: string, vs: V[]): V {
  if (f === "str") {
    const v = vs[0];
    if (typeof v === "number") return fmtNum(v);
    if (typeof v === "string") return v;
    if (typeof v === "boolean") return String(v);
    throw new Error("`str` of an array");
  }
  if (f === "len") {
    const v = vs[0];
    if (typeof v === "string") return Array.from(v).length;
    if (Array.isArray(v)) return v.length;
    throw new Error("`len` needs a string or array");
  }
  const n = vs.map((v) => num(v, "`" + f + "`"));
  switch (f) {
    case "fixed": {
      const d = Math.max(0, Math.min(12, Math.trunc(n[1])));
      return roundDigits(n[0], d).toFixed(d);
    }
    case "sqrt":
      return Math.sqrt(n[0]);
    case "abs":
      return Math.abs(n[0]);
    case "sin":
      return Math.sin(n[0]);
    case "cos":
      return Math.cos(n[0]);
    case "tan":
      return Math.tan(n[0]);
    case "asin":
      return Math.asin(n[0]);
    case "acos":
      return Math.acos(n[0]);
    case "atan":
      return Math.atan(n[0]);
    case "atan2":
      return Math.atan2(n[0], n[1]);
    case "exp":
      return Math.exp(n[0]);
    case "ln":
      return Math.log(n[0]);
    case "log":
      return n.length > 1 ? Math.log(n[0]) / Math.log(n[1]) : Math.log10(n[0]);
    case "pow":
      return Math.pow(n[0], n[1]);
    case "floor":
      return Math.floor(n[0]);
    case "ceil":
      return Math.ceil(n[0]);
    case "trunc":
      return Math.trunc(n[0]);
    case "round":
      return roundDigits(n[0], n.length > 1 ? Math.trunc(n[1]) : 0);
    case "min":
      return Math.min(...n);
    case "max":
      return Math.max(...n);
    case "clamp":
      return Math.min(Math.max(n[0], n[1]), n[2]);
    case "rem":
      return n[0] % n[1];
    case "hypot":
      return Math.hypot(n[0], n[1]);
  }
  throw new Error("unknown function " + f);
}

/** Resolve an attribute value (constant or expression). */
export function attrValue(a: Attr, env: Env): V {
  if (a !== null && typeof a === "object" && !Array.isArray(a) && "e" in a) return evalExpr((a as any).e, env);
  return a as V;
}

// ------------------------------------------------------------------ easing

/** Easing functions, identical to crates/helia-scene/src/ease.rs. */
export function ease(name: string, t: number): number {
  t = Math.min(1, Math.max(0, t));
  const PI = Math.PI;
  switch (name) {
    case "linear":
      return t;
    case "smooth":
      return t * t * t * (t * (t * 6 - 15) + 10);
    case "in":
    case "in-cubic":
      return t * t * t;
    case "out":
    case "out-cubic":
      return 1 - Math.pow(1 - t, 3);
    case "in-out":
    case "in-out-cubic":
      return t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;
    case "in-quad":
      return t * t;
    case "out-quad":
      return 1 - (1 - t) * (1 - t);
    case "in-out-quad":
      return t < 0.5 ? 2 * t * t : 1 - Math.pow(-2 * t + 2, 2) / 2;
    case "in-sine":
      return 1 - Math.cos((t * PI) / 2);
    case "out-sine":
      return Math.sin((t * PI) / 2);
    case "in-out-sine":
      return -(Math.cos(PI * t) - 1) / 2;
    case "in-expo":
      return t === 0 ? 0 : Math.pow(2, 10 * t - 10);
    case "out-expo":
      return t === 1 ? 1 : 1 - Math.pow(2, -10 * t);
    case "in-out-expo":
      if (t === 0 || t === 1) return t;
      return t < 0.5 ? Math.pow(2, 20 * t - 10) / 2 : (2 - Math.pow(2, -20 * t + 10)) / 2;
    case "out-back": {
      const c1 = 1.70158;
      const c3 = c1 + 1;
      return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);
    }
    case "out-elastic": {
      if (t === 0 || t === 1) return t;
      const c4 = (2 * PI) / 3;
      return Math.pow(2, -10 * t) * Math.sin((t * 10 - 0.75) * c4) + 1;
    }
    case "there-and-back": {
      const u = t < 0.5 ? 2 * t : 2 - 2 * t;
      return u * u * u * (u * (u * 6 - 15) + 10);
    }
    case "step":
      return t >= 1 ? 1 : 0;
  }
  return t;
}

// ------------------------------------------------------------------ colors

/** Named colors: [name, CSS variable, light fallback] (crates/helia-scene/src/color.rs). */
export const PALETTE: [string, string, string][] = [
  ["fg", "", "#1a1a1a"],
  ["bg", "--helia-bg", "#ffffff"],
  ["accent", "--helia-accent", "#1f5f8b"],
  ["muted", "--helia-muted", "#5c5c5c"],
  ["faint", "--helia-faint", "#8a8a8a"],
  ["red", "--helia-scene-red", "#d1453b"],
  ["orange", "--helia-scene-orange", "#e07b24"],
  ["yellow", "--helia-scene-yellow", "#e0b320"],
  ["green", "--helia-scene-green", "#3a9a4b"],
  ["teal", "--helia-scene-teal", "#1f9a8f"],
  ["blue", "--helia-scene-blue", "#2f6fdb"],
  ["purple", "--helia-scene-purple", "#8150c7"],
  ["pink", "--helia-scene-pink", "#d2508f"],
  ["gray", "--helia-scene-gray", "#8a8a8a"],
  ["white", "", "#ffffff"],
  ["black", "", "#000000"],
];
const PAL: Record<string, [string, string]> = {};
for (const [n, v, h] of PALETTE) PAL[n] = [v, h];
// A palette colour's default hex stands for the colour: math or text typeset
// with it at build time (`#text(fill: rgb("#d1453b"), ..)`) follows the theme.
const PAL_HEX: Record<string, string> = {};
for (const [, v, h] of PALETTE) if (v && !(h in PAL_HEX)) PAL_HEX[h] = v;

function parseHex(s: string): [number, number, number] | null {
  const m = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.exec(s);
  if (!m) return null;
  const h = m[1];
  if (h.length === 3) return [parseInt(h[0], 16) * 17, parseInt(h[1], 16) * 17, parseInt(h[2], 16) * 17];
  return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
}

function parseCss(s: string): [number, number, number] | null {
  s = s.trim();
  const h = parseHex(s);
  if (h) return h;
  const m = /^rgba?\(([^)]*)\)$/.exec(s);
  if (!m) return null;
  const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
  if (p.length < 3 || p.slice(0, 3).some((x) => Number.isNaN(x))) return null;
  return [p[0], p[1], p[2]];
}

function hex(c: [number, number, number]): string {
  const b = (x: number) => Math.max(0, Math.min(255, Math.round(x))).toString(16).padStart(2, "0");
  return "#" + b(c[0]) + b(c[1]) + b(c[2]);
}

/** Resolved RGB of named colors in the current theme (for interpolation). */
export type ColorResolver = (name: string) => [number, number, number] | null;

export function defaultResolver(name: string): [number, number, number] | null {
  const p = PAL[name];
  return p ? parseHex(p[1]) : parseHex(name);
}

export function lerpColor(a: string, b: string, k: number, res: ColorResolver = defaultResolver): string | null {
  const x = res(a);
  const y = res(b);
  if (!x || !y) return null;
  return hex([x[0] + (y[0] - x[0]) * k, x[1] + (y[1] - x[1]) * k, x[2] + (y[2] - x[2]) * k]);
}

// ------------------------------------------------------------------ timeline

export function lerp(a: V, b: V, k: number, res?: ColorResolver): V {
  if (k <= 0) return a;
  if (k >= 1 && k % 1 === 0) return b;
  if (typeof a === "number" && typeof b === "number") return a + (b - a) * k;
  if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) return a.map((x, i) => lerp(x, b[i], k, res));
  if (typeof a === "string" && typeof b === "string") {
    const c = lerpColor(a, b, k, res);
    if (c) return c;
  }
  return k >= 1 ? b : a;
}

export interface RTrack {
  o: number;
  a: string;
  t0: number;
  t1: number;
  from: V;
  to: V;
  ease: string;
  step: number;
}

export interface Resolved {
  base: Vals[];
  tracks: RTrack[];
  /** [object, attribute, track indices sorted by start] */
  index: [number, string, number[]][];
  steps: number[];
}

const DEFAULTS: Record<string, number> = { scale: 1, opacity: 1, draw: 1, vis: 1, fo: 1 };

/** Sample a plotted function (as crates/helia-scene timeline::plot_segments). */
export function plotSegments(p: NonNullable<ObjData["plot"]>, env: Env): V {
  const segs: V[] = [];
  let cur: V[] = [];
  const [y0, y1] = [p.map[2], p.map[3]];
  const span = Math.abs(y1 - y0);
  const vars: Record<string, V> = {};
  const e2: Env = { params: env.params, vars };
  for (let i = 0; i < p.samples; i++) {
    const u = p.domain[0] + ((p.domain[1] - p.domain[0]) * i) / (p.samples - 1);
    vars.x = u;
    let v: number | null = null;
    try {
      const r = evalExpr(p.f, e2);
      v = typeof r === "number" ? r : null;
    } catch (e) {
      v = null;
    }
    if (v !== null && Number.isFinite(v) && v >= y0 - span * 0.05 && v <= y1 + span * 0.05) {
      const m = p.map;
      const x = ((u - m[0]) / (m[1] - m[0])) * m[6] - m[6] / 2 + m[4];
      const y = ((v - m[2]) / (m[3] - m[2])) * m[7] - m[7] / 2 + m[5];
      cur.push([roundHalfAway(x * 1e4) / 1e4, roundHalfAway(y * 1e4) / 1e4]);
    } else {
      if (cur.length > 1) segs.push(cur);
      cur = [];
    }
  }
  if (cur.length > 1) segs.push(cur);
  return segs;
}

/** Evaluate all reactive attributes for the given input values. */
export function resolve(data: SceneData, params: Record<string, V>): Resolved {
  const env: Env = { params };
  const base: Vals[] = data.objects.map((o) => {
    const m: Vals = {};
    for (const k in o.a) m[k] = attrValue(o.a[k], env);
    if (o.plot) m.segs = plotSegments(o.plot, env);
    return m;
  });
  const tracks: RTrack[] = data.tracks.map((t) => ({
    o: t[0],
    a: t[1],
    t0: t[2],
    t1: t[3],
    from: attrValue(t[4], env),
    to: attrValue(t[5], env),
    ease: t[6],
    step: t[7],
  }));
  const map = new Map<string, [number, string, number[]]>();
  tracks.forEach((t, i) => {
    const key = t.o + "\u0000" + t.a;
    let e = map.get(key);
    if (!e) {
      e = [t.o, t.a, []];
      map.set(key, e);
    }
    e[2].push(i);
  });
  return { base, tracks, index: Array.from(map.values()), steps: data.steps };
}

/** Attribute values of every object at time `t` (tracks of steps after `maxStep` ignored). */
export function seek(r: Resolved, t: number, maxStep?: number, res?: ColorResolver): Vals[] {
  const vals: Vals[] = r.base.map((b) => Object.assign({}, b));
  for (const [o, a, idx] of r.index) {
    // Binary search: number of tracks with t0 <= t.
    let lo = 0;
    let hi = idx.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (r.tracks[idx[mid]].t0 <= t) lo = mid + 1;
      else hi = mid;
    }
    let n = lo;
    if (maxStep !== undefined) while (n > 0 && r.tracks[idx[n - 1]].step > maxStep) n--;
    if (n === 0) continue;
    const tr = r.tracks[idx[n - 1]];
    let v: V;
    if (t >= tr.t1) v = tr.ease === "there-and-back" ? tr.from : tr.to;
    else v = lerp(tr.from, tr.to, ease(tr.ease, (t - tr.t0) / (tr.t1 - tr.t0)), res);
    vals[o][a] = v;
  }
  return vals;
}

export function seekStep(r: Resolved, k: number, res?: ColorResolver): Vals[] {
  k = Math.max(0, Math.min(k, r.steps.length - 1));
  return seek(r, r.steps[k] || 0, k, res);
}

function nv(vals: Vals | undefined, k: string): number {
  const v = vals ? vals[k] : undefined;
  return typeof v === "number" ? v : DEFAULTS[k] !== undefined ? DEFAULTS[k] : 0;
}

function sv(vals: Vals | undefined, k: string): string {
  const v = vals ? vals[k] : undefined;
  return typeof v === "string" ? v : "";
}

// ------------------------------------------------------------------ geometry

export type M = [number, number, number, number, number, number];
const ID: M = [1, 0, 0, 1, 0, 0];

export function mul(p: M, q: M): M {
  return [
    p[0] * q[0] + p[2] * q[1],
    p[1] * q[0] + p[3] * q[1],
    p[0] * q[2] + p[2] * q[3],
    p[1] * q[2] + p[3] * q[3],
    p[0] * q[4] + p[2] * q[5] + p[4],
    p[1] * q[4] + p[3] * q[5] + p[5],
  ];
}

function apply(m: M, x: number, y: number): [number, number] {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
}

type BBox = [number, number, number, number];
const EMPTY: BBox = [Infinity, Infinity, -Infinity, -Infinity];

function union(a: BBox, b: BBox): BBox {
  return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[2], b[2]), Math.max(a[3], b[3])];
}

function ptOf(v: V | undefined): [number, number] {
  if (Array.isArray(v) && v.length === 2) return [Number(v[0]) || 0, Number(v[1]) || 0];
  return [0, 0];
}

function ptsOf(v: V | undefined): [number, number][] {
  if (!Array.isArray(v)) return [];
  const out: [number, number][] = [];
  for (const p of v) if (Array.isArray(p) && p.length === 2) out.push([Number(p[0]), Number(p[1])]);
  return out;
}

const GLYPHS = new Set(["text", "tex", "glyphs"]);

export function layoutKey(kind: string, src: string): string {
  if (kind === "tex") return "$" + src;
  if (kind === "text") return '"' + src;
  return src;
}

/** Scene model: compiled objects plus runtime-added ones (scripts). */
export interface Model {
  objects: ObjData[];
  layouts: Record<string, Layout>;
  glyphs: Record<string, string>;
}

export function layoutOf(m: Model, vals: Vals[], o: number): Layout | null {
  const k = m.objects[o].k;
  if (!GLYPHS.has(k)) return null;
  return m.layouts[layoutKey(k, sv(vals[o], "src"))] || null;
}

const pathBBoxCache = new Map<string, BBox>();

/** Bounding box of path data (control points included). */
export function pathBBox(d: string): BBox {
  const c = pathBBoxCache.get(d);
  if (c) return c;
  let b: BBox = EMPTY;
  for (const s of parsePath(d)) {
    for (let i = 1; i + 1 < s.length; i += 2) b = union(b, [s[i] as number, s[i + 1] as number, s[i] as number, s[i + 1] as number]);
  }
  if (!Number.isFinite(b[0])) b = [0, 0, 0, 0];
  pathBBoxCache.set(d, b);
  return b;
}

/** Local bounding box, y up (as crates/helia-scene svg::local_bbox). */
export function localBBox(m: Model, vals: Vals[], o: number): BBox {
  const obj = m.objects[o];
  const v = vals[o];
  switch (obj.k) {
    case "circle":
    case "dot":
    case "handle": {
      const r = nv(v, "r");
      return [-r, -r, r, r];
    }
    case "rect": {
      const w = nv(v, "w");
      const h = nv(v, "h");
      return [-w / 2, -h / 2, w / 2, h / 2];
    }
    case "line":
    case "arrow": {
      const a = ptOf(v.a);
      const b = ptOf(v.b);
      const [c1, c2] = bendControls(a, b, obj.bend ?? 0);
      return [a, b, c1, c2].reduce<BBox>((bb, p) => union(bb, [p[0], p[1], p[0], p[1]]), EMPTY);
    }
    case "polygon":
      return ptsOf(v.pts).reduce<BBox>((b, p) => union(b, [p[0], p[1], p[0], p[1]]), EMPTY);
    case "plot": {
      let b = EMPTY;
      if (Array.isArray(v.segs)) for (const s of v.segs) for (const p of ptsOf(s)) b = union(b, [p[0], p[1], p[0], p[1]]);
      return b;
    }
    case "path":
      return pathBBox(obj.d || "");
    case "text":
    case "tex":
    case "glyphs": {
      const k = nv(v, "size") / 10;
      const l = layoutOf(m, vals, o);
      if (l) return [(-l.w * k) / 2, (-l.h * k) / 2, (l.w * k) / 2, (l.h * k) / 2];
      const n = Array.from(sv(v, "src")).length;
      const s = nv(v, "size");
      return [-n * s * 0.28, -s * 0.5, n * s * 0.28, s * 0.5];
    }
    case "group": {
      let b = EMPTY;
      for (const c of obj.c || []) {
        const cb = localBBox(m, vals, c);
        if (!Number.isFinite(cb[0])) continue;
        const mm = objMatrixYUp(m, vals, c);
        for (const [px, py] of [
          [cb[0], cb[1]],
          [cb[2], cb[1]],
          [cb[0], cb[3]],
          [cb[2], cb[3]],
        ]) {
          const [x, y] = apply(mm, px, py);
          b = union(b, [x, y, x, y]);
        }
      }
      return b;
    }
  }
  return EMPTY;
}

const CENTERED = new Set(["circle", "dot", "rect", "text", "tex", "glyphs", "handle", "morph"]);

function objMatrixYUp(m: Model, vals: Vals[], o: number): M {
  const v = vals[o];
  const x = nv(v, "x");
  const y = nv(v, "y");
  const rot = nv(v, "rot");
  const s = nv(v, "scale");
  let cx = 0;
  let cy = 0;
  if ((rot !== 0 || s !== 1) && !CENTERED.has(m.objects[o].k)) {
    const b = localBBox(m, vals, o);
    if (Number.isFinite(b[0])) {
      cx = (b[0] + b[2]) / 2;
      cy = (b[1] + b[3]) / 2;
    }
  }
  const r = (rot * Math.PI) / 180;
  const sn = Math.sin(r);
  const cs = Math.cos(r);
  const a = cs * s;
  const b = sn * s;
  const c = -sn * s;
  const d = cs * s;
  return [a, b, c, d, x + cx - (a * cx + c * cy), y + cy - (b * cx + d * cy)];
}

/** Object matrix in SVG coordinates (y down), relative to its parent. */
export function objMatrix(m: Model, vals: Vals[], o: number): M {
  const q = objMatrixYUp(m, vals, o);
  return [q[0], -q[1], -q[2], q[3], q[4], -q[5]];
}

export function worldMatrix(m: Model, vals: Vals[], o: number): M {
  let w = objMatrix(m, vals, o);
  let p = m.objects[o].p;
  while (p !== undefined && p !== null) {
    w = mul(objMatrix(m, vals, p), w);
    p = m.objects[p].p;
  }
  return w;
}

// ------------------------------------------------------------------ paths

type Seg = (string | number)[];

/** Parse path data to absolute segments ["M",x,y] ["L",x,y] ["C",..6] ["Q",..4] ["Z"]. */
export function parsePath(d: string): Seg[] {
  const toks = d.match(/[a-df-zA-DF-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g) || [];
  const out: Seg[] = [];
  let cx = 0;
  let cy = 0;
  let sx = 0;
  let sy = 0;
  let lcx = 0;
  let lcy = 0;
  let cmd = "M";
  let i = 0;
  const isCmd = (t: string) => /^[a-zA-Z]$/.test(t);
  const n = (): number | null => (i < toks.length && !isCmd(toks[i]) ? Number(toks[i++]) : null);
  while (i < toks.length) {
    if (isCmd(toks[i])) {
      cmd = toks[i++];
      if (cmd === "Z" || cmd === "z") {
        out.push(["Z"]);
        cx = sx;
        cy = sy;
        continue;
      }
    }
    const rel = cmd === cmd.toLowerCase();
    const ox = rel ? cx : 0;
    const oy = rel ? cy : 0;
    const U = cmd.toUpperCase();
    if (U === "M" || U === "L") {
      const x = n();
      const y = n();
      if (x === null || y === null) break;
      cx = ox + x;
      cy = oy + y;
      if (U === "M") {
        sx = cx;
        sy = cy;
        out.push(["M", cx, cy]);
        cmd = rel ? "l" : "L";
      } else out.push(["L", cx, cy]);
    } else if (U === "H") {
      const x = n();
      if (x === null) break;
      cx = rel ? cx + x : x;
      out.push(["L", cx, cy]);
    } else if (U === "V") {
      const y = n();
      if (y === null) break;
      cy = rel ? cy + y : y;
      out.push(["L", cx, cy]);
    } else if (U === "C") {
      const v = [n(), n(), n(), n(), n(), n()];
      if (v.some((x) => x === null)) break;
      const w = v as number[];
      out.push(["C", ox + w[0], oy + w[1], ox + w[2], oy + w[3], ox + w[4], oy + w[5]]);
      lcx = ox + w[2];
      lcy = oy + w[3];
      cx = ox + w[4];
      cy = oy + w[5];
      continue;
    } else if (U === "S") {
      const v = [n(), n(), n(), n()];
      if (v.some((x) => x === null)) break;
      const w = v as number[];
      out.push(["C", 2 * cx - lcx, 2 * cy - lcy, ox + w[0], oy + w[1], ox + w[2], oy + w[3]]);
      lcx = ox + w[0];
      lcy = oy + w[1];
      cx = ox + w[2];
      cy = oy + w[3];
      continue;
    } else if (U === "Q") {
      const v = [n(), n(), n(), n()];
      if (v.some((x) => x === null)) break;
      const w = v as number[];
      out.push(["Q", ox + w[0], oy + w[1], ox + w[2], oy + w[3]]);
      lcx = ox + w[0];
      lcy = oy + w[1];
      cx = ox + w[2];
      cy = oy + w[3];
      continue;
    } else if (U === "T") {
      const v = [n(), n()];
      if (v.some((x) => x === null)) break;
      const w = v as number[];
      const qx = 2 * cx - lcx;
      const qy = 2 * cy - lcy;
      out.push(["Q", qx, qy, ox + w[0], oy + w[1]]);
      lcx = qx;
      lcy = qy;
      cx = ox + w[0];
      cy = oy + w[1];
      continue;
    } else if (U === "A") {
      const v = [n(), n(), n(), n(), n(), n(), n()];
      if (v.some((x) => x === null)) break;
      const w = v as number[];
      cx = ox + w[5];
      cy = oy + w[6];
      out.push(["L", cx, cy]);
    } else {
      i++;
    }
    lcx = cx;
    lcy = cy;
  }
  return out;
}

function flatten(d: string): [[number, number][], boolean][] {
  const out: [[number, number][], boolean][] = [];
  let cur: [number, number][] = [];
  let last: [number, number] = [0, 0];
  for (const s of parsePath(d)) {
    const c = s[0];
    const v = s.slice(1) as number[];
    if (c === "M") {
      if (cur.length > 1) out.push([cur, false]);
      cur = [[v[0], v[1]]];
      last = [v[0], v[1]];
    } else if (c === "L") {
      cur.push([v[0], v[1]]);
      last = [v[0], v[1]];
    } else if (c === "C") {
      for (let i = 1; i <= 12; i++) {
        const t = i / 12;
        const u = 1 - t;
        cur.push([
          u * u * u * last[0] + 3 * u * u * t * v[0] + 3 * u * t * t * v[2] + t * t * t * v[4],
          u * u * u * last[1] + 3 * u * u * t * v[1] + 3 * u * t * t * v[3] + t * t * t * v[5],
        ]);
      }
      last = [v[4], v[5]];
    } else if (c === "Q") {
      for (let i = 1; i <= 8; i++) {
        const t = i / 8;
        const u = 1 - t;
        cur.push([u * u * last[0] + 2 * u * t * v[0] + t * t * v[2], u * u * last[1] + 2 * u * t * v[1] + t * t * v[3]]);
      }
      last = [v[2], v[3]];
    } else if (c === "Z") {
      if (cur.length > 1) out.push([cur, true]);
      if (cur.length) last = cur[0];
      cur = [];
    }
  }
  if (cur.length > 1) out.push([cur, false]);
  return out;
}

export function f3(x: number): string {
  if (!Number.isFinite(x)) return "0";
  const n = roundHalfAway(x * 1000);
  if (n === 0) return "0";
  // Integer arithmetic on thousandths (hot: every transform and path);
  // same digits as `(n / 1000).toFixed(3)` with trailing zeros removed.
  if (Math.abs(n) < 9e15) {
    const a = Math.abs(n);
    const ip = Math.floor(a / 1000);
    let fp = a - ip * 1000;
    let s = (n < 0 ? "-" : "") + ip;
    if (fp) {
      let digits = 3;
      while (fp % 10 === 0) {
        fp /= 10;
        digits--;
      }
      s += "." + String(fp).padStart(digits, "0");
    }
    return s;
  }
  const s = (n / 1000).toFixed(3).replace(/0+$/, "").replace(/\.$/, "");
  return s === "-0" ? "0" : s;
}

function matStr(m: M): string {
  return "matrix(" + m.map(f3).join(" ") + ")";
}

function circleD(r: number): string {
  return `M${f3(r)} 0A${f3(r)} ${f3(r)} 0 1 1 ${f3(-r)} 0A${f3(r)} ${f3(r)} 0 1 1 ${f3(r)} 0Z`;
}

function rectD(w: number, h: number, rx: number): string {
  const x0 = -w / 2;
  const y0 = -h / 2;
  rx = Math.max(0, Math.min(rx, w / 2, h / 2));
  if (rx <= 0) return `M${f3(x0)} ${f3(y0)}H${f3(x0 + w)}V${f3(y0 + h)}H${f3(x0)}Z`;
  const r = f3(rx);
  return (
    `M${f3(x0 + rx)} ${f3(y0)}H${f3(x0 + w - rx)}A${r} ${r} 0 0 1 ${f3(x0 + w)} ${f3(y0 + rx)}` +
    `V${f3(y0 + h - rx)}A${r} ${r} 0 0 1 ${f3(x0 + w - rx)} ${f3(y0 + h)}H${f3(x0 + rx)}` +
    `A${r} ${r} 0 0 1 ${f3(x0)} ${f3(y0 + h - rx)}V${f3(y0 + rx)}A${r} ${r} 0 0 1 ${f3(x0 + rx)} ${f3(y0)}Z`
  );
}

function polyD(pts: [number, number][], closed: boolean): string {
  let d = "";
  pts.forEach((p, i) => (d += (i === 0 ? "M" : "L") + f3(p[0]) + " " + f3(-p[1])));
  if (closed && pts.length) d += "Z";
  return d;
}

/** The control points of an arrow's shaft: `bend` units off the chord, on the left of the direction of travel. */
function bendControls(a: [number, number], b: [number, number], bend: number): [[number, number], [number, number]] {
  if (!bend) return [a, b];
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const len = Math.max(Math.sqrt(dx * dx + dy * dy), 1e-9);
  const nx = -dy / len;
  const ny = dx / len;
  return [
    [a[0] + nx * bend, a[1] + ny * bend],
    [b[0] + nx * bend, b[1] + ny * bend],
  ];
}

/** Shaft and tip of an arrow: a straight shaft, or a cubic through the bend's control points, the tip along the end tangent. */
function arrowD(a: [number, number], b: [number, number], head: number, bend = 0): [string, string] {
  const [c1, c2] = bendControls(a, b, bend);
  const from = bend ? c2 : a;
  const dx = b[0] - from[0];
  const dy = b[1] - from[1];
  const len = Math.max(Math.sqrt(dx * dx + dy * dy), 1e-9);
  const ux = dx / len;
  const uy = dy / len;
  const chord = Math.hypot(b[0] - a[0], b[1] - a[1]);
  const h = Math.min(head, chord * 0.6);
  const base = [b[0] - ux * h, b[1] - uy * h];
  const px = -uy * h * 0.45;
  const py = ux * h * 0.45;
  const end = [base[0] + ux * h * 0.2, base[1] + uy * h * 0.2];
  const shaft = bend
    ? `M${f3(a[0])} ${f3(-a[1])}C${f3(c1[0])} ${f3(-c1[1])} ${f3(c2[0])} ${f3(-c2[1])} ${f3(end[0])} ${f3(-end[1])}`
    : `M${f3(a[0])} ${f3(-a[1])}L${f3(end[0])} ${f3(-end[1])}`;
  const tip = `M${f3(b[0])} ${f3(-b[1])}L${f3(base[0] + px)} ${f3(-(base[1] + py))}L${f3(base[0] - px)} ${f3(-(base[1] - py))}Z`;
  return [shaft, tip];
}

// ------------------------------------------------------------------ glyph matching

function itemKey(it: any[]): string {
  return it[0] === "g" ? it[1] : "shape:" + it[1];
}

/** Glyph matching, identical to crates/helia-scene math::match_layouts. */
export function matchLayouts(a: Layout, b: Layout): Plan {
  const centers = (l: Layout) =>
    l.i.map((it) => {
      const w = l.w > 0 ? l.w : 1;
      const h = l.h > 0 ? l.h : 1;
      return [it[6] / w, it[7] / h];
    });
  const ca = centers(a);
  const cb = centers(b);
  const group = (l: Layout) => {
    const m = new Map<string, number[]>();
    l.i.forEach((it, i) => {
      const k = itemKey(it);
      if (!m.has(k)) m.set(k, []);
      m.get(k)!.push(i);
    });
    return m;
  };
  const ga = group(a);
  const gb = group(b);
  const order = (v: number[], c: number[][]) =>
    v.sort((x, y) => c[x][0] - c[y][0] || c[x][1] - c[y][1] || x - y);
  const pairs: [number, number][] = [];
  const ma = new Array(a.i.length).fill(false);
  const mb = new Array(b.i.length).fill(false);
  const keys = Array.from(ga.keys()).sort();
  for (const k of keys) {
    const vb = gb.get(k);
    if (!vb) continue;
    const va = order(ga.get(k)!.slice(), ca);
    const vbb = order(vb.slice(), cb);
    for (let i = 0; i < Math.min(va.length, vbb.length); i++) {
      pairs.push([va[i], vbb[i]]);
      ma[va[i]] = true;
      mb[vbb[i]] = true;
    }
  }
  pairs.sort((x, y) => x[0] - y[0] || x[1] - y[1]);
  return {
    pairs,
    gone: ma.map((m, i) => (m ? -1 : i)).filter((i) => i >= 0),
    new: mb.map((m, i) => (m ? -1 : i)).filter((i) => i >= 0),
  };
}

function itemMatrix(it: any[]): M {
  return (it[0] === "g" ? it.slice(2, 8) : it.slice(2, 8)) as M;
}

// ------------------------------------------------------------------ tree layout (scripts)

export interface TreeIn {
  label?: any;
  children?: TreeIn[];
  w?: number;
  h?: number;
}

/** Tidy tree layout (as crates/helia-scene layout::tidy_tree); returns centers, y up. */
export function layoutTree(root: TreeIn, opts: { levelGap?: number; siblingGap?: number; up?: boolean } = {}) {
  const lg = opts.levelGap ?? 1;
  const sg = opts.siblingGap ?? 0.4;
  const nodes: { n: TreeIn; parent: number; kids: number[]; depth: number; w: number; h: number; width: number; x: number; y: number }[] = [];
  const add = (n: TreeIn, parent: number, depth: number): number => {
    const i = nodes.length;
    nodes.push({ n, parent, kids: [], depth, w: n.w ?? 0.6, h: n.h ?? 0.4, width: 0, x: 0, y: 0 });
    for (const c of n.children || []) nodes[i].kids.push(add(c, i, depth + 1));
    return i;
  };
  add(root, -1, 0);
  const measure = (i: number): number => {
    const nd = nodes[i];
    const kids = nd.kids.reduce((s, c) => s + measure(c), 0) + sg * Math.max(0, nd.kids.length - 1);
    nd.width = Math.max(nd.w, kids);
    return nd.width;
  };
  measure(0);
  const levels: number[] = [];
  for (const nd of nodes) levels[nd.depth] = Math.max(levels[nd.depth] || 0, nd.h);
  const ly = [0];
  for (let d = 1; d < levels.length; d++) ly[d] = ly[d - 1] + levels[d - 1] / 2 + lg + levels[d] / 2;
  const place = (i: number, left: number) => {
    const nd = nodes[i];
    if (!nd.kids.length) {
      nd.x = left + nd.width / 2;
      return;
    }
    const total = nd.kids.reduce((s, c) => s + nodes[c].width, 0) + sg * (nd.kids.length - 1);
    let x = left + (nd.width - total) / 2;
    for (const c of nd.kids) {
      place(c, x);
      x += nodes[c].width + sg;
    }
    nd.x = (nodes[nd.kids[0]].x + nodes[nd.kids[nd.kids.length - 1]].x) / 2;
  };
  place(0, 0);
  const cx = nodes[0].width / 2;
  for (const nd of nodes) {
    nd.x -= cx;
    nd.y = opts.up ? ly[nd.depth] : -ly[nd.depth];
  }
  return nodes.map((nd) => ({ node: nd.n, x: nd.x, y: nd.y, parent: nd.parent, depth: nd.depth }));
}

// ------------------------------------------------------------------ renderer

const SVGNS = "http://www.w3.org/2000/svg";

interface Slot {
  g: any;
  inner: any;
  shape?: any;
  extra?: any;
  hl?: any;
  cache: Record<string, string>;
  layoutKey?: string;
  uses?: any[];
  kids?: number[];
  order?: string;
}

function setA(el: any, cache: Record<string, string>, key: string, name: string, value: string | null) {
  const ck = key + ":" + name;
  if (cache[ck] === (value === null ? "\u0000" : value)) return;
  cache[ck] = value === null ? "\u0000" : value;
  if (value === null) el.removeAttribute(name);
  else el.setAttribute(name, value);
}

/** Paint an element: attribute plus themable style for named colors. */
// Typst's built-in raw theme ("Typst Light", pinned with the typst version)
// colours code tokens at build time; each of its colours stands for a scope,
// so it is painted through a variable a stylesheet can set per theme.
const CODE: Record<string, string> = {
  "#74747c": "--helia-code-comment",
  "#6b6b6f": "--helia-code-comment",
  "#d73948": "--helia-code-keyword",
  "#b60157": "--helia-code-constant",
  "#198810": "--helia-code-string",
  "#4b69c6": "--helia-code-function",
  "#16718d": "--helia-code-function",
  "#1d6c76": "--helia-code-operator",
  "#8b41b1": "--helia-code-other",
  "#301414": "--helia-code-other",
};

function paint(el: any, cache: Record<string, string>, key: string, prop: string, c: string) {
  if (!c || c === "none") {
    setA(el, cache, key, prop, "none");
    setStyle(el, cache, key, prop, "");
    return;
  }
  if (c === "fg") {
    setA(el, cache, key, prop, "currentColor");
    setStyle(el, cache, key, prop, "");
    return;
  }
  const named = CODE[c.toLowerCase()] || PAL_HEX[c.toLowerCase()];
  if (named) {
    setA(el, cache, key, prop, c);
    setStyle(el, cache, key, prop, "var(" + named + "," + c + ")");
    return;
  }
  const p = PAL[c];
  if (p) {
    setA(el, cache, key, prop, p[1]);
    setStyle(el, cache, key, prop, p[0] ? "var(" + p[0] + "," + p[1] + ")" : "");
    return;
  }
  setA(el, cache, key, prop, c);
  setStyle(el, cache, key, prop, "");
}

function setStyle(el: any, cache: Record<string, string>, key: string, prop: string, v: string) {
  const ck = key + ":style:" + prop;
  if (cache[ck] === v) return;
  cache[ck] = v;
  if (!el.style) return;
  if (v) el.style.setProperty(prop, v);
  else if (el.style.removeProperty) el.style.removeProperty(prop);
}

/**
 * SVG renderer: one `<g>` per object, attributes updated in place and
 * only when they change (so seeking 500 objects per frame is cheap).
 */
export class Renderer {
  doc: any;
  svg: any;
  root: any;
  defs: any;
  model: Model;
  slots: (Slot | null)[] = [];
  prefix: string;
  defined = new Set<string>();
  res: ColorResolver = defaultResolver;
  reduced = false;

  constructor(doc: any, model: Model, width: number, height: number, unit: number, prefix: string) {
    this.doc = doc;
    this.model = model;
    this.prefix = prefix;
    const svg = doc.createElementNS(SVGNS, "svg");
    svg.setAttribute("class", "helia-scene-svg helia-scene-live");
    svg.setAttribute("viewBox", `${f3(-width / 2)} ${f3(-height / 2)} ${f3(width)} ${f3(height)}`);
    svg.setAttribute("width", f3(width * unit));
    svg.setAttribute("height", f3(height * unit));
    svg.setAttribute("role", "img");
    this.defs = doc.createElementNS(SVGNS, "defs");
    svg.appendChild(this.defs);
    this.root = doc.createElementNS(SVGNS, "g");
    this.root.setAttribute("class", "helia-scene-root");
    this.root.setAttribute("stroke-linecap", "round");
    this.root.setAttribute("stroke-linejoin", "round");
    svg.appendChild(this.root);
    this.svg = svg;
  }

  el(tag: string): any {
    return this.doc.createElementNS(SVGNS, tag);
  }

  glyphRef(key: string): string {
    if (!this.defined.has(key)) {
      const d = this.model.glyphs[key];
      if (d !== undefined) {
        const p = this.el("path");
        p.setAttribute("id", this.prefix + "g" + key);
        p.setAttribute("d", d);
        this.defs.appendChild(p);
      }
      this.defined.add(key);
    }
    return "#" + this.prefix + "g" + key;
  }

  slot(o: number, parentEl: any): Slot {
    let s = this.slots[o];
    if (!s) {
      const g = this.el("g");
      g.setAttribute("data-id", this.model.objects[o].id);
      const inner = this.el("g");
      g.appendChild(inner);
      s = { g, inner, cache: {} };
      this.slots[o] = s;
      parentEl.appendChild(g);
    }
    return s;
  }

  /** Forget an object's slot and detach its element. */
  drop(o: number) {
    const s = this.slots[o];
    if (s && s.g.parentNode) s.g.parentNode.removeChild(s.g);
    delete this.slots[o];
  }

  /** Render a frame. `vals` are attribute values of every object. */
  render(vals: Vals[]) {
    const objs = this.model.objects;
    const top: number[] = [];
    for (let i = 0; i < objs.length; i++) if (!objs[i].gone && (objs[i].p === undefined || objs[i].p === null)) top.push(i);
    this.children(top, this.root, vals, "root");
  }

  children(list: number[], parentEl: any, vals: Vals[], key: string) {
    const order = list.slice().sort((a, b) => nv(vals[a], "z") - nv(vals[b], "z") || a - b);
    for (const o of order) this.obj(o, parentEl, vals);
    // Keep document order in z order (only when it changed).
    const sig = order.join(",");
    const holder = key === "root" ? this : (this.slots[Number(key)] as any);
    if (holder && holder.order !== sig) {
      holder.order = sig;
      for (const o of order) {
        const s = this.slots[o];
        if (s) parentEl.appendChild(s.g);
      }
    }
  }

  order?: string;

  obj(o: number, parentEl: any, vals: Vals[], ignoreVis = false) {
    const obj = this.model.objects[o];
    const v = vals[o];
    const s = this.slot(o, parentEl);
    const visible = ignoreVis || nv(v, "vis") >= 0.5;
    setA(s.g, s.cache, "g", "display", visible ? null : "none");
    if (!visible) return;
    const m = objMatrix(this.model, vals, o);
    const ident = m[0] === 1 && m[1] === 0 && m[2] === 0 && m[3] === 1 && m[4] === 0 && m[5] === 0;
    setA(s.g, s.cache, "g", "transform", ident ? null : matStr(m));
    const op = nv(v, "opacity");
    setA(s.g, s.cache, "g", "opacity", op < 0.999 ? f3(Math.max(0, op)) : null);
    this.highlight(o, s, vals);
    switch (obj.k) {
      case "group":
        this.children(obj.c || [], s.inner, vals, String(o));
        break;
      case "text":
      case "tex":
      case "glyphs":
        this.glyphs(o, s, vals);
        break;
      case "morph":
        this.morph(o, s, vals);
        break;
      default:
        this.shape(o, s, vals);
    }
  }

  highlight(o: number, s: Slot, vals: Vals[]) {
    const hl = nv(vals[o], "hl");
    if (hl > 0.001) {
      if (!s.hl) {
        s.hl = this.el("rect");
        s.hl.setAttribute("class", "helia-scene-hl");
        s.hl.setAttribute("rx", "0.08");
        s.g.insertBefore(s.hl, s.inner);
      }
      const b = localBBox(this.model, vals, o);
      if (Number.isFinite(b[0])) {
        const pad = 0.1;
        setA(s.hl, s.cache, "hl", "x", f3(b[0] - pad));
        setA(s.hl, s.cache, "hl", "y", f3(-b[3] - pad));
        setA(s.hl, s.cache, "hl", "width", f3(b[2] - b[0] + 2 * pad));
        setA(s.hl, s.cache, "hl", "height", f3(b[3] - b[1] + 2 * pad));
        paint(s.hl, s.cache, "hl", "fill", sv(vals[o], "hlc"));
        setA(s.hl, s.cache, "hl", "fill-opacity", f3(0.35 * hl));
        setA(s.hl, s.cache, "hl", "display", null);
      }
    } else if (s.hl) {
      setA(s.hl, s.cache, "hl", "display", "none");
    }
  }

  paints(el: any, s: Slot, key: string, v: Vals, fillK: number, strokeK: number) {
    paint(el, s.cache, key, "fill", sv(v, "fill"));
    paint(el, s.cache, key, "stroke", sv(v, "stroke"));
    const fo = nv(v, "fo") * fillK;
    setA(el, s.cache, key, "fill-opacity", fo < 0.999 ? f3(Math.max(0, fo)) : null);
    setA(el, s.cache, key, "stroke-opacity", strokeK < 0.999 ? f3(Math.max(0, strokeK)) : null);
    setA(el, s.cache, key, "stroke-width", f3(nv(v, "sw")));
  }

  drawAttrs(el: any, s: Slot, key: string, v: Vals): [number, number] {
    const d = Math.min(1, Math.max(0, nv(v, "draw")));
    const hasStroke = sv(v, "stroke") !== "none";
    const dash = nv(v, "dash");
    if (d >= 0.999) {
      setA(el, s.cache, key, "pathLength", null);
      setA(el, s.cache, key, "stroke-dashoffset", null);
      setA(el, s.cache, key, "stroke-dasharray", dash > 0 ? f3(dash) + " " + f3(dash) : null);
      return [1, 1];
    }
    const fillK = hasStroke ? Math.min(1, Math.max(0, d * 2 - 1)) : d;
    if (!hasStroke) {
      setA(el, s.cache, key, "pathLength", null);
      setA(el, s.cache, key, "stroke-dasharray", null);
      setA(el, s.cache, key, "stroke-dashoffset", null);
      return [fillK, d];
    }
    setA(el, s.cache, key, "pathLength", "1");
    setA(el, s.cache, key, "stroke-dasharray", "1 1");
    setA(el, s.cache, key, "stroke-dashoffset", f3(1 - d));
    return [fillK, 1];
  }

  shape(o: number, s: Slot, vals: Vals[]) {
    const obj = this.model.objects[o];
    const v = vals[o];
    if (!s.shape) {
      s.shape = this.el(obj.k === "handle" ? "circle" : "path");
      s.inner.appendChild(s.shape);
    }
    const el = s.shape;
    if (obj.k === "handle") {
      el.setAttribute("class", "helia-scene-handle");
      el.setAttribute("data-param", obj.param || "");
      setA(el, s.cache, "s", "r", f3(nv(v, "r")));
      paint(el, s.cache, "s", "fill", sv(v, "fill"));
      setA(el, s.cache, "s", "fill-opacity", "0.85");
      setA(el, s.cache, "s", "stroke", "white");
      setA(el, s.cache, "s", "stroke-width", "0.03");
      return;
    }
    const [fk, sk] = this.drawAttrs(el, s, "s", v);
    this.paints(el, s, "s", v, fk, sk);
    let d = "";
    switch (obj.k) {
      case "circle":
      case "dot":
        d = circleD(nv(v, "r"));
        break;
      case "rect":
        d = rectD(nv(v, "w"), nv(v, "h"), nv(v, "rx"));
        break;
      case "line": {
        const a = ptOf(v.a);
        const b = ptOf(v.b);
        d = `M${f3(a[0])} ${f3(-a[1])}L${f3(b[0])} ${f3(-b[1])}`;
        break;
      }
      case "arrow": {
        const a = ptOf(v.a);
        const b = ptOf(v.b);
        const head = (obj.head ?? 0.18) * Math.min(2.5, Math.max(0.6, Math.sqrt(nv(v, "sw") / 0.04)));
        const [shaft, tip] = arrowD(a, b, head, obj.bend ?? 0);
        d = shaft;
        if (!s.extra) {
          s.extra = this.el("path");
          s.inner.appendChild(s.extra);
        }
        setA(s.extra, s.cache, "x", "d", tip);
        paint(s.extra, s.cache, "x", "fill", sv(v, "stroke"));
        setA(s.extra, s.cache, "x", "stroke", "none");
        // The head appears as the shaft arrives: over the last fifth of the draw.
        const dr = nv(v, "draw");
        const tipOp = dr < 0.999 ? Math.min(1, Math.max(0, (dr - 0.8) / 0.2)) : 1;
        setA(s.extra, s.cache, "x", "fill-opacity", dr < 0.999 ? f3(tipOp) : null);
        break;
      }
      case "polygon":
        d = polyD(ptsOf(v.pts), true);
        break;
      case "plot":
        if (Array.isArray(v.segs)) for (const sg of v.segs) d += polyD(ptsOf(sg), false);
        break;
      case "path":
        setA(el, s.cache, "s", "transform", "scale(1 -1)");
        d = obj.d || "";
        break;
    }
    setA(el, s.cache, "s", "d", d);
  }

  glyphs(o: number, s: Slot, vals: Vals[]) {
    const obj = this.model.objects[o];
    const v = vals[o];
    const k = nv(v, "size") / 10;
    const draw = Math.min(1, Math.max(0, nv(v, "draw")));
    const key = layoutKey(obj.k, sv(v, "src"));
    const l = this.model.layouts[key];
    if (s.layoutKey !== key) {
      while (s.inner.firstChild) s.inner.removeChild(s.inner.firstChild);
      s.uses = [];
      s.layoutKey = key;
      s.cache = Object.fromEntries(Object.entries(s.cache).filter(([ck]) => ck.startsWith("g:") || ck.startsWith("hl:")));
      if (l) {
        const holder = this.el("g");
        s.inner.appendChild(holder);
        s.shape = holder;
        for (const it of l.i) {
          const e = this.itemEl(it);
          holder.appendChild(e);
          s.uses.push(e);
        }
      } else {
        const t = this.el("text");
        t.setAttribute("class", "helia-scene-fallback");
        t.setAttribute("text-anchor", "middle");
        t.setAttribute("dominant-baseline", "central");
        t.textContent = sv(v, "src");
        s.inner.appendChild(t);
        s.shape = t;
      }
    }
    const el = s.shape;
    paint(el, s.cache, "t", "fill", sv(v, "fill"));
    const fo = nv(v, "fo");
    setA(el, s.cache, "t", "fill-opacity", fo < 0.999 ? f3(fo) : null);
    if (l) {
      setA(el, s.cache, "t", "transform", matStr([k, 0, 0, k, (-l.w * k) / 2, (-l.h * k) / 2]));
      const n = Math.max(1, l.i.length);
      s.uses!.forEach((u, i) => {
        const gk = draw >= 0.999 ? 1 : Math.min(1, Math.max(0, draw * n - i));
        setA(u, s.cache, "u" + i, "opacity", gk < 0.999 ? f3(gk) : null);
      });
    } else {
      setA(el, s.cache, "t", "font-size", f3(nv(v, "size")));
      setA(el, s.cache, "t", "opacity", draw < 0.999 ? f3(draw) : null);
    }
  }

  /**
   * One glyph (or path item) reshaped into another, at `k` of the way: each
   * subpath's outline is resampled and interpolated point by point; a subpath
   * without a partner grows from, or shrinks to, a point. Even-odd filling
   * keeps holes as holes throughout.
   */
  reshape(ia: any[], ma: M, ib: any[], mb: M, k: number): any {
    const N = 48;
    const subs = (it: any[], w: M) =>
      flatten(it[0] === "g" ? this.model.glyphs[it[1]] || "" : it[1]).map(
        ([pts, closed]) => [pts.map(([x, y]) => apply(w, x, y)), closed] as [[number, number][], boolean],
      );
    const sa = subs(ia, ma);
    const sb = subs(ib, mb);
    const centre = (p: [number, number][]): [number, number] => [p.reduce((s, q) => s + q[0], 0) / p.length, p.reduce((s, q) => s + q[1], 0) / p.length];
    const point = (c: [number, number]) => Array.from({ length: N }, () => c) as [number, number][];
    // A subpath without a partner (a hole the other glyph lacks) grows out of,
    // or shrinks into, the centre of the other glyph's first subpath, so it
    // travels with the glyph instead of appearing at the destination.
    const heart = (ss: [[number, number][], boolean][], other: [[number, number][], boolean][]) => {
      const first = ss[0] || other[0];
      return point(centre(resample(first[0], first[1], N)));
    };
    let d = "";
    const n = Math.max(sa.length, sb.length);
    for (let q = 0; q < n; q++) {
      const a = sa[q];
      const b = sb[q];
      const closed = (b || a)[1];
      const pa = a ? resample(a[0], a[1], N) : heart(sa, sb);
      const pb0 = b ? resample(b[0], b[1], N) : heart(sb, sa);
      const pb = a && b ? align(pa, pb0, closed) : pb0;
      pa.forEach((p, i) => {
        const r = pb[i];
        d += (i === 0 ? "M" : "L") + f3(p[0] + (r[0] - p[0]) * k) + " " + f3(p[1] + (r[1] - p[1]) * k);
      });
      if (closed) d += "Z";
    }
    const p = this.el("path");
    p.setAttribute("d", d);
    p.setAttribute("fill-rule", "evenodd");
    return p;
  }

  itemEl(it: any[], m?: M): any {
    if (it[0] === "g") {
      const u = this.el("use");
      u.setAttribute("href", this.glyphRef(it[1]));
      u.setAttribute("transform", matStr(m || (it.slice(2, 8) as M)));
      if (it[8]) {
        const c: Record<string, string> = {};
        paint(u, c, "c", "fill", it[8]);
      }
      return u;
    }
    const p = this.el("path");
    p.setAttribute("d", it[1]);
    p.setAttribute("transform", matStr(m || (it.slice(2, 8) as M)));
    const c: Record<string, string> = {};
    const fill = it[8];
    const stroke = it[9];
    if (fill && fill !== "fg") paint(p, c, "c", "fill", fill);
    else if (fill === "fg") p.setAttribute("fill", "inherit");
    else p.setAttribute("fill", "none");
    if (stroke === "fg" || stroke === null || stroke === undefined) p.setAttribute("stroke", stroke ? "currentColor" : "none");
    else paint(p, c, "c", "stroke", stroke);
    p.setAttribute("stroke-width", f3(it[10] || 0));
    return p;
  }

  morph(o: number, s: Slot, vals: Vals[]) {
    const obj = this.model.objects[o];
    const info = obj.morph!;
    const k = Math.min(1, Math.max(0, nv(vals[o], "k")));
    while (s.inner.firstChild) s.inner.removeChild(s.inner.firstChild);
    const m = this.model;
    const la = layoutOf(m, vals, info.a);
    const lb = layoutOf(m, vals, info.b);
    if (la && lb) {
      const plan = info.plan || matchLayouts(la, lb);
      const gw = (x: number, l: Layout) => {
        const kk = nv(vals[x], "size") / 10;
        return mul(worldMatrix(m, vals, x), [kk, 0, 0, kk, (-l.w * kk) / 2, (-l.h * kk) / 2]);
      };
      const wa = gw(info.a, la);
      const wb = gw(info.b, lb);
      const g = this.el("g");
      const fill = lerp(sv(vals[info.a], "fill"), sv(vals[info.b], "fill"), k, this.res);
      const c: Record<string, string> = {};
      paint(g, c, "m", "fill", typeof fill === "string" ? fill : "fg");
      for (const [i, j] of plan.pairs) {
        const ma = mul(wa, itemMatrix(la.i[i]));
        const mb = mul(wb, itemMatrix(lb.i[j]));
        g.appendChild(this.itemEl(la.i[i], ma.map((x, q) => x + (mb[q] - x) * k) as M));
      }
      const gone = plan.gone.slice();
      const fresh = plan.new.slice();
      if (gone.length && fresh.length) {
        // Unmatched glyphs are reshaped into one another (manim's Transform):
        // paired left to right, an extra one sharing a partner, each outline
        // interpolated point by point.
        const xa = (i: number) => mul(wa, itemMatrix(la.i[i]))[4];
        const xb = (j: number) => mul(wb, itemMatrix(lb.i[j]))[4];
        gone.sort((p, q) => xa(p) - xa(q));
        fresh.sort((p, q) => xb(p) - xb(q));
        const count = Math.max(gone.length, fresh.length);
        for (let t = 0; t < count; t++) {
          const i = gone[Math.floor((t * gone.length) / count)];
          const j = fresh[Math.floor((t * fresh.length) / count)];
          g.appendChild(this.reshape(la.i[i], mul(wa, itemMatrix(la.i[i])), lb.i[j], mul(wb, itemMatrix(lb.i[j])), k));
        }
      } else {
        // Only additions or only removals: they fade while travelling with the whole.
        const wk = wa.map((x, q) => x + (wb[q] - x) * k) as M;
        const opGone = Math.min(1, Math.max(0, 1 - 2 * k));
        const opNew = Math.min(1, Math.max(0, 2 * k - 1));
        for (const i of gone)
          if (opGone > 0) {
            const e = this.itemEl(la.i[i], mul(wk, itemMatrix(la.i[i])));
            if (opGone < 1) e.setAttribute("opacity", f3(opGone));
            g.appendChild(e);
          }
        for (const j of fresh)
          if (opNew > 0) {
            const e = this.itemEl(lb.i[j], mul(wk, itemMatrix(lb.i[j])));
            if (opNew < 1) e.setAttribute("opacity", f3(opNew));
            g.appendChild(e);
          }
      }
      s.inner.appendChild(g);
      return;
    }
    const oa = outline(m, vals, info.a);
    const ob = outline(m, vals, info.b);
    if (oa && ob) {
      const n = 96;
      const ra = resample(oa[0], oa[1], n);
      const rb = align(ra, resample(ob[0], ob[1], n), oa[1] && ob[1]);
      const closed = k < 0.5 ? oa[1] : ob[1];
      let d = "";
      ra.forEach((p, i) => {
        const q = rb[i];
        d += (i === 0 ? "M" : "L") + f3(p[0] + (q[0] - p[0]) * k) + " " + f3(p[1] + (q[1] - p[1]) * k);
      });
      if (closed) d += "Z";
      const p = this.el("path");
      p.setAttribute("d", d);
      const c: Record<string, string> = {};
      for (const prop of ["fill", "stroke"]) {
        const ca = sv(vals[info.a], prop);
        const cb = sv(vals[info.b], prop);
        let col = cb;
        let ka = 1;
        let kb = 1;
        if (ca === "none" && cb === "none") {
          col = "none";
        } else if (ca === "none") {
          ka = 0;
        } else if (cb === "none") {
          col = ca;
          kb = 0;
        } else {
          const l = lerp(ca, cb, k, this.res);
          col = typeof l === "string" ? l : cb;
        }
        paint(p, c, "m", prop, col);
        const base = prop === "fill" ? nv(vals[info.a], "fo") + (nv(vals[info.b], "fo") - nv(vals[info.a], "fo")) * k : 1;
        p.setAttribute(prop === "fill" ? "fill-opacity" : "stroke-opacity", f3((ka + (kb - ka) * k) * base));
      }
      p.setAttribute("stroke-width", f3(nv(vals[info.a], "sw") + (nv(vals[info.b], "sw") - nv(vals[info.a], "sw")) * k));
      s.inner.appendChild(p);
      return;
    }
    // Cross-fade: render both subtrees into temporary holders.
    for (const [x, op] of [
      [info.a, 1 - k],
      [info.b, k],
    ] as [number, number][]) {
      const holder = this.el("g");
      holder.setAttribute("opacity", f3(op));
      const pm = m.objects[x].p;
      if (pm !== undefined && pm !== null) holder.setAttribute("transform", matStr(worldMatrix(m, vals, pm)));
      const saved = this.slots[x];
      this.slots[x] = null;
      this.obj(x, holder, vals, true);
      this.slots[x] = saved;
      s.inner.appendChild(holder);
    }
  }
}

function outline(m: Model, vals: Vals[], o: number): [[number, number][], boolean] | null {
  const w = worldMatrix(m, vals, o);
  const v = vals[o];
  let local: [[number, number][], boolean];
  switch (m.objects[o].k) {
    case "circle":
    case "dot": {
      const r = nv(v, "r");
      const pts: [number, number][] = [];
      for (let i = 0; i < 64; i++) {
        const t = -Math.PI / 2 + (2 * Math.PI * i) / 64;
        pts.push([r * Math.cos(t), r * Math.sin(t)]);
      }
      local = [pts, true];
      break;
    }
    case "rect": {
      const w2 = nv(v, "w") / 2;
      const h2 = nv(v, "h") / 2;
      local = [
        [
          [-w2, -h2],
          [w2, -h2],
          [w2, h2],
          [-w2, h2],
        ],
        true,
      ];
      break;
    }
    case "line":
    case "arrow": {
      const a = ptOf(v.a);
      const b = ptOf(v.b);
      local = [
        [
          [a[0], -a[1]],
          [b[0], -b[1]],
        ],
        false,
      ];
      break;
    }
    case "polygon":
      local = [ptsOf(v.pts).map((p) => [p[0], -p[1]] as [number, number]), true];
      break;
    case "plot": {
      const segs = Array.isArray(v.segs) ? v.segs : [];
      if (!segs.length) return null;
      local = [ptsOf(segs[0]).map((p) => [p[0], -p[1]] as [number, number]), false];
      break;
    }
    case "path": {
      const subs = flatten(m.objects[o].d || "");
      if (!subs.length) return null;
      local = [subs[0][0].map((p) => [p[0], -p[1]] as [number, number]), subs[0][1]];
      break;
    }
    default:
      return null;
  }
  if (local[0].length < 2) return null;
  return [local[0].map(([x, y]) => apply(w, x, y)), local[1]];
}

function resample(p: [number, number][], closed: boolean, n: number): [number, number][] {
  const pts = p.slice();
  if (closed) pts.push(p[0]);
  const cum = [0];
  for (let i = 1; i < pts.length; i++) cum.push(cum[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]));
  const total = cum[cum.length - 1];
  const out: [number, number][] = [];
  const denom = closed ? n : n - 1;
  let j = 0;
  for (let i = 0; i < n; i++) {
    const s = (total * i) / denom;
    while (j + 1 < cum.length - 1 && cum[j + 1] < s) j++;
    const seg = Math.max(cum[j + 1] - cum[j], 1e-12);
    const t = Math.min(1, Math.max(0, (s - cum[j]) / seg));
    out.push([pts[j][0] + (pts[j + 1][0] - pts[j][0]) * t, pts[j][1] + (pts[j + 1][1] - pts[j][1]) * t]);
  }
  return out;
}

function align(a: [number, number][], b: [number, number][], closed: boolean): [number, number][] {
  if (!closed || !b.length) return b;
  const n = b.length;
  let best = [Infinity, 0];
  for (let s = 0; s < n; s++) {
    let d = 0;
    for (let i = 0; i < n; i += 8) {
      const q = b[(i + s) % n];
      d += (a[i][0] - q[0]) ** 2 + (a[i][1] - q[1]) ** 2;
    }
    if (d < best[0]) best = [d, s];
  }
  return b.map((_, i) => b[(i + best[1]) % n]);
}

// ------------------------------------------------------------------ scene runtime

export interface SceneOptions {
  reducedMotion?: boolean;
  /** Time source (tests). */
  now?: () => number;
  raf?: (f: (t: number) => void) => any;
  prefix?: string;
}

type Listener = (...a: any[]) => void;

let instances = 0;

/**
 * A playable scene: the timeline, the current inputs, the renderer, and
 * any objects a script added. UI-independent (the Player builds controls).
 */
export class SceneRuntime {
  data: SceneData;
  model: Model;
  params: Record<string, V>;
  resolved: Resolved;
  renderer: Renderer;
  t = 0;
  cap: number | undefined = undefined;
  speed = 1;
  loop = false;
  playing = false;
  target = 0;
  reduced: boolean;
  listeners: Record<string, Listener[]> = {};
  dynamic: Map<number, Vals> = new Map();
  tweens: { o: number; a: string; from: V; to: V; t0: number; dur: number; ease: string; done: () => void }[] = [];
  now: () => number;
  raf: (f: (t: number) => void) => any;
  last = 0;
  scheduled = false;
  error: string | null = null;

  constructor(doc: any, data: SceneData, opts: SceneOptions = {}) {
    if (!data || data.v !== 1) throw new Error("unsupported scene data (format " + (data && data.v) + ")");
    this.data = data;
    this.model = { objects: data.objects.slice(), layouts: Object.assign({}, data.layouts), glyphs: Object.assign({}, data.glyphs) };
    this.params = {};
    for (const p of data.params) this.params[p.name] = p.value;
    this.reduced = !!opts.reducedMotion;
    this.now = opts.now || (() => (typeof performance !== "undefined" ? performance.now() : Date.now()));
    this.raf = opts.raf || ((f) => (typeof requestAnimationFrame !== "undefined" ? requestAnimationFrame(f) : setTimeout(() => f(this.now()), 16)));
    this.renderer = new Renderer(doc, this.model, data.w, data.h, data.unit, opts.prefix || "fxl" + ++instances + "-");
    this.renderer.reduced = this.reduced;
    this.resolved = resolve(data, this.params);
  }

  get duration(): number {
    return this.data.steps[this.data.steps.length - 1] || 0;
  }
  get nsteps(): number {
    return this.data.steps.length - 1;
  }

  on(ev: string, f: Listener): () => void {
    (this.listeners[ev] = this.listeners[ev] || []).push(f);
    return () => {
      this.listeners[ev] = (this.listeners[ev] || []).filter((g) => g !== f);
    };
  }

  emit(ev: string, ...a: any[]) {
    for (const f of this.listeners[ev] || []) {
      try {
        f(...a);
      } catch (e) {
        if (typeof console !== "undefined") console.error("helia scene listener", e);
      }
    }
  }

  /** Current step: the number of completed steps at time t. */
  get step(): number {
    const s = this.data.steps;
    let k = 0;
    for (let i = 1; i < s.length; i++) if (this.t >= s[i] - 1e-9) k = i;
    return this.cap !== undefined ? Math.min(k, this.cap) : k;
  }

  frame(): Vals[] {
    const vals = seek(this.resolved, this.t, this.cap, this.renderer.res);
    for (const [o, v] of this.dynamic) vals[o] = v;
    return vals;
  }

  draw() {
    try {
      this.renderer.render(this.frame());
      this.error = null;
    } catch (e: any) {
      this.error = String(e && e.message ? e.message : e);
      if (typeof console !== "undefined") console.error("helia scene", e);
    }
    this.emit("frame", this.t);
  }

  /** Set an input; reactive attributes are recomputed. */
  setParam(name: string, value: V) {
    if (!(name in this.params)) throw new Error("no input " + name);
    const p = this.data.params.find((q) => q.name === name)!;
    if (p.kind === "handle" && Array.isArray(value)) {
      let [x, y] = value as number[];
      if (p.bounds) {
        x = Math.min(p.bounds[2], Math.max(p.bounds[0], x));
        y = Math.min(p.bounds[3], Math.max(p.bounds[1], y));
      }
      if (p.snap) {
        x = roundStep(Math.round(x / p.snap) * p.snap, p.snap);
        y = roundStep(Math.round(y / p.snap) * p.snap, p.snap);
      }
      value = [x, y];
    } else if (typeof value === "number") {
      if (p.min !== undefined) value = Math.max(p.min, value);
      if (p.max !== undefined) value = Math.min(p.max, value);
      if (p.step) value = roundStep(p.min !== undefined ? p.min + Math.round((value - p.min) / p.step) * p.step : Math.round(value / p.step) * p.step, p.step);
    }
    const prev = this.params[name];
    this.params[name] = value;
    try {
      this.resolved = resolve(this.data, this.params);
    } catch (e: any) {
      this.params[name] = prev;
      this.resolved = resolve(this.data, this.params);
      throw e;
    }
    this.draw();
    this.emit("input", this.params, name);
  }

  seekTo(t: number, cap?: number) {
    this.t = Math.max(0, Math.min(this.duration, t));
    this.cap = cap;
    this.draw();
  }

  seekStep(k: number) {
    k = Math.max(0, Math.min(this.nsteps, k));
    this.stop();
    this.seekTo(this.data.steps[k] || 0, k);
    this.emit("step", k);
  }

  /** Play to time `to` (default: the end), or jump there under reduced motion. */
  play(to?: number, cap?: number) {
    const end = to === undefined ? this.duration : to;
    if (this.t >= end - 1e-9 && to === undefined) {
      if (this.loop || this.t >= this.duration - 1e-9) this.t = 0;
    }
    this.target = end;
    this.cap = undefined;
    if (this.reduced) {
      this.seekTo(end, cap);
      this.emit("step", this.step);
      return;
    }
    this.playing = true;
    this.pendingCap = cap;
    this.last = this.now();
    this.schedule();
    this.emit("play");
  }

  pendingCap: number | undefined;

  stop() {
    if (this.playing) {
      this.playing = false;
      this.emit("pause");
    }
  }

  next() {
    const k = this.step;
    if (k >= this.nsteps) return;
    this.cap = undefined;
    this.t = this.data.steps[k] || 0;
    this.play(this.data.steps[k + 1], k + 1);
  }

  prev() {
    const k = this.step;
    // Mid-step: back to its start; at a boundary: previous step.
    const atBoundary = Math.abs(this.t - (this.data.steps[k] || 0)) < 1e-6;
    this.seekStep(atBoundary ? k - 1 : k);
  }

  schedule() {
    if (this.scheduled) return;
    this.scheduled = true;
    this.raf(() => {
      this.scheduled = false;
      this.tick();
    });
  }

  tick() {
    const now = this.now();
    const dt = Math.max(0, (now - this.last) / 1000);
    this.last = now;
    if (this.playing) {
      this.t += dt * this.speed;
      if (this.t >= this.target - 1e-9) {
        this.t = this.target;
        if (this.loop && this.target >= this.duration - 1e-9 && this.pendingCap === undefined) {
          this.t = 0;
        } else {
          this.playing = false;
          this.cap = this.pendingCap;
          this.emit("pause");
          this.emit("step", this.step);
        }
      }
    }
    // Imperative tweens (scripts).
    const secs = now / 1000;
    for (const tw of this.tweens.slice()) {
      const k = tw.dur <= 0 ? 1 : Math.min(1, (secs - tw.t0) / tw.dur);
      const v = this.dynamic.get(tw.o);
      if (v) v[tw.a] = k >= 1 ? (tw.ease === "there-and-back" ? tw.from : tw.to) : lerp(tw.from, tw.to, ease(tw.ease, k), this.renderer.res);
      if (k >= 1) {
        this.tweens.splice(this.tweens.indexOf(tw), 1);
        tw.done();
      }
    }
    this.draw();
    if (this.playing || this.tweens.length) this.schedule();
  }

  // -------------------------------------------------------------- imperative API

  /** Add an object built by the script API; returns its index. */
  addObject(spec: any, parent?: number): number {
    const i = this.model.objects.length;
    const id = spec.id || "dyn-" + i;
    const kind = spec.k;
    const a: Vals = Object.assign(
      { x: 0, y: 0, rot: 0, scale: 1, opacity: 1, draw: 1, hl: 0, vis: 1, fill: GLYPHS.has(kind) || kind === "dot" ? "fg" : "none", stroke: GLYPHS.has(kind) || kind === "dot" ? "none" : "fg", sw: 0.04, fo: 1, z: 0, hlc: "yellow" },
      spec.a || {},
    );
    const obj: ObjData = { id, k: kind, a: {}, d: spec.d, head: spec.head, bend: spec.bend, role: spec.role };
    if (parent !== undefined) obj.p = parent;
    this.model.objects.push(obj);
    this.dynamic.set(i, a);
    if (parent !== undefined) {
      const po = this.model.objects[parent];
      po.c = (po.c || []).concat([i]);
    }
    for (const c of spec.children || []) this.addObject(c, i);
    this.draw();
    return i;
  }

  indexOf(ref: number | string): number {
    if (typeof ref === "number") return ref;
    const i = this.model.objects.findIndex((o) => o.id === ref);
    if (i < 0) throw new Error("no object " + ref);
    return i;
  }

  /** Current attribute values of an object. */
  attrs(ref: number | string): Vals {
    const i = this.indexOf(ref);
    return this.dynamic.get(i) || this.frame()[i];
  }

  /** Tween attributes of a script-added object. */
  tween(ref: number | string, attrs: Vals, duration = 1, easeName = "smooth"): Promise<void> {
    const o = this.indexOf(ref);
    const v = this.dynamic.get(o);
    if (!v) return Promise.reject(new Error("only script-added objects can be animated imperatively"));
    const t0 = this.now() / 1000;
    const ps: Promise<void>[] = [];
    for (const a in attrs) {
      if (this.reduced || duration <= 0) {
        v[a] = attrs[a];
        continue;
      }
      ps.push(
        new Promise((done) => {
          this.tweens = this.tweens.filter((tw) => !(tw.o === o && tw.a === a));
          this.tweens.push({ o, a, from: v[a] ?? (DEFAULTS[a] !== undefined ? DEFAULTS[a] : 0), to: attrs[a], t0, dur: duration, ease: easeName, done });
        }),
      );
    }
    this.last = this.now();
    this.schedule();
    if (!ps.length) this.draw();
    return Promise.all(ps).then(() => undefined);
  }

  /** Remove a script-added object and its descendants (DOM included); a
   *  compiled object is hidden instead. */
  removeObject(ref: number | string) {
    const i = this.indexOf(ref);
    const objs = this.model.objects;
    if (!this.dynamic.has(i)) {
      this.dynamic.set(i, Object.assign({}, this.frame()[i], { vis: 0 }));
    } else {
      const p = objs[i].p;
      if (p !== undefined && p !== null) objs[p].c = (objs[p].c || []).filter((c) => c !== i);
      const drop = (o: number) => {
        for (const c of objs[o].c || []) drop(c);
        objs[o].gone = true;
        objs[o].c = [];
        this.dynamic.delete(o);
        this.renderer.drop(o);
      };
      drop(i);
    }
    this.draw();
  }
}

function roundStep(x: number, step: number): number {
  let d = 0;
  let s = step;
  while (Math.abs(s - Math.round(s)) > 1e-9 && d < 10) {
    s *= 10;
    d++;
  }
  const m = Math.pow(10, d);
  return Math.round(x * m) / m;
}

// ------------------------------------------------------------------ script API

/** Object builders mirroring the declarative API (for scripts). */
function builders() {
  const mk = (k: string, a: Record<string, any>, extra: Record<string, any> = {}) => {
    const out: Vals = {};
    for (const key in a) {
      const v = a[key];
      if (v === undefined) continue;
      if (key === "at") {
        out.x = v[0];
        out.y = v[1];
      } else if (key === "from") out.a = v;
      else if (key === "to") out.b = v;
      else if (key === "points") out.pts = v;
      else if (key === "body") out.src = v;
      else if (key === "rotate") out.rot = v;
      else if (key === "stroke-width" || key === "strokeWidth") out.sw = v;
      else if (key === "fill-opacity" || key === "fillOpacity") out.fo = v;
      else if (key === "radius") out.rx = v;
      else if (key !== "id" && key !== "children" && key !== "d" && key !== "head") out[key] = v;
    }
    return Object.assign({ k, a: out, id: a.id, d: a.d, head: a.head, bend: a.bend, children: a.children }, extra);
  };
  return {
    circle: (a: any = {}) => mk("circle", Object.assign({ r: 1 }, a)),
    rect: (a: any = {}) => mk("rect", Object.assign({ w: 1, h: 1, rx: 0 }, a)),
    line: (a: any = {}) => mk("line", Object.assign({ from: [0, 0], to: [1, 0] }, a)),
    arrow: (a: any = {}) => mk("arrow", Object.assign({ from: [0, 0], to: [1, 0] }, a), { head: a.head ?? 0.18, bend: a.bend ?? 0 }),
    polygon: (a: any = {}) => mk("polygon", a),
    path: (a: any = {}) => mk("path", a),
    dot: (a: any = {}) => mk("dot", Object.assign({ r: 0.08, fill: "fg" }, a)),
    text: (a: any = {}) => mk("text", Object.assign({ size: 0.5 }, a)),
    math: (a: any = {}) => mk("tex", Object.assign({ size: 0.5 }, a)),
    /** Alias of `math`, the older name. */
    tex: (a: any = {}) => mk("tex", Object.assign({ size: 0.5 }, a)),
    group: (a: any = {}) => mk("group", a),
  };
}

/** The API handed to a scene script's `scene(api)` export. */
export function scriptApi(rt: SceneRuntime, host: any) {
  const b = builders();
  const api: any = {
    version: 1,
    svg: rt.renderer.svg,
    element: host,
    data: rt.data,
    get params() {
      return Object.assign({}, rt.params);
    },
    setParam: (n: string, v: V) => rt.setParam(n, v),
    on: (ev: string, f: Listener) => rt.on(ev, f),
    add: (spec: any) => rt.model.objects[rt.addObject(spec)].id,
    remove: (id: string) => rt.removeObject(id),
    set: (id: string, attrs: Vals) => rt.tween(id, normalize(attrs), 0),
    get: (id: string) => Object.assign({}, rt.attrs(id)),
    animate: (id: string, attrs: Vals, opts: { duration?: number; ease?: string } = {}) =>
      rt.tween(id, normalize(attrs), opts.duration ?? 1, opts.ease ?? "smooth"),
    moveTo: (id: string, at: [number, number], opts: any = {}) => api.animate(id, { x: at[0], y: at[1] }, opts),
    fadeIn: (id: string, opts: any = {}) => rt.tween(id, { vis: 1 }, 0).then(() => rt.tween(id, { opacity: 1 }, opts.duration ?? 0.6)),
    fadeOut: (id: string, opts: any = {}) => rt.tween(id, { opacity: 0 }, opts.duration ?? 0.6).then(() => rt.tween(id, { vis: 0 }, 0)),
    create: (id: string, opts: any = {}) => rt.tween(id, { draw: 0, vis: 1 }, 0).then(() => rt.tween(id, { draw: 1 }, opts.duration ?? 1, opts.ease ?? "smooth")),
    highlight: (id: string, opts: any = {}) =>
      rt.tween(id, { hlc: opts.color ?? "yellow" }, 0).then(() => rt.tween(id, { hl: opts.on === false ? 0 : 1 }, opts.duration ?? 0.4)),
    /** Play a list of steps: functions returning promises run in sequence; arrays run together. */
    play: async (...steps: any[]) => {
      for (const s of steps) {
        if (Array.isArray(s)) await Promise.all(s.map((f) => (typeof f === "function" ? f() : f)));
        else if (typeof s === "function") await s();
        else await s;
      }
    },
    wait: (secs: number) => new Promise<void>((ok) => (rt.reduced ? ok() : setTimeout(ok, secs * 1000))),
    /** The declarative timeline. */
    timeline: {
      seek: (t: number) => rt.seekTo(t),
      step: (k: number) => rt.seekStep(k),
      next: () => rt.next(),
      prev: () => rt.prev(),
      playAll: () => rt.play(),
    },
    /** Typst-rendered layouts available on this page (math pre-rendered at build time). */
    eqCache: rt.model.layouts,
    hasTex: (src: string) => !!rt.model.layouts[layoutKey("tex", src)],
    hasText: (src: string) => !!rt.model.layouts[layoutKey("text", src)],
    /** Size (w, h) of a text or math object in scene units. */
    measure: (spec: any) => {
      const src = spec.a.src;
      const l = rt.model.layouts[layoutKey(spec.k, src)];
      const size = spec.a.size ?? 0.5;
      if (l) return [(l.w * size) / 10, (l.h * size) / 10];
      return [Array.from(String(src)).length * size * 0.56, size];
    },
    layoutTree,
    /** Build a tree group from `{label, children}` with text/math labels. */
    tree: (root: any, opts: any = {}) => {
      const mkLabel = (lab: any) => (typeof lab === "string" ? (opts.math ? b.math({ body: lab, size: opts.size ?? 0.4 }) : b.text({ body: lab, size: opts.size ?? 0.4 })) : lab);
      const decorate = (n: any): any => {
        const label = mkLabel(n.label);
        const [w, h] = api.measure(label);
        return { label, w, h, children: (n.children || []).map(decorate), src: n };
      };
      const t = decorate(root);
      const pos = layoutTree(t, opts);
      const kids: any[] = [];
      pos.forEach((p) => {
        const lab = Object.assign({}, p.node.label, { a: Object.assign({}, p.node.label.a, { x: p.x, y: p.y }) });
        kids.push(lab);
        if (p.parent >= 0) {
          const q = pos[p.parent];
          kids.push(b.line({ from: [q.x, q.y - (q.node.h || 0.4) / 2 - 0.05], to: [p.x, p.y + (p.node.h || 0.4) / 2 + 0.05], "stroke-width": 0.03 }));
        }
      });
      return b.group({ children: kids, at: opts.at });
    },
    ...b,
  };
  return api;
}

function normalize(a: Vals): Vals {
  const out: Vals = {};
  for (const k in a) {
    const v = a[k];
    if (k === "at" && Array.isArray(v)) {
      out.x = v[0];
      out.y = v[1];
    } else if (k === "from") out.a = v;
    else if (k === "to") out.b = v;
    else if (k === "body") out.src = v;
    else if (k === "rotate") out.rot = v;
    else if (k === "points") out.pts = v;
    else out[k] = v;
  }
  return out;
}

// ------------------------------------------------------------------ player UI

const CSS = `
.helia-scene-player{display:block;position:relative;margin:.8em 0;max-width:100%}
.helia-scene-player .helia-scene-svg{display:block;width:100%;height:auto;max-width:100%;overflow:visible}
.helia-scene-controls{display:flex;flex-wrap:wrap;align-items:center;gap:.4em;margin-top:.3em;font-size:.85em;color:var(--helia-muted,#5c5c5c)}
.helia-scene-controls button{font:inherit;min-width:2em;padding:.15em .5em;border:1px solid var(--helia-border,#ccc);border-radius:var(--helia-radius,5px);background:var(--helia-bg,#fff);color:var(--helia-fg,#1a1a1a);cursor:pointer}
.helia-scene-controls button:focus-visible,.helia-scene-inputs input:focus-visible,.helia-scene-handle:focus-visible{outline:2px solid var(--helia-accent,#1f5f8b);outline-offset:2px}
.helia-scene-controls input[type=range]{flex:1 1 8em;min-width:6em;accent-color:var(--helia-accent,#1f5f8b)}
.helia-scene-controls select{font:inherit;border:1px solid var(--helia-border,#ccc);border-radius:var(--helia-radius,5px);background:var(--helia-bg,#fff);color:inherit}
.helia-scene-inputs{display:flex;flex-wrap:wrap;gap:.5em 1.2em;margin-top:.4em;font-size:.9em}
.helia-scene-inputs label{display:inline-flex;align-items:center;gap:.4em}
.helia-scene-inputs output{min-width:2.5em;font-variant-numeric:tabular-nums}
.helia-scene-handle{cursor:grab;touch-action:none;-webkit-user-select:none;user-select:none}
.helia-scene-player .helia-scene-svg{-webkit-tap-highlight-color:transparent}
.helia-scene-handle:active{cursor:grabbing}
.helia-scene-error{color:var(--helia-error-bg,#c62828);font-size:.85em}
.helia-scene [data-props*="helia-scene-script"]{display:none}
.helia-scene-step{display:none}
:root{--helia-scene-red:#d1453b;--helia-scene-orange:#e07b24;--helia-scene-yellow:#e0b320;--helia-scene-green:#3a9a4b;--helia-scene-teal:#1f9a8f;--helia-scene-blue:#2f6fdb;--helia-scene-purple:#8150c7;--helia-scene-pink:#d2508f;--helia-scene-gray:#8a8a8a}
@media (prefers-color-scheme: dark){:root:not([data-theme="light"]){--helia-scene-red:#f07167;--helia-scene-orange:#f4a259;--helia-scene-yellow:#f2cc5b;--helia-scene-green:#6cc47f;--helia-scene-teal:#4fc1b5;--helia-scene-blue:#6fa0f2;--helia-scene-purple:#b08ae8;--helia-scene-pink:#ec86b8;--helia-scene-gray:#a0a0a0}}
:root[data-theme="dark"]{--helia-scene-red:#f07167;--helia-scene-orange:#f4a259;--helia-scene-yellow:#f2cc5b;--helia-scene-green:#6cc47f;--helia-scene-teal:#4fc1b5;--helia-scene-blue:#6fa0f2;--helia-scene-purple:#b08ae8;--helia-scene-pink:#ec86b8;--helia-scene-gray:#a0a0a0}
`;

// Into the document head, and into the shadow root holding `el` when there
// is one (an embedding page): document styles do not cross a shadow boundary.
// Custom properties declared on :root still inherit into the shadow tree.
function injectCss(doc: any, el?: any) {
  if (doc.head && !doc.getElementById("helia-scene-css")) {
    const s = doc.createElement("style");
    s.id = "helia-scene-css";
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
  const root = el && typeof el.getRootNode === "function" ? el.getRootNode() : null;
  if (root && root !== doc && root.host && root.querySelector && !root.querySelector('style[data-helia-style="helia-scene-css"]')) {
    const s = doc.createElement("style");
    s.setAttribute("data-helia-style", "helia-scene-css");
    s.textContent = CSS;
    root.appendChild(s);
  }
}

/** Read the compiled scene JSON from a static frame (slot or element). */
export function readData(root: any): SceneData | null {
  const md = root.querySelector ? root.querySelector("metadata.helia-scene-data") : null;
  if (!md) return null;
  return JSON.parse(md.textContent || "null");
}

function themeResolver(el: any): ColorResolver {
  const cache: Record<string, [number, number, number] | null> = {};
  let cs: any = null;
  try {
    cs = typeof getComputedStyle !== "undefined" ? getComputedStyle(el) : null;
  } catch (e) {
    cs = null;
  }
  return (name: string) => {
    if (name in cache) return cache[name];
    let r: [number, number, number] | null = null;
    const p = PAL[name];
    if (cs && name === "fg") r = parseCss(cs.color || "");
    else if (cs && p && p[0]) r = parseCss(cs.getPropertyValue(p[0]) || "");
    if (!r) r = defaultResolver(name);
    cache[name] = r;
    return r;
  };
}

export interface MountProps {
  steps?: number;
  rest?: string | number;
  controls?: boolean;
  autoplay?: boolean;
  loop?: boolean;
  speed?: number;
  fragments?: boolean;
  script?: { url?: string; widget?: string; name?: string };
}

/** Mount a scene: `mountScene(element, props, slot, opts)`; returns the runtime. */
export function mountScene(el: any, props: MountProps, slot: any, opts: SceneOptions & { importer?: (u: string) => Promise<any> } = {}) {
  const doc = el.ownerDocument;
  injectCss(doc, el);
  const holder = slot && slot.querySelector ? slot : el;
  const data = readData(holder);
  if (!data) throw new Error("no scene data in the static frame");
  const reduced =
    opts.reducedMotion ??
    (typeof matchMedia !== "undefined" && !!matchMedia("(prefers-reduced-motion: reduce)").matches);
  const rt = new SceneRuntime(doc, data, Object.assign({}, opts, { reducedMotion: reduced }));
  rt.speed = props.speed || 1;
  rt.loop = !!props.loop;
  el.classList && el.classList.add("helia-scene-player");
  el.setAttribute("tabindex", el.getAttribute("tabindex") || "-1");
  const svg = rt.renderer.svg;
  if (data.title) {
    svg.setAttribute("aria-label", data.title);
  }
  el.appendChild(svg);
  rt.renderer.res = themeResolver(el);
  // Initial frame: as the build rendered it.
  const rest = props.rest ?? "end";
  if (rest === "start") rt.seekStep(0);
  else if (typeof rest === "number") rt.seekStep(rest);
  else rt.seekStep(rt.nsteps);
  const ui = buildControls(rt, el, props);
  bindHandles(rt, svg);
  if (props.fragments) bindFragments(rt, el);
  if (props.autoplay && !reduced && rt.nsteps > 0) {
    rt.seekStep(0);
    rt.play();
  }
  if (props.script) runScript(rt, el, props.script, opts.importer);
  return { runtime: rt, ui };
}

function buildControls(rt: SceneRuntime, el: any, props: MountProps) {
  const doc = el.ownerDocument;
  const wantPlayer = props.controls !== false && rt.nsteps > 0 && !props.fragments;
  const out: any = {};
  if (wantPlayer) {
    const bar = doc.createElement("div");
    bar.className = "helia-scene-controls";
    bar.setAttribute("role", "group");
    bar.setAttribute("aria-label", "Animation controls");
    const btn = (label: string, title: string, f: () => void) => {
      const b = doc.createElement("button");
      b.type = "button";
      b.textContent = label;
      b.title = title;
      b.setAttribute("aria-label", title);
      b.addEventListener("click", f);
      bar.appendChild(b);
      return b;
    };
    out.prev = btn("«", "Previous step", () => rt.prev());
    out.play = btn("▶", "Play", () => (rt.playing ? rt.stop() : rt.play()));
    out.next = btn("»", "Next step", () => rt.next());
    const scrub = doc.createElement("input");
    scrub.type = "range";
    scrub.min = "0";
    scrub.max = String(rt.duration);
    scrub.step = "0.01";
    scrub.value = String(rt.t);
    scrub.setAttribute("aria-label", "Time");
    scrub.addEventListener("input", () => {
      rt.stop();
      rt.seekTo(Number(scrub.value));
    });
    bar.appendChild(scrub);
    out.scrub = scrub;
    const label = doc.createElement("span");
    label.className = "helia-scene-step-label";
    label.setAttribute("aria-live", "polite");
    bar.appendChild(label);
    const speed = doc.createElement("select");
    speed.setAttribute("aria-label", "Speed");
    for (const s of [0.25, 0.5, 1, 1.5, 2]) {
      const o = doc.createElement("option");
      o.value = String(s);
      o.textContent = s + "×";
      if (s === rt.speed) o.selected = true;
      speed.appendChild(o);
    }
    speed.addEventListener("change", () => (rt.speed = Number(speed.value)));
    bar.appendChild(speed);
    const loopL = doc.createElement("label");
    const loop = doc.createElement("input");
    loop.type = "checkbox";
    loop.checked = rt.loop;
    loop.addEventListener("change", () => (rt.loop = loop.checked));
    loopL.appendChild(loop);
    loopL.appendChild(doc.createTextNode(" loop"));
    bar.appendChild(loopL);
    el.appendChild(bar);
    const sync = () => {
      scrub.value = String(rt.t);
      label.textContent = "step " + rt.step + "/" + rt.nsteps;
      out.play.textContent = rt.playing ? "||" : "▶";
      out.play.title = rt.playing ? "Pause" : "Play";
      out.play.setAttribute("aria-label", out.play.title);
    };
    rt.on("frame", sync);
    rt.on("play", sync);
    rt.on("pause", sync);
    sync();
    el.addEventListener("keydown", (ev: any) => {
      if (ev.target && /^(INPUT|SELECT|TEXTAREA)$/.test(ev.target.tagName) && ev.target.type !== "range") return;
      if (ev.key === " " || ev.key === "k") {
        ev.preventDefault();
        rt.playing ? rt.stop() : rt.play();
      } else if (ev.key === "ArrowRight" && !(ev.target && ev.target.type === "range")) {
        ev.preventDefault();
        rt.next();
      } else if (ev.key === "ArrowLeft" && !(ev.target && ev.target.type === "range")) {
        ev.preventDefault();
        rt.prev();
      } else if (ev.key === "Home") rt.seekStep(0);
      else if (ev.key === "End") rt.seekStep(rt.nsteps);
    });
  }
  const inputs = rt.data.params.filter((p) => p.kind !== "handle");
  if (inputs.length && props.controls !== false) {
    const box = doc.createElement("div");
    box.className = "helia-scene-inputs";
    for (const p of inputs) {
      const lab = doc.createElement("label");
      lab.appendChild(doc.createTextNode(p.label || p.name));
      let input: any;
      const outEl = doc.createElement("output");
      const show = () => (outEl.textContent = Array.isArray(rt.params[p.name]) ? "" : String(typeof rt.params[p.name] === "number" ? fmtNum(rt.params[p.name] as number) : rt.params[p.name]));
      if (p.kind === "slider" || p.kind === "number") {
        input = doc.createElement("input");
        input.type = p.kind === "slider" ? "range" : "number";
        if (p.min !== undefined) input.min = String(p.min);
        if (p.max !== undefined) input.max = String(p.max);
        input.step = p.step ? String(p.step) : "any";
        input.value = String(rt.params[p.name]);
        input.addEventListener("input", () => {
          const n = Number(input.value);
          if (!Number.isNaN(n)) rt.setParam(p.name, n);
          show();
        });
      } else if (p.kind === "toggle") {
        input = doc.createElement("input");
        input.type = "checkbox";
        input.checked = !!rt.params[p.name];
        input.addEventListener("change", () => rt.setParam(p.name, !!input.checked));
      } else if (p.kind === "select") {
        input = doc.createElement("select");
        for (const opt of p.options || []) {
          const o = doc.createElement("option");
          o.value = String(opt);
          o.textContent = String(opt);
          if (opt === rt.params[p.name]) o.selected = true;
          input.appendChild(o);
        }
        input.addEventListener("change", () => {
          const opt = (p.options || []).find((x) => String(x) === input.value);
          rt.setParam(p.name, opt === undefined ? input.value : opt);
        });
      } else {
        input = doc.createElement("input");
        input.type = "text";
        input.value = String(rt.params[p.name]);
        input.addEventListener("input", () => rt.setParam(p.name, String(input.value)));
      }
      input.setAttribute("aria-label", p.label || p.name);
      lab.appendChild(input);
      if (p.kind === "slider") {
        lab.appendChild(outEl);
        show();
      }
      box.appendChild(lab);
      out["input:" + p.name] = input;
    }
    el.appendChild(box);
  }
  return out;
}

/** Draggable handles (pointer and keyboard). */
function bindHandles(rt: SceneRuntime, svg: any) {
  const handles = rt.data.params.filter((p) => p.kind === "handle");
  if (!handles.length) return;
  const toScene = (ev: any): [number, number] | null => {
    const m = svg.getScreenCTM ? svg.getScreenCTM() : null;
    if (!m || !svg.createSVGPoint) return null;
    const pt = svg.createSVGPoint();
    pt.x = ev.clientX;
    pt.y = ev.clientY;
    const p = pt.matrixTransform(m.inverse());
    return [p.x, -p.y];
  };
  let dragging: string | null = null;
  const refresh = () => {
    for (const c of svg.querySelectorAll ? svg.querySelectorAll(".helia-scene-handle") : []) {
      const name = c.getAttribute("data-param");
      const p = handles.find((h) => h.name === name);
      if (!p) continue;
      if (!c.hasAttribute("tabindex")) {
        c.setAttribute("tabindex", "0");
        c.setAttribute("role", "slider");
        c.setAttribute("aria-label", (p.label || p.name) + " (arrow keys move)");
      }
      const v = rt.params[p.name] as number[];
      c.setAttribute("aria-valuetext", "(" + fmtNum(v[0]) + ", " + fmtNum(v[1]) + ")");
    }
  };
  rt.on("frame", refresh);
  refresh();
  svg.addEventListener("pointerdown", (ev: any) => {
    const t = ev.target;
    if (!t || !t.getAttribute || !t.classList || !t.classList.contains("helia-scene-handle")) return;
    dragging = t.getAttribute("data-param");
    if (t.setPointerCapture) t.setPointerCapture(ev.pointerId);
    ev.preventDefault();
  });
  svg.addEventListener("pointermove", (ev: any) => {
    if (!dragging) return;
    const p = toScene(ev);
    if (p) rt.setParam(dragging, p);
  });
  const end = () => (dragging = null);
  svg.addEventListener("pointerup", end);
  svg.addEventListener("pointercancel", end);
  // iOS Safari does not honour touch-action on SVG shapes in every version:
  // without this a drag on a handle also scrolls the page, and the browser
  // then cancels the pointer stream.
  svg.addEventListener("touchstart", (ev: any) => {
    const t = ev.target;
    if (t && t.classList && t.classList.contains("helia-scene-handle") && ev.cancelable) ev.preventDefault();
  }, { passive: false });
  svg.addEventListener("keydown", (ev: any) => {
    const t = ev.target;
    if (!t || !t.classList || !t.classList.contains("helia-scene-handle")) return;
    const name = t.getAttribute("data-param");
    const p = handles.find((h) => h.name === name);
    if (!p) return;
    const d = p.snap || 0.1;
    const v = (rt.params[name] as number[]).slice();
    if (ev.key === "ArrowLeft") v[0] -= d;
    else if (ev.key === "ArrowRight") v[0] += d;
    else if (ev.key === "ArrowUp") v[1] += d;
    else if (ev.key === "ArrowDown") v[1] -= d;
    else return;
    ev.preventDefault();
    ev.stopPropagation();
    rt.setParam(name, v);
  });
}

/**
 * Fragment binding: the scene's steps follow the `.helia-scene-step` markers
 * next to it (slide fragments). A marker made visible (class `visible`, set
 * by the slide runtime or reveal.js) plays its step; hiding it goes back.
 */
export function bindFragments(rt: SceneRuntime, el: any) {
  const group = el.parentElement;
  if (!group) return;
  const markers = (): any[] => Array.from(group.children).filter((c: any) => c.classList && c.classList.contains("helia-scene-step"));
  let shown = 0;
  const update = () => {
    const k = markers().filter((m: any) => m.classList.contains("visible")).length;
    if (k === shown) return;
    if (k === shown + 1) {
      rt.seekStep(shown);
      rt.next();
    } else {
      rt.seekStep(k);
    }
    shown = k;
  };
  const Obs = typeof MutationObserver !== "undefined" ? MutationObserver : (group.ownerDocument.defaultView || ({} as any)).MutationObserver;
  if (Obs) {
    const obs = new Obs(update);
    for (const m of markers()) obs.observe(m, { attributes: true, attributeFilter: ["class"] });
  }
  el.addEventListener && el.addEventListener("helia-scene-sync", update);
  (rt as any).syncFragments = update;
  update();
}

async function runScript(rt: SceneRuntime, el: any, script: NonNullable<MountProps["script"]>, importer?: (u: string) => Promise<any>) {
  const doc = el.ownerDocument;
  let url: string | null = null;
  if (script.url) url = script.url;
  else if (script.widget) {
    const m = doc.getElementById("helia-widgets");
    const manifest = m ? JSON.parse(m.textContent || "{}") : {};
    url = manifest[script.widget] || null;
  }
  if (!url) throw new Error("scene script not found");
  const base = doc.baseURI || (typeof location !== "undefined" ? location.href : undefined);
  const abs = base ? new URL(url, base).href : url;
  try {
    // An embedding page that cannot serve modules by URL (a single-file
    // preview, a strict CSP) may set `globalThis.heliaSceneImporter`.
    const hook = typeof globalThis !== "undefined" ? (globalThis as any).heliaSceneImporter : null;
    const mod = await (importer || (typeof hook === "function" ? hook : null) || ((u: string) => import(/* @vite-ignore */ u)))(abs);
    const f = mod.scene || (script.url ? mod.default : null);
    if (typeof f !== "function") throw new Error("the scene script exports no `scene(api)` function");
    await f(scriptApi(rt, el));
  } catch (e: any) {
    const box = doc.createElement("div");
    box.className = "helia-scene-error";
    box.setAttribute("role", "alert");
    box.textContent = "scene script failed: " + (e && e.message ? e.message : String(e));
    el.appendChild(box);
    if (typeof console !== "undefined") console.error("helia scene script", e);
  }
}

/** Widget entry point. */
export default function mount(el: any, props: MountProps, slot: any) {
  if ((props as any)["helia-scene-script"]) return;
  const { runtime } = mountScene(el, props || {}, slot);
  (el as any).heliaScene = runtime;
  return () => runtime.stop();
}
