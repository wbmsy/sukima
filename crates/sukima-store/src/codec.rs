//! Conversions between domain values and SQLite columns.

use chrono::{DateTime, Utc};
use sukima_core::{Energy, Hlc, Place, Priority, Repeat, Uuid};

use crate::{Result, StoreError};

pub fn to_ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis()
}

pub fn from_ms(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or(DateTime::<Utc>::MIN_UTC)
}

pub fn opt_from_ms(ms: Option<i64>) -> Option<DateTime<Utc>> {
    ms.map(from_ms)
}

fn invalid(column: &'static str, value: impl std::fmt::Display) -> StoreError {
    StoreError::InvalidData {
        column,
        value: value.to_string(),
    }
}

pub fn parse_uuid(column: &'static str, value: &str) -> Result<Uuid> {
    Uuid::parse_str(value).map_err(|_| invalid(column, value))
}

pub fn parse_hlc(value: &str) -> Result<Hlc> {
    value.parse().map_err(|_| invalid("updated_at", value))
}

pub fn place_to(p: Place) -> &'static str {
    match p {
        Place::Anywhere => "anywhere",
        Place::Home => "home",
        Place::Out => "out",
    }
}

pub fn place_from(s: &str) -> Result<Place> {
    match s {
        "anywhere" => Ok(Place::Anywhere),
        "home" => Ok(Place::Home),
        "out" => Ok(Place::Out),
        _ => Err(invalid("place", s)),
    }
}

pub fn energy_to(e: Energy) -> &'static str {
    match e {
        Energy::Low => "low",
        Energy::Mid => "mid",
        Energy::High => "high",
    }
}

pub fn energy_from(s: &str) -> Result<Energy> {
    match s {
        "low" => Ok(Energy::Low),
        "mid" => Ok(Energy::Mid),
        "high" => Ok(Energy::High),
        _ => Err(invalid("energy", s)),
    }
}

pub fn priority_from(level: u8) -> Result<Priority> {
    Priority::from_level(level).ok_or_else(|| invalid("priority", level))
}

pub fn repeat_to(r: Repeat) -> &'static str {
    match r {
        Repeat::Never => "never",
        Repeat::Daily => "daily",
        Repeat::Weekly => "weekly",
    }
}

pub fn repeat_from(s: &str) -> Result<Repeat> {
    match s {
        "never" => Ok(Repeat::Never),
        "daily" => Ok(Repeat::Daily),
        "weekly" => Ok(Repeat::Weekly),
        _ => Err(invalid("repeat", s)),
    }
}
