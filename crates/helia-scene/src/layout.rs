//! Automatic layouts for trees (parse trees, derivation trees) and graphs.
//! All coordinates are scene units with y up; node positions are centers.

/// A tree node during layout.
#[derive(Clone, Debug)]
pub struct TNode {
    pub obj: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// Structural path: `r`, `r.0`, `r.0.1`, ...
    pub path: String,
    pub name: Option<String>,
    /// The rule-name label (derivation trees).
    pub rule_obj: Option<usize>,
}

/// An inference bar: (node whose premises it separates, left end, right end).
pub type Bar = (usize, (f64, f64), (f64, f64));
/// A rule label: (node, center, width).
pub type RuleLabel = (usize, (f64, f64), f64);

/// Result of a tree layout.
#[derive(Clone, Debug, Default)]
pub struct TreePos {
    pub nodes: Vec<(f64, f64)>,
    /// Inference bars: (node whose premises it separates, left, right).
    pub bars: Vec<Bar>,
    /// Rule label positions per node: (node, center, width).
    pub rule_labels: Vec<Option<RuleLabel>>,
}

/// A layered tree, root at the top (or bottom with `up`): each subtree is
/// as wide as its children side by side (or its own label), and a parent
/// is centered over its first and last child.
pub fn tidy_tree(nodes: &[TNode], sizes: &[(f64, f64)], level_gap: f64, sibling_gap: f64, up: bool) -> TreePos {
    let n = nodes.len();
    let mut width = vec![0.0; n];
    fn measure(i: usize, nodes: &[TNode], sizes: &[(f64, f64)], sg: f64, width: &mut [f64]) -> f64 {
        let kids: f64 = nodes[i].children.iter().map(|&c| measure(c, nodes, sizes, sg, width)).sum::<f64>()
            + sg * (nodes[i].children.len().saturating_sub(1)) as f64;
        width[i] = sizes[i].0.max(kids);
        width[i]
    }
    if n == 0 {
        return TreePos::default();
    }
    measure(0, nodes, sizes, sibling_gap, &mut width);
    // Level heights.
    let mut depth = vec![0usize; n];
    for i in 0..n {
        if let Some(p) = nodes[i].parent {
            depth[i] = depth[p] + 1;
        }
    }
    let levels = depth.iter().copied().max().unwrap_or(0) + 1;
    let mut lh = vec![0.0f64; levels];
    for i in 0..n {
        lh[depth[i]] = lh[depth[i]].max(sizes[i].1);
    }
    let mut ly = vec![0.0; levels];
    for d in 1..levels {
        ly[d] = ly[d - 1] + lh[d - 1] / 2.0 + level_gap + lh[d] / 2.0;
    }
    let mut pos = vec![(0.0, 0.0); n];
    fn place(i: usize, left: f64, nodes: &[TNode], width: &[f64], sg: f64, pos: &mut [(f64, f64)]) {
        let kids = &nodes[i].children;
        if kids.is_empty() {
            pos[i].0 = left + width[i] / 2.0;
            return;
        }
        let total: f64 = kids.iter().map(|&c| width[c]).sum::<f64>() + sg * (kids.len() - 1) as f64;
        let mut x = left + (width[i] - total) / 2.0;
        for &c in kids {
            place(c, x, nodes, width, sg, pos);
            x += width[c] + sg;
        }
        let first = pos[kids[0]].0;
        let last = pos[*kids.last().expect("child")].0;
        pos[i].0 = (first + last) / 2.0;
    }
    place(0, 0.0, nodes, &width, sibling_gap, &mut pos);
    for i in 0..n {
        pos[i].1 = if up { ly[depth[i]] } else { -ly[depth[i]] };
    }
    TreePos { nodes: pos, bars: vec![], rule_labels: vec![None; n] }
}

