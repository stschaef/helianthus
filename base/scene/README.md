# Scenes: the helia animation API

`@base/scene` is a declarative, programmable animation library (manim in
the project). A scene is ordinary helia code evaluated at build time; the
compiler (`crates/helia-scene`) turns it into a timeline and a static SVG
frame, and the `helia-scene` widget (`base/assets/scene/scene.ts`) plays it in
the browser. Slides live in `@base/slides` (see
`docs/manual/slides-and-scenes.md` for both).

Files:

| Path | What |
|---|---|
| `base/entries/scene.hel` | the helia API (`@base/scene`) |
| `base/entries/slides.hel` | the slides kind (`@base/slides`) |
| `base/assets/scene/scene.ts` | scene runtime (widget `helia-scene`) |
| `base/assets/scene/slides.ts` | slide runtime (widget `helia-slides`) |
| `base/assets/scene/tests/` | node tests of both runtimes |
| `crates/helia-scene` | compiler: expressions, timeline, SVG frames, glyph matching |

## A scene

```typst
#import "@base/scene": *

#let demo = scene(width: 8, height: 4.5, params: (r: slider(0.5, 2, 1, step: 0.5)), p => {
  let c = circle(r: q => q.r, fill: "blue", fill-opacity: 0.3)   // reactive radius
  let t = math(q => "r = " + str(q.r), at: (0, -1.8))               // reactive math
  (
    create(c),                         // step 1
    write(t),                          // step 2
    par(move-to(c, (2, 0)), indicate(t)),  // step 3
  )
})

#demo()                                       // player with controls
#demo(autoplay: true, loop: true, controls: false)
#demo(fragments: true)                        // inside a slide: fragments drive steps
```

- `scene(width:, height:, unit: 40, params: (..), background: none, title: none, script: none, body)`.
  Coordinates are scene units, origin at the center, **y up**; `unit` is
  pixels per unit of the static SVG (it scales to its container).
- `body` is a function of the inputs' default values (a dictionary), or the
  steps directly. It returns an array of **steps**. An object in the array
  is added at the start of the next step (leading objects are the setup,
  shown from the start). Anything else is one step (use `seq`/`par` to
  group).
- The returned function mounts the scene: `(controls: auto, autoplay: false,
  loop: false, speed: 1, fragments: false, rest: auto, pdf: "final",
  caption: none)`. `rest` is the frame the page shows before JavaScript
  runs (and without it): `"end"` (default) or `"start"` (default with
  `fragments`), or a step number. `pdf: "keyframes"` prints one image per
  step in PDF export.

Scenes are values: write combinators as ordinary functions.

```typst
#let pop-in(obj) = seq(grow(obj, duration: 0.4, ease: "out-back"), indicate(obj))
#let row(n) = range(n).map(i => square(0.6, at: (i - n / 2, 0)))
```

## Objects

All take `id`, `at: (x, y)`, `rotate` (degrees), `scale`, `opacity`, `fill`,
`stroke`, `stroke-width`, `fill-opacity`, `dash`, `z`. Colors: theme names
`fg bg accent muted faint red orange yellow green teal blue purple pink gray
white black` (themed, dark mode aware), `"#rrggbb"`, or `none`. A named
colour's default hex (`#d1453b` for `red`; `PALETTE` in scene.ts) stands for
it inside typeset math and code too: `#text(fill: rgb("#d1453b"), $d$)` follows
the theme like `fill: "red"`.

