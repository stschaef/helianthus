//! Richer tasks (docs/manual/tasks.md): repeaters, effort, dependencies and
//! completion logs of `todo` entries, as facts, and completing a repeating
//! todo.
//!
//! - [`Repeater`]: org-mode repeaters `+1w` (shift from the old date),
//!   `++1m` (shift by whole intervals until the date is in the future) and
//!   `.+1d` (shift from the completion date), with an optional habit
//!   maximum `.+2d/4d`.
//! - [`derive_facts`]: the task relations (`scheduled`, `deadline`,
//!   `repeat`, `habit`, `effort`, `blocks`, `done-on`) and the clock
//!   relations (`clock`, `clock-day`) computed from an entry's metadata
//!   and added to its pass-1 facts by helia-build. The `todo(entry, status,
//!   due)` fact gets the deadline when only `deadline:` is written.
//! - [`complete_source`]: the syntax-tree edit that completing a repeating
//!   todo makes instead of setting `status: "done"`: advance `scheduled` /
//!   `deadline` (`due`) per the repeater, reset `status` to `pending`, and
//!   append the completion time to `log:`.

use std::fmt;
use std::ops::Range;
use std::str::FromStr;

use helia_core::{Date, DateTime, EntryId, Fact, Record, Term, Value};
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::edit::{set_meta_field, str_lit};

// ------------------------------------------------------------------ dates

/// A task date: a day, or a day with a wall-clock time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskDate {
    Day(Date),
    At(DateTime),
}

impl TaskDate {
    pub fn date(self) -> Date {
        match self {
            TaskDate::Day(d) => d,
            TaskDate::At(t) => t.date,
        }
    }

    fn with_date(self, d: Date) -> TaskDate {
        match self {
            TaskDate::Day(_) => TaskDate::Day(d),
            TaskDate::At(t) => TaskDate::At(DateTime { date: d, ..t }),
        }
    }

    /// From a metadata value (a date, a datetime, or a string of either).
    pub fn of_value(v: &Value) -> Option<TaskDate> {
        match v {
            Value::Date(d) => Some(TaskDate::Day(*d)),
            Value::DateTime(t) => Some(TaskDate::At(*t)),
            Value::Str(s) => s.parse().ok(),
            _ => None,
        }
    }

    pub fn term(self) -> Term {
        match self {
            TaskDate::Day(d) => Term::Date(d),
            TaskDate::At(t) => Term::DateTime(t),
        }
    }

    /// Strictly after `now`: a day is after `now` when it is a later day.
    fn after(self, now: DateTime) -> bool {
        match self {
            TaskDate::Day(d) => d > now.date,
            TaskDate::At(t) => t > now,
        }
    }
}

impl FromStr for TaskDate {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        if s.contains(['T', ' ']) {
            s.parse::<DateTime>().map(TaskDate::At).map_err(|_| ())
        } else {
            s.parse::<Date>().map(TaskDate::Day).map_err(|_| ())
        }
    }
}

impl fmt::Display for TaskDate {
    /// `YYYY-MM-DD`, or `YYYY-MM-DDTHH:MM` (`:SS` only when nonzero).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TaskDate::Day(d) => write!(f, "{d}"),
            TaskDate::At(t) if t.second == 0 => write!(f, "{}T{:02}:{:02}", t.date, t.hour, t.minute),
            TaskDate::At(t) => write!(f, "{t}"),
        }
    }
}

fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// `d` plus `n` months, the day clamped to the end of the target month
/// (Jan 31 + 1 month = Feb 28, or 29 in a leap year).
pub fn add_months(d: Date, n: i64) -> Date {
    let m0 = d.year as i64 * 12 + (d.month as i64 - 1) + n;
    let y = m0.div_euclid(12) as i32;
    let m = (m0.rem_euclid(12) + 1) as u8;
    let day = d.day.min(days_in_month(y, m));
    Date::new(y, m, day).expect("clamped date is valid")
}

// -------------------------------------------------------------- repeaters

