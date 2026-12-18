//! Adding, changing, moving and removing events, with the checks the CLI and
//! the app share (read-only Google calendars, recurring instances) and local
//! times turned into UTC. [`StoreError::Rejected`] carries a message for the
//! user.

use chrono::{DateTime, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use sukima_core::{CalendarRef, Event, Settings, Tz};

use crate::{GoogleCalendar, Result, Store, StoreError};

pub(crate) fn rejected(message: impl Into<String>) -> StoreError {
    StoreError::Rejected(message.into())
}

/// An event's color is empty (the calendar's color) or `#rrggbb`; it is
/// stored in lower case.
fn color(value: &str) -> Result<String> {
    let hex = value.strip_prefix('#').unwrap_or("");
    if value.is_empty() || (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(rejected(format!(
            "色は #rrggbb の形で指定してください：{value}"
        )))
    }
}

/// When an event happens, in local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    AllDay(NaiveDate),
    /// All-day from `first` to `last`, both included.
    AllDays {
        first: NaiveDate,
        last: NaiveDate,
    },
    /// An end before the start is on the next day.
    Timed {
        date: NaiveDate,
        start: NaiveTime,
        end: NaiveTime,
    },
    /// From one local date and time to another (over several days).
    Span {
        start: NaiveDateTime,
        end: NaiveDateTime,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub title: String,
    /// `sukima`, `google` (the primary calendar), `google:<id>` or a Google
    /// calendar's name; `None` for the default calendar setting.
    pub calendar: Option<String>,
    pub when: When,
    pub color: String,
    pub notes: String,
}

/// What to change; `None` keeps the current value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventChange {
    pub title: Option<String>,
    /// Moves the event to this day, keeping its times.
    pub date: Option<NaiveDate>,
    pub start: Option<NaiveTime>,
    pub end: Option<NaiveTime>,
    /// The day it ends: the last day of an all-day event, or the day of the
    /// end time (else the end is on the start's day, or the next when
    /// before the start). Given alone it keeps the times.
    pub end_date: Option<NaiveDate>,
    /// Makes it an all-day event.
    pub all_day: bool,
    pub color: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub event: Event,
    /// It was on Google and now is sukima's only (Google's copy goes at the
    /// next sync).
    pub left_google: bool,
}

impl Store {
    /// A cached Google calendar by `google`, `google:<id>`, id or name.
    pub fn find_google_calendar(&self, query: &str) -> Result<GoogleCalendar> {
        let calendars = self.google_calendars()?;
        if calendars.is_empty() {
            return Err(rejected(
                "Googleカレンダーの一覧がありません。先にGoogleと同期してください（sukima cal ls）",
            ));
        }
        if query == "google" {
            return calendars
                .into_iter()
                .find(|c| c.primary)
                .ok_or_else(|| rejected("メインのGoogleカレンダーが見つかりません"));
        }
        let id = query.strip_prefix("google:").unwrap_or(query);
        calendars
            .iter()
            .find(|c| c.id == id)
            .or_else(|| calendars.iter().find(|c| c.name == query))
            .cloned()
            .ok_or_else(|| rejected(format!("「{query}」というGoogleカレンダーはありません")))
    }

    /// A calendar to write to: `sukima` or a writable Google calendar.
    pub fn resolve_calendar(&self, query: &str) -> Result<CalendarRef> {
        if query == "sukima" {
            return Ok(CalendarRef::Sukima);
        }
        let calendar = self.find_google_calendar(query)?;
        if !calendar.writable() {
            return Err(rejected(format!(
                "「{}」は読み取り専用のカレンダーです",
                calendar.name
            )));
        }
        Ok(CalendarRef::Google(calendar.id))
    }

    /// Where new events go when no calendar is named: the setting, or the
    /// main Google calendar (sukima when not logged in to Google).
    pub fn default_event_calendar(&self, settings: &Settings) -> Result<CalendarRef> {
        match &settings.default_calendar {
            None => Ok(self
                .resolve_calendar("google")
                .unwrap_or(CalendarRef::Sukima)),
            Some(c) => Ok(c.clone()),
        }
    }

