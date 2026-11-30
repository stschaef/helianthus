// The helia sync web app: the project's Loro document in the browser,
// synced over the server's WebSocket (crates/helia-sync/src/proto.rs), with
// an entry list, a CodeMirror editor bound to each entry's text, new
// entries, and photo upload into inbox/.

import { LoroDoc, VersionVector } from "loro-crdt/base64";
import { EditorState, Annotation } from "@codemirror/state";
import { EditorView, keymap, lineNumbers, drawSelection } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { blake3 } from "@noble/hashes/blake3.js";

const PROTOCOL = 1;
const UPDATES = 1;
const BLOB = 2;
const remote = Annotation.define();

const $ = (sel) => document.querySelector(sel);
const store = {
  get(k) {
    try {
      return localStorage.getItem("helia-sync." + k);
    } catch {
      return null;
    }
  },
  set(k, v) {
    try {
      localStorage.setItem("helia-sync." + k, v);
    } catch {}
  },
};

// The snapshot is cached in IndexedDB so opening the app sends only what
// changed since; the server holds the real copy.
const idb = {
  open() {
    return new Promise((ok, err) => {
      const r = indexedDB.open("helia-sync", 1);
      r.onupgradeneeded = () => r.result.createObjectStore("kv");
      r.onsuccess = () => ok(r.result);
      r.onerror = () => err(r.error);
    });
  },
  async get(k) {
    try {
      const db = await idb.open();
      return await new Promise((ok) => {
        const r = db.transaction("kv").objectStore("kv").get(k);
        r.onsuccess = () => ok(r.result);
        r.onerror = () => ok(undefined);
      });
    } catch {
      return undefined;
    }
  },
  async put(k, v) {
    try {
      const db = await idb.open();
      db.transaction("kv", "readwrite").objectStore("kv").put(v, k);
    } catch {}
  },
};

const b64 = {
  enc(u8) {
    let s = "";
    for (const b of u8) s += String.fromCharCode(b);
    return btoa(s);
  },
  dec(s) {
    const bin = atob(s);
    const u8 = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
    return u8;
  },
};
const hex = (u8) => Array.from(u8, (b) => b.toString(16).padStart(2, "0")).join("");

// The document model, as in crates/helia-sync/src/doc.rs.
const keyFor = (path) => {
  if (path.endsWith(".hel")) {
    const stem = path.slice(0, -4).split("/").pop();
    return "e:" + stem;
  }
  return "p:" + path;
};
const textName = (key) => "t:" + key.replace(/%/g, "%25").replace(/\//g, "%2F").replace(/\0/g, "%00");
const decodeEntry = (s) => {
  if (typeof s !== "string") return null;
  if (s.startsWith("T\t")) return { kind: "text", path: s.slice(2) };
  if (s.startsWith("B\t")) {
    const [, hash, size, ...rest] = s.split("\t");
    return { kind: "blob", path: rest.join("\t"), hash, size: Number(size) };
  }
  return null;
};
const safePath = (p) =>
  p.length > 0 && !p.startsWith("/") && !p.includes("\\") && p.split("/").every((c) => c && c !== "." && c !== "..");

let doc = new LoroDoc();
let ws = null;
let connected = false;
let rpcId = 0;
const pending = new Map();
let site = null;
let deployTargets = [];
let current = null; // { key, path, view, unsub }
let onWelcome = () => {};

function status(text, ok) {
  const el = $("#status");
  el.textContent = text;
  el.dataset.ok = ok ? "1" : "0";
}

function tree() {
  const out = [];
  const t = doc.getMap("tree").toJSON();
  for (const [key, v] of Object.entries(t)) {
    const e = decodeEntry(v);
    if (e) out.push({ key, ...e });
  }
  out.sort((a, b) => a.path.localeCompare(b.path));
  return out;
}

function titleOf(key) {
  const s = doc.getText(textName(key)).toString().slice(0, 600);
  const m = s.match(/title:\s*\[([^\]\n]*)\]/);
  return m ? m[1] : null;
}

function nameDevice() {
  const peers = doc.getMap("peers");
  const name = "web:" + (store.get("device") || "browser");
  if (peers.get(doc.peerIdStr) !== name) peers.set(doc.peerIdStr, name);
}

let saveTimer = null;
function scheduleSave() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => idb.put("snapshot", doc.export({ mode: "snapshot" })), 1500);
}

function send(bytes) {
  if (ws && connected) ws.send(bytes);
}

function frame(tag, ...parts) {
  const len = 1 + parts.reduce((n, p) => n + p.length, 0);
  const out = new Uint8Array(len);
  out[0] = tag;
  let i = 1;
  for (const p of parts) {
    out.set(p, i);
    i += p.length;
  }
  return out;
}

function rpc(method, params = {}) {
  return new Promise((ok, err) => {
    if (!connected) return err(new Error("not connected"));
    const id = ++rpcId;
    pending.set(id, { ok, err });
    ws.send(JSON.stringify({ t: "rpc", id, method, params }));
  });
}

