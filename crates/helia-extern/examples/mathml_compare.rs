//! Compare the SVG and MathML math paths on the equations of some projects.
//!
//! `cargo run --release -p helia-extern --example mathml_compare -- MODE DIR...`
//! with MODE `svg`, `mathml` or `report`. Each mode runs in a fresh process
//! (typst's memoization is process-wide) and times a cold and a warm pass.

use std::time::Instant;

use helia_extern::{TypstOpts, TypstWorld};
use typst_syntax::ast::AstNode;
use typst_syntax::{SyntaxKind, SyntaxNode, ast};

fn collect(dir: &std::path::Path, out: &mut Vec<(String, bool, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect(&p, out);
        } else if matches!(p.extension().and_then(|e| e.to_str()), Some("hel" | "fx")) {
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            let root = typst_syntax::parse(&text);
            walk(&root, &p.display().to_string(), out);
        } else if p.file_name().is_some_and(|n| n == "math-corpus.txt") {
            for l in std::fs::read_to_string(&p).unwrap().lines() {
                if l.trim().is_empty() || l.starts_with('#') {
                    continue;
                }
                match l.strip_prefix("block:") {
                    Some(b) => out.push((b.to_string(), true, "corpus".into())),
                    None => out.push((l.to_string(), false, "corpus".into())),
                }
            }
        } else if p.file_name().is_some_and(|n| n == "math-corpus.tsv") {
            for l in std::fs::read_to_string(&p).unwrap().lines() {
                if l.starts_with('#') {
                    continue;
                }
                if let Some((_, t)) = l.split_once('\t')
                    && !t.starts_with('!')
                {
                    out.push((t.to_string(), false, "texmath".into()));
                }
            }
        }
    }
}

fn walk(node: &SyntaxNode, file: &str, out: &mut Vec<(String, bool, String)>) {
    if node.kind() == SyntaxKind::Equation
        && let Some(eq) = node.cast::<ast::Equation>()
    {
        out.push((eq.body().to_untyped().full_text().to_string(), eq.block(), file.to_string()));
        return;
    }
    for c in node.children() {
        walk(c, file, out);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args[0].clone();
    let mut eqs = Vec::new();
    for d in &args[1..] {
        collect(std::path::Path::new(d), &mut eqs);
    }
    let mut seen = std::collections::HashSet::new();
    eqs.retain(|(s, b, _)| seen.insert((s.clone(), *b)));
    let t0 = Instant::now();
    let w = TypstWorld::new(TypstOpts::default().with_system_package_dirs());
    let t_world = t0.elapsed();
    match mode.as_str() {
        "css" => println!("{}", w.mathml_css().unwrap()),
        "svg" | "mathml" => {
            let run = |pass: &str| {
                let t = Instant::now();
                let (mut bytes, mut ok, mut max) = (0usize, 0usize, 0f64);
                for (s, b, _) in &eqs {
                    let t1 = Instant::now();
                    let r = if mode == "svg" {
                        w.render_math_uncached(s, *b).ok()
                    } else {
                        w.render_mathml_uncached(s, *b).ok()
                    };
                    max = max.max(t1.elapsed().as_secs_f64());
                    if let Some(r) = r {
                        bytes += r.len();
                        ok += 1;
                    }
                }
                let el = t.elapsed().as_secs_f64();
                println!(
                    "{mode} {pass}: {} eqs, {ok} ok, total {:.1} ms, mean {:.3} ms, max {:.1} ms, bytes {bytes} (mean {})",
                    eqs.len(),
                    el * 1e3,
                    el * 1e3 / eqs.len() as f64,
                    max * 1e3,
                    bytes / ok.max(1)
                );
            };
            println!("world init {:.1} ms", t_world.as_secs_f64() * 1e3);
            run("cold");
            run("warm");
        }
        _ => {
            let (mut n_ok, mut n_fb, mut n_err) = (0, 0, 0);
            for (s, b, f) in &eqs {
                let svg = w.render_math_uncached(s, *b);
                match (w.render_mathml_uncached(s, *b), svg) {
                    (_, Err(e)) => {
                        n_err += 1;
                        println!("ERROR [{f}] {s:?}\n    -> {}", e.message);
                    }
                    (Ok(m), Ok(_)) => {
                        n_ok += 1;
                        if std::env::var_os("DUMP").is_some() {
                            println!("OK {s:?}\n    {m}");
                        }
                    }
                    (Err(why), Ok(_)) => {
                        n_fb += 1;
                        println!(
                            "FALLBACK [{f}] block={b} {:?}\n    -> {why}",
                            s.chars().take(100).collect::<String>()
                        );
                    }
                }
            }
            println!("{} equations: {n_ok} MathML, {n_fb} SVG fallback, {n_err} errors in both", eqs.len());
        }
    }
}
