//! `sukima event …` (alias `block`): add, list, edit, move and delete events.
//! The rules live in `sukima_store` (shared with the app); this formats.

use std::collections::HashMap;
use std::io::Write;

use anyhow::bail;
use chrono::NaiveDate;
use sukima_core::{CalendarRef, Event};
use sukima_store::{EventChange, GoogleCalendar, NewEvent, When};

use crate::commands::{App, not_found_ja};
use crate::format::{self, EventView};
use crate::{EventAddArgs, EventEditArgs};

impl App {
    /// Google calendar id → display name, from the cached calendar list.
    pub(crate) fn calendar_names(&self) -> anyhow::Result<HashMap<String, String>> {
        Ok(self
            .store
            .google_calendars()?
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect())
    }

    /// Finds a cached Google calendar by `google:<id>`, id or name.
    pub(crate) fn find_google_calendar(&self, query: &str) -> anyhow::Result<GoogleCalendar> {
        Ok(self.store.find_google_calendar(query)?)
    }

    /// Resolves a calendar the user wants to write to: `sukima`, `google`
    /// (the primary calendar), `google:<id>`, or a Google calendar's name.
    pub(crate) fn resolve_calendar(&self, query: &str) -> anyhow::Result<CalendarRef> {
        Ok(self.store.resolve_calendar(query)?)
    }

    fn print_event(&mut self, verb: &str, event: &Event) -> anyhow::Result<()> {
        if self.json {
            return self.json(&EventView::new(event));
        }
        let day = event.start.with_timezone(&self.settings.tz).date_naive();
        let names = self.calendar_names()?;
        let line = format::event_line(event, day, self.settings.tz, &names);
        writeln!(self.out, "{verb}：{} {line}", format::date_heading(day))?;
        if event.calendar.is_google() {
            writeln!(self.out, "（Googleカレンダーには次の同期で反映されます）")?;
        }
        Ok(())
    }

    pub(crate) fn event_add(&mut self, a: EventAddArgs) -> anyhow::Result<()> {
        let date = self.day(a.date)?;
        let when = match (a.start, a.end, a.until) {
            (Some(start), Some(end), None) => When::Timed { date, start, end },
            (Some(start), Some(end), Some(last)) => When::Span {
                start: date.and_time(start),
                end: last.and_time(end),
            },
            (None, None, None) => When::AllDay(date),
            (None, None, Some(last)) => When::AllDays { first: date, last },
            _ => bail!("開始時刻と終了時刻は両方指定してください（省くと終日）"),
        };
        let new = NewEvent {
            title: a.title,
            calendar: a.cal,
            when,
            color: a.color,
            notes: a.notes,
        };
        let event = self.store.add_event(new, &self.settings, self.now)?;
        self.print_event("追加しました", &event)
    }

    pub(crate) fn event_ls(&mut self, date: Option<NaiveDate>) -> anyhow::Result<()> {
        let day = self.day(date)?;
        let events = self.load_day(day)?;
        if self.json {
            let views: Vec<EventView> = events.iter().map(EventView::new).collect();
            return self.json(&views);
        }
        if events.is_empty() {
            writeln!(self.out, "{}の予定はありません", format::date_heading(day))?;
        }
        let names = self.calendar_names()?;
        for e in &events {
            let line = format::event_line(e, day, self.settings.tz, &names);
            writeln!(self.out, "  {line}")?;
        }
        Ok(())
    }

    pub(crate) fn event_edit(&mut self, a: EventEditArgs) -> anyhow::Result<()> {
        let change = EventChange {
            title: a.title,
            date: a.date,
            start: a.start,
            end: a.end,
            end_date: a.until,
            all_day: a.all_day,
            color: a.color,
            notes: a.notes,
        };
        let event = self
            .store
            .edit_event(&a.id, &change, &self.settings, self.now)
            .map_err(not_found_ja)?;
        self.print_event("変更しました", &event)
    }

    pub(crate) fn event_mv(&mut self, id: &str, cal: &str) -> anyhow::Result<()> {
        let moved = self
            .store
            .move_event(id, cal, self.now)
            .map_err(not_found_ja)?;
        self.print_event("移動しました", &moved.event)?;
        if moved.left_google && !self.json {
            writeln!(
                self.out,
                "（次の同期でGoogleカレンダーから削除され、sukima専用の予定として残ります）"
            )?;
        }
        Ok(())
    }

    pub(crate) fn event_rm(&mut self, id: &str) -> anyhow::Result<()> {
        let event = self
            .store
            .remove_event(id, self.now)
            .map_err(not_found_ja)?;
        self.print_event("削除しました", &event)
    }
}
