//! `calendar.ics` (RFC 5545): todos with a due date as `VTODO`s, and
//! optionally the entries a `[calendar] query` selects as all-day
//! `VEVENT`s on their `date`. Any calendar application can subscribe to the
//! published file (read-only); changes come back through the widget edit
//! outbox (`helia apply`).
//!
//! Output is deterministic: components are sorted, UIDs derive from entry
//! IDs, and `DTSTAMP` is the build date (`HELIA_NOW` when set, else midnight
//! UTC of `HELIA_TODAY` / today), never the wall clock of the write.

use std::sync::Arc;

use helia_core::{Date, DateTime, Diagnostic, EntryId, Term};

use crate::ctx::ProfileCtx;
use crate::project::Project;

/// An output file: its path under the profile output and its bytes.
type OutputFile = (String, Arc<[u8]>);

/// Output path of the calendar, relative to the output root.
pub const CALENDAR_FILE: &str = "calendar.ics";

/// What to export (see `[calendar]` in docs/manual/configuration.md).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarOptions {
    /// Datalog program whose first column selects entries exported as
    /// events on their `date`.
    pub query: Option<String>,
    /// Include done and cancelled todos.
    pub include_done: bool,
    /// `X-WR-CALNAME`.
    pub name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Day(Date),
    At(DateTime),
}

impl When {
    /// Chronological sort key: a date sorts before times on that day.
    fn key(&self) -> (Date, u8, u8, u8, u8) {
        match self {
            When::Day(d) => (*d, 0, 0, 0, 0),
            When::At(t) => (t.date, 1, t.hour, t.minute, t.second),
        }
    }

    fn of(t: &Term) -> Option<When> {
        match t {
            Term::Date(d) => Some(When::Day(*d)),
            Term::DateTime(d) => Some(When::At(*d)),
            Term::Str(s) if !s.is_empty() => {
                if let Ok(d) = s.parse::<DateTime>() {
                    Some(When::At(d))
                } else {
                    s.parse::<Date>().ok().map(When::Day)
                }
            }
            _ => None,
        }
    }

    /// `;VALUE=DATE:20260924` or `:20260924T120000` (floating local time).
    fn prop(&self, name: &str) -> String {
        match self {
            When::Day(d) => format!("{name};VALUE=DATE:{}", ics_date(d)),
            When::At(t) => format!("{name}:{}", ics_datetime(t)),
        }
    }
}

fn ics_date(d: &Date) -> String {
    format!("{:04}{:02}{:02}", d.year, d.month, d.day)
}

fn ics_datetime(t: &DateTime) -> String {
    format!("{}T{:02}{:02}{:02}", ics_date(&t.date), t.hour, t.minute, t.second)
}

/// Escape a TEXT value (RFC 5545 3.3.11).
pub fn escape_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            ';' => o.push_str("\\;"),
            ',' => o.push_str("\\,"),
            '\n' => o.push_str("\\n"),
            '\r' => {}
            c if c.is_control() => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// Fold a content line to at most 75 octets per physical line (RFC 5545
/// 3.1), never splitting a UTF-8 character; lines end with CRLF.
pub fn fold_line(line: &str, out: &mut String) {
    let mut width = 0;
    let mut limit = 75;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > limit {
            out.push_str("\r\n ");
            width = 1;
            limit = 75;
        }
        out.push(c);
        width += n;
    }
    out.push_str("\r\n");
}

struct Item {
    when: When,
    id: EntryId,
    lines: Vec<String>,
}

impl Project {
    /// The calendar of what `profile` publishes (`None`: the default
    /// profile), as `calendar.ics` text.
    pub fn calendar(&mut self, profile: Option<&str>, opts: &CalendarOptions) -> Result<String, Diagnostic> {
        self.analyze();
        let prof = self.profile_ctx(profile);
        self.calendar_for(&prof, opts)
    }

    /// `calendar.ics` (output path, bytes) for a build, when `[calendar]`
    /// enables it.
    pub(crate) fn calendar_file(&self, prof: &ProfileCtx) -> Option<Result<OutputFile, Diagnostic>> {
        let cfg = self.data_config();
        if !cfg.calendar.enabled {
            return None;
        }
        let opts = CalendarOptions {
            query: cfg.calendar.query.clone(),
            include_done: cfg.calendar.include_done,
            name: cfg.calendar.name.clone(),
        };
        Some(self.calendar_for(prof, &opts).map(|s| (CALENDAR_FILE.to_string(), Arc::from(s.into_bytes()))))
    }

