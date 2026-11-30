//! Dump every math site of a Forester forest: `tree \t display \t tex \t typst-or-ERR`.
use forester_convert::ir::{C, tex_string};
use std::collections::HashMap;
use std::rc::Rc;

fn walk(cs: &[C], out: &mut Vec<(bool, String)>) {
    for c in cs {
        match c {
            C::Math { display, body, .. } => out.push((*display, tex_string(body))),
            C::Prim(_, b) | C::Xml { body: b, .. } => walk(b, out),
            C::Link { title: Some(t), .. } => walk(t, out),
            C::Subtree { doc, .. } => {
                if let Some(t) = &doc.title {
                    walk(t, out)
                }
                walk(&doc.body, out)
            }
            _ => {}
        }
    }
}

fn main() {
    let src = camino::Utf8PathBuf::from(std::env::args().nth(1).unwrap());
    let only_public = std::env::args().nth(2).as_deref() == Some("public");
    let cfg = forester_convert::read_forester_config(&src);
    let (trees, _) = forester_convert::scan_trees(&src, &cfg).unwrap();
    let sources: HashMap<String, String> =
        trees.iter().map(|t| (t.id.clone(), std::fs::read_to_string(src.join(&t.path)).unwrap())).collect();
    let mut ev = forester_convert::eval::Evaluator::new(Rc::new(sources.clone()));
    let m = forester_convert::MacroTable::new();
    for t in &trees {
        if only_public && !t.dir.as_str().starts_with("public") {
            continue;
        }
        let nodes = forester_convert::syntax::parse(&sources[&t.id]).unwrap();
        let e = ev.eval_tree(&t.id, &nodes);
        let mut out = Vec::new();
        if let Some(ti) = &e.doc.title {
            walk(ti, &mut out)
        }
        walk(&e.doc.body, &mut out);
        for (d, tex) in out {
            let r = forester_convert::math::tex_to_typst_mode(&tex, &m, d);
            let tex1 = tex.replace(['\n', '\t'], " ");
            match r {
                Ok(s) => println!("{}\t{}\t{}\t{}", t.id, d, tex1, s),
                Err(e) => println!("{}\t{}\t{}\tERR {}", t.id, d, tex1, e),
            }
        }
    }
}
