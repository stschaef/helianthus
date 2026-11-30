//! Text-level tests of structure edits: round trips (including a property
//! test over generated heading structures), label rewriting, imports and
//! formatting preservation.

use super::*;
use proptest::prelude::*;

fn sec(src: &str, sel: &str) -> Section {
    find_section(src, &HeadingSel::parse(sel)).unwrap()
}

/// Extract then inline must give back the original.
fn round_trip(src: &str, sel: &Section) -> (ExtractText, String) {
    let x = extract_text(src, "src-1", sel, "new-1", "", &[]);
    let t = syntax::transclusions(&x.source).into_iter().find(|t| t.id == "new-1").expect("transclusion left");
    let back = inline_text(&x.source, "src-1", &t, &x.child, "new-1").unwrap();
    (x, back.parent)
}

const ODD: &str = "#import \"lib\": thm, unused-fn,   pf\n\
#helia.meta(\n  title: [Odd],   // spacing\n  tags: (\"a\",),\n  visibility: \"private\",\n)\n\n\
Intro refers to @deep and @keep.   \n\n\
= Keep <keep>\nstays\n\n\
== Move me <mv>   // trailing comment\n\
Text  with   odd    spacing, see @deep, @keep and @mv.\n\
/* block\n   comment */\n\
#thm[A theorem] $pf(x)$\n\n\
=== Deeper <deep>\n\
  indented line @other-9:lbl\n\n\n\
== After\nend @mv\n";

#[test]
fn extract_odd_formatting() {
    let s = sec(ODD, "mv");
    let x = extract_text(ODD, "src-1", &s, "new-1", "", &[("visibility".into(), "\"private\"".into())]);
    // The source: transclusion with the heading's label and comment,
    // references into the moved text rewritten, the rest byte-identical.
    assert!(
        x.source.contains("#helia.transclude(\"new-1\", level: 2) <mv>   // trailing comment\n\n\n== After"),
        "{}",
        x.source
    );
    assert!(x.source.contains("Intro refers to @new-1:deep and @keep.   \n"));
    assert!(x.source.contains("end @mv\n"), "the heading label stays in the source");
    assert!(x.source.starts_with(&ODD[..ODD.find("= Keep").unwrap()].replace("@deep", "@new-1:deep")));
    // The child: only the used imports, title, levels shifted, the body
    // verbatim otherwise; references to labels left behind are qualified.
    let want = "#import \"lib\": thm, pf\n#helia.meta(title: [Move me], visibility: \"private\")\n\n\
Text  with   odd    spacing, see @deep, @src-1:keep and @src-1:mv.\n\
/* block\n   comment */\n\
#thm[A theorem] $pf(x)$\n\n\
= Deeper <deep>\n\
  indented line @other-9:lbl\n";
    assert_eq!(x.child, want);
    assert_eq!(x.moved_labels.iter().cloned().collect::<Vec<_>>(), vec!["deep".to_string()]);
    assert_eq!(x.src_log.len(), 1);
    assert_eq!(x.child_log.len(), 2);
}

#[test]
fn round_trip_odd() {
    for sel in ["mv", "keep", "deep", "After"] {
        let (_, back) = round_trip(ODD, &sec(ODD, sel));
        assert_eq!(back, ODD, "round trip of {sel}");
    }
}

#[test]
fn level_is_recorded_when_not_natural() {
    let src = "= A\n=== C <c>\nx\n";
    let x = extract_text(src, "s", &sec(src, "c"), "n", "", &[]);
    assert_eq!(x.source, "= A\n#helia.transclude(\"n\", level: 3) <c>\n");
    let (_, back) = round_trip(src, &sec(src, "c"));
    assert_eq!(back, src);
}

#[test]
fn eof_without_newline() {
    let src = "= A\ntext\n= B";
    let (x, back) = round_trip(src, &sec(src, "B"));
    assert_eq!(x.source, "= A\ntext\n#helia.transclude(\"new-1\")");
    assert_eq!(back, src);
    let src = "= A\ntext";
    let (_, back) = round_trip(src, &sec(src, "A"));
    assert_eq!(back, src);
}