    /// Why the event cannot be changed, if it cannot: it is on a read-only
    /// Google calendar (holidays…) or a birthday from Google Contacts.
    pub fn read_only_reason(&self, event: &Event) -> Result<Option<String>> {
        let Some(id) = event.calendar.google_id() else {
            return Ok(None);
        };
        if let Some(c) = self.google_calendars()?.iter().find(|c| c.id == id)
            && !c.writable()
        {
            return Ok(Some(format!(
                "「{}」は読み取り専用のカレンダーです",
                c.name
            )));
        }
        if self
            .google_link(event.meta.id)?
            .is_some_and(|l| l.is_birthday())
        {
            return Ok(Some(
                "Googleの誕生日の予定は変更できません（Googleの連絡先で変えられます）".to_owned(),
            ));
        }
        Ok(None)
    }

    /// Refuses changes to events that are read-only (see [`Self::read_only_reason`]).
    fn ensure_editable(&self, event: &Event) -> Result<()> {
        if let Some(reason) = self.read_only_reason(event)? {
            return Err(rejected(format!(
                "「{}」は変更できません：{reason}",
                event.title
            )));
        }
        Ok(())
    }

    pub fn add_event(
        &mut self,
        new: NewEvent,
        settings: &Settings,
        now: DateTime<Utc>,
    ) -> Result<Event> {
        if new.title.trim().is_empty() {
            return Err(rejected("タイトルを入力してください"));
        }
        let color = color(&new.color)?;
        let calendar = match &new.calendar {
            Some(c) => self.resolve_calendar(c)?,
            None => self.default_event_calendar(settings)?,
        };
        let tz = settings.tz;
        let ((start, end), all_day) = match new.when {
            When::AllDay(day) => (all_day_span(tz, day, 1)?, true),
            When::AllDays { first, last } => (all_day_span(tz, first, days(first, last)?)?, true),
            When::Timed { date, start, end } => (span(tz, date, start, end)?, false),
            When::Span { start, end } => (dated_span(tz, start, end)?, false),
        };
        let mut event = Event {
            meta: self.new_meta(now),
            calendar,
            title: new.title,
            start,
            end,
            all_day,
            color,
            notes: new.notes,
        };
        self.save_event(&mut event, now)?;
        Ok(event)
    }

    pub fn edit_event(
        &mut self,
        id: &str,
        change: &EventChange,
        settings: &Settings,
        now: DateTime<Utc>,
    ) -> Result<Event> {
        let mut event = self.find_event(id)?;
        self.ensure_editable(&event)?;
        edit_times(&mut event, change, settings.tz)?;
        if let Some(title) = &change.title {
            if title.trim().is_empty() {
                return Err(rejected("タイトルを空にはできません"));
            }
            event.title.clone_from(title);
        }
        if let Some(value) = &change.color {
            event.color = color(value)?;
        }
        if let Some(notes) = &change.notes {
            event.notes.clone_from(notes);
        }
        self.save_event(&mut event, now)?;
        Ok(event)
    }

    /// Moves an event to another calendar (see [`Self::resolve_calendar`]).
    pub fn move_event(&mut self, id: &str, calendar: &str, now: DateTime<Utc>) -> Result<Moved> {
        let mut event = self.find_event(id)?;
        self.ensure_editable(&event)?;
        let target = self.resolve_calendar(calendar)?;
        if target == event.calendar {
            return Err(rejected("すでにそのカレンダーの予定です"));
        }
        if event.calendar.is_google()
            && target.is_google()
            && self
                .google_link(event.meta.id)?
                .is_some_and(|l| l.recurring_event_id.is_some())
        {
            return Err(rejected(
                "繰り返し予定の1回分は、別のGoogleカレンダーには移せません（sukimaには移せます）",
            ));
        }
        let left_google = event.calendar.is_google() && !target.is_google();
        event.calendar = target;
        self.save_event(&mut event, now)?;
        Ok(Moved { event, left_google })
    }

