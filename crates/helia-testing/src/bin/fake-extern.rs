//! Deterministic fake extern for tests.
//!
//! Reads stdin and writes output derived from `blake3(stdin)`. Behaviour is
//! chosen by the first argument:
//!
//! - `svg` (default): `<svg xmlns=".." data-hash="HEX"><text>LEN</text></svg>`
//! - `text`: `HEX`
//! - `json`: `{"hash":"HEX","len":LEN,"stdin":"..."}`
//! - `html`: `<div data-hash="HEX">..stdin..</div>`
//! - `fail`: writes `boom` to stderr and exits 3
//! - `sleep:MS`: sleeps MS milliseconds, then behaves like `svg`
//! - `garbage`: writes invalid UTF-8 / non-SVG bytes
//! - `read:PATH`: tries to read PATH and prints its contents (sandbox tests)
//! - `png`: writes a tiny valid PNG
//!
//! If `FAKE_EXTERN_LOG` is set, appends one line per invocation to that file,
//! so tests can count process spawns.

use std::io::{Read, Write};

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "svg".into());
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let hash = blake3::hash(&input).to_hex().to_string();
    if let Ok(log) = std::env::var("FAKE_EXTERN_LOG") {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
        writeln!(f, "{mode} {hash}").unwrap();
    }
    let text = String::from_utf8_lossy(&input);
    let mut out = std::io::stdout();
    let svg = |out: &mut std::io::Stdout| {
        write!(out, "<svg xmlns=\"http://www.w3.org/2000/svg\" data-hash=\"{hash}\"><text>{}</text></svg>", input.len())
            .unwrap()
    };
    match mode.as_str() {
        "text" => write!(out, "{hash}").unwrap(),
        "json" => {
            let esc = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            write!(out, "{{\"hash\":\"{hash}\",\"len\":{},\"stdin\":\"{esc}\"}}", input.len()).unwrap()
        }
        "html" => write!(out, "<div data-hash=\"{hash}\">{text}</div>").unwrap(),
        "fail" => {
            eprintln!("boom");
            std::process::exit(3)
        }
        "garbage" => out.write_all(&[0xff, 0xfe, b'n', b'o', b't', 0x00]).unwrap(),
        "png" => out
            .write_all(&[
                0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0,
                0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c,
                0x63, 0, 1, 0, 0, 5, 0, 1, 0x0d, 0x0a, 0x2d, 0xb4, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42,
                0x60, 0x82,
            ])
            .unwrap(),
        m if m.starts_with("sleep:") => {
            let ms: u64 = m[6..].parse().unwrap_or(1000);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            svg(&mut out)
        }
        m if m.starts_with("read:") => match std::fs::read_to_string(&m[5..]) {
            Ok(s) => write!(out, "{s}").unwrap(),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(4)
            }
        },
        _ => svg(&mut out),
    }
}