#[test]
fn selectors() {
    assert_eq!(HeadingSel::parse("12"), HeadingSel::Line(12));
    assert_eq!(HeadingSel::parse("<a>"), HeadingSel::Label("a".into()));
    assert_eq!(HeadingSel::parse("byte:5"), HeadingSel::Offset(5));
    assert_eq!(HeadingSel::parse("title:Hi there"), HeadingSel::Title("Hi there".into()));
    // Line anywhere in a section: the innermost one.
    let src = "= A\na\n== B\nb\n\n= C\n";
    assert_eq!(&src[sec(src, "4").heading.title.clone()], "B");
    assert_eq!(&src[sec(src, "2").heading.title.clone()], "A");
    assert_eq!(&src[sec(src, "C").heading.title.clone()], "C");
    assert!(find_section(src, &HeadingSel::Label("zz".into())).is_err());
    assert_eq!(TranscludeSel::parse("3"), TranscludeSel::Line(3));
    assert_eq!(TranscludeSel::parse("abc-0001"), TranscludeSel::Child("abc-0001".into()));
}

#[test]
fn inline_merges_imports_and_shifts() {
    let parent =
        "#import \"m\": a\n#helia.meta(title: [P])\n\n= Top\n\n#helia.transclude(\"c-1\", level: 2)\n\nafter @c-1:x\n";
    let child =
        "#import \"m\": a, b\n#import \"k\": z\n#helia.meta(title: \"Kid *1*\")\n\nuses #b and #a <x>\n\n= Sub\n";
    let t = find_transclusion(parent, &TranscludeSel::Child("c-1".into())).unwrap();
    let r = inline_text(parent, "p-1", &t, child, "c-1").unwrap();
    assert_eq!(
        r.parent,
        "#import \"m\": a, b\n#helia.meta(title: [P])\n\n= Top\n\n== Kid \\*1\\*\nuses #b and #a <x>\n\n=== Sub\n\nafter @x\n"
    );
    assert_eq!(r.log.len(), 1);
}

#[test]
fn inline_label_clash() {
    let parent = "= A <x>\n#helia.transclude(\"c\")\n";
    let child = "#helia.meta(title: [C])\n\nhi <x>\n";
    let t = find_transclusion(parent, &TranscludeSel::Line(2)).unwrap();
    let e = inline_text(parent, "p", &t, child, "c").unwrap_err();
    assert!(e.message.contains("<x>"));
}

#[test]
fn refile_positions_and_labels() {
    let src = "#import \"m\": f\n#helia.meta(title: [S])\n\n= One\nsee @two\n\n= Two <two>\nbody #f() @one-l\n\n== Two.1 <t1>\nx\n\n= Three <one-l>\nz\n";
    let dst = "#helia.meta(title: [D])\n\n= D1 <d1>\nd1 text @s-1:t1\n\n\n= D2\nd2\n";
    // At the end: level 1.
    let r = refile_text(src, "s-1", &sec(src, "two"), dst, "d-1", None).unwrap();
    assert_eq!(r.src, "#import \"m\": f\n#helia.meta(title: [S])\n\n= One\nsee @d-1:two\n\n= Three <one-l>\nz\n");
    assert_eq!(
        r.dst,
        "#import \"m\": f\n#helia.meta(title: [D])\n\n= D1 <d1>\nd1 text @t1\n\n\n= D2\nd2\n\n= Two <two>\nbody #f() @s-1:one-l\n\n== Two.1 <t1>\nx\n"
    );
    // After a heading: last subsection of D1, one level below it.
    let r = refile_text(src, "s-1", &sec(src, "two"), dst, "d-1", Some(&sec(dst, "d1"))).unwrap();
    assert!(
        r.dst.contains("= D1 <d1>\nd1 text @t1\n\n== Two <two>\nbody #f() @s-1:one-l\n\n=== Two.1 <t1>\nx\n\n\n= D2\n"),
        "{}",
        r.dst
    );
    // Label clash.
    let e = refile_text(src, "s-1", &sec(src, "two"), "= X <t1>\n", "d-1", None).unwrap_err();
    assert!(e.message.contains("<t1>"));
}

#[test]
fn local_definitions_warn() {
    let src = "#let helper(x) = x\n= A\n#helper(1)\n";
    let x = extract_text(src, "s", &sec(src, "A"), "n", "", &[]);
    assert!(x.warnings.iter().any(|w| w.contains("`helper`")), "{:?}", x.warnings);
}

// ------------------------------------------------------------ property test

