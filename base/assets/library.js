// base-library: a reference-manager view (sortable, filterable table) of
// `reference` entries, with reading status, rating, notes and tags edited
// through `api.propose` (the edit outbox on a static site; applied directly
// under `helia serve --allow-edit`).
//
// Props: { rows: [Row], title?: string }. A Row is a dict of facts:
//   id, title, author: [string], tags: [string], year, month, entry-type,
//   container, publisher, volume, pages, doi, url, eprint, bibtex,
//   reading: "to-read" | "reading" | "read", rating: 1..5, notes,
//   pdf: string (site-relative or absolute URL) | { url, name? }.
// A PDF gets two links: "PDF" opens it, "Download" saves it as the `name`'s
// file name (`pdfs/x.pdf` saves as `x.pdf`), else `<id>.pdf`.
// Every field but `id` may be missing.
//
// Edits carry `expected` = the build-time value (null when absent), so a
// later build that changed the field makes the edit conflict instead of
// silently overwriting it.

const STYLE_ID = "helia-library-style";
const CSS = `
.helia-library { color: var(--helia-fg, #1a1a1a); }
.helia-library-title { margin: 0 0 .5rem; font-size: 1.1em; }
.helia-library-toolbar { display: flex; flex-wrap: wrap; gap: .5rem 1rem; align-items: flex-end; margin: 0 0 .5rem; }
.helia-library-toolbar label { display: flex; flex-direction: column; gap: .15rem; font-size: .85em; color: var(--helia-muted, #5c5c5c); }
.helia-library input, .helia-library select, .helia-library textarea, .helia-library button {
  font: inherit; font-size: .9em; color: inherit; background: var(--helia-bg, #fff);
  border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); padding: .2em .45em; max-width: 100%;
}
.helia-library button { cursor: pointer; }
.helia-library button:hover:not([disabled]) { background: var(--helia-hover-strong, rgba(0,100,255,.1)); }
.helia-library button[disabled], .helia-library select[disabled], .helia-library textarea[disabled], .helia-library input[disabled] { opacity: .55; cursor: not-allowed; }
.helia-library :focus-visible { outline: 2px solid var(--helia-accent, #1f5f8b); outline-offset: 1px; }
.helia-library-count { font-size: .85em; color: var(--helia-muted, #5c5c5c); margin-left: auto; }
.helia-library-status { min-height: 1.4em; margin: .25rem 0; font-size: .9em; color: var(--helia-muted, #5c5c5c); }
.helia-library-status[data-kind="error"] { color: var(--helia-error-fg, #fff); background: var(--helia-error-bg, #c62828); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
.helia-library-status[data-kind="queued"] { color: var(--helia-pending-fg, #6b6b6b); background: var(--helia-pending-bg, rgba(0,100,100,.06)); padding: .1em .4em; border-radius: var(--helia-radius, 5px); }
.helia-library-note { font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .25rem 0; }
.helia-library-scroll { overflow-x: auto; }
.helia-library table { width: 100%; border-collapse: collapse; font-size: .92em; }
.helia-library th, .helia-library td { text-align: left; vertical-align: top; padding: .35rem .4rem; border-bottom: 1px solid var(--helia-border, #e2e2e2); }
.helia-library th { white-space: nowrap; }
.helia-library th button { border: 0; background: none; padding: 0; font-weight: 600; font-size: 1em; }
.helia-library th[aria-sort="ascending"] button::after { content: " \\25B2"; font-size: .75em; }
.helia-library th[aria-sort="descending"] button::after { content: " \\25BC"; font-size: .75em; }
.helia-library tbody tr:hover > td { background: var(--helia-hover, rgba(0,100,255,.045)); }
.helia-library-tag { display: inline-block; background: var(--helia-code-bg, rgba(0,100,100,.05)); border-radius: var(--helia-radius, 5px); padding: 0 .35em; margin: 0 .2em .2em 0; font-size: .85em; }
.helia-library-authors, .helia-library-container { color: var(--helia-muted, #5c5c5c); }
.helia-library-actions { display: flex; flex-wrap: wrap; gap: .25rem; }
.helia-library-actions a { display: inline-block; padding: .2em .45em; border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); font-size: .9em; color: var(--helia-link, inherit); text-decoration: none; }
.helia-library-panel > td { background: var(--helia-hover, rgba(0,100,255,.045)); }
.helia-library-panel label { display: block; font-size: .85em; color: var(--helia-muted, #5c5c5c); margin: .25rem 0 .15rem; }
.helia-library-panel textarea { width: 100%; min-height: 5em; box-sizing: border-box; font-family: inherit; }
.helia-library-panel-row { display: flex; flex-wrap: wrap; gap: .4rem; align-items: center; margin-top: .3rem; }
.helia-library-panel-row input { flex: 1 1 12rem; }
@media (max-width: 40rem) {
  .helia-library table, .helia-library tbody, .helia-library tr, .helia-library td { display: block; width: auto; }
  .helia-library thead tr { display: flex; flex-wrap: wrap; gap: .25rem .75rem; }
  .helia-library thead th { border: 0; padding: .15rem 0; }
  .helia-library thead th.helia-library-noshow { display: none; }
  .helia-library tbody tr { border: 1px solid var(--helia-border, #e2e2e2); border-radius: var(--helia-radius, 5px); margin: 0 0 .6rem; padding: .3rem .5rem; }
  .helia-library td { border: 0; padding: .15rem 0; }
  .helia-library td[data-label]::before { content: attr(data-label) ": "; font-size: .8em; color: var(--helia-faint, #8a8a8a); }
  .helia-library td.helia-library-cell-title::before { content: none; }
  .helia-library-count { margin-left: 0; }
}
`;

