# Slides and scenes

helia ships two base libraries for presenting mathematics:

- `@base/slides`, a kind that turns an entry into a slide deck;
- `@base/scene`, a programmable animation library (in the spirit of manim)
  whose scenes are ordinary helia values, compiled at build time and played by
  a small runtime in the browser.

They work together (a scene inside a slide can advance with the slide's
fragments) and separately (a scene in an ordinary note gets its own player).
The worked examples in `fixtures/slides/` build with `helia build`:

| Entry | Shows |
|---|---|
| `sld-0001` | The Pythagorean theorem: a proof by rearrangement, draggable vertices updating $a^2 + b^2 = c^2$ live |
| `sld-0002` | An animated typing derivation for the simply typed λ-calculus, one rule per fragment |
| `sld-0003` | Scenes imported from the decks and mounted in an ordinary note |
| `sld-0004` | A gallery of object kinds, including a script-driven scene (a live parse tree) |
| `sld-0005` | A minimal deck (used by the tests) |

The API reference for both libraries, written for authors of reusable
scene code, is `base/scene/README.md`. This page is the user's guide.

## Slides

```typst
#import "@base/slides": *
#show: slides.with(transition: "slide", aspect: 16/9)
#helia.meta(title: [My talk], subtitle: [at a seminar], author: "me", date: "2026-09-24")

= First slide
- a point #pause
- appears on the next key press

#notes[Speaker notes: only in the speaker view.]

== A vertical sub-slide
#fragment(effect: "fade-up")[Appears as one step.]

= Two columns
#columns[Left text.][Right text.]
```

- **Slides.** A level-1 heading (or `#slide(title: ..)[..]`) starts a slide;
  a level-2 heading (or `#subslides(..)`) starts a vertical sub-slide of the
  current one. The title slide is made from the metadata (`title`,
  `subtitle`, `author`, `date`); turn it off with `title-slide: false`.
- **Steps.** `#pause` splits a slide: what follows is revealed on the next
  step. `#fragment(effect:)[..]` reveals one block (`inline: true` for a
  span). Effects use reveal.js names: `fade-in fade-out fade-up fade-down
  fade-left fade-right grow shrink highlight-red highlight-blue
  highlight-green strike semi-fade-out`.
- **Notes.** `#notes[..]` is shown in the speaker view and left out of PDF.
- **Layout.** `#columns[..][..]` places blocks side by side.

Options (`slides.with(..)` or fields in `helia.meta`):

| Field | Default | Meaning |
|---|---|---|
| `theme` | `"helia"` | `"dark"`, `"light"`, or any name: the deck gets the class `helia-theme-NAME` for the site's stylesheet to style (its `--helia-*` and `--helia-code-*` variables reach the scenes); `?theme=NAME` on the page overrides it |
| `transition` | `"slide"` | `slide fade convex concave zoom none` |
| `aspect` | `16/9` | `16/9`, `16/10` or `4/3`; sets the PDF page size |
| `engine` | `"helia"` | `"reveal"` loads reveal.js from cdnjs instead of the built-in runtime |
| `controls`, `progress`, `slide-number` | `true` | on-screen furniture |
| `title-slide` | `true` | generate the title slide |
| `vim` | `true` | vim keys: `h` / `l` step back / forward, `j` / `k` move a slide, `gg` / `G` first / last |
| `pdf-fragments` | `false` | PDF: one page per step instead of per slide |

### In the browser

The HTML is reveal.js-compatible markup (`.reveal > .slides > section`,
`.fragment`, `aside.notes`) inside the `helia-slides` widget. The built-in
runtime has no dependencies:

| Key | Action |
|---|---|
| Space, Enter, `n`, PageDown / Shift+Space, `p`, PageUp, Backspace | next / previous step |
| Arrows | move between slides and sub-slides |
| `h` / `l`, `j` / `k`, `gg` / `G` | step back / forward, previous / next slide, first / last (vim keys; `vim: false` makes `h j k l` the arrows) |
| Home / End | first / last slide |
| `o`, Escape | overview (click a slide to go there) |
| `s` | speaker view (notes, next slide, timer) in a second window |
| `f` | fullscreen |
| `b`, `.` | black out |
| `?` | help |

On touch screens, swipe left / right for the next / previous step (and up /
down between sub-slides when the deck fills the screen); swipes that start
on a scene handle, slider or input are left to it. The inline player has a
fullscreen button; where the Fullscreen API is missing (iPhone Safari) the
deck covers the viewport instead. On a container narrower than 640 px the
deck lays slides out on a 720 px-wide canvas (portrait inline, the screen's
shape when it fills the screen) instead of shrinking the 1280×720 canvas,
and a slide taller than the canvas scrolls. Widget styles are also injected
into an enclosing shadow root, so decks and scenes work in pages that embed
them in one. The URL hash (`#/3/1/2`: slide, sub-slide,
fragment) tracks the position, so reloads and links keep it. Adding
`?print-pdf` lays every slide out as a page for the browser's print dialog.
Without JavaScript the deck reads as one ordinary page.

A slide may transclude entries (`#slide(title: ..)[#helia.transclude("id",
title: none)]`): the transclusion is content of that slide, not a vertical
sub-slide, and its `.fragment` elements are the slide's steps.

Transcluded into another entry, a deck is an inline mini-player, whose
keyboard shortcuts work while it has focus.

### PDF

`helia pdf <deck>` and `helia build --pdf` print one page per slide in its final
state, or, with `pdf-fragments: true`, one page per step (every `#pause`
and fragment). Speaker notes are omitted; scenes print their final frame
(or one image per step with `pdf: "keyframes"`, below).

