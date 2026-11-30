//! Clocking (docs/manual/tasks.md, "Clocking"): `helia clock in ID`, `helia clock
//! out`, `helia clock status`, `helia clock cancel`, `helia clock report`, and the
//! daemon methods `clock.*`.
//!
//! Closed clock intervals are data on the entry: a `clock:` list of
//! `(start, end)` pairs in its `helia.meta` call, appended by a syntax-tree
//! edit on clock-out. The running clock lives only in `.helia/clock.json`
//! (untracked local state) until then, so it survives crashes and restarts
//! of the CLI, the daemon or the editor. Timestamps are local wall-clock
//! times with an explicit UTC offset (`2026-09-25T09:00+02:00`); the offset
//! comes from `[time] zone` in `helia.toml` (`"local"` (default), `"UTC"`,
//! or a fixed `"+02:00"`). `HELIA_NOW` (optionally with an offset) pins the
//! current time, else `HELIA_TODAY` pins it to midnight of that day.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Date, DateTime, Diagnostic, EntryId, Hash, codes};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::edit::str_lit;
use crate::project::Project;
use crate::tasks::{Stamp, append_list_item, clock_entries, split_by_day};

/// Diagnostic code of clock errors.
pub const E_CLOCK: &str = "E-CLOCK";

/// State file of the running clock, relative to the project root.
pub const CLOCK_FILE: &str = ".helia/clock.json";

/// The time zone for new timestamps (`[time] zone`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Zone {
    /// The system's local zone (chrono; DST-aware).
    Local,
    /// A fixed offset in minutes east of UTC (`"UTC"` is 0).
    Fixed(i32),
}

/// `[time]` in `helia.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeConfig {
    pub zone: Zone,
    /// A running clock older than this many hours is stale (default 12).
    pub stale_hours: i64,
}

impl Default for TimeConfig {
    fn default() -> Self {
        TimeConfig { zone: Zone::Local, stale_hours: 12 }
    }
}

/// `"+02:00"`, `"-0430"`, `"UTC"`, `"Z"` → minutes east of UTC.
pub fn parse_offset(s: &str) -> Option<i32> {
    let s = s.trim();
    if matches!(s, "UTC" | "utc" | "Z" | "GMT") {
        return Some(0);
    }
    let sign = match s.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let body = &s[1..];
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h, m),
        None if body.len() == 4 => (&body[..2], &body[2..]),
        None => (body, "0"),
    };
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 23 && m <= 59).then_some(sign * (h * 60 + m))
}

impl TimeConfig {
    pub fn parse(text: &str) -> TimeConfig {
        let mut c = TimeConfig::default();
        let Ok(v) = text.parse::<toml::Table>() else { return c };
        let Some(t) = v.get("time").and_then(|t| t.as_table()) else { return c };
        if let Some(z) = t.get("zone").and_then(|z| z.as_str()) {
            c.zone = if z == "local" { Zone::Local } else { parse_offset(z).map(Zone::Fixed).unwrap_or(Zone::Local) };
        }
        if let Some(h) = t.get("clock-stale-hours").and_then(|h| h.as_integer()) {
            c.stale_hours = h.max(1);
        }
        c
    }

    /// The offset for `local` wall-clock time in this zone.
    pub fn offset_at(&self, local: DateTime) -> i32 {
        match self.zone {
            Zone::Fixed(o) => o,
            Zone::Local => local_offset_at(local),
        }
    }

    /// The offset assumed for stored timestamps written without one.
    pub fn default_offset(&self) -> i32 {
        match self.zone {
            Zone::Fixed(o) => o,
            Zone::Local => {
                use chrono::Offset;
                chrono::Local::now().offset().fix().local_minus_utc() / 60
            }
        }
    }
}