/// How a repeater shifts the date when the todo is completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RepeatKind {
    /// `+`: from the old date, once (the new date may still be past).
    Shift,
    /// `++`: from the old date, by as many intervals as it takes to be in
    /// the future (after today; after now for dates with a time).
    CatchUp,
    /// `.+`: from the completion date (keeping the time of day).
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    fn letter(self) -> char {
        match self {
            Unit::Hour => 'h',
            Unit::Day => 'd',
            Unit::Week => 'w',
            Unit::Month => 'm',
            Unit::Year => 'y',
        }
    }

    fn of(c: char) -> Option<Unit> {
        Some(match c {
            'h' => Unit::Hour,
            'd' => Unit::Day,
            'w' => Unit::Week,
            'm' => Unit::Month,
            'y' => Unit::Year,
            _ => return None,
        })
    }

    /// Longest length in days (so estimates never overshoot).
    fn approx_days(self, n: i64) -> i64 {
        match self {
            Unit::Hour => n / 24,
            Unit::Day => n,
            Unit::Week => 7 * n,
            Unit::Month => 31 * n,
            Unit::Year => 366 * n,
        }
    }
}

/// An org-mode repeater: `+1w`, `++1m`, `.+1d`, with an optional habit
/// maximum interval `.+2d/4d`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Repeater {
    pub kind: RepeatKind,
    pub n: u32,
    pub unit: Unit,
    /// Habits: the longest acceptable interval (`/4d`).
    pub max: Option<(u32, Unit)>,
}

fn parse_interval(s: &str) -> Option<(u32, Unit)> {
    let s = s.trim();
    let c = s.chars().last()?;
    let unit = Unit::of(c)?;
    let n: u32 = s[..s.len() - 1].trim().parse().ok()?;
    (n > 0 && n <= 10_000).then_some((n, unit))
}

impl FromStr for Repeater {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let t = s.trim();
        let (kind, rest) = if let Some(r) = t.strip_prefix("++") {
            (RepeatKind::CatchUp, r)
        } else if let Some(r) = t.strip_prefix(".+") {
            (RepeatKind::Restart, r)
        } else if let Some(r) = t.strip_prefix('+') {
            (RepeatKind::Shift, r)
        } else {
            return Err(format!("repeater {s:?} must start with `+`, `++` or `.+`"));
        };
        let (main, max) = match rest.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        let bad = || format!("repeater {s:?}: expected a count and a unit h, d, w, m or y (e.g. `+1w`)");
        let (n, unit) = parse_interval(main).ok_or_else(bad)?;
        let max = match max {
            Some(m) => Some(parse_interval(m).ok_or_else(bad)?),
            None => None,
        };
        Ok(Repeater { kind, n, unit, max })
    }
}

impl fmt::Display for Repeater {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = match self.kind {
            RepeatKind::Shift => "+",
            RepeatKind::CatchUp => "++",
            RepeatKind::Restart => ".+",
        };
        write!(f, "{p}{}{}", self.n, self.unit.letter())?;
        if let Some((n, u)) = self.max {
            write!(f, "/{n}{}", u.letter())?;
        }
        Ok(())
    }
}

/// `d` plus `k` units.
pub fn add_units(d: TaskDate, unit: Unit, k: i64) -> TaskDate {
    match unit {
        Unit::Hour => {
            let t = match d {
                TaskDate::Day(d) => DateTime { date: d, hour: 0, minute: 0, second: 0 },
                TaskDate::At(t) => t,
            };
            TaskDate::At(DateTime::from_unix(t.to_unix() + k * 3600))
        }
        Unit::Day => d.with_date(d.date().add_days(k)),
        Unit::Week => d.with_date(d.date().add_days(7 * k)),
        Unit::Month => d.with_date(add_months(d.date(), k)),
        Unit::Year => d.with_date(add_months(d.date(), 12 * k)),
    }
}

impl Repeater {
    /// The iCalendar `RRULE` value (`FREQ=WEEKLY;INTERVAL=1`). `.+` and
    /// `++` have no exact iCalendar equivalent; the interval is the same.
    pub fn rrule(&self) -> String {
        let freq = match self.unit {
            Unit::Hour => "HOURLY",
            Unit::Day => "DAILY",
            Unit::Week => "WEEKLY",
            Unit::Month => "MONTHLY",
            Unit::Year => "YEARLY",
        };
        format!("FREQ={freq};INTERVAL={}", self.n)
    }

