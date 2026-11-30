// DOM shim setup shared by the widget tests.
// @ts-ignore: plain JS module shared with helia-widgets' tests
import { Event, makeDocument, settle, typeInto } from "../../crates/helia-widgets/tests/dom_shim.mjs";

export function installDom() {
  const doc = makeDocument("https://example.net/demos/stlc.html");
  const g = globalThis as any;
  g.document = doc;
  g.window = g;
  g.Event = Event;
  g.location = new URL(doc.baseURI);
  g.matchMedia = () => ({ matches: false });
  g.getComputedStyle = () => ({ paddingLeft: "0", paddingTop: "0" });
  g.CSS = { escape: (s: string) => s };
  // The shim has no HTML parser: keep innerHTML as an opaque string.
  const proto = Object.getPrototypeOf(doc.createElement("div"));
  if (!Object.getOwnPropertyDescriptor(proto, "innerHTML")) {
    Object.defineProperty(proto, "innerHTML", {
      get() {
        return this._html ?? "";
      },
      set(v: string) {
        this.replaceChildren();
        this._html = String(v);
      },
    });
  }
  return doc;
}

