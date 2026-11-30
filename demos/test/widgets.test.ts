// Mount the STLC and LL(1) widgets in the helia-widgets DOM shim and drive
// them through their tabs and steppers (smoke tests of the UI code).
import { test } from "node:test";
import assert from "node:assert/strict";

import { installDom } from "./dom";
// @ts-ignore: plain JS module shared with helia-widgets' tests
import { Event, settle, typeInto } from "../../crates/helia-widgets/tests/dom_shim.mjs";

const text = (n: any): string => (n.textContent ?? "") + (n._html ?? "") + (n.childNodes ?? []).map((c: any) => (c._html ?? "")).join("");
const allText = (n: any): string => {
  let s = n._html ?? "";
  if (n.nodeType === 3) s += n.textContent;
  for (const c of n.childNodes ?? []) s += allText(c);
  return s;
};
const buttons = (root: any) => root.querySelectorAll("button");
const byText = (root: any, t: string) => buttons(root).find((b: any) => b.textContent.includes(t));

test("STLC widget mounts, switches tabs and steps", async () => {
  const doc = installDom();
  const { default: mount } = await import("../src/stlc/index");
  const el = doc.createElement("div");
  doc.body.appendChild(el);
  const unmount = mount(el, { term: "(\\x:Nat. \\f:Nat->Nat. f x) 3 succ" });
  assert.match(allText(el), /Well typed/);
  assert.match(allText(el), /T-App/);
  // step through the derivation
  byText(el, "|◀").click();
  assert.match(allText(el), /Start from the goal/);
  byText(el, "▶").click();
  assert.match(allText(el), /Open T-App/);
  // evaluation tab
  byText(el, "Evaluation").click();
  assert.match(allText(el), /3 steps to a normal form/);
  byText(el, "▶|").click();
  assert.match(allText(el), /A value: evaluation is finished, with type Nat/);
  byText(el, "Call-by-name").click();
  assert.match(allText(el), /steps? to a normal form/);
  // syntax tree tab renders an svg
  byText(el, "Syntax tree").click();
  assert.ok(el.querySelector("svg"));
  // a type error
  const ta = el.querySelector("textarea");
  typeInto(ta, "(\\x:Nat. x) true");
  byText(el, "Typing derivation").click();
  assert.match(allText(el), /type error/);
  assert.match(allText(el), /argument has type Bool, expected Nat/);
  // a syntax error
  typeInto(ta, "(\\x:Nat. x");
  assert.match(allText(el), /Syntax error/);
  if (typeof unmount === "function") unmount();
  await settle();
});

test("LL(1) widget mounts and runs every preset", async () => {
  const doc = installDom();
  const { default: mount } = await import("../src/ll1/index");
  const { PRESETS } = await import("../src/ll1/grammar");
  const el = doc.createElement("div");
  doc.body.appendChild(el);
  mount(el, { preset: 0 });
  assert.match(allText(el), /LL\(1\): every table cell/);
  assert.match(allText(el), /Fixpoint after/);
  byText(el, "FOLLOW").click();
  byText(el, "|◀").click();
  assert.match(allText(el), /showing 1 of/);
  byText(el, "2. Parse table").click();
  assert.ok(el.querySelector("table"));
  byText(el, "3. Parse").click();
  byText(el, "▶|").click();
  assert.match(allText(el), /Accept/);
  const sel = el.querySelector("select");
  for (let i = 0; i < PRESETS.length; i++) {
    sel.value = String(i);
    sel.dispatchEvent(new Event("change"));
    byText(el, "▶|").click();
    const t = allText(el);
    if (i >= 2) assert.match(t, /Not LL\(1\)/);
    else assert.match(t, /Accept/);
  }
  // an input error
  sel.value = "0";
  sel.dispatchEvent(new Event("change"));
  const input = el.querySelector("input");
  typeInto(input, "id + * id");
  byText(el, "▶|").click();
  assert.match(allText(el), /not in the language/);
  void text;
});
