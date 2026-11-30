export default function mount(el, props, slot) {
  let n = props.start ?? 0;
  const b = document.createElement("button");
  const show = () => { b.textContent = `count: ${n}`; };
  b.addEventListener("click", () => { n += 1; show(); });
  show();
  el.replaceChildren(b);
}
