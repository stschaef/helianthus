# Actions

An action is a named callback declared in an entry. It takes typed
parameters and returns **project edits**: create an entry from a kind's
skeleton, set a field, append to a body, import a reference. The CLI, the
daemon, Emacs and widgets run actions; the edits go through the same
syntax-tree edits as `helia set`, `helia new` and `helia apply`, so formatting and
comments are preserved.

## Declaring

```typst
#let add-todo = helia.action(
  name: "add-todo",
  description: "Create a todo",
  params: (title: "string", due: (type: "date", optional: true), priority: (type: "string", default: "medium")),
  permission: "create",
  run: p => (op: "create", kind: "todo", title: p.title,
             fields: (due: if p.due == none { none } else { str(p.due) }, priority: p.priority)),
)
```

An action is exported like any definition; nothing is registered in
advance. Declaring one emits the fact `action(entry, name)`, so
`?E, ?N -: action ?E ?N` lists every action. A project action shadows a
base-library action of the same name.

- `params`: a dictionary of parameter types, either a type name or
  `(type:, optional:, default:, description:)`. Types: `string`, `int`,
  `number`, `bool`, `date`, `list` (of strings; `"a, b"` on the command
  line), `entry` (an existing entry ID). A parameter with a default is
  optional; a missing optional parameter is `none`. Values are checked and
  converted before `run` is called; unknown parameters are errors.
- `permission`: `"create"` (may only create entries), `"edit"` (the
  default: create, set, append) or `"network"` (also `ref.add`). An action
  that produces an edit its permission does not cover is refused.
- `run`: a function of the parameter dictionary. It is evaluated where the
  action runs, against the project as it is then, so it can use
  `helia.query` to read the current state.

## Edits

`run` returns an edit, a list of edits (nested lists are flattened) or
`none`. The set of ops is closed:

| Edit | Does | Permission |
|---|---|---|
| `(op: "set", id:, field:, value:, expected: ..)` | rewrite one metadata field; `expected` guards against concurrent changes | edit |
| `(op: "create", kind:, title:, fields: (..), skeleton:, vars: (NAME: ..), body:, bind: "x")` | create an entry from the kind's skeleton (default `default`); `vars` fill `$NAME` placeholders in the skeleton (markup-escaped, like `$TITLE`); `body` is appended | create |
| `(op: "append", id:, text:)` | append markup to the end of an entry | edit |
| `(op: "ref.add", id: "arXiv:.." \| "doi:.." \| URL, key:, no_pdf:, bind: "x")` | reference import, as `helia ref add` (full metadata, open-access PDF) | network |
| `(op: "seq", edits: (..))` | a list of edits | theirs |
| `(op: "action", name:, params: (..))` | another action's edits (its permission must not exceed the caller's) | theirs |

`bind: "x"` names the entry an edit created (or, for `ref.add`, found
already present); later edits refer to it as `id: "$x"`, and `$x` in
appended text becomes its ID:

```typst
#let new-meeting = helia.action(
  name: "new-meeting",
  params: (title: "string", topic: "string"),
  run: p => (
    (op: "create", kind: "meeting", title: p.title, vars: (TOPIC: p.topic), bind: "m"),
    (op: "append", id: "lab-notebook", text: "- meeting #helia.link(\"$m\")"),
  ),
)
```

A batch is validated first, all or nothing (unknown entries and kinds,
field types, conflicts: a `set` whose `expected` value changed, a `create`
whose kind already has an entry with that title); then it is executed in
order. When an edit fails during execution (a network error in
`ref.add`), the batch stops; the report says which earlier edits were
applied.

The base library's `@base/actions` has `add-paper(id, key?, reading?,
tags?)` (permission network): `ref.add` then `set` of `reading` and `tags`.
The paper search widget uses it ([External sources](external-sources.md#reference-search)).

## Running

```sh
helia action list
helia action run add-todo --param title="Buy milk" --param due=2026-10-02 --dry-run
helia action run add-todo -p title="Buy milk" -p due=2026-10-02
```

`--dry-run` evaluates the action and checks the edits without writing
(and without network requests); the output lists the concrete edits and
their status. `--json` prints the report of the daemon method
`action.run(name, params?, dry_run?, force?)`; `action.list()` lists the
actions. In Emacs, `M-x helia-run-action` completes over the actions, prompts
for each parameter, previews the edits and asks before applying them
(`clients/emacs/helia-actions.el`).

Widgets call `api.action(name, params, {dryRun})`:

- served by `helia serve --allow-edit`: the runtime POSTs `action.run` to
  `/api`; the result is `{status: "applied" | "preview" | "rejected"}`;
- on a static site: the *invocation* `{op: "action", name, params}` is
  queued in the edit outbox (`{status: "queued"}`). `helia apply
  helia-edits.json` evaluates it then, against the current project, so an
  action that reads the project (a counter increment) sees the latest
  state. The outbox panel's "copy as `helia` commands" prints `helia action run
  NAME --param K=V`.

## Permissions

| Caller | create / edit | network |
|---|---|---|
| `helia action run`, `helia apply`, the Unix socket | allowed | needs `[actions] allow-network = true` |
| HTTP `/api` under `helia serve --allow-edit` | allowed | needs `[actions] allow-network = true` |
| HTTP `/api` without `--allow-edit` | refused (`-32001`) | refused |

Dry runs are always allowed. Over HTTP, `helia serve` marks pages with
`<meta name="helia-api" content="edit">` (with `--allow-edit`) or `content="read"`
(read-only), which is what the widget runtime's `api.canEdit` and
`api.served` report.