| Constructor | Notes |
|---|---|
| `circle(r)`, `dot(at, r: 0.08)` | |
| `rect(w, h, radius: 0)`, `square(side)` | centered at `at` |
| `line(from, to)`, `arrow(from, to, head: 0.18, bend: 0)` | absolute points; `at` translates; `bend` curves the arrow that far off its chord (left of travel), head on the end tangent |
| `polygon(p1, p2, ..)` | or `polygon(points: p => (..))` |
| `path(d)` | SVG path data, scene units, y up |
| `text(body, size: 0.5)` | typeset by typst (outlines, so it morphs) |
| `math(body, size: 0.5)` | typst math: `math($a^2 + b^2$)`; mixed `[$->$I]` works. (the partner of `text`; compiled kind `tex`) |
| `group(..children)` | transforms/animations apply to all |
| `code(src, lang: auto, size: 0.3)` | highlighted by typst; parts `line-of(c, n)`, `token-of(c, n, i)` (1-based) |
| `axes(x: (-4, 4), y: (-3, 3), width: 6, height: 4, ticks: 1, labels: true)` | `coords(ax, (u, v))` maps data to scene |
| `plot(f, axes: ax, domain: auto, samples: 160)` | `x => ..` sampled at build; `(x, p) => ..` re-sampled on input change |
| `tree(root, style: "edges" \| "rule", direction:, level-gap:, sibling-gap:)` | with `node(label, name: none, rule: none, ..children)`; style `"rule"` is an inference-rule (derivation) tree, conclusion at the bottom |
| `graph(nodes: (a: [$A$], ..), edges: (("a", "b"), ("a", "c", [$f$])), layout: "layered" \| "circle" \| "grid" \| "manual", positions: (a: (x, y)), directed: true)` | |

Parts of composite objects are animation targets: `node-of(t, "0.1")` (path:
child indices from the root, or a node `name`), `edge-of(t, path)` /
`edge-of(g, "a", "b")`, `rule-of(t, path-or-name)` (the bar),
`rule-label-of(t, ..)`, `line-of(code, n)`, `token-of(code, n, i)`, or
`part(obj, what, key)`. A child that is itself the target of an introducing
animation (`create`, `write`, `fade-in`, `add`, `grow`) starts hidden, so
`add(t)` then `create(node-of(t, ..))` builds a tree node by node.

**Identity.** An object without `id` is identified by its value: using the
same value twice means the same object (natural for pure code). Give an
`id` to distinguish identical objects.

## Animations

All take `duration:` (seconds) and `ease:` (`linear smooth in out in-out
in-quad out-quad in-out-quad in-cubic out-cubic in-out-cubic in-sine
out-sine in-out-sine in-expo out-expo in-out-expo out-back out-elastic
there-and-back step`). A target is an object, a part, an id string, or an
array of those.

| Animation | Effect |
|---|---|
| `add(o)`, `remove(o)` | instant |
| `create(o)`, `uncreate(o)` | draw outline then fill; glyph by glyph for text |
| `write(o)` | glyph by glyph (linear) |
| `grow(o)` | scale from 0 |
| `fade-in(o, shift: (dx, dy))`, `fade-out(o, shift:)` | |
| `move-to(o, (x, y))`, `shift(o, (dx, dy))` | |
| `rotate(o, deg)`, `scale(o, k)` | about the object's center |
| `color(o, fill:, stroke:)` | |
| `animate(o, ..attrs)` | tween `at r w h radius points from to fill stroke opacity scale rotate size stroke-width fill-opacity dash z`; `body` switches at the end |
| `update(o, ..attrs)` | instant `animate` |
| `transform(a, b)` | morph `a` into `b` (`b` replaces `a`): math/text glyph by glyph, matching identical glyphs (TransformMatchingTex) and reshaping the rest into one another outline by outline (Transform), travelling from `a`'s place to `b`'s; shapes by outline; else cross-fade |
| `highlight(o, color: "yellow", on: true)` | translucent box behind |
| `indicate(o, color:, scale: 1.2)` | pulse and flash |
| `wait(d)` | |
| `seq(..)`, `par(..)`, `stagger(lag: 0.2, ..)` | composition |

Any value of an attribute may be a **reactive closure** over the inputs
(`p => p.a * 2`), including targets of `move-to`, `animate`, `shift`.

## Inputs and reactive expressions

```typst
params: (
  a: slider(1, 6, 3, step: 1, label: "a"),
  n: number(4, min: 1, max: 9),
  on: toggle(true),
  mode: select(("sum", "product")),
  name: textbox("x"),
  A: handle(1, 2, snap: 0.5, bounds: ((-3, -2), (3, 2))),   // draggable point, value (x, y)
)
```