    pub fn remove_event(&mut self, id: &str, now: DateTime<Utc>) -> Result<Event> {
        let mut event = self.find_event(id)?;
        self.ensure_editable(&event)?;
        event.meta.deleted = true;
        self.save_event(&mut event, now)?;
        Ok(event)
    }
}

/// Applies the date, times and all-day parts of a change.
fn edit_times(event: &mut Event, change: &EventChange, tz: Tz) -> Result<()> {
    let start = event.start.with_timezone(&tz);
    let end = event.end.with_timezone(&tz);
    let day = change.date.unwrap_or_else(|| start.date_naive());
    let times = change.start.is_some() || change.end.is_some();
    let (s, e) = if change.all_day || (event.all_day && !times) {
        if !change.all_day && change.date.is_none() && change.end_date.is_none() {
            return Ok(());
        }
        let was_all_day = event.all_day;
        event.all_day = true;
        let count = match change.end_date {
            Some(last) => days(day, last)?,
            // Moved: keep the number of days (Google all-day events can
            // span several); made all-day: one day.
            None if !was_all_day => 1,
            None => u64::try_from((end.date_naive() - start.date_naive()).num_days().max(1))
                .unwrap_or(1),
        };
        all_day_span(tz, day, count)?
    } else if event.all_day {
        let (Some(s), Some(e)) = (change.start, change.end) else {
            return Err(rejected(
                "終日の予定に時刻を付ける時は、開始と終了を両方指定してください",
            ));
        };
        event.all_day = false;
        match change.end_date {
            Some(last) => dated_span(tz, day.and_time(s), last.and_time(e))?,
            None => span(tz, day, s, e)?,
        }
    } else if times || change.date.is_some() || change.end_date.is_some() {
        let s = change.start.unwrap_or_else(|| start.time());
        let e = change.end.unwrap_or_else(|| end.time());
        match change.end_date {
            Some(last) => dated_span(tz, day.and_time(s), last.and_time(e))?,
            // Only moved: the same length (it may last several days).
            None if !times => {
                let from = local(tz, day, s)?;
                (from, from + (event.end - event.start))
            }
            None => span(tz, day, s, e)?,
        }
    } else {
        return Ok(());
    };
    event.start = s;
    event.end = e;
    Ok(())
}

/// Days from `first` to `last`, both included.
fn days(first: NaiveDate, last: NaiveDate) -> Result<u64> {
    let n = (last - first).num_days() + 1;
    u64::try_from(n)
        .ok()
        .filter(|n| *n >= 1)
        .ok_or_else(|| rejected("終了日は開始日と同じか、それより後にしてください"))
}

/// Start and end at local dates and times; the end must be later.
fn dated_span(
    tz: Tz,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    if end <= start {
        return Err(rejected("終了は開始より後にしてください"));
    }
    Ok((
        local(tz, start.date(), start.time())?,
        local(tz, end.date(), end.time())?,
    ))
}

pub(crate) fn local(tz: Tz, day: NaiveDate, time: NaiveTime) -> Result<DateTime<Utc>> {
    tz.from_local_datetime(&day.and_time(time))
        .earliest()
        .map(|t| t.to_utc())
        .ok_or_else(|| {
            rejected(format!(
                "{day} {time} はこのタイムゾーンに存在しない時刻です"
            ))
        })
}

/// Start and end for local times on `day`; an end before the start is on
/// the next day.
pub(crate) fn span(
    tz: Tz,
    day: NaiveDate,
    start: NaiveTime,
    end: NaiveTime,
) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    if start == end {
        return Err(rejected("開始と終了が同じ時刻です"));
    }
    let end_day = if end < start {
        day.succ_opt().ok_or_else(|| rejected("日付が範囲外です"))?
    } else {
        day
    };
    Ok((local(tz, day, start)?, local(tz, end_day, end)?))
}

/// Local midnight of `day` to local midnight `days` days later.
fn all_day_span(tz: Tz, day: NaiveDate, days: u64) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let end = day
        .checked_add_days(Days::new(days))
        .ok_or_else(|| rejected("日付が範囲外です"))?;
    Ok((
        local(tz, day, NaiveTime::MIN)?,
        local(tz, end, NaiveTime::MIN)?,
    ))
}
