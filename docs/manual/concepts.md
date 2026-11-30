# Concepts

**Project.** A directory of entries, assets and configuration
(`helia.toml`), tracked by git.

**Entry.** One source file with extension `.hel`: the unit of identity,
rendering, linking and querying. (Kodama's "section", Forester's "tree".)

**ID.** The file name stem, for example `sss-00DM`. `helia new` names files by
ID at creation (a configurable prefix and a base-36 counter, as in
Forester); files are never renamed. Directories under an entries root are
organizational only and do not affect IDs. Two files with the same ID
anywhere under the entries roots are a build error (`E-DUPLICATE-ID`).
Titles are free text and carry no identity.

**Label.** A typst label `<name>` on a block inside an entry. Other entries
address it as `<id:name>` (`@id:name` in prose). Labels are the block-level
unit of linking and transclusion.

**Kind.** A schema, a rendering layout and authoring skeletons, declared in
an entry with `helia.kind`. Examples: definition, theorem, todo, daily,
reference, widget, or your own `recipe`. An entry applies a kind with
`#show: kind`; an entry without one is a `note`. See [Kinds](kinds.md).

**Layout.** The function a kind uses to turn an entry's body into page
content. Layouts return content, never HTML; a backend prints content as
HTML, or as typst for PDF.

**Skeleton.** The prefilled source `helia new` writes for a kind. Authoring
sugar only.

**Fact.** A tuple in a named relation (`tag("me-0002", "algebra")`),
extracted from an entry's elaborated source, never from rendered output.

**Query.** A Datalog program over facts, run by the host and returned to the
language as data (an array of dictionaries). See
[Facts and queries](facts-and-queries.md).

**Extern.** A user-declared foreign renderer: a function whose body is a
command (or an in-process renderer) and whose result is cached by content
hash. LaTeX, TikZ, Graphviz, code execution and typst blocks are all
externs. See [Externs](externs.md).

**Island.** A call to an extern inside prose. Typst math is the built-in
island.

**Capture.** A build-time reference to code in a file or repository,
optionally pinned to a revision. See [Captures](captures.md).

**Widget.** An interactive web element declared in an entry and mounted
inline. See [Widgets](widgets.md).

**Asset.** A binary file (image, PDF, script) addressed by content hash.

**Reference.** An entry of the base kind `reference`, usually generated from
a bibliography file. Citations are links to references.
