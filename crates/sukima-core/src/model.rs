//! Domain model.

use std::fmt;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::hlc::Hlc;

/// Identifier of the device that last changed a record.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Sync metadata carried by every persisted, synced record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    /// `UUIDv7`, so ids sort by creation time.
    pub id: Uuid,
    pub updated_at: Hlc,
    /// Deletions are kept as tombstones.
    pub deleted: bool,
    pub device_id: DeviceId,
}

impl Meta {
    pub fn new(id: Uuid, updated_at: Hlc, device_id: DeviceId) -> Self {
        Self {
            id,
            updated_at,
            deleted: false,
            device_id,
        }
    }

    /// Last-writer-wins: whether this version should replace `other`.
    ///
    /// Compares `updated_at` first and breaks ties with `device_id`, so every
    /// device picks the same winner.
    pub fn supersedes(&self, other: &Self) -> bool {
        (self.updated_at, &self.device_id) > (other.updated_at, &other.device_id)
    }

    /// Creation time encoded in the `UUIDv7` id, if the id carries one.
    pub fn created_at(&self) -> Option<DateTime<Utc>> {
        let (secs, nanos) = self.id.get_timestamp()?.to_unix();
        DateTime::from_timestamp(i64::try_from(secs).ok()?, nanos)
    }
}

/// Where a task can be done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Anywhere,
    Home,
    Out,
}

/// How much energy a task needs (or how much is available).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Energy {
    Low,
    #[default]
    Mid,
    High,
}

/// Task priority. Levels follow the design doc's 1–3, where 1 is the highest.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(into = "u8", try_from = "u8")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    /// Maps level 1 (highest) – 3 (lowest) to a priority.
    pub fn from_level(level: u8) -> Option<Self> {
        match level {
            1 => Some(Self::High),
            2 => Some(Self::Normal),
            3 => Some(Self::Low),
            _ => None,
        }
    }

    pub fn level(self) -> u8 {
        match self {
            Self::High => 1,
            Self::Normal => 2,
            Self::Low => 3,
        }
    }
}

impl From<Priority> for u8 {
    fn from(p: Priority) -> Self {
        p.level()
    }
}

impl TryFrom<u8> for Priority {
    type Error = String;

    fn try_from(level: u8) -> Result<Self, Self::Error> {
        Self::from_level(level).ok_or_else(|| format!("priority must be 1-3, got {level}"))
    }
}

/// How a task repeats once done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    Weekly,
}

/// A task meant to fill a gap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    #[serde(flatten)]
    pub meta: Meta,
    pub title: String,
    pub estimate_min: u32,
    pub place: Place,
    pub energy: Energy,
    pub priority: Priority,
    pub notes: String,
    pub done_at: Option<DateTime<Utc>>,
    pub repeat: Repeat,
    /// The time set aside for the task (it is then busy time, like an
    /// event). Kept after it is over, for the timeline of that day.
    #[serde(default)]
    pub scheduled: Option<Slot>,
}

/// A span of time set aside for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// Where a task stands at some moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// No time set (or a repeating task due again): can be suggested.
    Open,
    /// Its time is set and not over yet.
    Scheduled,
    /// Reported done.
    Done,
    /// Its time is over without a report: counted as done, and can be put
    /// back (see `Store::reopen_task`).
    Passed,
}

impl Task {
    /// Where the task stands at `now`. A repeating task that was done (or
    /// whose time passed) is open again from the next day (daily) or a
    /// week later (weekly).
    pub fn status(&self, now: DateTime<Utc>, tz: Tz) -> TaskStatus {
        let finished = match (self.done_at, self.scheduled) {
            (Some(at), _) => Some((at, TaskStatus::Done)),
            (None, Some(slot)) if slot.end <= now => Some((slot.end, TaskStatus::Passed)),
            _ => None,
        };
        if let Some((at, status)) = finished {
            let days = local_days_between(at, now, tz);
            let again = match self.repeat {
                Repeat::Never => false,
                Repeat::Daily => days >= 1,
                Repeat::Weekly => days >= 7,
            };
            return if again { TaskStatus::Open } else { status };
        }
        if self.scheduled.is_some() {
            TaskStatus::Scheduled
        } else {
            TaskStatus::Open
        }
    }

    /// Whether the task can be suggested at `now` (it is open).
    ///
    /// One-off tasks are available until done. Daily tasks become available again
    /// on the next local day, weekly tasks 7 local days after they were done.
    pub fn is_available(&self, now: DateTime<Utc>, tz: Tz) -> bool {
        !self.meta.deleted && self.status(now, tz) == TaskStatus::Open
    }

    /// The time the task was last done, or else when it was created.
    pub fn last_touched(&self) -> Option<DateTime<Utc>> {
        self.done_at.or_else(|| self.meta.created_at())
    }
}

