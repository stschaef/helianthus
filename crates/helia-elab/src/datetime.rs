//! Datetime methods and `display` formatting (typst's format-description
//! subset: `[year]`, `[month]`, `[day]`, `[weekday]`, `[hour]`, `[minute]`,
//! `[second]`, `[ordinal]`, `[period]` with `padding:` and `repr:`).

use helia_core::{Date, Value};

use crate::builtins::expect_str;
use crate::eval::{ArgList, R, Vm};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn parts(v: &Value) -> (Option<Date>, Option<(u8, u8, u8)>) {
    match v {
        Value::Date(d) => (Some(*d), None),
        Value::DateTime(d) => (Some(d.date), Some((d.hour, d.minute, d.second))),
        _ => (None, None),
    }
}

fn ordinal(d: Date) -> i64 {
    let jan1 = Date { year: d.year, month: 1, day: 1 };
    jan1.days_until(d) + 1
}

/// Call a datetime method.
pub fn method(vm: &mut Vm, v: &Value, name: &str, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let (date, time) = parts(v);
    let opt = |x: Option<i64>| x.map(Value::Int).unwrap_or(Value::None);
    let r = match name {
        "year" => opt(date.map(|d| d.year as i64)),
        "month" => opt(date.map(|d| d.month as i64)),
        "day" => opt(date.map(|d| d.day as i64)),
        "weekday" => opt(date.map(|d| d.weekday() as i64)),
        "ordinal" => opt(date.map(ordinal)),
        "hour" => opt(time.map(|t| t.0 as i64)),
        "minute" => opt(time.map(|t| t.1 as i64)),
        "second" => opt(time.map(|t| t.2 as i64)),
        "display" => {
            let pat = match al.eat().or_else(|| al.named("pattern")) {
                Some(Value::Auto) | None => None,
                Some(p) => Some(expect_str(vm, &p, span, "pattern")?),
            };
            let pat = pat.map(|p| p.to_string()).unwrap_or_else(|| match time {
                Some(_) => "[year]-[month]-[day] [hour]:[minute]:[second]".into(),
                None => "[year]-[month]-[day]".into(),
            });
            match format(&pat, date, time) {
                Ok(s) => Value::str(s),
                Err(m) => return Err(vm.rt(span, m)),
            }
        }
        _ => return Err(vm.ty(span, format!("datetime does not have a method `{name}`"))),
    };
    al.finish(vm)?;
    Ok(r)
}

fn pad(n: i64, width: usize, padding: &str) -> String {
    match padding {
        "none" => n.to_string(),
        "space" => format!("{n:>width$}"),
        _ => {
            if n < 0 {
                format!("-{:0>width$}", -n, width = width)
            } else {
                format!("{n:0>width$}")
            }
        }
    }
}

/// Format with a typst/`time` format description.
pub fn format(pat: &str, date: Option<Date>, time: Option<(u8, u8, u8)>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = pat;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix('[') {
            out.push('[');
            rest = r;
            continue;
        }
        let Some(j) = rest.find(']') else { return Err("unclosed component in format description".into()) };
        let comp = &rest[..j];
        rest = &rest[j + 1..];
        let mut words = comp.split_whitespace();
        let name = words.next().unwrap_or("");
        let mut padding = "zero";
        let mut repr = "";
        for w in words {
            if let Some((k, v)) = w.split_once(':') {
                match k {
                    "padding" => padding = v,
                    "repr" => repr = v,
                    _ => {}
                }
            }
        }
        let need_date = || date.ok_or_else(|| format!("cannot format component `{name}`: date is missing"));
        let need_time = || time.ok_or_else(|| format!("cannot format component `{name}`: time is missing"));
        match name {
            "year" => {
                let y = need_date()?.year as i64;
                if repr == "last_two" {
                    out.push_str(&pad(y.rem_euclid(100), 2, padding))
                } else {
                    out.push_str(&pad(y, 4, padding))
                }
            }
            "month" => {
                let m = need_date()?.month;
                match repr {
                    "long" => out.push_str(MONTHS[(m as usize - 1) % 12]),
                    "short" => out.push_str(&MONTHS[(m as usize - 1) % 12][..3]),
                    _ => out.push_str(&pad(m as i64, 2, padding)),
                }
            }
            "day" => out.push_str(&pad(need_date()?.day as i64, 2, padding)),
            "weekday" => {
                let w = need_date()?.weekday();
                match repr {
                    "short" => out.push_str(&DAYS[(w as usize - 1) % 7][..3]),
                    "sunday" => out.push_str(&(w % 7 + 1).to_string()),
                    "monday" => out.push_str(&w.to_string()),
                    _ => out.push_str(DAYS[(w as usize - 1) % 7]),
                }
            }
            "ordinal" => out.push_str(&pad(ordinal(need_date()?), 3, padding)),
            "week_number" => {
                let d = need_date()?;
                let wd = d.weekday() as i64;
                let ord = ordinal(d);
                let n = match repr {
                    "sunday" => (ord - (wd % 7) + 6) / 7,
                    "monday" => (ord - (wd - 1) + 6) / 7,
                    _ => iso_week(d),
                };
                out.push_str(&pad(n, 2, padding));
            }
            "hour" => {
                let h = need_time()?.0 as i64;
                if repr == "12" {
                    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
                    out.push_str(&pad(h12, 2, padding));
                } else {
                    out.push_str(&pad(h, 2, padding));
                }
            }
            "minute" => out.push_str(&pad(need_time()?.1 as i64, 2, padding)),
            "second" => out.push_str(&pad(need_time()?.2 as i64, 2, padding)),
            "period" => {
                let h = need_time()?.0;
                let s = if h < 12 { "AM" } else { "PM" };
                if repr == "lower" { out.push_str(&s.to_lowercase()) } else { out.push_str(s) }
            }
            other => return Err(format!("unsupported format component `{other}`")),
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn weeks_in_year(y: i32) -> i64 {
    let jan1 = Date { year: y, month: 1, day: 1 }.weekday();
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    if jan1 == 4 || (leap && jan1 == 3) { 53 } else { 52 }
}

/// ISO 8601 week number.
fn iso_week(d: Date) -> i64 {
    let w = (ordinal(d) - d.weekday() as i64 + 10) / 7;
    if w < 1 {
        weeks_in_year(d.year - 1)
    } else if w > weeks_in_year(d.year) {
        1
    } else {
        w
    }
}