fn local_offset_at(local: DateTime) -> i32 {
    use chrono::{Offset, TimeZone};
    let naive = chrono::NaiveDate::from_ymd_opt(local.date.year, local.date.month as u32, local.date.day as u32)
        .and_then(|d| d.and_hms_opt(local.hour as u32, local.minute as u32, local.second.min(59) as u32));
    match naive.and_then(|n| chrono::Local.from_local_datetime(&n).earliest()) {
        Some(t) => t.offset().fix().local_minus_utc() / 60,
        None => chrono::Local::now().offset().fix().local_minus_utc() / 60,
    }
}

/// The current time as a stamp with an offset: `HELIA_NOW` (its offset, or
/// the zone's), else midnight of `HELIA_TODAY`, else the system clock in the
/// zone. Seconds are dropped.
pub fn local_now(cfg: &TimeConfig) -> Stamp {
    if let Some(s) = helia_core::naming::env_var("HELIA_NOW")
        && let Ok(st) = s.parse::<Stamp>()
    {
        let offset = st.offset.unwrap_or_else(|| cfg.offset_at(st.local));
        return Stamp { local: DateTime { second: 0, ..st.local }, offset: Some(offset) };
    }
    if let Some(s) = helia_core::naming::env_var("HELIA_TODAY")
        && let Ok(d) = s.parse::<Date>()
    {
        let local = DateTime { date: d, hour: 0, minute: 0, second: 0 };
        return Stamp { local, offset: Some(cfg.offset_at(local)) };
    }
    let utc = DateTime::now().to_unix();
    let offset = match cfg.zone {
        Zone::Fixed(o) => o,
        Zone::Local => {
            use chrono::Offset;
            chrono::Local::now().offset().fix().local_minus_utc() / 60
        }
    };
    let local = DateTime::from_unix(utc + 60 * offset as i64);
    Stamp { local: DateTime { second: 0, ..local }, offset: Some(offset) }
}

type TimeCache = HashMap<Utf8PathBuf, (Hash, Arc<TimeConfig>)>;
static TIME_CACHE: LazyLock<Mutex<TimeCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The running clock as stored in `.helia/clock.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningClock {
    pub id: String,
    pub start: String,
}

/// `helia clock status` / `clock.status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockStatus {
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// Minutes since start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<i64>,
    /// A clock left running (crash, forgotten clock-out): older than
    /// `[time] clock-stale-hours`, started in the future, on an entry that
    /// no longer exists, or an unreadable state file.
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Today's clocked minutes of the running entry (closed intervals).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub today_minutes: Option<i64>,
}

/// One closed interval written by clock-out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockOut {
    pub id: String,
    pub start: String,
    pub end: String,
    pub minutes: i64,
    pub path: String,
}

/// `helia clock in` / `clock.in`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockIn {
    pub id: String,
    pub start: String,
    /// The clock that was running on another entry and was closed first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<ClockOut>,
    /// Already clocked in to this entry (nothing changed).
    #[serde(default)]
    pub already: bool,
}

/// Grouping of a clock report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportBy {
    Entry,
    Tag,
    Day,
}

impl std::str::FromStr for ReportBy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "entry" => Ok(ReportBy::Entry),
            "tag" => Ok(ReportBy::Tag),
            "day" => Ok(ReportBy::Day),
            o => Err(format!("unknown grouping `{o}` (entry, tag or day)")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportRow {
    /// Entry ID, tag (`(untagged)` for none) or day.
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub minutes: i64,
}

/// `helia clock report` / `clock.report`: clocked minutes within `[from, to]`
/// (whole local days; intervals across midnight are split), grouped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockReport {
    pub from: Option<String>,
    pub to: Option<String>,
    pub by: ReportBy,
    pub rows: Vec<ReportRow>,
    /// Sum of the entries' minutes (with `by: tag` an entry with two tags
    /// counts in both rows but once in the total).
    pub total: i64,
}