    /// Smallest `k >= 1` with `d + k*n units` after `now`.
    fn catch_up_k(&self, d: TaskDate, now: DateTime) -> i64 {
        let n = self.n as i64;
        let step_days = self.unit.approx_days(n).max(0);
        // Start from an estimate a little below the answer, then walk up.
        let mut k = 1;
        if step_days > 0 {
            let gap = d.date().days_until(now.date);
            if gap > 0 {
                k = (gap / step_days - 2).max(1);
            }
        } else if let (Unit::Hour, TaskDate::At(t)) = (self.unit, d) {
            let gap = now.to_unix() - t.to_unix();
            if gap > 0 {
                k = (gap / (3600 * n) - 2).max(1);
            }
        }
        while !add_units(d, self.unit, k * n).after(now) {
            k += 1;
        }
        k
    }

    /// The dates after completing at `now` (local wall-clock time):
    /// `(scheduled, deadline)`. The primary date is `scheduled` when set,
    /// else `deadline`; both move by the same number of intervals (`+`,
    /// `++`, counted on the primary date), or by the same number of days as
    /// the primary date (`.+`).
    pub fn advance(
        &self,
        scheduled: Option<TaskDate>,
        deadline: Option<TaskDate>,
        now: DateTime,
    ) -> (Option<TaskDate>, Option<TaskDate>) {
        let Some(primary) = scheduled.or(deadline) else { return (None, None) };
        let n = self.n as i64;
        match self.kind {
            RepeatKind::Shift | RepeatKind::CatchUp => {
                let k = if self.kind == RepeatKind::Shift { 1 } else { self.catch_up_k(primary, now) };
                let mv = |d: Option<TaskDate>| d.map(|d| add_units(d, self.unit, k * n));
                (mv(scheduled), mv(deadline))
            }
            RepeatKind::Restart => {
                let base = match (self.unit, primary) {
                    (Unit::Hour, _) => TaskDate::At(now),
                    (_, p) => p.with_date(now.date),
                };
                let new_primary = add_units(base, self.unit, n);
                let mv = |d: Option<TaskDate>| {
                    d.map(|d| match (self.unit, new_primary, primary) {
                        (Unit::Hour, TaskDate::At(np), _) => {
                            let from = match primary {
                                TaskDate::At(t) => t.to_unix(),
                                TaskDate::Day(d) => d.to_days() * 86400,
                            };
                            let delta = np.to_unix() - from;
                            match d {
                                TaskDate::At(t) => TaskDate::At(DateTime::from_unix(t.to_unix() + delta)),
                                TaskDate::Day(x) => TaskDate::Day(x.add_days(delta.div_euclid(86400))),
                            }
                        }
                        _ => d.with_date(d.date().add_days(primary.date().days_until(new_primary.date()))),
                    })
                };
                (mv(scheduled), mv(deadline))
            }
        }
    }
}

// ----------------------------------------------------------------- effort

/// Minutes of an effort estimate: `"1h30m"`, `"90m"`, `"2h"`, `"1d"` (24
/// hours, as org), `"1:30"`, `"45"` (minutes), or a number of minutes.
pub fn parse_effort(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) if *n >= 0 => Some(*n),
        Value::Float(f) if *f >= 0.0 => Some(f.round() as i64),
        Value::Str(s) => parse_duration(s),
        _ => None,
    }
}

/// See [`parse_effort`].
pub fn parse_duration(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((h, m)) = s.split_once(':') {
        let h: i64 = h.trim().parse().ok()?;
        let m: i64 = m.trim().parse().ok()?;
        return (h >= 0 && (0..60).contains(&m)).then_some(h * 60 + m);
    }
    if let Ok(n) = s.parse::<i64>() {
        return (n >= 0).then_some(n);
    }
    let mut total = 0i64;
    let mut num = String::new();
    let mut any = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else if c.is_whitespace() {
            continue;
        } else {
            let n: i64 = num.parse().ok()?;
            num.clear();
            total += n * match c {
                'm' => 1,
                'h' => 60,
                'd' => 1440,
                'w' => 10080,
                _ => return None,
            };
            any = true;
        }
    }
    (num.is_empty() && any).then_some(total)
}

/// `90` → `"1h30m"`, `45` → `"45m"`, `120` → `"2h"`.
pub fn format_minutes(m: i64) -> String {
    let (h, mm) = (m / 60, m % 60);
    match (h, mm) {
        (0, mm) => format!("{mm}m"),
        (h, 0) => format!("{h}h"),
        (h, mm) => format!("{h}h{mm:02}m"),
    }
}

