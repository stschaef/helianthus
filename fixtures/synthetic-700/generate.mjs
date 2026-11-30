#!/usr/bin/env node
// Deterministically generate the synthetic-700 benchmark project (spec T13).
// Usage: node generate.mjs [OUT_DIR] [N]
// 700 entries: ~1 macro entry, prose with emphasis/links/math, tags drawn
// from a small vocabulary, a few transclusions, ~5% todos, ~2% query pages.
import fs from "node:fs";
import path from "node:path";

const out = process.argv[2] ?? path.join(path.dirname(new URL(import.meta.url).pathname), "project");
const N = Number(process.argv[3] ?? 700);

// xorshift32, fixed seed
let s = 0x9e3779b9;
const rnd = () => { s ^= s << 13; s >>>= 0; s ^= s >>> 17; s ^= s << 5; s >>>= 0; return s / 4294967296; };
const pick = (a) => a[Math.floor(rnd() * a.length)];
const id = (i) => "syn-" + i.toString(36).toUpperCase().padStart(4, "0");

const words = "category functor morphism object limit colimit adjoint monad grammar parser semantic action type term proof lemma theorem cubical path homotopy fibration presheaf sheaf topos logic syntax model interpretation".split(" ");
const tags = ["category-theory", "logic", "parsing", "types", "cubical", "notes", "reading", "project-a", "project-b", "icebox"];
const sentence = () => {
  const n = 8 + Math.floor(rnd() * 10);
  const w = [];
  for (let i = 0; i < n; i++) w.push(pick(words));
  w[0] = w[0][0].toUpperCase() + w[0].slice(1);
  return w.join(" ") + ".";
};

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(path.join(out, "entries"), { recursive: true });
fs.writeFileSync(path.join(out, "helia.toml"), `[project]
entries = ["entries"]
id-prefix = "syn"
default-visibility = "public"

[profiles.public]
visibilities = ["public"]
output = "output/public"
allow-html = false
`);

fs.writeFileSync(path.join(out, "entries", "syn-macros.hel"), `#helia.meta(title: [Synthetic macros])
#let term(x) = emph(x)
#let defn(name, body) = [*#name.* #body]
#let unused(x) = x
`);

for (let i = 1; i <= N; i++) {
  const me = id(i);
  const lines = [];
  const isTodo = rnd() < 0.05;
  const isQuery = rnd() < 0.02;
  const t = [pick(tags), pick(tags)].filter((v, k, a) => a.indexOf(v) === k);
  lines.push(`#import "syn-macros": term, defn`);
  if (isTodo) lines.push(`#import "@base/todo": todo`, `#show: todo`);
  const meta = [`title: [${sentence().slice(0, 40)}]`, `tags: (${t.map((x) => `"${x}"`).join(", ")},)`, `date: "2026-0${1 + (i % 9)}-${String(1 + (i % 28)).padStart(2, "0")}"`];
  if (isTodo) meta.push(`status: "${pick(["pending", "in-progress", "done"])}"`);
  lines.push(`#helia.meta(${meta.join(", ")})`, "");
  const paras = 3 + Math.floor(rnd() * 4);
  for (let p = 0; p < paras; p++) {
    let para = sentence() + " " + sentence();
    if (rnd() < 0.5) para += ` See @${id(1 + Math.floor(rnd() * N))}.`;
    if (rnd() < 0.3) para += ` We have $${pick(["f compose g", "a^2 + b^2", "sum_(i=0)^n i", "A times B -> C", "integral_0^1 x dif x"])}$.`;
    if (rnd() < 0.3) para += ` A #term[${pick(words)}] appears.`;
    lines.push(para, "");
    if (p === 1 && rnd() < 0.3) lines.push(`== ${sentence().slice(0, 30)}`, "");
  }
  if (rnd() < 0.1 && i > 10) lines.push(`#helia.transclude("${id(1 + Math.floor(rnd() * (i - 1)))}")`, "");
  if (isQuery) lines.push(`#for r in helia.query("?X -: tag ?X \\"${pick(tags)}\\" order by ?X limit 20") [`, `  - #helia.link(r.X)`, `]`, "");
  fs.writeFileSync(path.join(out, "entries", me + ".hel"), lines.join("\n"));
}
console.log(`wrote ${N + 1} entries to ${out}`);
