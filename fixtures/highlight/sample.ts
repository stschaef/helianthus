interface Props { size: number; label?: string }

export default function mount(el: HTMLElement, props: Props): void {
  const n: number = props.size ?? 10;
  el.textContent = `size ${n}`; // template
  for (let i = 0; i < n; i++) console.log(i);
}

type Pair<A, B> = [A, B];
enum Color { Red = "red", Green = "green" }