const STATUS_LABELS = [
  ["", "Unset"],
  ["to-read", "To read"],
  ["reading", "Reading"],
  ["read", "Read"],
];
const STATUS_ORDER = { "to-read": 1, reading: 2, read: 3 };
const COLUMNS = [
  { key: "title", label: "Title" },
  { key: "authors", label: "Authors" },
  { key: "year", label: "Year" },
  { key: "container", label: "Container" },
  { key: "tags", label: "Tags" },
  { key: "reading", label: "Status" },
  { key: "rating", label: "Rating" },
];
const DEFAULT_VIEW = { q: "", status: "all", tag: "all", sort: "year", dir: "desc" };
const EDIT_FIELDS = ["reading", "rating", "notes", "tags"];

let mounts = 0;

// Styles go into the document head and, when the element lives in a shadow
// root (an embedding page), into that root too: document styles do not
// cross the shadow boundary.
function injectStyle(doc, el) {
  if (doc.head && !doc.getElementById(STYLE_ID)) {
    const s = doc.createElement("style");
    s.setAttribute("id", STYLE_ID);
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
  const root = el && el.getRootNode ? el.getRootNode() : null;
  if (root && root !== doc && root.host && root.querySelector && !root.querySelector('style[data-helia-style="' + STYLE_ID + '"]')) {
    const s = doc.createElement("style");
    s.setAttribute("data-helia-style", STYLE_ID);
    s.textContent = CSS;
    root.appendChild(s);
  }
}

function memoryStore() {
  const m = new Map();
  const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
  return {
    get: async (k, d) => (m.has(k) ? clone(m.get(k)) : d),
    set: async (k, v) => void m.set(k, clone(v)),
    delete: async (k) => void m.delete(k),
    keys: async () => [...m.keys()].sort(),
  };
}

const clone = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
const str = (v) => (v == null ? "" : String(v));
const authorsOf = (r) => (Array.isArray(r.author) ? r.author.map(String) : r.author != null ? [String(r.author)] : []);
const tagsOf = (r) => (Array.isArray(r.tags) ? r.tags.map(String) : r.tags != null && r.tags !== "" ? [String(r.tags)] : []);
const titleOf = (r) => str(r.title) || str(r.id);
// The file name a downloaded PDF is saved under: the asset's own (last path
// component of `pdf.name`), else the entry ID.
const pdfName = (r) => {
  const n = r.pdf && typeof r.pdf.name === "string" ? r.pdf.name.split("/").pop() : "";
  return n || str(r.id) + ".pdf";
};

/** A BibTeX entry generated from a row's fields (used when it has no `bibtex`). */
export function generateBibtex(r) {
  const t = str(r["entry-type"]).toLowerCase();
  const map = { article: "article", inproceedings: "inproceedings", chapter: "incollection", book: "book", thesis: "phdthesis", report: "techreport" };
  const type = map[t] || "misc";
  const fields = [];
  const authors = authorsOf(r);
  if (authors.length) fields.push(["author", authors.join(" and ")]);
  if (r.title != null && r.title !== "") fields.push(["title", str(r.title)]);
  if (r.year != null && r.year !== "") fields.push(["year", str(r.year)]);
  if (r.container != null && r.container !== "") fields.push([type === "article" ? "journal" : "booktitle", str(r.container)]);
  if (r.doi != null && r.doi !== "") fields.push(["doi", str(r.doi)]);
  const body = fields.map(([k, v]) => "  " + k + " = {" + v + "}").join(",\n");
  return "@" + type + "{" + str(r.id) + (body ? ",\n" + body : ",") + "\n}";
}

function describe(value) {
  if (value == null || value === "") return "unset";
  if (Array.isArray(value)) return value.length ? value.join(", ") : "none";
  const s = String(value);
  return s.length > 40 ? s.slice(0, 40) + "…" : s;
}

function resultMessage(res, desc) {
  if (res.status === "applied") return { kind: "ok", text: "Saved: " + desc };
  if (res.status === "queued") {
    const n = res.pending;
    const count = typeof n === "number" ? n + " pending edit" + (n === 1 ? "" : "s") + "; " : "";
    return { kind: "queued", text: "Queued: " + desc + " (" + count + "apply with helia apply)" };
  }
  return { kind: "error", text: "Rejected: " + (res.error || "edit refused") };
}

export default function mount(element, props, slot, api) {
  const doc = element.ownerDocument;
  props = props && typeof props === "object" ? props : {};
  injectStyle(doc, element);
  element.classList.add("helia-library");
  const uid = "helia-library-" + ++mounts;
  const canPropose = !!(api && typeof api.propose === "function");
  const local = api && api.local ? api.local : memoryStore();
  const href = (id) => (api && typeof api.href === "function" ? api.href(id) : encodeURIComponent(String(id)) + ".html");
  const url = (p) => (api && typeof api.url === "function" ? api.url(p) : p);
  let dead = false;

  const rows = (Array.isArray(props.rows) ? props.rows : [])
    .filter((r) => r && typeof r === "object" && r.id != null)
    .map((r) => Object.assign({}, r, { id: String(r.id) }));
  const original = new Map();
  for (const r of rows) {
    const o = {};
    for (const f of EDIT_FIELDS) o[f] = Object.prototype.hasOwnProperty.call(r, f) ? clone(r[f]) : null;
    original.set(r.id, o);
  }
  const view = Object.assign({}, DEFAULT_VIEW);
  const expanded = new Set();
  const drafts = new Map();

  const h = (tag, attrs, ...kids) => {
    const e = doc.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) if (v != null && v !== false) e.setAttribute(k, v === true ? "" : v);
    for (const c of kids) if (c != null) e.appendChild(typeof c === "string" ? doc.createTextNode(c) : c);
    return e;
  };
  const select = (attrs, options, value) => {
    const s = h("select", attrs);
    for (const [v, l] of options) s.appendChild(h("option", { value: v }, l));
    s.value = value;
    return s;
  };

  // ---------------------------------------------------------------- layout
  const status = h("div", { class: "helia-library-status", role: "status", "aria-live": "polite" });
  const announce = (text, kind) => {
    status.textContent = text;
    status.setAttribute("data-kind", kind || "info");
  };

  const q = h("input", { type: "search", id: uid + "-q", placeholder: "title, author, tag…", autocomplete: "off" });
  const statusFilter = select({ id: uid + "-status" }, [["all", "All"], ["to-read", "To read"], ["reading", "Reading"], ["read", "Read"], ["unset", "Unset"]], "all");
  const tagFilter = select({ id: uid + "-tag" }, [["all", "All"]], "all");
  const count = h("div", { class: "helia-library-count", "aria-live": "polite" });
  const toolbar = h(
    "div",
    { class: "helia-library-toolbar", role: "search" },
    h("label", { for: uid + "-q" }, "Filter", q),
    h("label", { for: uid + "-status" }, "Reading status", statusFilter),
    h("label", { for: uid + "-tag" }, "Tag", tagFilter),
    count,
  );

  const headRow = h("tr");
  const headers = new Map();
  for (const c of COLUMNS) {
    const b = h("button", { type: "button" }, c.label);
    const th = h("th", { scope: "col", "aria-sort": "none" }, b);
    b.addEventListener("click", () => {
      if (view.sort === c.key) view.dir = view.dir === "asc" ? "desc" : "asc";
      else {
        view.sort = c.key;
        view.dir = "asc";
      }
      saveView();
      render();
    });
    headers.set(c.key, th);
    headRow.appendChild(th);
  }
  headRow.appendChild(h("th", { scope: "col", class: "helia-library-noshow" }, "Actions"));
  const tbody = h("tbody");
  const caption = h("caption", { class: "helia-library-note", style: "text-align:left" }, "Click a column heading to sort.");
  const table = h("table", {}, caption, h("thead", {}, headRow), tbody);

  const kids = [];
  if (props.title) kids.push(h("h3", { class: "helia-library-title" }, String(props.title)));
  kids.push(toolbar);
  if (!canPropose)
    kids.push(h("p", { class: "helia-library-note" }, "Editing is unavailable here (this page's widget runtime has no edit API); the table is read-only."));
  kids.push(status, h("div", { class: "helia-library-scroll" }, table));
  element.replaceChildren(...kids);

  q.addEventListener("input", () => {
    view.q = q.value;
    saveView();
    render();
  });
  statusFilter.addEventListener("change", () => {
    view.status = statusFilter.value;
    saveView();
    render();
  });
  tagFilter.addEventListener("change", () => {
    view.tag = tagFilter.value;
    saveView();
    render();
  });

  function saveView() {
    Promise.resolve(local.set("view", Object.assign({}, view))).catch(() => {});
  }

  // --------------------------------------------------------------- editing
  async function edit(row, field, value, what) {
    if (!canPropose) {
      announce("Editing is unavailable on this page.", "error");
      render();
      return false;
    }
    const desc = what + " of “" + titleOf(row) + "” → " + describe(value);
    let res;
    try {
      res = await api.propose({ op: "set", id: row.id, field, value, expected: original.get(row.id)[field] });
    } catch (err) {
      res = { status: "rejected", error: (err && err.message) || String(err) };
    }
    if (dead) return false;
    res = res || { status: "rejected", error: "no result" };
    const ok = res.status === "applied" || res.status === "queued";
    if (ok) row[field] = value;
    const m = resultMessage(res, desc);
    announce(m.text, m.kind);
    render();
    return ok;
  }

  async function copy(text, done) {
    const nav = globalThis.navigator;
    const cb = nav && nav.clipboard;
    if (!cb || typeof cb.writeText !== "function") {
      announce("Clipboard unavailable; copy by hand: " + text, "error");
      return;
    }
    try {
      await cb.writeText(text);
      announce(done, "ok");
    } catch (err) {
      announce("Could not copy: " + ((err && err.message) || err), "error");
    }
  }

  // ---------------------------------------------------------------- render
  function matches(r) {
    const needle = view.q.trim().toLowerCase();
    if (needle) {
      const hay = [r.title, authorsOf(r).join(" "), r.container, tagsOf(r).join(" "), r.id].map(str).join("\n").toLowerCase();
      if (!needle.split(/\s+/).every((w) => hay.includes(w))) return false;
    }
    if (view.status !== "all") {
      const s = STATUS_ORDER[r.reading] ? r.reading : "unset";
      if (s !== view.status) return false;
    }
    if (view.tag !== "all" && !tagsOf(r).includes(view.tag)) return false;
    return true;
  }

  function sortKey(r, key) {
    switch (key) {
      case "title":
        return titleOf(r).toLowerCase();
      case "authors":
        return authorsOf(r).join(", ").toLowerCase();
      case "year": {
        const n = Number(r.year);
        return r.year == null || r.year === "" || Number.isNaN(n) ? null : n;
      }
      case "container":
        return str(r.container).toLowerCase();
      case "tags":
        return tagsOf(r).join(", ").toLowerCase();
      case "reading":
        return STATUS_ORDER[r.reading] || null;
      case "rating": {
        const n = Number(r.rating);
        return r.rating == null || r.rating === "" || Number.isNaN(n) ? null : n;
      }
    }
    return null;
  }

  function compare(a, b) {
    const va = sortKey(a, view.sort);
    const vb = sortKey(b, view.sort);
    const ma = va == null || va === "";
    const mb = vb == null || vb === "";
    if (ma !== mb) return ma ? 1 : -1; // missing values last either way
    let c = 0;
    if (!ma) c = typeof va === "number" && typeof vb === "number" ? va - vb : String(va).localeCompare(String(vb));
    if (view.dir === "desc") c = -c;
    return c || titleOf(a).toLowerCase().localeCompare(titleOf(b).toLowerCase()) || a.id.localeCompare(b.id);
  }

  function refreshTagOptions() {
    const all = [...new Set(rows.flatMap(tagsOf))].sort((a, b) => a.localeCompare(b));
    if (view.tag !== "all" && !all.includes(view.tag)) all.push(view.tag);
    tagFilter.replaceChildren(h("option", { value: "all" }, "All"), ...all.map((t) => h("option", { value: t }, t)));
    tagFilter.value = view.tag;
  }

  function cell(label, cls, ...kids) {
    return h("td", { "data-label": label, class: cls }, ...kids);
  }

  function renderRow(r) {
    const title = titleOf(r);
    const safe = uid + "-" + r.id.replace(/[^A-Za-z0-9_-]/g, "_");
    const tr = h("tr", { "data-id": r.id });

    const titleCell = cell("Title", "helia-library-cell-title", h("a", { href: href(r.id) }, title));
    const tags = tagsOf(r);

    const statusSel = select(
      { "aria-label": "Reading status of " + title, disabled: !canPropose, "data-field": "reading" },
      STATUS_LABELS,
      STATUS_ORDER[r.reading] ? r.reading : "",
    );
    statusSel.addEventListener("change", () => edit(r, "reading", statusSel.value || null, "status"));

    const ratingSel = select(
      { "aria-label": "Rating of " + title, disabled: !canPropose, "data-field": "rating" },
      [["", "—"], ["1", "1"], ["2", "2"], ["3", "3"], ["4", "4"], ["5", "5"]],
      r.rating != null && r.rating !== "" ? String(r.rating) : "",
    );
    ratingSel.addEventListener("change", () => edit(r, "rating", ratingSel.value ? Number(ratingSel.value) : null, "rating"));

    const cite = h("button", { type: "button", "data-action": "cite", "aria-label": "Copy citation @" + r.id }, "Cite");
    cite.addEventListener("click", () => copy("@" + r.id, "Copied @" + r.id));
    const bib = h("button", { type: "button", "data-action": "bibtex", "aria-label": "Copy BibTeX for " + title }, "BibTeX");
    bib.addEventListener("click", () => {
      const text = typeof r.bibtex === "string" && r.bibtex.trim() ? r.bibtex : generateBibtex(r);
      copy(text, "Copied BibTeX for @" + r.id);
    });
    const actions = h("div", { class: "helia-library-actions" }, cite, bib);
    const pdf = typeof r.pdf === "string" ? r.pdf : r.pdf && typeof r.pdf.url === "string" ? r.pdf.url : "";
    if (pdf) {
      actions.appendChild(h("a", { href: url(pdf), target: "_blank", rel: "noopener", "data-action": "pdf", "aria-label": "PDF of " + title }, "PDF"));
      actions.appendChild(h("a", { href: url(pdf), download: pdfName(r), "data-action": "download", "aria-label": "Download the PDF of " + title }, "Download"));
    }
    const panelId = safe + "-panel";
    const open = expanded.has(r.id);
    const notesBtn = h("button", { type: "button", "data-action": "notes", "aria-expanded": open ? "true" : "false", "aria-controls": panelId, "aria-label": "Notes and tags for " + title }, "Notes");
    actions.appendChild(notesBtn);

    tr.append(
      titleCell,
      cell("Authors", "helia-library-authors", authorsOf(r).join(", ")),
      cell("Year", null, str(r.year)),
      cell("Container", "helia-library-container", str(r.container)),
      cell("Tags", null, ...tags.map((t) => h("span", { class: "helia-library-tag" }, t))),
      cell("Status", null, statusSel),
      cell("Rating", null, ratingSel),
      cell("Actions", null, actions),
    );

    // Notes + tags panel.
    const panel = h("tr", { class: "helia-library-panel", id: panelId, hidden: !open, "data-panel-for": r.id });
    const td = h("td", { colspan: String(COLUMNS.length + 1) });
    panel.appendChild(td);
    const notes = h("textarea", { id: safe + "-notes", rows: "4", disabled: !canPropose });
    notes.value = drafts.has(r.id) ? drafts.get(r.id) : str(r.notes);
    if (!drafts.has(r.id)) {
      Promise.resolve(local.get("draft:" + r.id, null))
        .then((d) => {
          if (typeof d === "string" && !drafts.has(r.id)) {
            drafts.set(r.id, d);
            notes.value = d;
          }
        })
        .catch(() => {});
    }
    notes.addEventListener("input", () => {
      drafts.set(r.id, notes.value);
      Promise.resolve(local.set("draft:" + r.id, notes.value)).catch(() => {});
    });
    const saveNotes = h("button", { type: "button", "data-action": "save-notes", disabled: !canPropose }, "Save notes");
    saveNotes.addEventListener("click", async () => {
      const value = notes.value;
      if (await edit(r, "notes", value, "notes")) {
        drafts.delete(r.id);
        await Promise.resolve(local.delete("draft:" + r.id)).catch(() => {});
      }
    });
    const tagsInput = h("input", { type: "text", id: safe + "-tags", disabled: !canPropose, autocomplete: "off" });
    tagsInput.value = tags.join(", ");
    const saveTags = h("button", { type: "button", "data-action": "save-tags", disabled: !canPropose }, "Save tags");
    const doSaveTags = () => {
      const value = tagsInput.value.split(",").map((s) => s.trim()).filter(Boolean);
      edit(r, "tags", value, "tags");
    };
    saveTags.addEventListener("click", doSaveTags);
    tagsInput.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        doSaveTags();
      }
    });
    td.append(
      h("label", { for: safe + "-notes" }, "Notes on " + title),
      notes,
      h("div", { class: "helia-library-panel-row" }, saveNotes),
      h("label", { for: safe + "-tags" }, "Tags for " + title + " (comma-separated)"),
      h("div", { class: "helia-library-panel-row" }, tagsInput, saveTags),
    );
    notesBtn.addEventListener("click", () => {
      const now = !expanded.has(r.id);
      if (now) expanded.add(r.id);
      else expanded.delete(r.id);
      panel.hidden = !now;
      notesBtn.setAttribute("aria-expanded", now ? "true" : "false");
      if (now && typeof notes.focus === "function" && !notes.disabled) notes.focus();
    });
    return [tr, panel];
  }

  function render() {
    if (dead) return;
    q.value = view.q;
    statusFilter.value = view.status;
    refreshTagOptions();
    for (const [key, th] of headers) th.setAttribute("aria-sort", key === view.sort ? (view.dir === "asc" ? "ascending" : "descending") : "none");
    const shown = rows.filter(matches).sort(compare);
    tbody.replaceChildren(...shown.flatMap(renderRow));
    count.textContent = shown.length + " of " + rows.length + " reference" + (rows.length === 1 ? "" : "s");
  }

  render();
  Promise.resolve(local.get("view", null))
    .then((saved) => {
      if (dead || !saved || typeof saved !== "object") return;
      for (const k of Object.keys(DEFAULT_VIEW)) if (typeof saved[k] === "string") view[k] = saved[k];
      if (!COLUMNS.some((c) => c.key === view.sort)) view.sort = DEFAULT_VIEW.sort;
      if (view.dir !== "asc" && view.dir !== "desc") view.dir = DEFAULT_VIEW.dir;
      render();
    })
    .catch(() => {});

  return () => {
    dead = true;
    element.replaceChildren();
    element.classList.remove("helia-library");
  };
}