    fn calendar_for(&self, prof: &ProfileCtx, opts: &CalendarOptions) -> Result<String, Diagnostic> {
        let base = self.config.project.base_url.clone().unwrap_or_default();
        let base = base.trim_end_matches('/').to_string();
        let host = {
            let h = base.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
            if h.is_empty() { "helia".to_string() } else { h.to_string() }
        };
        let stamp = match helia_core::naming::env_var("HELIA_NOW").and_then(|s| s.parse::<DateTime>().ok()) {
            Some(t) => format!("{}Z", ics_datetime(&t)),
            None => format!("{}T000000Z", ics_date(&self.today)),
        };
        let url_of = |id: &EntryId| -> Option<String> {
            if base.is_empty() {
                return None;
            }
            let u = self.url_of(prof, id, false)?;
            Some(format!("{base}/{}", u.trim_start_matches('/')))
        };

        let mut ids: Vec<&EntryId> = prof.visible.iter().collect();
        ids.sort();
        let mut todos: Vec<Item> = Vec::new();
        let mut todo_ids = std::collections::HashSet::new();
        for id in &ids {
            let Some(p) = self.slots.get(*id).and_then(|s| s.p1()) else { continue };
            // Task facts derived by crate::tasks (scheduled, deadline, repeat, habit).
            let facts: &[helia_core::Fact] = self.applied.get(*id).map(|(_, f)| f.as_slice()).unwrap_or(&p.facts);
            let Some(todo) = facts.iter().find(|f| f.relation.as_str() == "todo") else { continue };
            let status = todo.args.get(1).and_then(Term::as_text).unwrap_or("pending").to_string();
            let fact_arg = |rel: &str| facts.iter().find(|f| f.relation.as_str() == rel).and_then(|f| f.args.get(1));
            let start = fact_arg("scheduled").and_then(When::of);
            let due = fact_arg("deadline").and_then(When::of).or_else(|| todo.args.get(2).and_then(When::of));
            let repeat = fact_arg("repeat").and_then(Term::as_text).map(str::to_string);
            let habit = facts.iter().any(|f| f.relation.as_str() == "habit");
            let Some(first) = start.or(due) else { continue };
            todo_ids.insert((*id).clone());
            if !opts.include_done && matches!(status.as_str(), "done" | "cancelled") {
                continue;
            }
            let meta = |key: &str| {
                p.facts
                    .iter()
                    .find(|f| f.relation.as_str() == "meta" && f.args.get(1).and_then(Term::as_text) == Some(key))
                    .and_then(|f| f.args.get(2))
                    .and_then(Term::as_text)
                    .map(str::to_string)
            };
            let title = p.info.title.as_ref().map(|t| t.plain_text()).filter(|t| !t.trim().is_empty());
            let mut lines = vec![
                "BEGIN:VTODO".to_string(),
                format!("UID:{}@{}", escape_text(id.as_str()), host),
                format!("DTSTAMP:{stamp}"),
                format!("SUMMARY:{}", escape_text(title.as_deref().unwrap_or(id.as_str()))),
                format!(
                    "STATUS:{}",
                    match status.as_str() {
                        "in-progress" => "IN-PROCESS",
                        "done" => "COMPLETED",
                        "cancelled" => "CANCELLED",
                        _ => "NEEDS-ACTION",
                    }
                ),
            ];
            if let Some(pr) = meta("priority") {
                let n = match pr.as_str() {
                    "high" => Some(1),
                    "medium" => Some(5),
                    "low" => Some(9),
                    _ => None,
                };
                if let Some(n) = n {
                    lines.push(format!("PRIORITY:{n}"));
                }
            }
            lines.splice(4..4, date_lines(start, due, repeat.as_deref(), habit));
            let mut tags = tags_of(&p.facts);
            if habit {
                tags.push("habit".into());
                tags.sort();
                tags.dedup();
            }
            if !tags.is_empty() {
                lines.push(format!("CATEGORIES:{}", tags.iter().map(|t| escape_text(t)).collect::<Vec<_>>().join(",")));
            }
            if let Some(u) = url_of(id) {
                lines.push(format!("URL:{u}"));
            }
            lines.push("END:VTODO".into());
            todos.push(Item { when: first, id: (*id).clone(), lines });
        }

        let mut events: Vec<Item> = Vec::new();
        if let Some(q) = opts.query.as_deref() {
            let view = self.fact_view(prof);
            let store = view.as_deref().unwrap_or(&self.facts);
            let rows = self.engine.run(store, q, None, self.today)?;
            let mut seen = std::collections::HashSet::new();
            for row in &rows.rows {
                let id = match row.first() {
                    Some(Term::Entry(e)) => e.clone(),
                    Some(t) => match t.as_text() {
                        Some(s) => EntryId::new(s),
                        None => continue,
                    },
                    None => continue,
                };
                if !prof.is_visible(&id) || todo_ids.contains(&id) || !seen.insert(id.clone()) {
                    continue;
                }
                let Some(p) = self.slots.get(&id).and_then(|s| s.p1()) else { continue };
                let Some(when) = p
                    .facts
                    .iter()
                    .find(|f| f.relation.as_str() == "date")
                    .and_then(|f| f.args.get(1))
                    .and_then(When::of)
                else {
                    continue;
                };
                let title = p.info.title.as_ref().map(|t| t.plain_text()).filter(|t| !t.trim().is_empty());
                let mut lines = vec![
                    "BEGIN:VEVENT".to_string(),
                    format!("UID:{}@{}", escape_text(id.as_str()), host),
                    format!("DTSTAMP:{stamp}"),
                    format!("SUMMARY:{}", escape_text(title.as_deref().unwrap_or(id.as_str()))),
                    when.prop("DTSTART"),
                    "TRANSP:TRANSPARENT".to_string(),
                ];
                let tags = tags_of(&p.facts);
                if !tags.is_empty() {
                    lines.push(format!(
                        "CATEGORIES:{}",
                        tags.iter().map(|t| escape_text(t)).collect::<Vec<_>>().join(",")
                    ));
                }
                if let Some(u) = url_of(&id) {
                    lines.push(format!("URL:{u}"));
                }
                lines.push("END:VEVENT".into());
                events.push(Item { when, id, lines });
            }
        }
        todos.sort_by(|a, b| a.when.key().cmp(&b.when.key()).then_with(|| a.id.cmp(&b.id)));
        events.sort_by(|a, b| a.when.key().cmp(&b.when.key()).then_with(|| a.id.cmp(&b.id)));

        let name = opts.name.clone().unwrap_or_else(|| if base.is_empty() { "helia".into() } else { base.clone() });
        let mut out = String::new();
        for l in [
            "BEGIN:VCALENDAR".to_string(),
            "VERSION:2.0".to_string(),
            "PRODID:-//helia//Helianthus project calendar//EN".to_string(),
            "CALSCALE:GREGORIAN".to_string(),
            "METHOD:PUBLISH".to_string(),
            format!("X-WR-CALNAME:{}", escape_text(&name)),
        ] {
            fold_line(&l, &mut out);
        }
        for item in todos.iter().chain(events.iter()) {
            for l in &item.lines {
                fold_line(l, &mut out);
            }
        }
        fold_line("END:VCALENDAR", &mut out);
        Ok(out)
    }
}