A reactive closure `p => ...` is compiled at build time into a tiny safe
expression language: numbers, strings, booleans, arrays; `+ - * / == != <
<= > >= and or not`; `if c { a } else { b }`; `.at(i)`, `.len()`,
`.first()`, `.last()`; `str(x)`, `int(x)`, `float(x)`; `calc.sqrt abs sin
cos tan asin acos atan atan2 exp ln log pow floor ceil trunc round(x,
digits:) min max clamp rem norm`, `calc.pi`, `calc.e`; `let` bindings in
blocks; captured variables (constants) and calls of captured closures
(inlined, so helpers are reusable: `let hyp(p) = calc.sqrt(p.a * p.a + p.b
* p.b)`). Anything else (loops, assignment, content, other functions) is a
build error naming the construct. There is no `eval` of JavaScript: the
client evaluates the compiled tree.

Reactive math (`math(p => str(p.a) + "^2")`) is pre-rendered by typst at
build time for every value its inputs can take, when they have small finite
domains (sliders with `step`, toggles, selects, handles with `snap` and
`bounds`; at most 600 combinations). Otherwise the client shows the source
as plain text and the build prints a warning.

## Scripts (imperative scenes)

For logic beyond expressions (parsers, type checkers), a scene can run
JavaScript: `scene(.., script: helia.asset("ll1.js"))` (a plain ES module)
or `script: "my-widget"` (a widget declared with `@base/widget`, bundled by
esbuild, TypeScript allowed; its default export must be a no-op, since the
widget runtime also mounts it, hidden). The module exports

```js
export async function scene(api) {
  const id = api.add(api.math({ body: "x^2", at: [0, 1] }));  // math from the page's cache
  const t = api.add(api.tree({ label: "E", children: [{ label: "T" }, { label: "E'" }] }, { at: [0, 0] }));
  await api.play(() => api.create(id), [() => api.moveTo(id, [2, 1]), () => api.highlight(t)]);
  api.on("input", (params) => { /* recompute */ });
}
```

`api`: `add(obj) -> id`, `remove(id)` (a script-added object is deleted with its
descendants; a compiled one is hidden), `set(id, attrs)`, `get(id)`,
`animate(id, attrs, {duration, ease})`, `moveTo`, `fadeIn`, `fadeOut`,
`create`, `highlight`, `play(...steps)` (functions run in sequence, arrays
together), `wait(s)`, builders `circle rect line arrow polygon path dot
text math group` (same attribute names as helia: `at`, `from`, `to`, `body`,
...), `tree(root, opts)` and `layoutTree(root, opts)` (tidy layout),
`measure(obj)`, `eqCache` / `hasTex(src)` (typst layouts on the page),
`params`, `setParam(name, v)`, `on("input" | "step" | "frame" | "play" |
"pause", f)`, `timeline.{seek, step, next, prev, playAll}`, `svg`,
`element`. Math a script shows must be pre-rendered: put it in the scene
(e.g. hidden objects) or pass it through reactive `math`. A complete example is
`fixtures/slides/assets/parse-tree.js` (mounted in `sld-0004`, tested by
`base/assets/scene/tests/runtime.test.mjs`): it parses the text input and
redraws the parse tree on every `input` event.

## Runtime behaviour

- Player: play/pause, previous/next step, scrubber, speed, loop; keyboard
  (space/k, arrows, Home/End) when the scene has focus; step label is
  `aria-live`.
- `prefers-reduced-motion: reduce`: steps jump to their end states.
- Handles: drag with a pointer, or focus (Tab) and use arrow keys.
- Responsive: the SVG scales to the container width; colors follow the
  `--helia-*` theme tokens and `--helia-scene-*` (set for light and dark by the
  runtime).
- Fragment binding: with `fragments: true` the scene emits one
  `.fragment.helia-scene-step` marker per step after the widget; whenever a
  slide runtime (helia or reveal.js) marks one `visible`, the next step plays.
- Without JavaScript (and in PDF) the page shows the build-time frame.

## Compiled format

The static SVG carries `<metadata class="helia-scene-data">` with JSON
(`crates/helia-scene/src/lib.rs::to_json`): `v`, `w`, `h`, `unit`, `params`,
`objects` (`id`, `k` kind, `a` attributes as values or `{"e": expr}`, `p`
parent, `c` children, `d`, `plot`, `morph`, `role`), `tracks` (`[object,
attr, t0, t1, from, to, ease, step]`), `steps` (boundary times), `layouts`
(glyph layouts by key: `$src` math, `"src` text), `glyphs` (outlines).
Timeline semantics: the last track of an attribute with `t0 <= t` decides
its value; "end of step k" ignores tracks of later steps.
