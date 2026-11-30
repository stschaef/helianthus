//! Hierarchical section counters and typst-style numbering patterns.

/// A hierarchical counter indexed by absolute heading level (1-based).
#[derive(Clone, Debug, Default)]
pub(crate) struct Counter {
    counts: Vec<u32>,
}

impl Counter {
    /// Step the counter at `level`, resetting deeper levels; returns the
    /// counts for levels `1..=level`.
    pub fn step(&mut self, level: usize) -> Vec<u32> {
        let level = level.max(1);
        if self.counts.len() < level {
            self.counts.resize(level, 0);
        }
        self.counts.truncate(level);
        self.counts[level - 1] += 1;
        self.counts.clone()
    }
}

/// Format counts with a typst numbering pattern such as `"1.1"`, `"1.a"`,
/// `"I."`, `"(i)"`. Counting symbols are `1`, `a`, `A`, `i`, `I`; the last
/// symbol (with its preceding separator) repeats for deeper levels. Prefix
/// and suffix text around the symbols is kept. An empty or symbol-free
/// pattern falls back to `"1.1"`.
pub(crate) fn format(pattern: &str, counts: &[u32]) -> String {
    // Split into (prefix, [(symbol, separator-before)], suffix).
    let chars: Vec<char> = pattern.chars().collect();
    let is_sym = |c: char| matches!(c, '1' | 'a' | 'A' | 'i' | 'I');
    let Some(first) = chars.iter().position(|&c| is_sym(c)) else {
        return format("1.1", counts);
    };
    let last = chars.iter().rposition(|&c| is_sym(c)).unwrap();
    let prefix: String = chars[..first].iter().collect();
    let suffix: String = chars[last + 1..].iter().collect();
    let mut syms: Vec<(char, String)> = Vec::new();
    let mut sep = String::new();
    for &c in &chars[first..=last] {
        if is_sym(c) {
            syms.push((c, std::mem::take(&mut sep)));
        } else {
            sep.push(c);
        }
    }
    // Typst: a pattern with a single symbol numbers only the deepest level
    // unless it carries a separator; we always print every level, reusing
    // `.` as the separator when the pattern has none.
    let mut out = prefix;
    for (i, &n) in counts.iter().enumerate() {
        let (sym, sep) = syms.get(i).cloned().unwrap_or_else(|| {
            let (s, sep) = syms.last().cloned().unwrap();
            (s, if sep.is_empty() { ".".into() } else { sep })
        });
        if i > 0 {
            out.push_str(if sep.is_empty() { "." } else { &sep });
        }
        out.push_str(&count(sym, n));
    }
    out.push_str(&suffix);
    out
}

/// A formatted number without the pattern's prefix and suffix punctuation,
/// as typst prints it in references: `"1."` → `"1"`, `"(ii)"` → `"ii"`.
pub(crate) fn trimmed(n: &str) -> String {
    n.trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

fn count(sym: char, n: u32) -> String {
    match sym {
        'a' => alpha(n, b'a'),
        'A' => alpha(n, b'A'),
        'i' => roman(n).to_lowercase(),
        'I' => roman(n),
        _ => n.to_string(),
    }
}

fn alpha(mut n: u32, base: u8) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut s = Vec::new();
    while n > 0 {
        n -= 1;
        s.push((base + (n % 26) as u8) as char);
        n /= 26;
    }
    s.iter().rev().collect()
}

fn roman(mut n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    const T: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for &(v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_resets() {
        let mut c = Counter::default();
        assert_eq!(c.step(1), vec![1]);
        assert_eq!(c.step(2), vec![1, 1]);
        assert_eq!(c.step(2), vec![1, 2]);
        assert_eq!(c.step(1), vec![2]);
        assert_eq!(c.step(3), vec![2, 0, 1]);
    }

    #[test]
    fn patterns() {
        assert_eq!(format("1.1", &[1, 2, 3]), "1.2.3");
        assert_eq!(format("1.", &[1, 2]), "1.2.");
        assert_eq!(format("1.a", &[2, 3]), "2.c");
        assert_eq!(format("I", &[4]), "IV");
        assert_eq!(format("(i)", &[3]), "(iii)");
        assert_eq!(format("", &[1, 1]), "1.1");
        assert_eq!(format("A", &[27]), "AA");
    }
}