/// A natural-deduction (inference-rule) tree: the conclusion at the bottom,
/// premises side by side above a bar, the rule name right of the bar.
pub fn proof_tree(
    nodes: &[TNode],
    sizes: &[(f64, f64)],
    rule_sizes: &[Option<(f64, f64)>],
    gap: f64,
    sibling_gap: f64,
) -> TreePos {
    struct Boxed {
        /// (node, x, y) relative to this subtree's conclusion center.
        pos: Vec<(usize, f64, f64)>,
        bars: Vec<Bar>,
        labels: Vec<(usize, (f64, f64), f64)>,
        left: f64,
        right: f64,
    }
    fn lay(i: usize, nodes: &[TNode], sizes: &[(f64, f64)], rs: &[Option<(f64, f64)>], gap: f64, sg: f64) -> Boxed {
        let (w, h) = sizes[i];
        let mut b = Boxed { pos: vec![(i, 0.0, 0.0)], bars: vec![], labels: vec![], left: -w / 2.0, right: w / 2.0 };
        let kids = &nodes[i].children;
        let rule = rs[i];
        // A rule with no premises (an axiom) still gets a bar.
        let bar_y = h / 2.0 + gap;
        if kids.is_empty() {
            if rule.is_some() {
                let (l, r) = (-w / 2.0, w / 2.0);
                b.bars.push((i, (l, bar_y), (r, bar_y)));
                if let Some((lw, _)) = rule {
                    let lx = r + gap + lw / 2.0;
                    b.labels.push((i, (lx, bar_y), lw));
                    b.right = b.right.max(lx + lw / 2.0);
                }
            }
            return b;
        }
        let subs: Vec<Boxed> = kids.iter().map(|&c| lay(c, nodes, sizes, rs, gap, sg)).collect();
        // Side by side.
        let mut offsets = Vec::new();
        let mut x = 0.0;
        for (k, s) in subs.iter().enumerate() {
            let off = if k == 0 { -s.left } else { x - s.left };
            offsets.push(off);
            x = off + s.right + sg;
        }
        // Span of the premises' conclusions.
        let mut sl = f64::INFINITY;
        let mut sr = f64::NEG_INFINITY;
        for (k, _s) in subs.iter().enumerate() {
            let c = kids[k];
            sl = sl.min(offsets[k] - sizes[c].0 / 2.0);
            sr = sr.max(offsets[k] + sizes[c].0 / 2.0);
        }
        let shift = -(sl + sr) / 2.0;
        let (bl, br) = ((sl + shift).min(-w / 2.0), (sr + shift).max(w / 2.0));
        b.bars.push((i, (bl, bar_y), (br, bar_y)));
        b.left = b.left.min(bl);
        b.right = b.right.max(br);
        if let Some((lw, _)) = rule {
            let lx = br + gap + lw / 2.0;
            b.labels.push((i, (lx, bar_y), lw));
            b.right = b.right.max(lx + lw / 2.0);
        }
        for (k, s) in subs.into_iter().enumerate() {
            let c = kids[k];
            let dy = bar_y + gap + sizes[c].1 / 2.0;
            let dx = offsets[k] + shift;
            for (n, px, py) in s.pos {
                b.pos.push((n, px + dx, py + dy));
            }
            for (n, a, c2) in s.bars {
                b.bars.push((n, (a.0 + dx, a.1 + dy), (c2.0 + dx, c2.1 + dy)));
            }
            for (n, p, lw) in s.labels {
                b.labels.push((n, (p.0 + dx, p.1 + dy), lw));
            }
            b.left = b.left.min(s.left + dx);
            b.right = b.right.max(s.right + dx);
        }
        b
    }
    if nodes.is_empty() {
        return TreePos::default();
    }
    let b = lay(0, nodes, sizes, rule_sizes, gap, sibling_gap);
    let mut out = TreePos { nodes: vec![(0.0, 0.0); nodes.len()], bars: b.bars, rule_labels: vec![None; nodes.len()] };
    for (n, x, y) in b.pos {
        out.nodes[n] = (x, y);
    }
    for (n, p, w) in b.labels {
        out.rule_labels[n] = Some((n, p, w));
    }
    out
}

/// Shorten the segment between two box centers so it starts and ends at
/// the boxes' borders (plus `pad`).
pub fn trim_segment(
    a: (f64, f64),
    b: (f64, f64),
    sa: (f64, f64),
    sb: (f64, f64),
    pad: f64,
) -> ((f64, f64), (f64, f64)) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        return (a, b);
    }
    // Distance from a box center to its border along the direction.
    let border = |s: (f64, f64)| -> f64 {
        let (hw, hh) = (s.0 / 2.0 + pad, s.1 / 2.0 + pad);
        let tx = if dx.abs() > 1e-12 { hw / (dx.abs() / len) } else { f64::INFINITY };
        let ty = if dy.abs() > 1e-12 { hh / (dy.abs() / len) } else { f64::INFINITY };
        tx.min(ty)
    };
    let (ta, tb) = (border(sa), border(sb));
    if ta + tb >= len {
        return (a, b);
    }
    let (ux, uy) = (dx / len, dy / len);
    ((a.0 + ux * ta, a.1 + uy * ta), (b.0 - ux * tb, b.1 - uy * tb))
}

pub fn circle_layout(n: usize, w: f64, h: f64) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let a = std::f64::consts::FRAC_PI_2 - std::f64::consts::TAU * i as f64 / n.max(1) as f64;
            (w / 2.0 * a.cos(), h / 2.0 * a.sin())
        })
        .collect()
}

pub fn grid_layout(n: usize, w: f64, h: f64) -> Vec<(f64, f64)> {
    let cols = (n as f64).sqrt().ceil().max(1.0) as usize;
    let rows = n.div_ceil(cols).max(1);
    (0..n)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            let x = if cols > 1 { -w / 2.0 + w * c as f64 / (cols - 1) as f64 } else { 0.0 };
            let y = if rows > 1 { h / 2.0 - h * r as f64 / (rows - 1) as f64 } else { 0.0 };
            (x, y)
        })
        .collect()
}

/// Layers by longest path from the sources; nodes of a layer spread evenly
/// in insertion order; first layer at the top.
pub fn layered_layout(n: usize, edges: &[(usize, usize)], w: f64, h: f64) -> Vec<(f64, f64)> {
    let mut layer = vec![0usize; n];
    // Relax (bounded by n rounds, so cycles terminate).
    for _ in 0..n {
        let mut changed = false;
        for &(a, b) in edges {
            if a != b && layer[b] < layer[a] + 1 && layer[a] + 1 < n {
                layer[b] = layer[a] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let nl = layer.iter().copied().max().unwrap_or(0) + 1;
    let mut rows: Vec<Vec<usize>> = vec![vec![]; nl];
    for i in 0..n {
        rows[layer[i]].push(i);
    }
    let mut pos = vec![(0.0, 0.0); n];
    for (l, row) in rows.iter().enumerate() {
        let y = if nl > 1 { h / 2.0 - h * l as f64 / (nl - 1) as f64 } else { 0.0 };
        for (k, &i) in row.iter().enumerate() {
            let x = if row.len() > 1 { -w / 2.0 + w * k as f64 / (row.len() - 1) as f64 } else { 0.0 };
            pos[i] = (x, y);
        }
    }
    pos
}