/// DTSTART (scheduled), DUE (deadline), RRULE and X-HELIA-REPEAT lines of a
/// VTODO. DUE and DTSTART share a value type (RFC 5545): a date deadline
/// with a timed start is due at 23:59 that day, a date start with a timed
/// deadline starts at midnight; a start not before the deadline is dropped.
/// A repeating todo without a start starts on its deadline (RRULE needs
/// DTSTART). Habits without a repeater recur daily.
fn date_lines(start: Option<When>, due: Option<When>, repeat: Option<&str>, habit: bool) -> Vec<String> {
    let (mut start, mut due) = (start, due);
    match (start, due) {
        (Some(When::At(_)), Some(When::Day(d))) => {
            due = Some(When::At(DateTime { date: d, hour: 23, minute: 59, second: 0 }));
        }
        (Some(When::Day(d)), Some(When::At(_))) => {
            start = Some(When::At(DateTime { date: d, hour: 0, minute: 0, second: 0 }));
        }
        _ => {}
    }
    if let (Some(s), Some(d)) = (start, due)
        && s.key() >= d.key()
    {
        start = None;
    }
    let rep = repeat.and_then(|r| r.parse::<crate::tasks::Repeater>().ok());
    let rrule = rep.map(|r| r.rrule()).or_else(|| habit.then(|| "FREQ=DAILY;INTERVAL=1".to_string()));
    if rrule.is_some() && start.is_none() {
        start = due;
    }
    let mut out = Vec::new();
    if let Some(s) = start {
        out.push(s.prop("DTSTART"));
    }
    if let Some(d) = due {
        out.push(d.prop("DUE"));
    }
    if let Some(r) = rrule {
        out.push(format!("RRULE:{r}"));
    }
    if let Some(r) = rep {
        out.push(format!("X-HELIA-REPEAT:{r}"));
    }
    out
}

fn tags_of(facts: &[helia_core::Fact]) -> Vec<String> {
    let mut tags: Vec<String> = facts
        .iter()
        .filter(|f| f.relation.as_str() == "tag")
        .filter_map(|f| f.args.get(1).and_then(Term::as_text).map(str::to_string))
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_and_folding() {
        assert_eq!(escape_text("a,b;c\\d\ne\r"), "a\\,b\\;c\\\\d\\ne");
        let mut out = String::new();
        fold_line(&format!("SUMMARY:{}", "x".repeat(200)), &mut out);
        for l in out.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(l.len() <= 75, "{} octets", l.len());
        }
        assert_eq!(out.replace("\r\n ", ""), format!("SUMMARY:{}\r\n", "x".repeat(200)));
        // Multi-byte characters are never split.
        let mut out = String::new();
        let long = format!("SUMMARY:{}", "é".repeat(80));
        fold_line(&long, &mut out);
        for l in out.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(l.len() <= 75);
            assert!(std::str::from_utf8(l.as_bytes()).is_ok());
        }
        assert_eq!(out.replace("\r\n ", ""), format!("{long}\r\n"));
    }
}