// ------------------------------------------------------------------ clock

/// A clock timestamp: local wall-clock time and an optional UTC offset in
/// minutes (`2026-09-25T09:00+02:00`; `Z` is offset 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub local: DateTime,
    pub offset: Option<i32>,
}

impl Stamp {
    /// Seconds since the epoch; a stamp without offset is taken in
    /// `default_offset` (minutes east of UTC).
    pub fn unix(&self, default_offset: i32) -> i64 {
        self.local.to_unix() - 60 * self.offset.unwrap_or(default_offset) as i64
    }
}

impl FromStr for Stamp {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        if let Some(rest) = s.strip_suffix('Z') {
            return Ok(Stamp { local: rest.parse().map_err(|_| ())?, offset: Some(0) });
        }
        // An offset is a trailing `+HH:MM` / `-HH:MM` after the time.
        if let Some(tpos) = s.find('T') {
            let time = &s[tpos..];
            if let Some(i) = time.rfind(['+', '-']) {
                let (lt, off) = (&s[..tpos + i], &time[i..]);
                let sign = if off.starts_with('-') { -1 } else { 1 };
                let body = &off[1..];
                let (h, m) =
                    body.split_once(':').unwrap_or((body.get(..2).unwrap_or(""), body.get(2..).unwrap_or("0")));
                let h: i32 = h.parse().map_err(|_| ())?;
                let m: i32 = if m.is_empty() { 0 } else { m.parse().map_err(|_| ())? };
                if h > 23 || m > 59 {
                    return Err(());
                }
                return Ok(Stamp { local: lt.parse().map_err(|_| ())?, offset: Some(sign * (h * 60 + m)) });
            }
        }
        Ok(Stamp { local: s.parse().map_err(|_| ())?, offset: None })
    }
}

impl fmt::Display for Stamp {
    /// `YYYY-MM-DDTHH:MM[:SS][±HH:MM]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", TaskDate::At(self.local))?;
        if let Some(o) = self.offset {
            let sign = if o < 0 { '-' } else { '+' };
            write!(f, "{sign}{:02}:{:02}", o.abs() / 60, o.abs() % 60)?;
        }
        Ok(())
    }
}

/// One closed clock interval of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockEntry {
    pub start: Stamp,
    pub end: Stamp,
    /// Whole minutes between start and end (0 when end is before start).
    pub minutes: i64,
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::DateTime(t) => Some(t.to_string()),
        Value::Date(d) => Some(d.to_string()),
        _ => None,
    }
}

/// The `clock:` field: a list of `(start, end)` pairs (or dictionaries
/// `(start: .., end: ..)`). Malformed items are skipped.
pub fn clock_entries(meta: &Record, default_offset: i32) -> Vec<ClockEntry> {
    let Some(Value::Array(items)) = meta.get("clock") else { return vec![] };
    let mut out = Vec::new();
    for it in items.iter() {
        let (s, e) = match it {
            Value::Array(p) if p.len() >= 2 => (text_of(&p[0]), text_of(&p[1])),
            Value::Dict(d) => (d.get("start").and_then(text_of), d.get("end").and_then(text_of)),
            _ => continue,
        };
        let (Some(Ok(start)), Some(Ok(end))) = (s.map(|s| s.parse::<Stamp>()), e.map(|e| e.parse::<Stamp>())) else {
            continue;
        };
        let minutes = ((end.unix(default_offset) - start.unix(default_offset)) / 60).max(0);
        out.push(ClockEntry { start, end, minutes });
    }
    out
}

/// Minutes of `c` falling on each local day (split at local midnight of the
/// start's wall clock), in day order.
pub fn split_by_day(c: &ClockEntry) -> Vec<(Date, i64)> {
    let mut out: Vec<(Date, i64)> = Vec::new();
    let mut left = c.minutes;
    let mut cur = c.start.local;
    while left > 0 {
        let to_midnight = (86400 - (cur.hour as i64 * 3600 + cur.minute as i64 * 60 + cur.second as i64)) / 60;
        let take = left.min(to_midnight.max(1));
        out.push((cur.date, take));
        left -= take;
        cur = DateTime { date: cur.date.add_days(1), hour: 0, minute: 0, second: 0 };
    }
    if out.is_empty() {
        out.push((c.start.local.date, 0));
    }
    out
}