/// Number of local calendar days from `from` to `to` (negative if `to` is earlier).
pub(crate) fn local_days_between(from: DateTime<Utc>, to: DateTime<Utc>, tz: Tz) -> i64 {
    let from = from.with_timezone(&tz).date_naive();
    let to = to.with_timezone(&tz).date_naive();
    (to - from).num_days()
}

/// Which calendar an event belongs to.
///
/// `Sukima` events stay on the user's devices (and the end-to-end encrypted
/// sync); they are never sent to Google. `Google` events are two-way synced
/// with that Google calendar. Written as `sukima` or `google:<calendar id>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum CalendarRef {
    #[default]
    Sukima,
    Google(String),
}

impl CalendarRef {
    pub fn is_google(&self) -> bool {
        matches!(self, Self::Google(_))
    }

    pub fn google_id(&self) -> Option<&str> {
        match self {
            Self::Google(id) => Some(id),
            Self::Sukima => None,
        }
    }
}

impl fmt::Display for CalendarRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sukima => f.write_str("sukima"),
            Self::Google(id) => write!(f, "google:{id}"),
        }
    }
}

impl std::str::FromStr for CalendarRef {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.split_once(':') {
            None if s == "sukima" => Ok(Self::Sukima),
            Some(("google", id)) if !id.is_empty() => Ok(Self::Google(id.to_owned())),
            _ => Err(format!(
                "calendar must be `sukima` or `google:<id>`, got {s:?}"
            )),
        }
    }
}

impl Serialize for CalendarRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CalendarRef {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// A scheduled event: placed in sukima, or synced with a Google calendar.
///
/// All-day events span local midnight to midnight (`end` exclusive).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    #[serde(flatten)]
    pub meta: Meta,
    pub calendar: CalendarRef,
    pub title: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub all_day: bool,
    /// Display color (`#rrggbb`); empty means the calendar's color.
    pub color: String,
    pub notes: String,
}

/// A record of how a gap was used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GapLog {
    #[serde(flatten)]
    pub meta: Meta,
    pub date: NaiveDate,
    pub gap_start: DateTime<Utc>,
    pub gap_min: u32,
    pub task_id: Option<Uuid>,
    pub used_min: u32,
    pub completed: bool,
}