impl ClockReport {
    pub fn render(&self) -> String {
        let w = self.rows.iter().map(|r| r.key.chars().count()).max().unwrap_or(0).max(5);
        let mut s = String::new();
        let range = match (&self.from, &self.to) {
            (None, None) => "all time".to_string(),
            (f, t) => format!("{} .. {}", f.as_deref().unwrap_or("…"), t.as_deref().unwrap_or("…")),
        };
        s.push_str(&format!("Clock report by {:?} ({range})\n", self.by).to_lowercase().replacen("clock", "Clock", 1));
        for r in &self.rows {
            let t = r.title.as_deref().map(|t| format!("  {t}")).unwrap_or_default();
            s.push_str(&format!("{:<w$}  {:>7}{t}\n", r.key, fmt_hm(r.minutes)));
        }
        s.push_str(&format!("{:<w$}  {:>7}\n", "Total", fmt_hm(self.total)));
        s
    }
}

/// `90` → `1:30` (org's clock-table format).
pub fn fmt_hm(m: i64) -> String {
    format!("{}:{:02}", m / 60, m % 60)
}

/// A named range relative to `today`: `today`, `yesterday`, `week` (the
/// ISO week, Monday to Sunday), `last-week`, `month`, `last-month`,
/// `year`, `all`.
pub fn named_range(name: &str, today: Date) -> Result<(Option<Date>, Option<Date>), String> {
    let monday = today.add_days(-(today.weekday() as i64 - 1));
    let first = Date::new(today.year, today.month, 1).unwrap();
    Ok(match name {
        "today" => (Some(today), Some(today)),
        "yesterday" => (Some(today.add_days(-1)), Some(today.add_days(-1))),
        "week" => (Some(monday), Some(monday.add_days(6))),
        "last-week" => (Some(monday.add_days(-7)), Some(monday.add_days(-1))),
        "month" => (Some(first), Some(crate::tasks::add_months(first, 1).add_days(-1))),
        "last-month" => (Some(crate::tasks::add_months(first, -1)), Some(first.add_days(-1))),
        "year" => (Some(Date::new(today.year, 1, 1).unwrap()), Some(Date::new(today.year, 12, 31).unwrap())),
        "all" => (None, None),
        o => {
            return Err(format!(
                "unknown range `{o}` (today, yesterday, week, last-week, month, last-month, year, all)"
            ));
        }
    })
}

fn err(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(E_CLOCK, msg)
}

fn read_state(root: &Utf8Path) -> Result<Option<RunningClock>, String> {
    let p = root.join(CLOCK_FILE);
    match std::fs::read_to_string(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{p}: {e}")),
        Ok(t) => serde_json::from_str::<RunningClock>(&t).map(Some).map_err(|e| format!("{p}: {e}")),
    }
}

fn write_state(root: &Utf8Path, st: Option<&RunningClock>) -> Result<(), Diagnostic> {
    let p = root.join(CLOCK_FILE);
    match st {
        None => match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(err(format!("{p}: {e}"))),
            _ => Ok(()),
        },
        Some(s) => {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).map_err(|e| err(format!("{dir}: {e}")))?;
            }
            let text = serde_json::to_string_pretty(s).unwrap_or_default() + "\n";
            helia_store::atomic_write(&p, text.as_bytes()).map_err(|e| err(format!("{p}: {e}")))
        }
    }
}

impl Project {
    /// `[time]` of `helia.toml` (cached per config revision).
    pub fn time_config(&self) -> Arc<TimeConfig> {
        let mut cache = TIME_CACHE.lock();
        if let Some((h, c)) = cache.get(&self.root)
            && *h == self.config_hash
        {
            return c.clone();
        }
        let text = std::fs::read_to_string(helia_core::naming::config_path(&self.root)).unwrap_or_default();
        let c = Arc::new(TimeConfig::parse(&text));
        cache.insert(self.root.clone(), (self.config_hash, c.clone()));
        c
    }

    /// The current time in the project's zone (see [`local_now`]).
    pub fn now_stamp(&self) -> Stamp {
        local_now(&self.time_config())
    }

    fn title_text(&self, id: &EntryId) -> Option<String> {
        let p = self.slots.get(id)?.p1()?;
        p.info.title.as_ref().map(|t| t.plain_text()).filter(|t| !t.trim().is_empty())
    }