// ------------------------------------------------------------------ facts

fn has_rel(facts: &[Fact], rel: &str) -> bool {
    facts.iter().any(|f| f.relation.as_str() == rel)
}

/// The task and clock facts derived from an entry's metadata (see the
/// module docs), or `None` when there is nothing to add or change. The
/// result replaces the entry's pass-1 facts.
pub fn derive_facts(id: &EntryId, meta: &Record, facts: &[Fact], default_offset: i32) -> Option<Vec<Fact>> {
    let e = Term::Entry(id.clone());
    let mut extra: Vec<Fact> = Vec::new();
    let is_todo = has_rel(facts, "todo");
    let get_date = |k: &str| meta.get(k).and_then(TaskDate::of_value);
    let mut todo_due: Option<TaskDate> = None;
    if is_todo {
        if let Some(d) = get_date("scheduled") {
            extra.push(Fact::new("scheduled", [e.clone(), d.term()]));
        }
        if let Some(d) = get_date("deadline").or_else(|| get_date("due")) {
            extra.push(Fact::new("deadline", [e.clone(), d.term()]));
            todo_due = Some(d);
        }
        if let Some(Value::Str(r)) = meta.get("repeat")
            && let Ok(rep) = r.parse::<Repeater>()
        {
            extra.push(Fact::new("repeat", [e.clone(), Term::str(rep.to_string())]));
        }
        if matches!(meta.get("habit"), Some(Value::Bool(true))) {
            extra.push(Fact::new("habit", [e.clone()]));
        }
        if let Some(m) = meta.get("effort").and_then(parse_effort) {
            extra.push(Fact::new("effort", [e.clone(), Term::Int(m)]));
        }
        if let Some(Value::Array(bs)) = meta.get("blocked-by") {
            for b in bs.iter() {
                if let Some(s) = b.as_str().filter(|s| !s.is_empty()) {
                    extra.push(Fact::new("blocks", [Term::Entry(EntryId::new(s)), e.clone()]));
                }
            }
        }
        if let Some(Value::Array(log)) = meta.get("log") {
            for it in log.iter() {
                let d = match it {
                    Value::Dict(d) => d.get("date").and_then(TaskDate::of_value),
                    v => TaskDate::of_value(v),
                };
                if let Some(d) = d {
                    extra.push(Fact::new("done-on", [e.clone(), Term::Date(d.date())]));
                }
            }
        }
    }
    let clocks = clock_entries(meta, default_offset);
    let mut per_day: std::collections::BTreeMap<Date, i64> = std::collections::BTreeMap::new();
    for c in &clocks {
        extra.push(Fact::new(
            "clock",
            [e.clone(), Term::DateTime(c.start.local), Term::DateTime(c.end.local), Term::Int(c.minutes)],
        ));
        for (d, m) in split_by_day(c) {
            *per_day.entry(d).or_default() += m;
        }
    }
    for (d, m) in per_day {
        extra.push(Fact::new("clock-day", [e.clone(), Term::Date(d), Term::Int(m)]));
    }
    // `todo(e, status, "")` with a `deadline:` field: fill in the deadline.
    let fix_todo = todo_due.is_some()
        && facts.iter().any(|f| f.relation.as_str() == "todo" && f.args.get(2).and_then(Term::as_text) == Some(""));
    if extra.is_empty() && !fix_todo {
        return None;
    }
    let mut out: Vec<Fact> = Vec::with_capacity(facts.len() + extra.len());
    for f in facts {
        if fix_todo && f.relation.as_str() == "todo" && f.args.get(2).and_then(Term::as_text) == Some("") {
            let mut g = f.clone();
            g.args[2] = todo_due.unwrap().term();
            out.push(g);
        } else {
            out.push(f.clone());
        }
    }
    for f in extra {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    Some(out)
}

// ------------------------------------------------------------- source edits

/// The byte range of the expression of `field` in the entry's
/// `helia.meta(..)` call.
pub fn meta_field_expr(src: &str, field: &str) -> Option<Range<usize>> {
    crate::edit::meta_field_range(src, field)
}

fn node_at<'a>(node: &'a SyntaxNode, offset: usize, range: &Range<usize>) -> Option<&'a SyntaxNode> {
    if offset == range.start && node.len() == range.len() && node.kind() != SyntaxKind::Markup {
        // Prefer the outermost node spanning exactly the range.
        return Some(node);
    }
    let mut off = offset;
    for c in node.children() {
        let end = off + c.len();
        if off <= range.start && range.end <= end {
            return node_at(c, off, range);
        }
        off = end;
    }
    None
}