/// A secret string whose `Debug` output is redacted, so it never lands in logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// User settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Display time zone. Times are stored in UTC.
    pub tz: Tz,
    /// Start of the daily activity window (local time).
    pub activity_start: NaiveTime,
    /// End of the daily activity window (local time). If it is not after
    /// `activity_start`, it is on the next day (e.g. 7:00–1:00).
    pub activity_end: NaiveTime,
    /// Gaps shorter than this are dropped.
    pub min_gap_min: u32,
    /// Padding added before and after every event.
    pub buffer_min: u32,
    /// Whether all-day events are ignored when finding gaps.
    pub ignore_all_day: bool,
    /// Calendar for new events; `None` is the main Google calendar (sukima
    /// when not logged in to Google).
    pub default_calendar: Option<CalendarRef>,
    pub ical_url: Option<Secret>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tz: Tz::Asia__Tokyo,
            activity_start: NaiveTime::from_hms_opt(7, 0, 0).unwrap_or(NaiveTime::MIN),
            activity_end: NaiveTime::from_hms_opt(23, 30, 0).unwrap_or(NaiveTime::MIN),
            min_gap_min: 5,
            buffer_min: 5,
            ignore_all_day: true,
            default_calendar: None,
            ical_url: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn task(repeat: Repeat, done_at: Option<DateTime<Utc>>) -> Task {
        Task {
            meta: Meta::new(Uuid::nil(), Hlc::default(), DeviceId::new("d")),
            title: "t".into(),
            estimate_min: 5,
            place: Place::Anywhere,
            energy: Energy::Low,
            priority: Priority::Normal,
            notes: String::new(),
            done_at,
            repeat,
            scheduled: None,
        }
    }

    fn tokyo(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .to_utc()
    }

    #[test]
    fn one_off_task_is_unavailable_once_done() {
        let now = tokyo(2026, 12, 11, 12, 0);
        assert!(task(Repeat::Never, None).is_available(now, Tz::Asia__Tokyo));
        assert!(!task(Repeat::Never, Some(now)).is_available(now, Tz::Asia__Tokyo));
    }

    #[test]
    fn daily_task_returns_on_the_next_local_day() {
        let done = tokyo(2026, 12, 10, 23, 50);
        let t = task(Repeat::Daily, Some(done));
        assert!(!t.is_available(tokyo(2026, 12, 10, 23, 59), Tz::Asia__Tokyo));
        assert!(t.is_available(tokyo(2026, 12, 11, 0, 1), Tz::Asia__Tokyo));
    }

    #[test]
    fn weekly_task_returns_after_seven_days() {
        let t = task(Repeat::Weekly, Some(tokyo(2026, 12, 1, 9, 0)));
        assert!(!t.is_available(tokyo(2026, 12, 7, 23, 0), Tz::Asia__Tokyo));
        assert!(t.is_available(tokyo(2026, 12, 8, 0, 0), Tz::Asia__Tokyo));
    }

    #[test]
    fn a_scheduled_task_passes_when_its_time_is_over() {
        let tz = Tz::Asia__Tokyo;
        let slot = Slot {
            start: tokyo(2026, 12, 11, 13, 0),
            end: tokyo(2026, 12, 11, 13, 30),
        };
        let mut t = task(Repeat::Never, None);
        t.scheduled = Some(slot);
        assert_eq!(
            t.status(tokyo(2026, 12, 11, 12, 0), tz),
            TaskStatus::Scheduled
        );
        assert!(!t.is_available(tokyo(2026, 12, 11, 12, 0), tz));
        assert_eq!(
            t.status(tokyo(2026, 12, 11, 13, 15), tz),
            TaskStatus::Scheduled
        );
        assert_eq!(
            t.status(tokyo(2026, 12, 11, 13, 30), tz),
            TaskStatus::Passed
        );
        assert_eq!(t.status(tokyo(2026, 12, 20, 0, 0), tz), TaskStatus::Passed);
        t.done_at = Some(tokyo(2026, 12, 11, 13, 10));
        assert_eq!(t.status(tokyo(2026, 12, 11, 13, 15), tz), TaskStatus::Done);

        let mut daily = task(Repeat::Daily, None);
        daily.scheduled = Some(slot);
        assert_eq!(
            daily.status(tokyo(2026, 12, 11, 20, 0), tz),
            TaskStatus::Passed
        );
        assert_eq!(
            daily.status(tokyo(2026, 12, 12, 0, 1), tz),
            TaskStatus::Open
        );
    }

    #[test]
    fn deleted_task_is_unavailable() {
        let mut t = task(Repeat::Never, None);
        t.meta.deleted = true;
        assert!(!t.is_available(tokyo(2026, 12, 11, 12, 0), Tz::Asia__Tokyo));
    }

    #[test]
    fn lww_breaks_ties_by_device() {
        let a = Meta::new(Uuid::nil(), Hlc::new(10, 0), DeviceId::new("a"));
        let b = Meta::new(Uuid::nil(), Hlc::new(10, 0), DeviceId::new("b"));
        let newer = Meta::new(Uuid::nil(), Hlc::new(10, 1), DeviceId::new("a"));
        assert!(b.supersedes(&a));
        assert!(!a.supersedes(&b));
        assert!(newer.supersedes(&b));
        assert!(!a.supersedes(&a));
    }

    #[test]
    fn created_at_comes_from_uuid_v7() {
        let id = uuid::Builder::from_unix_timestamp_millis(1_796_957_000_000, &[0; 10]).into_uuid();
        let meta = Meta::new(id, Hlc::default(), DeviceId::new("d"));
        assert_eq!(meta.created_at().unwrap().timestamp(), 1_796_957_000);
        let nil = Meta::new(Uuid::nil(), Hlc::default(), DeviceId::new("d"));
        assert_eq!(nil.created_at(), None);
    }

    #[test]
    fn priority_levels_round_trip() {
        for level in 1..=3 {
            assert_eq!(Priority::from_level(level).unwrap().level(), level);
        }
        assert_eq!(Priority::from_level(0), None);
        assert_eq!(Priority::from_level(4), None);
    }

    #[test]
    fn calendar_ref_round_trips_as_a_string() {
        for (text, value) in [
            ("sukima", CalendarRef::Sukima),
            ("google:primary", CalendarRef::Google("primary".into())),
            (
                "google:abc@group.calendar.google.com",
                CalendarRef::Google("abc@group.calendar.google.com".into()),
            ),
        ] {
            assert_eq!(text.parse::<CalendarRef>().unwrap(), value);
            assert_eq!(value.to_string(), text);
        }
        for bad in ["", "google", "google:", "outlook:x", "Sukima"] {
            assert!(bad.parse::<CalendarRef>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secret_is_redacted_in_debug_output() {
        let settings = Settings {
            ical_url: Some(Secret::new(
                "https://calendar.example/private-abc/basic.ics",
            )),
            ..Settings::default()
        };
        assert!(!format!("{settings:?}").contains("private-abc"));
    }
}

/// Where an event exists on Google. Sync state of one device; never sent
/// through sukima's own sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleLink {
    pub calendar_id: String,
    pub event_id: String,
    pub etag: Option<String>,
    /// Set for one instance of a recurring event.
    pub recurring_event_id: Option<String>,
    /// Google's `eventType` ("default", "birthday", …).
    #[serde(default)]
    pub event_type: Option<String>,
}

impl GoogleLink {
    /// A birthday from Google Contacts: shown, but changed only in Contacts.
    pub fn is_birthday(&self) -> bool {
        self.event_type.as_deref() == Some("birthday")
    }
}

/// An event with its Google sync state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedEvent {
    pub event: Event,
    pub link: Option<GoogleLink>,
    /// A local change has not been sent to Google yet.
    pub dirty: bool,
}