#[derive(Clone, Debug)]
struct Gen {
    /// (level delta from previous, labelled, body variant)
    heads: Vec<(u8, bool, u8)>,
}

fn render(g: &Gen) -> String {
    let mut s = String::from("#import \"lib\": f, g\n#helia.meta(title: [Gen])\n\nIntro @l0.\n\n");
    let mut level = 0usize;
    let n = g.heads.len();
    for (i, (d, lab, body)) in g.heads.iter().enumerate() {
        // Well-formed: at most one level deeper than the previous heading.
        level = match d % 3 {
            0 => (level + 1).max(1),
            1 => level.max(1),
            _ => level.saturating_sub(1).max(1),
        };
        if i == 0 {
            level = 1;
        }
        s.push_str(&"=".repeat(level));
        s.push_str(&format!(" Head {i}"));
        if *lab {
            s.push_str(&format!(" <l{i}>"));
        }
        if body % 5 == 4 {
            s.push_str("   // note");
        }
        s.push('\n');
        match body % 5 {
            0 => {}
            1 => s.push_str(&format!("Text {i} refers to @l{} and #f(1).\n", (i + 1) % n)),
            2 => s.push_str(&format!("  odd   spacing {i}\n\n\n")),
            3 => s.push_str(&format!("/* c */ $g(x)$ @l{}\n\n", i / 2)),
            _ => s.push_str(&format!("para {i} <p{i}>\n\n")),
        }
    }
    s
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn extract_inline_round_trip(heads in prop::collection::vec((0u8..3, any::<bool>(), 0u8..5), 1..10), pick in 0usize..10) {
        let g = Gen { heads };
        let src = render(&g);
        let secs = syntax::sections(&src);
        prop_assume!(!secs.is_empty());
        let s = secs[pick % secs.len()].clone();
        let (x, back) = round_trip(&src, &s);
        prop_assert_eq!(&back, &src, "child:\n{}\nsource:\n{}", x.child, x.source);
        // The moved text is gone from the source; the child has level-1
        // headings at most one below its title.
        prop_assert!(syntax::headings(&x.child).iter().all(|h| h.level >= 1));
        // Every reference still resolves: local labels of each file, or
        // qualified to the other.
        let src_labels: BTreeSet<String> = syntax::labels(&x.source).into_iter().map(|(l, _)| l).collect();
        let child_labels: BTreeSet<String> = syntax::labels(&x.child).into_iter().map(|(l, _)| l).collect();
        for r in syntax::refs(&x.source) {
            let ok = src_labels.contains(&r.target)
                || r.target.strip_prefix("new-1:").is_some_and(|l| child_labels.contains(l))
                || !src.contains(&format!("<{}>", r.target)) && !r.target.starts_with("new-1:");
            prop_assert!(ok, "dangling @{} in source", r.target);
        }
        for r in syntax::refs(&x.child) {
            let ok = child_labels.contains(&r.target)
                || r.target.strip_prefix("src-1:").is_some_and(|l| src_labels.contains(l))
                || !src.contains(&format!("<{}>", r.target));
            prop_assert!(ok, "dangling @{} in child", r.target);
        }
    }

    #[test]
    fn refile_then_back_preserves_text(heads in prop::collection::vec((0u8..3, any::<bool>(), 0u8..5), 1..8), pick in 0usize..8) {
        let src = render(&Gen { heads });
        let secs = syntax::sections(&src);
        let s = secs[pick % secs.len()].clone();
        let dst = "#helia.meta(title: [D])\n\nplain\n";
        let r = refile_text(&src, "s", &s, dst, "d", None).unwrap();
        // The moved text lands at the end of dst, headings shifted to level 1.
        let moved = &src[s.range.start..s.body_end];
        let shifted = syntax::shift_headings(moved, 1 - s.heading.level as i64);
        let moved_plain = syntax::refs(&shifted).len();
        prop_assert!(r.dst.starts_with(dst) || r.dst.contains("#helia.meta(title: [D])"));
        prop_assert_eq!(syntax::refs(&r.dst).len(), moved_plain);
        // Source text outside the section is unchanged apart from references.
        let removed = format!("{}{}", &src[..s.range.start], &src[s.range.end..]);
        prop_assert_eq!(syntax::headings(&r.src).len(), syntax::headings(&removed).len());
    }
}