function connect() {
  const url = location.origin.replace(/^http/, "ws") + "/sync";
  ws = new WebSocket(url);
  ws.binaryType = "arraybuffer";
  status("connecting", false);
  ws.onopen = () => {
    const hello = {
      t: "hello",
      proto: PROTOCOL,
      device: store.get("device") || "browser",
      vv: b64.enc(doc.oplogVersion().encode()),
      rpc: false,
    };
    const token = store.get("token");
    if (token) hello.token = token;
    ws.send(JSON.stringify(hello));
  };
  ws.onmessage = async (ev) => {
    if (typeof ev.data === "string") {
      const m = JSON.parse(ev.data);
      if (m.t === "welcome") {
        connected = true;
        status(tree().length ? "in sync" : "downloading the notes", tree().length > 0);
        const theirs = VersionVector.decode(b64.dec(m.vv));
        const mine = doc.export({ mode: "update", from: theirs });
        if (mine.length) send(frame(UPDATES, mine));
        onWelcome();
        try {
          const s = await rpc("status");
          site = s.site || null;
          deployTargets = store.get("token") ? s.deploy || [] : [];
          renderMenu();
        } catch {}
      } else if (m.t === "rpc-result") {
        const p = pending.get(m.id);
        pending.delete(m.id);
        if (p) (m.ok ? p.ok : p.err)(m.ok ? m.result : new Error(m.result));
      } else if (m.t === "error") {
        status(m.message, false);
      }
      return;
    }
    const b = new Uint8Array(ev.data);
    if (b[0] === UPDATES) {
      doc.import(b.subarray(1));
      status("in sync", true);
      scheduleSave();
      if (!current) renderList();
    }
  };
  ws.onclose = () => {
    connected = false;
    status("offline; edits are kept and sent on reconnect", false);
    for (const p of pending.values()) p.err(new Error("disconnected"));
    pending.clear();
    setTimeout(connect, 3000);
  };
}

function renderList() {
  const q = $("#search").value.trim().toLowerCase();
  const list = $("#list");
  const rows = [];
  for (const e of tree()) {
    if (e.kind !== "text") continue;
    const title = e.path.endsWith(".hel") ? titleOf(e.key) : null;
    const hay = (e.path + " " + (title || "")).toLowerCase();
    if (q && !hay.includes(q)) continue;
    rows.push({ ...e, title });
    if (rows.length >= 300) break;
  }
  list.replaceChildren(
    ...rows.map((r) => {
      const li = document.createElement("li");
      const btn = document.createElement("button");
      const t = document.createElement("span");
      t.className = "title";
      t.textContent = r.title || r.path.split("/").pop();
      const p = document.createElement("span");
      p.className = "path";
      p.textContent = r.path;
      btn.append(t, p);
      btn.onclick = () => openEntry(r.key, r.path);
      li.append(btn);
      return li;
    }),
  );
}

// Apply a Loro text delta to the editor.
function applyDelta(view, delta) {
  const changes = [];
  let pos = 0;
  for (const d of delta) {
    if (d.retain !== undefined) pos += d.retain;
    else if (d.insert !== undefined) {
      changes.push({ from: pos, insert: d.insert });
    } else if (d.delete !== undefined) {
      changes.push({ from: pos, to: pos + d.delete });
      pos += d.delete;
    }
  }
  view.dispatch({ changes, annotations: remote.of(true) });
}

function openEntry(key, path) {
  closeEntry();
  const text = doc.getText(textName(key));
  const view = new EditorView({
    parent: $("#editor"),
    state: EditorState.create({
      doc: text.toString(),
      extensions: [
        lineNumbers(),
        drawSelection(),
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap]),
        EditorView.lineWrapping,
        EditorView.cspNonce.of(document.querySelector('meta[name="csp-nonce"]')?.content || ""),
        EditorView.updateListener.of((u) => {
          if (!u.docChanged || u.transactions.some((t) => t.annotation(remote))) return;
          let shift = 0;
          u.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
            const at = fromA + shift;
            if (toA > fromA) text.delete(at, toA - fromA);
            const s = inserted.toString();
            if (s) text.insert(at, s);
            shift += s.length - (toA - fromA);
          });
          nameDevice();
          doc.commit({ origin: "editor" });
        }),
      ],
    }),
  });
  const unsub = text.subscribe((e) => {
    if (e.by === "local") return;
    for (const ev of e.events) {
      if (ev.diff.type === "text") applyDelta(view, ev.diff.diff);
    }
    if (view.state.doc.toString() !== text.toString()) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text.toString() },
        annotations: remote.of(true),
      });
    }
  });
  current = { key, path, view, unsub };
  $("#entry-path").textContent = path;
  const id = path.endsWith(".hel") ? path.slice(0, -4).split("/").pop() : null;
  const preview = $("#preview");
  if (site && id) {
    preview.href = site.replace(/\/$/, "") + "/" + encodeURIComponent(id) + ".html";
    preview.hidden = false;
  } else preview.hidden = true;
  document.body.dataset.view = "editor";
  history_push("editor");
}

