//! Embeds the base library (entries and `rules.dl`) and sets the wasm stack
//! size.
use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let base = manifest.join("../../base");
    let entries = base.join("entries");
    println!("cargo:rerun-if-changed={}", entries.display());
    println!("cargo:rerun-if-changed={}", base.join("rules.dl").display());
    let mut names: Vec<String> = std::fs::read_dir(&entries)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let p = e.path();
                    (p.extension().is_some_and(|x| x == "hel"))
                        .then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut out = String::from(
        "/// `(id, source)` of every base library entry.\npub static BASE_ENTRIES: &[(&str, &str)] = &[\n",
    );
    for n in &names {
        let p = entries.join(format!("{n}.hel"));
        println!("cargo:rerun-if-changed={}", p.display());
        writeln!(out, "    (\"@base/{n}\", include_str!({:?})),", p.canonicalize().unwrap().display().to_string())
            .unwrap();
    }
    out.push_str("];\n");
    let rules = base.join("rules.dl").canonicalize().unwrap();
    writeln!(
        out,
        "/// `base/rules.dl`.\npub static BASE_RULES: &str = include_str!({:?});",
        rules.display().to_string()
    )
    .unwrap();
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("base.rs");
    std::fs::write(dest, out).unwrap();

    // The evaluator recurses; give the wasm module an 8 MiB shadow stack
    // (the default is 1 MiB). `helia_elab`'s depth limit is sized for this.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=8388608");
    }
}