/// Append `item` (an expression) to the list expression of `field`,
/// keeping the list's layout (one item per line, or inline); a missing
/// field is set to `(item,)`, a non-list value `v` becomes `(v, item)`.
pub fn append_list_item(src: &str, field: &str, item: &str) -> Result<String, helia_core::Diagnostic> {
    let Some(r) = meta_field_expr(src, field) else {
        return set_meta_field(src, field, &format!("({item},)"));
    };
    let root = typst_syntax::parse(src);
    let node = node_at(&root, 0, &r);
    let splice = |at: usize, text: &str| format!("{}{}{}", &src[..at], text, &src[at..]);
    let Some(arr) = node.filter(|n| matches!(n.kind(), SyntaxKind::Array | SyntaxKind::Parenthesized)) else {
        let old = &src[r.clone()];
        return Ok(format!("{}({old}, {item}){}", &src[..r.start], &src[r.end..]));
    };
    // Items and the closing paren.
    let mut last_end = None;
    let mut close = r.end - 1;
    let mut comma_after_last = None;
    let mut off = r.start;
    for c in arr.children() {
        match c.kind() {
            SyntaxKind::LeftParen | SyntaxKind::Space | SyntaxKind::LineComment | SyntaxKind::BlockComment => {}
            SyntaxKind::RightParen => close = off,
            SyntaxKind::Comma => comma_after_last = Some(off + 1),
            _ => {
                last_end = Some(off + c.len());
                comma_after_last = None;
            }
        }
        off += c.len();
    }
    let Some(last_end) = last_end else {
        // `()`.
        return Ok(format!("{}({item},){}", &src[..r.start], &src[r.end..]));
    };
    let multiline = src[r.clone()].contains('\n');
    if multiline {
        let line_start = src[..last_end].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let indent: String = src[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        Ok(match comma_after_last {
            Some(c) => splice(c, &format!("\n{indent}{item},")),
            None => splice(last_end, &format!(",\n{indent}{item}")),
        })
    } else {
        let _ = close;
        Ok(match comma_after_last {
            Some(c) => splice(c, &format!(" {item},")),
            None => splice(last_end, &format!(", {item}")),
        })
    }
}

/// What completing a repeating todo changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub repeat: Repeater,
    pub scheduled: Option<(TaskDate, TaskDate)>,
    pub deadline: Option<(TaskDate, TaskDate)>,
    /// The field holding the deadline (`deadline` or its alias `due`).
    pub deadline_field: &'static str,
    /// The appended log item.
    pub logged: TaskDate,
}

/// If `meta` describes an open repeating todo, the rewritten source after
/// completing it at `now` (local time): dates advanced, `status` back to
/// `pending` (when the source has a `status` field), and `now` appended to
/// `log:`. Every edit is a syntax-tree edit of one field.
pub fn complete_source(
    src: &str,
    meta: &Record,
    now: DateTime,
) -> Option<Result<(String, Completion), helia_core::Diagnostic>> {
    let rep: Repeater = match meta.get("repeat") {
        Some(Value::Str(s)) => s.parse().ok()?,
        _ => return None,
    };
    if matches!(meta.get("status").and_then(Value::as_str), Some("done" | "cancelled")) {
        return None;
    }
    let get = |k: &str| meta.get(k).and_then(TaskDate::of_value);
    let scheduled = get("scheduled");
    let (deadline_field, deadline) = match get("deadline") {
        Some(d) => ("deadline", Some(d)),
        None => ("due", get("due")),
    };
    // A repeater without a date starts from the completion day.
    let (ns, nd) = if scheduled.is_none() && deadline.is_none() {
        let base = TaskDate::Day(now.date);
        (Some(add_units(base, rep.unit, rep.n as i64)), None)
    } else {
        rep.advance(scheduled, deadline, now)
    };
    let logged = TaskDate::At(DateTime { second: 0, ..now });
    let run = || -> Result<(String, Completion), helia_core::Diagnostic> {
        let mut s = src.to_string();
        if let Some(n) = ns {
            s = set_meta_field(&s, "scheduled", &str_lit(&n.to_string()))?;
        }
        if let Some(n) = nd {
            s = set_meta_field(&s, deadline_field, &str_lit(&n.to_string()))?;
        }
        if meta_field_expr(&s, "status").is_some() {
            s = set_meta_field(&s, "status", "\"pending\"")?;
        }
        s = append_list_item(&s, "log", &str_lit(&logged.to_string()))?;
        Ok((
            s,
            Completion {
                repeat: rep,
                scheduled: scheduled.zip(ns),
                deadline: deadline.zip(nd),
                deadline_field,
                logged,
            },
        ))
    };
    Some(run())
}

