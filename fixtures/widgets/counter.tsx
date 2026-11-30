// A trivial widget: a button counting clicks, starting at `props.start`.
interface Props {
  start?: number;
  label?: string;
}

function render(button: HTMLButtonElement, label: string, n: number): void {
  button.textContent = `${label}: ${n}`;
}

export default function mount(el: HTMLElement, props: Props, slot: DocumentFragment): () => void {
  let n: number = props.start ?? 0;
  const label = props.label ?? "count";
  const button = el.ownerDocument.createElement("button") as HTMLButtonElement;
  render(button, label, n);
  const onClick = () => render(button, label, ++n);
  if (button.addEventListener) button.addEventListener("click", onClick);
  el.appendChild(button);
  el.appendChild(slot);
  return () => el.removeChild(button);
}
