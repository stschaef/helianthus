// The `counter` widget (declared in min-0006): a count and a +1 button.
// Contract (crates/helia-widgets/README.md): default-export mount(el, props, slot).
// Styled inline with the theme's tokens so it works in a shadow root too.
export default function mount(el, props, slot) {
  let n = Number(props.start ?? 0);
  const wrap = document.createElement("span");
  wrap.className = "helia-counter";
  wrap.style.cssText = "display:inline-flex;align-items:center;gap:0.55em;vertical-align:middle";
  const out = document.createElement("output");
  out.style.cssText = "font-weight:700;font-variant-numeric:tabular-nums;min-width:2ch;text-align:right";
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = "+1";
  b.style.cssText =
    "font:inherit;font-size:0.9em;font-weight:600;line-height:1.2;padding:0.3em 1em;" +
    "border-radius:999px;border:1px solid var(--helia-accent,#1f5f8b);" +
    "background:var(--helia-accent,#1f5f8b);color:var(--helia-bg,#fff);cursor:pointer;touch-action:manipulation";
  const render = () => {
    out.textContent = String(n);
    b.setAttribute("aria-label", "Add one (count is " + n + ")");
  };
  b.onclick = () => {
    n += 1;
    render();
  };
  wrap.append(out, b);
  render();
  el.replaceChildren(wrap);
  return () => {
    b.onclick = null;
  };
}