    /// The running clock, if any (`helia clock status`).
    pub fn clock_status(&mut self) -> ClockStatus {
        self.analyze();
        let cfg = self.time_config();
        let mut st = ClockStatus {
            running: false,
            id: None,
            title: None,
            start: None,
            minutes: None,
            stale: false,
            reason: None,
            today_minutes: None,
        };
        match read_state(&self.root) {
            Ok(None) => {}
            Err(e) => {
                st.running = true;
                st.stale = true;
                st.reason = Some(format!("unreadable clock state ({e}); run `helia clock cancel`"));
            }
            Ok(Some(rc)) => {
                st.running = true;
                let id = EntryId::new(&rc.id);
                st.title = self.title_text(&id);
                st.id = Some(rc.id.clone());
                st.start = Some(rc.start.clone());
                let now = local_now(&cfg);
                match rc.start.parse::<Stamp>() {
                    Err(_) => {
                        st.stale = true;
                        st.reason = Some(format!("unreadable start time {:?}", rc.start));
                    }
                    Ok(start) => {
                        let off = cfg.default_offset();
                        let mins = (now.unix(off) - start.unix(off)) / 60;
                        st.minutes = Some(mins.max(0));
                        if mins < 0 {
                            st.stale = true;
                            st.reason = Some("the clock starts in the future".into());
                        } else if mins > cfg.stale_hours * 60 {
                            st.stale = true;
                            st.reason = Some(format!(
                                "running for more than {} hours (crash or forgotten clock-out?)",
                                cfg.stale_hours
                            ));
                        }
                    }
                }
                if !self.is_project_entry(&id) {
                    st.stale = true;
                    st.reason = Some(format!("no project entry `{}`", rc.id));
                } else if let Some(p) = self.slots.get(&id).and_then(|s| s.p1()) {
                    let today = now.local.date;
                    let m: i64 = clock_entries(&p.module.meta, cfg.default_offset())
                        .iter()
                        .flat_map(split_by_day)
                        .filter(|(d, _)| *d == today)
                        .map(|(_, m)| m)
                        .sum();
                    st.today_minutes = Some(m);
                }
            }
        }
        st
    }

    /// Start the clock on `id` (`helia clock in`). A clock running on another
    /// entry is closed first (at the same time), unless it is stale: then
    /// nothing changes and the error says how to resolve it.
    pub fn clock_in(&mut self, id: &EntryId, at: Option<Stamp>) -> Result<ClockIn, Diagnostic> {
        self.analyze();
        if !self.is_project_entry(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no project entry `{id}`")));
        }
        let now = at.unwrap_or_else(|| self.now_stamp());
        let status = self.clock_status();
        let mut closed = None;
        if status.running {
            if status.stale {
                return Err(err(format!(
                    "a stale clock is running{}{}: {}; close it with `helia clock out --at TIME` or discard it with `helia clock cancel`",
                    status.id.as_deref().map(|i| format!(" on {i}")).unwrap_or_default(),
                    status.start.as_deref().map(|s| format!(" since {s}")).unwrap_or_default(),
                    status.reason.as_deref().unwrap_or("stale"),
                )));
            }
            if status.id.as_deref() == Some(id.as_str()) {
                return Ok(ClockIn {
                    id: id.to_string(),
                    start: status.start.unwrap_or_default(),
                    closed: None,
                    already: true,
                });
            }
            closed = Some(self.clock_out(Some(now))?);
        }
        let rc = RunningClock { id: id.to_string(), start: now.to_string() };
        write_state(&self.root, Some(&rc))?;
        Ok(ClockIn { id: rc.id, start: rc.start, closed, already: false })
    }

