fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lines: Vec<String> = if args.first().map(String::as_str) == Some("-") {
        std::io::read_to_string(std::io::stdin()).unwrap().lines().map(str::to_string).collect()
    } else {
        args
    };
    for a in lines {
        match helia_export::math::typst_to_tex(&a) {
            Ok(t) => println!(
                "{a}\t{}{}",
                t.tex,
                if t.raw_chars.is_empty() { String::new() } else { format!("  RAW {:?}", t.raw_chars) }
            ),
            Err(e) => println!("{a}\tERR {e}"),
        }
    }
}
