// A scene script (plain ES module): builds a parse tree for an arithmetic
// expression typed into the scene's text input, with the imperative scene API.
function parse(src) {
  const toks = src.match(/\d+|[a-z]+|[-+*/()]/g) || [];
  let i = 0;
  const peek = () => toks[i];
  const atom = () => {
    const t = toks[i++];
    if (t === "(") { const e = expr(); i++; return e; }
    return { label: t || "?" };
  };
  const term = () => {
    let l = atom();
    while (peek() === "*" || peek() === "/") { const op = toks[i++]; l = { label: op, children: [l, atom()] }; }
    return l;
  };
  const expr = () => {
    let l = term();
    while (peek() === "+" || peek() === "-") { const op = toks[i++]; l = { label: op, children: [l, term()] }; }
    return l;
  };
  return expr();
}

export async function scene(api) {
  let current = null;
  const draw = async () => {
    if (current) api.remove(current);
    const t = api.tree(parse(api.params.src), { at: [0, 1.2], levelGap: 0.7, size: 0.45 });
    current = api.add(t);
    await api.create(current, { duration: 0.8 });
  };
  api.on("input", draw);
  await draw();
}
