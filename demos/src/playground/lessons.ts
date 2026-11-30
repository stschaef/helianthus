// Guided lessons for the helia playground: starter entries, an explanation,
// and checks over the compiler output that turn green.

import type { HeliaOutput } from "../heliawasm";

export type Entries = Record<string, string>;

export interface Check {
  label: string;
  test: (out: HeliaOutput, entries: Entries) => boolean;
}

export interface Lesson {
  id: string;
  title: string;
  /** HTML explanation. */
  intro: string;
  /** Starter entries. */
  entries: Entries;
  /** Entries that pass every check. */
  solution: Entries;
  /** Tab to open first. */
  focus: string;
  checks: Check[];
}

// ------------------------------------------------------------- helpers

export const facts = (o: HeliaOutput, rel: string, ...args: (string | undefined)[]) =>
  o.facts.filter((f) => f.relation === rel && args.every((a, i) => a === undefined || f.args[i] === a));

export const page = (o: HeliaOutput, id: string) => o.pages[id] ?? "";

export const noErrors: Check = {
  label: "No errors",
  test: (o, e) => !o.error && !o.diagnostics.some((d) => d.severity === "error" && (d.entry === null || d.entry in e)),
};

const GREEK = /\b(alpha|beta|gamma|delta|epsilon|theta|lambda|mu|pi|sigma|phi|omega|Gamma|Delta|Sigma|Omega)\b/;