function closeEntry() {
  if (!current) return;
  current.unsub();
  current.view.destroy();
  current = null;
}

function history_push(v) {
  if (window.history.state?.v !== v) window.history.pushState({ v }, "");
}

function showList() {
  closeEntry();
  document.body.dataset.view = "list";
  renderList();
}

window.addEventListener("popstate", () => showList());

function today() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

function newEntry() {
  const path = prompt("Path of the new entry", "entries/transcriptions/" + today() + "-.hel");
  if (!path) return;
  if (!safePath(path)) return alert("Not a path in the project: " + path);
  const key = keyFor(path);
  const existing = decodeEntry(doc.getMap("tree").get(key));
  if (existing) return openEntry(key, existing.path);
  const text = doc.getText(textName(key));
  const skeleton = `#helia.meta(\n  title: [],\n  date: "${today()}",\n)\n\n`;
  const old = text.toString();
  if (old) text.delete(0, old.length);
  text.insert(0, skeleton);
  doc.getMap("tree").set(key, "T\t" + path);
  nameDevice();
  doc.commit({ origin: "new" });
  openEntry(key, path);
}

// Photos are drawn into a canvas and re-encoded, which drops their
// metadata (location, camera); other files go up as they are.
async function prepare(file) {
  if (!file.type.startsWith("image/")) {
    return { bytes: new Uint8Array(await file.arrayBuffer()), name: file.name };
  }
  const img = await createImageBitmap(file);
  const scale = Math.min(1, 2400 / Math.max(img.width, img.height));
  const c = document.createElement("canvas");
  c.width = Math.round(img.width * scale);
  c.height = Math.round(img.height * scale);
  c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
  const blob = await new Promise((ok) => c.toBlob(ok, "image/jpeg", 0.88));
  const base = file.name.replace(/\.[^.]*$/, "") || "photo";
  return { bytes: new Uint8Array(await blob.arrayBuffer()), name: base + ".jpg" };
}

async function upload(files) {
  if (!connected) return alert("Uploads need a connection to the server.");
  for (const f of files) {
    const { bytes, name } = await prepare(f);
    const clean = name.toLowerCase().replace(/[^a-z0-9._-]+/g, "-");
    const path = `inbox/${today()}-${clean}`;
    const hash = hex(blake3(bytes));
    send(frame(BLOB, new TextEncoder().encode(hash), bytes));
    doc.getMap("tree").set(keyFor(path), `B\t${hash}\t${bytes.length}\t${path}`);
    nameDevice();
    doc.commit({ origin: "upload" });
    status(`uploaded ${path}`, true);
  }
}

function renderMenu() {
  const m = $("#deploy");
  m.replaceChildren();
  m.hidden = deployTargets.length === 0;
  for (const t of deployTargets) {
    const b = document.createElement("button");
    b.textContent = "Deploy " + t;
    b.onclick = () => deploy(t);
    m.append(b);
  }
}

async function deploy(target) {
  const out = $("#output");
  out.hidden = false;
  out.textContent = `Dry run of ${target}...`;
  try {
    const dry = await rpc("deploy", { target, "dry-run": true });
    out.textContent = dry.output;
    if (!dry.ok) return;
    if (!confirm(`The dry run of ${target} passed. Deploy it?`)) return;
    out.textContent = `Deploying ${target}...`;
    const r = await rpc("deploy", { target, "dry-run": false });
    out.textContent = r.output + (r.ok ? "\nDeployed." : "\nThe deploy failed.");
  } catch (e) {
    out.textContent = String(e.message || e);
  }
}

function settings() {
  const device = prompt("Name of this device (shown in history)", store.get("device") || "phone");
  if (device) store.set("device", device.replace(/[^A-Za-z0-9-]/g, "").slice(0, 32));
  const token = prompt(
    "Device token, for deploying and history (from `helia sync device add` on the server); leave empty to skip",
    "",
  );
  if (token) store.set("token", token.trim());
  if (ws) ws.close();
}

async function main() {
  const snap = await idb.get("snapshot");
  if (snap) {
    try {
      doc.import(snap);
    } catch {
      doc = new LoroDoc();
    }
  }
  // Typing commits per keystroke; the server gets one update per pause.
  let sentVV = doc.oplogVersion();
  let flushTimer = null;
  const flush = () => {
    flushTimer = null;
    if (!connected) return;
    const u = doc.export({ mode: "update", from: sentVV });
    sentVV = doc.oplogVersion();
    if (u.length) send(frame(UPDATES, u));
  };
  doc.subscribeLocalUpdates(() => {
    if (!flushTimer) flushTimer = setTimeout(flush, 200);
    scheduleSave();
  });
  onWelcome = () => {
    sentVV = doc.oplogVersion();
  };
  $("#search").addEventListener("input", renderList);
  $("#new").onclick = newEntry;
  $("#back").onclick = () => window.history.back();
  $("#settings").onclick = settings;
  $("#upload-input").onchange = (e) => upload(e.target.files);
  window.history.replaceState({ v: "list" }, "");
  showList();
  connect();
}

main();