/// Whether a `status` expression (as `Project::set` receives it) is `done`.
pub fn is_done_expr(expr: &str) -> bool {
    matches!(expr.trim(), "\"done\"" | "done")
}

impl crate::project::Project {
    /// The source after completing `id`, when `field` is `status`, `expr` is
    /// `"done"` and the entry is an open repeating todo (see
    /// [`complete_source`]); `None` for every other edit.
    pub(crate) fn complete_repeating(
        &self,
        id: &EntryId,
        field: &str,
        expr: &str,
        src: &str,
    ) -> Option<Result<String, helia_core::Diagnostic>> {
        if field != "status" || !is_done_expr(expr) {
            return None;
        }
        let p = self.slots.get(id)?.p1()?;
        if !has_rel(&p.facts, "todo") {
            return None;
        }
        let now = self.now_stamp().local;
        complete_source(src, &p.module.meta, now).map(|r| r.map(|(s, _)| s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> TaskDate {
        s.parse().unwrap()
    }
    fn now(s: &str) -> DateTime {
        s.parse().unwrap()
    }

    #[test]
    fn repeaters_parse_and_print() {
        for s in ["+1w", "++1m", ".+1d", "+2y", ".+2d/4d", "+3h"] {
            assert_eq!(s.parse::<Repeater>().unwrap().to_string(), s);
        }
        for s in ["1w", "+w", "+0d", "+1x", "", "++", ".+1d/"] {
            assert!(s.parse::<Repeater>().is_err(), "{s}");
        }
        assert_eq!(" ++ 2w ".parse::<Repeater>().unwrap().to_string(), "++2w");
    }

    #[test]
    fn month_ends_and_leap_years() {
        assert_eq!(add_months("2026-01-31".parse().unwrap(), 1).to_string(), "2026-02-28");
        assert_eq!(add_months("2028-01-31".parse().unwrap(), 1).to_string(), "2028-02-29");
        assert_eq!(add_months("2028-02-29".parse().unwrap(), 12).to_string(), "2029-02-28");
        assert_eq!(add_months("2026-12-15".parse().unwrap(), 1).to_string(), "2027-01-15");
        assert_eq!(add_months("2026-03-31".parse().unwrap(), -1).to_string(), "2026-02-28");
        assert_eq!(add_months("2000-02-29".parse().unwrap(), 12 * 100).to_string(), "2100-02-28");
    }

    #[test]
    fn org_semantics() {
        let r = |s: &str| s.parse::<Repeater>().unwrap();
        let t = now("2026-09-25T10:00:00");
        // `+`: once from the old date, even if still past.
        assert_eq!(r("+1w").advance(Some(d("2026-09-01")), None, t).0, Some(d("2026-09-08")));
        // `++`: into the future (after today).
        assert_eq!(r("++1w").advance(Some(d("2026-09-01")), None, t).0, Some(d("2026-09-29")));
        assert_eq!(r("++1d").advance(Some(d("2026-09-25")), None, t).0, Some(d("2026-09-26")));
        // `.+`: from the completion day, keeping the time.
        assert_eq!(r(".+1d").advance(Some(d("2026-09-01T08:30")), None, t).0, Some(d("2026-09-26T08:30")));
        // Deadline follows the primary (scheduled) date.
        let (s, dl) = r(".+1w").advance(Some(d("2026-09-01")), Some(d("2026-09-03")), t);
        assert_eq!((s, dl), (Some(d("2026-10-02")), Some(d("2026-10-04"))));
        let (s, dl) = r("++1m").advance(Some(d("2026-01-31")), Some(d("2026-02-02")), t);
        assert_eq!((s, dl), (Some(d("2026-09-30")), Some(d("2026-10-02"))));
        // Hours.
        assert_eq!(r("+3h").advance(None, Some(d("2026-09-25T22:00")), t).1, Some(d("2026-09-26T01:00")));
        assert_eq!(r("++2h").advance(None, Some(d("2026-09-25T05:00")), t).1, Some(d("2026-09-25T11:00")));
        assert_eq!(r(".+2h").advance(None, Some(d("2026-09-20T05:00")), t).1, Some(d("2026-09-25T12:00")));
    }

    #[test]
    fn effort_and_durations() {
        let e = |s: &str| parse_duration(s);
        assert_eq!(e("1h30m"), Some(90));
        assert_eq!(e("90m"), Some(90));
        assert_eq!(e("2h"), Some(120));
        assert_eq!(e("1:30"), Some(90));
        assert_eq!(e("45"), Some(45));
        assert_eq!(e("1d"), Some(1440));
        assert_eq!(e("1 h 5 m"), Some(65));
        for bad in ["", "h", "1x", "1:75", "1h30"] {
            assert_eq!(e(bad), None, "{bad}");
        }
        assert_eq!(format_minutes(90), "1h30m");
        assert_eq!(format_minutes(45), "45m");
        assert_eq!(format_minutes(120), "2h");
    }

    #[test]
    fn stamps_and_clock_minutes() {
        let s: Stamp = "2026-09-25T09:00+02:00".parse().unwrap();
        assert_eq!(s.offset, Some(120));
        assert_eq!(s.to_string(), "2026-09-25T09:00+02:00");
        let z: Stamp = "2026-09-25T07:00:00Z".parse().unwrap();
        assert_eq!(z.unix(0), s.unix(0));
        let n: Stamp = "2026-09-25T09:00-04:30".parse().unwrap();
        assert_eq!(n.offset, Some(-270));
        let plain: Stamp = "2026-09-25T09:00".parse().unwrap();
        assert_eq!(plain.offset, None);
        // Across a DST change: 01:30-04:00 to 01:30-05:00 is one hour... later.
        let c = ClockEntry {
            start: "2026-11-01T01:30-04:00".parse().unwrap(),
            end: "2026-11-01T01:30-05:00".parse().unwrap(),
            minutes: 0,
        };
        assert_eq!((c.end.unix(0) - c.start.unix(0)) / 60, 60);
        let c = ClockEntry {
            start: "2026-09-25T23:00".parse().unwrap(),
            end: "2026-09-26T01:30".parse().unwrap(),
            minutes: 150,
        };
        assert_eq!(split_by_day(&c), vec![(d("2026-09-25").date(), 60), (d("2026-09-26").date(), 90)]);
    }

    #[test]
    fn appending_to_lists_keeps_layout() {
        let a = |src: &str| append_list_item(src, "log", "\"X\"").unwrap();
        assert_eq!(a("#helia.meta(title: [A])\n"), "#helia.meta(title: [A], log: (\"X\",))\n");
        assert_eq!(a("#helia.meta(log: ())\n"), "#helia.meta(log: (\"X\",))\n");
        assert_eq!(a("#helia.meta(log: (\"a\",))\n"), "#helia.meta(log: (\"a\", \"X\",))\n");
        assert_eq!(a("#helia.meta(log: (\"a\", \"b\"))\n"), "#helia.meta(log: (\"a\", \"b\", \"X\"))\n");
        assert_eq!(a("#helia.meta(log: \"a\")\n"), "#helia.meta(log: (\"a\", \"X\"))\n");
        assert_eq!(
            a("#helia.meta(\n  log: (\n    \"a\", // first\n    \"b\",\n  ),\n)\n"),
            "#helia.meta(\n  log: (\n    \"a\", // first\n    \"b\",\n    \"X\",\n  ),\n)\n"
        );
        assert_eq!(
            a("#helia.meta(\n  log: (\n    \"a\"\n  ),\n)\n"),
            "#helia.meta(\n  log: (\n    \"a\",\n    \"X\"\n  ),\n)\n"
        );
        let clock = append_list_item("#helia.meta(clock: ((\"a\", \"b\"),))\n", "clock", "(\"c\", \"d\")").unwrap();
        assert_eq!(clock, "#helia.meta(clock: ((\"a\", \"b\"), (\"c\", \"d\"),))\n");
    }
}