    /// Stop the running clock (`helia clock out`, at `at` or now): append
    /// `(start, end)` to the entry's `clock:` list and clear the state.
    pub fn clock_out(&mut self, at: Option<Stamp>) -> Result<ClockOut, Diagnostic> {
        self.analyze();
        let rc = match read_state(&self.root) {
            Ok(Some(rc)) => rc,
            Ok(None) => return Err(err("no clock is running")),
            Err(e) => return Err(err(format!("unreadable clock state ({e}); run `helia clock cancel`"))),
        };
        let id = EntryId::new(&rc.id);
        if !self.is_project_entry(&id) {
            return Err(err(format!(
                "the running clock is on `{}`, which is no longer a project entry; run `helia clock cancel`",
                rc.id
            )));
        }
        let start: Stamp = rc.start.parse().map_err(|_| err(format!("unreadable start time {:?}", rc.start)))?;
        let end = at.unwrap_or_else(|| self.now_stamp());
        let off = self.time_config().default_offset();
        let minutes = (end.unix(off) - start.unix(off)) / 60;
        if minutes < 0 {
            return Err(err(format!("clock-out time {end} is before the start {start}")));
        }
        let path = self.entry_file(&id).expect("project entries have files");
        let src = std::fs::read_to_string(&path).map_err(|e| Diagnostic::error(codes::E_IO, format!("{path}: {e}")))?;
        let item = format!("({}, {})", str_lit(&start.to_string()), str_lit(&end.to_string()));
        let new = append_list_item(&src, "clock", &item)?;
        helia_store::atomic_write(&path, new.as_bytes())
            .map_err(|e| Diagnostic::error(codes::E_IO, format!("{path}: {e}")))?;
        write_state(&self.root, None)?;
        self.apply_changes(std::slice::from_ref(&path));
        Ok(ClockOut { id: rc.id, start: start.to_string(), end: end.to_string(), minutes, path: path.to_string() })
    }

    /// Discard the running clock without recording it (`helia clock cancel`).
    pub fn clock_cancel(&mut self) -> Result<Option<RunningClock>, Diagnostic> {
        let old = read_state(&self.root).ok().flatten();
        write_state(&self.root, None)?;
        Ok(old)
    }

    /// Clocked time in `[from, to]` (inclusive local days; `None`: open),
    /// grouped `by` entry, tag or day, over the project's entries.
    pub fn clock_report(&mut self, from: Option<Date>, to: Option<Date>, by: ReportBy) -> ClockReport {
        self.analyze();
        let off = self.time_config().default_offset();
        let mut groups: BTreeMap<String, i64> = BTreeMap::new();
        let mut titles: BTreeMap<String, String> = BTreeMap::new();
        let mut total = 0;
        let mut ids: Vec<&EntryId> = self.slots.keys().collect();
        ids.sort();
        for id in ids {
            let Some(slot) = self.slots.get(id) else { continue };
            if slot.is_base() || slot.is_bib() {
                continue;
            }
            let Some(p) = slot.p1() else { continue };
            let days: Vec<(Date, i64)> = clock_entries(&p.module.meta, off)
                .iter()
                .flat_map(split_by_day)
                .filter(|(d, _)| from.is_none_or(|f| *d >= f) && to.is_none_or(|t| *d <= t))
                .collect();
            let sum: i64 = days.iter().map(|(_, m)| m).sum();
            if days.is_empty() {
                continue;
            }
            total += sum;
            match by {
                ReportBy::Entry => {
                    *groups.entry(id.to_string()).or_default() += sum;
                    if let Some(t) = self.title_text(id) {
                        titles.insert(id.to_string(), t);
                    }
                }
                ReportBy::Day => {
                    for (d, m) in days {
                        *groups.entry(d.to_string()).or_default() += m;
                    }
                }
                ReportBy::Tag => {
                    let mut tags: Vec<String> = p
                        .facts
                        .iter()
                        .filter(|f| f.relation.as_str() == "tag")
                        .filter_map(|f| f.args.get(1).and_then(|t| t.as_text()).map(str::to_string))
                        .collect();
                    tags.sort();
                    tags.dedup();
                    if tags.is_empty() {
                        tags.push("(untagged)".into());
                    }
                    for t in tags {
                        *groups.entry(t).or_default() += sum;
                    }
                }
            }
        }
        let mut rows: Vec<ReportRow> = groups
            .into_iter()
            .map(|(key, minutes)| ReportRow { title: titles.get(&key).cloned(), key, minutes })
            .collect();
        if by != ReportBy::Day {
            rows.sort_by(|a, b| b.minutes.cmp(&a.minutes).then_with(|| a.key.cmp(&b.key)));
        }
        ClockReport { from: from.map(|d| d.to_string()), to: to.map(|d| d.to_string()), by, rows, total }
    }