## Scenes

```typst
#import "@base/scene": *

#let demo = scene(width: 8, height: 4.5, params: (r: slider(0.5, 2, 1, step: 0.5)), p => {
  let c = circle(r: q => q.r, fill: "blue", fill-opacity: 0.3)
  let t = math(q => "r = " + str(q.r), at: (0, -1.8))
  (create(c), write(t), par(move-to(c, (2, 0)), indicate(t)))
})

#demo()
```

A scene has a size in scene units (origin at the center, y up), optional
inputs (`params`), and a body returning a list of **steps**. Each step is
one animation (group several with `seq`, `par` or `stagger`); objects
placed between steps appear when the next step starts, and leading objects
are the setup, visible from the start.

Everything is an ordinary helia value, so reusable pieces are `#let`
functions:

```typst
#let pop-in(obj) = seq(grow(obj, duration: 0.4, ease: "out-back"), indicate(obj))
```

**Objects:** `circle rect square line arrow polygon path dot text math`
(an arrow takes `bend:` to curve, with its head on the end tangent)
(typst math: `math($a^2 + b^2 = c^2$)`, rendered by the in-process typst in
the current text color), `group`, `code` (highlighted, with addressable
lines and tokens; the colours are `--helia-code-comment keyword constant
string function operator other`, so a theme restyles them), `axes` and `plot`, `tree` (including inference-rule
derivation trees) and `graph` (layered, circular, grid or manual layout).

**Animations:** `create write grow fade-in fade-out move-to shift rotate
scale color animate update transform highlight indicate wait`, composed
with `seq`, `par` and `stagger`, each with `duration:` and `ease:`.
`transform(a, b)` of two formulas morphs glyph by glyph, moving glyphs the
formulas share and reshaping the rest into one another, outline by outline
(manim's TransformMatchingTex for what matches, its Transform for what does
not), so a transform between objects in different places both moves and
rewrites.

**Mounting:** the scene function returns a mounter:
`demo(controls: auto, autoplay: false, loop: false, speed: 1, fragments:
false, rest: auto, pdf: "final", caption: none)`.

- `fragments: true` inside a slide binds the scene's steps to the slide's
  fragments: each key press plays the next step, and going back rewinds.
- `rest` is the frame shown before (or without) JavaScript: `"end"`,
  `"start"` (the default with `fragments`) or a step number.
- `pdf: "keyframes"` prints one image per step instead of the final frame.

### Interactive inputs

```typst
#let tri = scene(params: (A: handle(2, 1, snap: 0.25), k: slider(1, 4, 2, step: 1)), p => {
  let P = polygon((0, 0), (3, 0), q => q.A, fill: "teal", fill-opacity: 0.3)
  let label = math(q => "k = " + str(q.k), at: (0, -1.5))
  (P, label)
})
```

Inputs: `slider(min, max, value, step:)`, `number`, `toggle`, `select`,
`textbox`, and `handle(x, y, snap:, bounds:)`, a point the reader drags in
the picture (or moves with the arrow keys after focusing it). An attribute
written as a closure `q => ...` is **reactive**: it is compiled at build
time to a small expression language (arithmetic, comparisons,
conditionals, `calc` functions, arrays, captured constants and helper
closures) and re-evaluated by the browser on every change. Anything outside
that language (loops, content, arbitrary functions) is a build error that
names the construct; no JavaScript is generated from source text.

Reactive math is rendered by typst at build time for every combination of
input values, when the inputs have small finite domains (stepped sliders,
toggles, selects, snapped and bounded handles). Otherwise the build warns
and the browser shows the formula's source.

### Scripts

When expressions are not enough, a scene can be driven by JavaScript:
`scene(.., script: helia.asset("parse-tree.js"))`, a plain ES module in the
project's assets, or `script: "name"`, a widget (TypeScript allowed) bundled
by esbuild. The module exports `async function scene(api)`, which adds
objects, animates them and listens for input changes:

```js
export async function scene(api) {
  let current = null;
  const draw = async () => {
    if (current) api.remove(current);
    current = api.add(api.tree(parse(api.params.src), { at: [0, 1.2] }));
    await api.create(current, { duration: 0.8 });
  };
  api.on("input", draw);
  await draw();
}
```

The full `api` is listed in `base/scene/README.md`. Math a script shows must
be pre-rendered at build time (put it in the scene or in a reactive `math`).

### The player

A scene outside a slide gets play/pause, previous/next step, a scrubber,
speed and loop controls, with keyboard shortcuts (Space, arrows, Home/End)
while focused. It scales to the width of its container, takes its colors
from the theme (light and dark), announces the current step to screen
readers, and respects `prefers-reduced-motion` by jumping to the end of
each step. Without JavaScript, in feeds and in PDF the page shows the
static SVG frame computed at build time.

## How it works

The scene function runs at build time like any helia code; the resulting
value is passed to the trusted in-process extern `helia-scene`
(`crates/helia-scene`), which compiles reactive closures, lays out trees,
graphs and plots, typesets math and text with typst (reusing the build's
typst world), matches glyphs for morphs, schedules the timeline, and writes
a static SVG frame embedding the compiled scene as JSON. The widget
`helia-scene` (`base/assets/scene/scene.ts`) reads that JSON and renders any
time of the timeline; the slide runtime is `base/assets/scene/slides.ts`.
Scene output is cached like other externs: an unchanged scene is not
recompiled. The cache key includes the extern `version` in
`base/entries/scene.hel`; bump it whenever the compiler changes what a scene
produces, or stale frames survive the change.