/** Math sources on a page (the playground leaves math as source). */
export const mathSources = (html: string): string[] =>
  [...html.matchAll(/class="helia-math[^"]*"[^>]*><code>([^<]*)<\/code>/g)].map((m) => m[1]);

// -------------------------------------------------------------- lessons

export const LESSONS: Lesson[] = [
  {
    id: "metadata",
    title: "Title and metadata",
    intro: `<p>An <b>entry</b> (a "tree" in Forester's terms) is one file written in typst syntax. Its ID is its
file name; here, the tab name. <code>#helia.meta(..)</code> declares its metadata: title, authors, date,
tags, and any field its kind defines.</p>
<p>The compiler turns metadata into <b>facts</b> such as <code>title "hello" [..]</code> and
<code>tag "hello" "helia"</code>. Facts are what queries and backlinks are built from: open the
<i>Facts</i> panel to watch them change as you type.</p>`,
    focus: "hello",
    entries: {
      hello: `#helia.meta(
  title: [My first tree],
  date: "2026-09-24",
  tags: ("helia",),
)

Hello, *Helianthus*! This paragraph has _emphasis_ and \`code\`.

// Your turn: add  author: "Your Name"  to the metadata,
// and a second tag, like  tags: ("helia", "notes").
`,
    },
    solution: {
      hello: `#helia.meta(
  title: [My first tree],
  author: "Ada",
  date: "2026-09-24",
  tags: ("helia", "notes"),
)

Hello, *Helianthus*! This paragraph has _emphasis_ and \`code\`.
`,
    },
    checks: [
      { label: "The entry has a title", test: (o) => facts(o, "title", "hello").length === 1 },
      { label: "It has an author (author: \"..\")", test: (o) => facts(o, "author", "hello").length >= 1 },
      { label: "It has at least two tags", test: (o) => facts(o, "tag", "hello").length >= 2 },
      noErrors,
    ],
  },
  {
    id: "structure",
    title: "Headings and lists",
    intro: `<p>Markup is typst's: <code>= Heading</code> (more <code>=</code> for deeper levels),
<code>- bullet</code>, <code>+ numbered</code>, <code>/ Term: description</code>, <code>*strong*</code>,
<code>_emphasis_</code>. A label <code>&lt;name&gt;</code> after a heading names it, and
<code>@name</code> refers to it.</p>
<p>Labelled headings become <code>heading</code> facts and appear in the table of contents in the
page's side rail.</p>`,
    focus: "hello",
    entries: {
      hello: `#helia.meta(title: [Structure])

= A heading <intro>

A paragraph under the heading.

- a bullet
- another bullet

// Your turn: add a second-level heading (== ...), a numbered list
// (+ first, + second), a term list (/ Term: description),
// and a reference to the first heading with @intro.
`,
    },
    solution: {
      hello: `#helia.meta(title: [Structure])

= A heading <intro>

A paragraph under the heading.

- a bullet
- another bullet

== Details

+ first
+ second

/ Tree: an entry of your notes.

As @intro says.
`,
    },
    checks: [
      {
        label: "A labelled heading",
        test: (o) => facts(o, "heading", "hello").some((f) => f.args[1] !== ""),
      },
      { label: "A second-level heading (==)", test: (o) => facts(o, "heading", "hello").some((f) => f.args[2] === "2") },
      { label: "A numbered list (+ item)", test: (o) => /<ol[\s>]/.test(page(o, "hello")) },
      { label: "A term list (/ Term: ..)", test: (o) => page(o, "hello").includes("helia-terms") },
      { label: "A reference to the heading (@intro)", test: (o) => /href="#intro"/.test(page(o, "hello").split("helia-rail")[0]) },
      noErrors,
    ],
  },
  {
    id: "math",
    title: "Math",
    intro: `<p>Math is typst math: <code>$x^2$</code> inline, and with spaces inside the dollars,
<code>$ sum_(i=1)^n i $</code>, a display equation. Symbols have names (<code>alpha</code>,
<code>arrow.r</code>, <code>RR</code>), <code>_</code> and <code>^</code> make scripts, and
<code>a/b</code> is a fraction.</p>
<p><i>In this playground</i> math is shown with a small approximate renderer; <code>helia build</code>
typesets it with typst itself (as SVG), exactly as a typst document would.</p>`,
    focus: "hello",
    entries: {
      hello: `#helia.meta(title: [Some mathematics])

Inline math goes between dollars: $a^2 + b^2 = c^2$.

// Your turn: write a display equation (spaces inside the dollars),
// for instance  $ sum_(i=1)^n i = (n(n+1))/2 $,
// and use a Greek letter somewhere, like alpha or pi.
`,
    },
    solution: {
      hello: `#helia.meta(title: [Some mathematics])

Inline math goes between dollars: $a^2 + b^2 = c^2$.

$ sum_(i=1)^n i = (n(n+1))/2 $

The circle constant is $pi approx 3.14159$.
`,
    },
    checks: [
      { label: "Inline math ($..$)", test: (o) => page(o, "hello").includes("helia-math-inline") },
      { label: "Display math ($ .. $)", test: (o) => page(o, "hello").includes("helia-math-display") },
      { label: "A Greek letter by name", test: (o) => mathSources(page(o, "hello")).some((s) => GREEK.test(s)) },
      noErrors,
    ],
  },
  {
    id: "links",
    title: "Links and transclusion",
    intro: `<p>Entries link to each other by ID: <code>@pythagoras</code>, or
<code>#helia.link("pythagoras")[text]</code>. A link to a missing entry is an error, so links never
dangle. Every link is a <code>link</code> fact, and the target's page lists its <b>backlinks</b>.</p>
<p><b>Transclusion</b>, <code>#helia.transclude("id")</code> (or <code>#include "id"</code>), embeds
another entry's body, with its title as a heading: this is how notes grow into longer documents
without copying.</p>`,
    focus: "hello",
    entries: {
      hello: `#helia.meta(title: [Links and transclusion])

Link to another entry with @pythagoras, or with your own text:
#helia.link("pythagoras")[the theorem].

// Your turn: transclude the theorem below with
//   #helia.transclude("pythagoras")
// then add a new tab (the + button), say "euclid",
// and link to it from here.
`,
      pythagoras: `#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Pythagoras])

For a right triangle with legs $a$, $b$ and hypotenuse $c$,
$a^2 + b^2 = c^2$.
`,
    },
    solution: {
      hello: `#helia.meta(title: [Links and transclusion])

Link to another entry with @pythagoras, or with your own text:
#helia.link("pythagoras")[the theorem]. See also @euclid.

#helia.transclude("pythagoras")
`,
      pythagoras: `#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Pythagoras])

For a right triangle with legs $a$, $b$ and hypotenuse $c$,
$a^2 + b^2 = c^2$.
`,
      euclid: `#helia.meta(title: [Euclid])

Author of the _Elements_.
`,
    },
    checks: [
      { label: "hello links to pythagoras", test: (o) => facts(o, "link", "hello", "pythagoras").length > 0 },
      { label: "hello transcludes pythagoras", test: (o) => facts(o, "transclude", "hello", "pythagoras").length > 0 },
      {
        label: "pythagoras lists hello as a backlink",
        test: (o) => {
          const p = page(o, "pythagoras");
          const i = p.indexOf("helia-backlinks");
          return i >= 0 && p.slice(i).includes('data-entry="hello"');
        },
      },
      {
        label: "A third entry, linked from hello",
        test: (o, e) => facts(o, "link", "hello").some((f) => f.args[1] !== "pythagoras" && f.args[1] in e),
      },
      noErrors,
    ],
  },
  {
    id: "macros",
    title: "Macros with #let",
    intro: `<p><code>#let</code> binds a value or defines a function; functions return content, so they
are macros. Every top-level <code>let</code> whose name does not start with <code>_</code> is
<b>exported</b>, and another entry imports it with <code>#import "macros": greet</code>.</p>
<p>Macros are ordinary values: they take named arguments with defaults (<code>#let
box(body, title: none) = ..</code>), can loop with <code>#for</code>, and are type-checked where they
are called.</p>`,
    focus: "hello",
    entries: {
      macros: `#helia.meta(title: [My macros])

#let greet(name) = [Hello, *#name*!]

#let squared(x) = x * x
`,
      hello: `#import "macros": greet
#helia.meta(title: [Using macros])

#greet("reader")

// Your turn: import squared as well, and write #squared(12).
// Then, in the macros tab, define a macro with a named argument,
// e.g.  #let note(body, title: [Note]) = [*#title.* #body]
// and use it here.
`,
    },
    solution: {
      macros: `#helia.meta(title: [My macros])

#let greet(name) = [Hello, *#name*!]

#let squared(x) = x * x

#let note(body, title: [Note]) = [*#title.* #body]
`,
      hello: `#import "macros": greet, squared, note
#helia.meta(title: [Using macros])

#greet("reader") Twelve squared is #squared(12).

#note[Macros are just functions.]
`,
    },
    checks: [
      { label: "hello imports greet", test: (o) => facts(o, "import", "hello", "macros", "greet").length > 0 },
      {
        label: "hello uses a second macro",
        test: (o) => new Set(facts(o, "import", "hello", "macros").map((f) => f.args[2])).size >= 2,
      },
      {
        label: "A macro with a named argument",
        test: (_o, e) => Object.values(e).some((src) => /#let\s+[\w-]+\([^)]*[\w-]+\s*:/.test(src)),
      },
      { label: "12 squared appears on the page", test: (o) => page(o, "hello").includes("144") },
      noErrors,
    ],
  },
  {
    id: "kinds",
    title: "Kinds and #show",
    intro: `<p>A <b>kind</b> is a type of entry: its metadata fields, the facts it adds, and its layout.
<code>#show: theorem</code> applies the base library's theorem kind to the rest of the entry.</p>
<p>You can declare your own with <code>helia.kind(..)</code>: <code>fields</code> are checked
against every entry of the kind, <code>relations</code> project fields into facts
(<code>serves "pancakes" 4</code>), and <code>layout</code> is an ordinary function from the entry
record and body to content.</p>`,
    focus: "hello",
    entries: {
      hello: `#helia.meta(title: [Kinds])

// Your turn: make this entry a theorem. Add, at the top:
//   #import "@base/theorem": theorem
//   #show: theorem

Every natural number is interesting.
`,
      kinds: `#import "@base/note": page-layout
#helia.meta(title: [A recipe kind])

#let recipe = helia.kind(
  name: "recipe",
  fields: (
    servings: (type: "number"),
  ),
  relations: (serves: ("servings",)),
  layout: (entry, body) => page-layout(entry, body,
    extra: [Serves #entry.meta.servings.]),
)
`,
      pancakes: `#import "kinds": recipe
#show: recipe
#helia.meta(title: [Pancakes], servings: 4)

Whisk, rest, fry.

// Your turn: add another recipe tab ("toast") that serves 2.
`,
    },
    solution: {
      hello: `#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Kinds])

Every natural number is interesting.
`,
      kinds: `#import "@base/note": page-layout
#helia.meta(title: [A recipe kind])

#let recipe = helia.kind(
  name: "recipe",
  fields: (
    servings: (type: "number"),
  ),
  relations: (serves: ("servings",)),
  layout: (entry, body) => page-layout(entry, body,
    extra: [Serves #entry.meta.servings.]),
)
`,
      pancakes: `#import "kinds": recipe
#show: recipe
#helia.meta(title: [Pancakes], servings: 4)

Whisk, rest, fry.
`,
      toast: `#import "kinds": recipe
#show: recipe
#helia.meta(title: [Toast], servings: 2)

Toast the bread.
`,
    },
    checks: [
      { label: "hello is a theorem", test: (o) => facts(o, "kind", "hello", "theorem").length > 0 },
      { label: "The recipe kind is declared", test: (o) => facts(o, "kind-of", "recipe").length > 0 },
      { label: "pancakes is a recipe", test: (o) => facts(o, "kind", "pancakes", "recipe").length > 0 },
      {
        label: "A second recipe that serves 2",
        test: (o) => facts(o, "serves").some((f) => f.args[0] !== "pancakes" && f.args[1] === "2"),
      },
      noErrors,
    ],
  },
  {
    id: "queries",
    title: "Queries",
    intro: `<p><code>helia.query(..)</code> runs a <b>Datalog</b> query over the facts of the whole
project and returns rows, one dictionary per answer. <code>?X -: tag ?X "helia"</code> reads "all
<code>?X</code> such that <code>tag ?X "helia"</code> holds".</p>
<p>Queries run in a second pass, after every entry's facts are known, so an index page stays up to
date by itself: tag a new entry and it appears. Relations from kinds (like <code>serves</code>) and
derived ones (<code>backlink</code>, <code>related</code>) work the same way.</p>`,
    focus: "index",
    entries: {
      index: `#helia.meta(title: [Index])

#let rows = helia.query("?X -: tag ?X \\"helia\\" order by ?X")
#for r in rows [
  - #helia.link(r.X)
]

// Your turn: tag another entry with "helia" (or add a new one) and watch
// it appear. Then add a second query with a limit, e.g.
//   helia.query("?X -: entry ?X order by ?X limit 2")
`,
      a: `#helia.meta(title: [Alpha], tags: ("helia",))\nFirst.\n`,
      b: `#helia.meta(title: [Beta], tags: ("helia",))\nSecond.\n`,
      c: `#helia.meta(title: [Gamma], tags: ("other",))\nThird.\n`,
    },
    solution: {
      index: `#helia.meta(title: [Index])

#let rows = helia.query("?X -: tag ?X \\"helia\\" order by ?X")
#for r in rows [
  - #helia.link(r.X)
]

Two entries: #helia.query("?X -: entry ?X order by ?X limit 2").map(r => r.X).join(", ")
`,
      a: `#helia.meta(title: [Alpha], tags: ("helia",))\nFirst.\n`,
      b: `#helia.meta(title: [Beta], tags: ("helia",))\nSecond.\n`,
      c: `#helia.meta(title: [Gamma], tags: ("other", "helia"))\nThird.\n`,
    },
    checks: [
      {
        label: "The index lists every entry tagged helia",
        test: (o) => {
          const tagged = facts(o, "tag", undefined, "helia").map((f) => f.args[0]);
          const body = page(o, "index").split("helia-rail")[0];
          return tagged.length >= 2 && tagged.every((t) => t === "index" || body.includes(`data-entry="${t}"`));
        },
      },
      { label: "At least three entries are tagged helia", test: (o) => facts(o, "tag", undefined, "helia").length >= 3 },
      { label: "A query with a limit", test: (_o, e) => /limit\s+\d/.test(e.index ?? "") },
      noErrors,
    ],
  },
];

export interface CheckResult {
  label: string;
  ok: boolean;
}

export const runChecks = (lesson: Lesson, out: HeliaOutput, entries: Entries): CheckResult[] =>
  lesson.checks.map((c) => {
    let ok = false;
    try {
      ok = !!c.test(out, entries);
    } catch {
      ok = false;
    }
    return { label: c.label, ok };
  });
