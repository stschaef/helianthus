//! Calendar dates and datetimes (proleptic Gregorian, no time zones).
//!
//! Deliberately tiny so every crate agrees on ordering, parsing and
//! arithmetic without pulling a date library into the shared crate.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A calendar date.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

/// A date with a wall-clock time, seconds precision.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        _ => 28,
    }
}

impl Date {
    /// Construct a validated date.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Days since 1970-01-01 (negative before).
    pub fn to_days(self) -> i64 {
        // Howard Hinnant's days_from_civil.
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = self.month as i64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }

    /// Inverse of [`Date::to_days`].
    pub fn from_days(z: i64) -> Self {
        let z = z + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        Self { year: (y + if m <= 2 { 1 } else { 0 }) as i32, month: m, day: d }
    }

    pub fn add_days(self, n: i64) -> Self {
        Self::from_days(self.to_days() + n)
    }

    /// `other - self` in days.
    pub fn days_until(self, other: Date) -> i64 {
        other.to_days() - self.to_days()
    }

    /// ISO weekday, Monday = 1 .. Sunday = 7.
    pub fn weekday(self) -> u8 {
        (((self.to_days() % 7) + 7 + 3) % 7 + 1) as u8
    }

    /// Resolve `HELIA_TODAY` (YYYY-MM-DD) if set, else the system clock (UTC).
    pub fn today() -> Self {
        if let Some(s) = crate::naming::env_var("HELIA_TODAY")
            && let Ok(d) = s.parse()
        {
            return d;
        }
        let secs = unix_now();
        Self::from_days(secs.div_euclid(86400))
    }
}

impl DateTime {
    pub fn new(date: Date, hour: u8, minute: u8, second: u8) -> Option<Self> {
        (hour < 24 && minute < 60 && second < 61).then_some(Self { date, hour, minute, second })
    }

    /// Seconds since the Unix epoch.
    pub fn to_unix(self) -> i64 {
        self.date.to_days() * 86400 + self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64
    }

    pub fn from_unix(s: i64) -> Self {
        let date = Date::from_days(s.div_euclid(86400));
        let r = s.rem_euclid(86400);
        Self { date, hour: (r / 3600) as u8, minute: (r % 3600 / 60) as u8, second: (r % 60) as u8 }
    }

    /// Resolve `HELIA_NOW` (RFC 3339-ish `YYYY-MM-DDTHH:MM:SS`) if set, else the
    /// system clock (UTC).
    pub fn now() -> Self {
        if let Some(s) = crate::naming::env_var("HELIA_NOW")
            && let Ok(d) = s.parse()
        {
            return d;
        }
        let secs = unix_now();
        Self::from_unix(secs)
    }
}

/// Error from parsing a date or datetime.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid date: {0:?}")]
pub struct DateParseError(pub String);

impl FromStr for Date {
    type Err = DateParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || DateParseError(s.to_string());
        let s = s.trim();
        let mut it = s.splitn(3, '-');
        let y = it.next().ok_or_else(err)?.parse().map_err(|_| err())?;
        let m = it.next().ok_or_else(err)?.parse().map_err(|_| err())?;
        let d = it.next().ok_or_else(err)?.parse().map_err(|_| err())?;
        Date::new(y, m, d).ok_or_else(err)
    }
}

impl FromStr for DateTime {
    type Err = DateParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || DateParseError(s.to_string());
        let s = s.trim().trim_end_matches('Z');
        let (d, t) = s.split_once(['T', ' ']).unwrap_or((s, "00:00:00"));
        let date: Date = d.parse()?;
        let mut it = t.split(':');
        let h = it.next().unwrap_or("0").parse().map_err(|_| err())?;
        let mi = it.next().unwrap_or("0").parse().map_err(|_| err())?;
        let se = it.next().unwrap_or("0").split('.').next().unwrap_or("0").parse().map_err(|_| err())?;
        DateTime::new(date, h, mi, se).ok_or_else(err)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}
impl fmt::Debug for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}T{:02}:{:02}:{:02}", self.date, self.hour, self.minute, self.second)
    }
}
impl fmt::Debug for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

macro_rules! str_serde {
    ($t:ty) => {
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}
str_serde!(Date);
str_serde!(DateTime);

/// Seconds since the Unix epoch from the system clock. `wasm32-unknown-unknown`
/// has no clock (`SystemTime::now` panics there), so it reads as the epoch;
/// hosts on that target supply the date through `Host::today`.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn unix_now() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_days() {
        for z in -800_000..800_000i64 {
            if z % 997 != 0 {
                continue;
            }
            assert_eq!(Date::from_days(z).to_days(), z);
        }
        assert_eq!(Date::new(1970, 1, 1).unwrap().to_days(), 0);
        assert_eq!(Date::new(2026, 9, 24).unwrap().weekday(), 4);
    }

    #[test]
    fn parse() {
        assert_eq!("2026-09-24".parse::<Date>().unwrap(), Date::new(2026, 9, 24).unwrap());
        assert!("2026-02-30".parse::<Date>().is_err());
        let dt: DateTime = "2026-09-24T10:11:12Z".parse().unwrap();
        assert_eq!(dt.to_string(), "2026-09-24T10:11:12");
        assert_eq!(DateTime::from_unix(dt.to_unix()), dt);
    }
}