    /// Today in the project's zone (for named report ranges).
    pub fn local_today(&self) -> Date {
        self.now_stamp().local.date
    }

    /// A user-given time (`--at`): `HH:MM` today, or `YYYY-MM-DDTHH:MM`
    /// with an optional offset; without one, the zone's offset is attached.
    pub fn parse_at(&self, s: &str) -> Result<Stamp, String> {
        let t = s.trim();
        let full = if t.len() <= 5 && t.contains(':') { format!("{}T{t}", self.local_today()) } else { t.to_string() };
        let mut st =
            full.parse::<Stamp>().map_err(|_| format!("invalid time {s:?} (HH:MM or YYYY-MM-DDTHH:MM[±HH:MM])"))?;
        if st.offset.is_none() {
            st.offset = Some(self.time_config().offset_at(st.local));
        }
        Ok(st)
    }

    /// [`Project::clock_report`] from a named range (default `week` when
    /// neither `from` nor `to` is given; they override its ends), dates as
    /// text, and a grouping name (`helia clock report`, `clock.report`).
    pub fn clock_report_named(
        &mut self,
        range: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        by: &str,
    ) -> Result<ClockReport, String> {
        let by: ReportBy = by.parse()?;
        let date = |k: &str, v: Option<&str>| -> Result<Option<Date>, String> {
            v.map(|s| s.parse::<Date>().map_err(|_| format!("invalid {k} date {s:?}"))).transpose()
        };
        let (mut f, mut t) = (date("from", from)?, date("to", to)?);
        let range = range.or(if f.is_none() && t.is_none() { Some("week") } else { None });
        if let Some(r) = range {
            let (a, b) = named_range(r, self.local_today())?;
            f = f.or(a);
            t = t.or(b);
        }
        Ok(self.clock_report(f, t, by))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_and_config() {
        assert_eq!(parse_offset("+02:00"), Some(120));
        assert_eq!(parse_offset("-0430"), Some(-270));
        assert_eq!(parse_offset("UTC"), Some(0));
        assert_eq!(parse_offset("+25:00"), None);
        assert_eq!(parse_offset("Europe/Paris"), None);
        let c = TimeConfig::parse("[time]\nzone = \"-05:00\"\nclock-stale-hours = 3\n");
        assert_eq!(c, TimeConfig { zone: Zone::Fixed(-300), stale_hours: 3 });
        assert_eq!(TimeConfig::parse("").zone, Zone::Local);
    }

    #[test]
    fn ranges() {
        let t: Date = "2026-09-24".parse().unwrap(); // a Thursday
        let r = |n: &str| named_range(n, t).unwrap();
        let d = |s: &str| Some(s.parse::<Date>().unwrap());
        assert_eq!(r("week"), (d("2026-09-21"), d("2026-09-27")));
        assert_eq!(r("last-week"), (d("2026-09-14"), d("2026-09-20")));
        assert_eq!(r("month"), (d("2026-09-01"), d("2026-09-30")));
        assert_eq!(r("last-month"), (d("2026-08-01"), d("2026-08-31")));
        assert_eq!(r("today"), (d("2026-09-24"), d("2026-09-24")));
        assert_eq!(r("all"), (None, None));
        assert!(named_range("fortnight", t).is_err());
        assert_eq!(fmt_hm(90), "1:30");
    }
}
