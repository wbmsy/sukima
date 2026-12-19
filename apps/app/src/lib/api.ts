// Typed wrappers around the Rust commands. The shapes mirror
// src-tauri/src/view.rs; all computation happens on the Rust side.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type EventItem = {
  kind: "event";
  id: string;
  short_id: string;
  title: string;
  calendar: string;
  calendar_name: string;
  color: string;
  /** Its part of the day (it may start the day before or end the next). */
  start: string;
  end: string;
  minutes: number;
  /** "10:00〜11:00", or "前日 23:00〜01:00" past midnight. */
  when: string;
  current: boolean;
  /** Minutes until it ends, when happening now. */
  left_min?: number | null;
};

export type GapItem = {
  kind: "gap";
  start_at: string;
  end_at: string;
  start: string;
  end: string;
  minutes: number;
  current: boolean;
  /** Minutes until it ends, when happening now. */
  left_min?: number | null;
  past: boolean;
};

/** Events that overlap in time, side by side (`column` from 0; the event
 * starts `offset_min` minutes after the group). */
export type GroupItem = {
  kind: "group";
  start: string;
  end: string;
  minutes: number;
  current: boolean;
  /** Minutes until it ends, when happening now. */
  left_min?: number | null;
  columns: number;
  events: ((EventItem | TaskItem) & { column: number; offset_min: number })[];
};

export type TaskItem = {
  kind: "task";
  id: string;
  title: string;
  start: string;
  end: string;
  minutes: number;
  current: boolean;
  /** Minutes until it ends, when happening now. */
  left_min?: number | null;
  status: TaskStatus;
};

export type Item = EventItem | TaskItem | GroupItem | GapItem;

/** Mirrors src-tauri/src/events.rs. */
/** `color`: the calendar's, shown by events without their own. */
export type CalendarChoice = { value: string; name: string; color: string };

export type EventForm = {
  id: string | null;
  title: string;
  date: string;
  /** The day it ends: an all-day event's last day, else the end time's day. */
  end_date: string;
  all_day: boolean;
  start: string;
  end: string;
  calendar: string;
  /** `#rrggbb`, or "" for the calendar's color. */
  color: string;
  notes: string;
  editable: boolean;
  /** Why it cannot be changed (empty when editable). */
  read_only: string;
  calendars: CalendarChoice[];
};

export type EventInput = Omit<EventForm, "editable" | "read_only" | "calendars">;

export type AllDay = {
  id: string;
  short_id: string;
  title: string;
  calendar: string;
  calendar_name: string;
  color: string;
  /** Over several days: "12/18〜12/20（2/3日目）" (with times when timed). */
  when: string;
};

export type TodayView = {
  date: string;
  heading: string;
  is_today: boolean;
  window_start: string;
  window_end: string;
  end: string;
  all_day: AllDay[];
  items: Item[];
  free_minutes: number;
};

export type Place = "anywhere" | "home" | "out";
export type Energy = "low" | "mid" | "high";
export type Repeat = "never" | "daily" | "weekly";

/** open: no time (can be suggested) · scheduled: time set, not over ·
 * done: reported done · passed: time over without a report (can be put back). */
export type TaskStatus = "open" | "scheduled" | "done" | "passed";

/** A task's time, local. `label`: "12/18（金） 13:00〜13:30". */
export type TaskSlot = { date: string; start: string; end: string; label: string };

export type Task = {
  id: string;
  short_id: string;
  title: string;
  estimate_min: number;
  place: Place;
  energy: Energy;
  priority: number;
  repeat: Repeat;
  notes: string;
  available: boolean;
  status: TaskStatus;
  scheduled: TaskSlot | null;
};

export type TaskInput = {
  title: string;
  estimate_min: number;
  place: Place;
  energy: Energy;
  priority: number;
  repeat: Repeat;
  notes: string;
  /** Time to set aside: date and start ("HH:MM"), for the estimate. */
  date?: string | null;
  start?: string | null;
};

/** Notifications of this device (Android only: `available`). */
export type NotifySettings = { available: boolean; gaps: boolean; tasks: boolean };

export type Theme = { id: string; name: string; note: string };
export type ThemeView = { current: string; themes: Theme[] };

/** A task kept to add again quickly ("よく使う"; per device). */
export type TaskFavorite = {
  title: string;
  estimate_min: number;
  place: Place;
  energy: Energy;
  priority: number;
};

export type Suggestion = { task: Task; reason: string; over_min: number };

export type SuggestView = {
  range: string;
  minutes: number;
  /** Where "start" puts the task by default ("HH:MM"). */
  start: string;
  current: boolean;
  suggestions: Suggestion[];
};

/** A day's piece of an event; a bar over several days keeps its row in a week
 * ("blank" keeps a row free). */
export type DayPart = "single" | "start" | "middle" | "end" | "blank";

export type DayEvent = {
  title: string;
  color: string;
  all_day: boolean;
  part: DayPart;
  /** Write the title (a bar's first day, and each week's first). */
  label: boolean;
};

export type DayCell = {
  date: string;
  day: number;
  in_month: boolean;
  is_today: boolean;
  weekday: number;
  events: DayEvent[];
  more: number;
  free_minutes: number;
};

export type WeekBlock = {
  kind: "event" | "task";
  id: string;
  title: string;
  color: string;
  /** Minutes from the top of the scale. */
  top: number;
  height: number;
  column: number;
  columns: number;
  done: boolean;
  range: string;
};

export type WeekDay = {
  date: string;
  day: number;
  weekday: number;
  is_today: boolean;
  all_day: DayEvent[];
  blocks: WeekBlock[];
  gaps: { top: number; height: number; gap: GapItem }[];
  free_minutes: number;
};

export type WeekView = {
  /** The Sunday. */
  start: string;
  title: string;
  prev: string;
  next: string;
  year: number;
  month: number;
  has_today: boolean;
  from_min: number;
  length_min: number;
  hours: { label: string; top: number }[];
  days: WeekDay[];
  now_top: number | null;
};

export type MonthView = {
  year: number;
  month: number;
  title: string;
  prev_year: number;
  prev_month: number;
  next_year: number;
  next_month: number;
  weeks: DayCell[][];
};

export type SyncStatus = { running: boolean; summary: string | null; error: string | null };

export type CalendarRow = {
  id: string;
  value: string;
  name: string;
  color: string;
  visible: boolean;
  writable: boolean;
  primary: boolean;
};

export type ReviewDay = {
  weekday: string;
  date: string;
  gap_min: number;
  used_min: number;
  today: boolean;
  future: boolean;
};

export type ReviewWeek = {
  label: string;
  gap_min: number;
  used_min: number;
  /** Percent of the gap time used; null without gap time. */
  rate: number | null;
  done: number;
  days: ReviewDay[];
};

/** This week first. */
export type ReviewView = { weeks: ReviewWeek[] };

export type SettingsView = {
  activity_start: string;
  activity_end: string;
  buffer_min: number;
  min_gap_min: number;
  ignore_all_day: boolean;
  tz: string;
  default_calendar: string;
  calendars: CalendarRow[];
  google: {
    has_client: boolean;
    /** Android: Google Play services does the login (no client JSON). */
    play_services: boolean;
    logged_in: boolean;
    secret_store: string;
    login_at: string | null;
    last_sync: string | null;
    pending: number;
    sync: SyncStatus;
    error: string | null;
  };
  devsync: { url: string | null; last_sync: string | null; pending: number };
};

export type TimetableInput = {
  from: string;
  to: string;
  /** "HH:MM"; both empty when the period is not used. */
  periods: { start: string; end: string }[];
  /** weekday 0 is Monday; period 0 is 1限. */
  classes: { weekday: number; period: number; title: string }[];
};

/** A task widget link: show a task, or add one. */
export type TaskLink = { kind: "show"; id: string } | { kind: "new" };

export const api = {
  today: (date?: string) => invoke<TodayView>("today", { date }),
  tasks: () => invoke<Task[]>("tasks"),
  /** Tasks with every word of `query` in the title or notes (kana and width folded). */
  taskSearch: (query: string) => invoke<Task[]>("task_search", { query }),
  taskAdd: (input: TaskInput) => invoke<Task>("task_add", { input }),
  notifySettings: () => invoke<NotifySettings>("notify_settings"),
  /** Turning one on asks for the permission; refused, it fails and stays off. */
  notifySet: (gaps: boolean, tasks: boolean) => invoke<NotifySettings>("notify_set", { gaps, tasks }),
  theme: () => invoke<ThemeView>("theme"),
  setTheme: (id: string) => invoke<ThemeView>("set_theme", { id }),
  taskFavorites: () => invoke<TaskFavorite[]>("task_favorites"),
  taskFavoriteAdd: (favorite: TaskFavorite) =>
    invoke<TaskFavorite[]>("task_favorite_add", { favorite }),
  taskFavoriteRemove: (title: string) => invoke<TaskFavorite[]>("task_favorite_remove", { title }),
  taskUpdate: (id: string, input: TaskInput) => invoke<Task>("task_update", { id, input }),
  taskDone: (id: string, done: boolean) => invoke<Task>("task_done", { id, done }),
  /** "Done" in the suggestion sheet: done, in this gap (recorded for the review). */
  taskDoneInGap: (id: string, start: string, end: string) =>
    invoke<void>("task_done_in_gap", { id, start, end }),
  review: () => invoke<ReviewView>("review"),
  taskRemove: (id: string) => invoke<void>("task_remove", { id }),
  taskRestore: (id: string) => invoke<void>("task_restore", { id }),
  /** Clears the task's time: it is open again. */
  taskUnschedule: (id: string) => invoke<Task>("task_unschedule", { id }),
  suggest: (start: string, end: string, location?: "home" | "out", energy?: Energy) =>
    invoke<SuggestView>("suggest", { start, end, location, energy }),
  /** Sets aside time in the gap from `at` ("HH:MM"; now or the gap's start when omitted). */
  taskStart: (id: string, start: string, end: string, at?: string) =>
    invoke<void>("task_start", { id, start, end, at }),
  /** Sets or moves a task's time (local date and "HH:MM"). */
  taskSchedule: (id: string, date: string, start: string, end: string) =>
    invoke<Task>("task_schedule", { id, date, start, end }),
  month: (year?: number, month?: number) => invoke<MonthView>("month", { year, month }),
  /** The week holding `date` (this week when omitted). */
  week: (date?: string) => invoke<WeekView>("week", { date }),
  settings: () => invoke<SettingsView>("settings"),
  setSetting: (key: string, value: string) => invoke<SettingsView>("set_setting", { key, value }),
  timeZones: () => invoke<string[]>("time_zones"),
  setCalendarVisible: (id: string, visible: boolean) =>
    invoke<SettingsView>("set_calendar_visible", { id, visible }),
  googleSetClient: (json: string) => invoke<SettingsView>("google_set_client", { json }),
  googleLogin: () => invoke<SettingsView>("google_login"),
  googleLogout: () => invoke<SettingsView>("google_logout"),
  syncNow: () => invoke<void>("sync_now"),
  /** A typed time as "HH:MM" ("930" → "09:30"), or null if it is no time. */
  formatHm: (text: string) => invoke<string | null>("format_hm", { text }),
  /** Applies tasks checked off on the task widget; true when any changed. */
  widgetChecks: () => invoke<boolean>("widget_checks"),
  devsyncCheck: (url: string, token: string) =>
    invoke<{ new_server: boolean; min_passphrase: number }>("devsync_check", { url, token }),
  devsyncConnect: (url: string, token: string, passphrase: string) =>
    invoke<SettingsView>("devsync_connect", { url, token, passphrase }),
  devsyncOff: () => invoke<SettingsView>("devsync_off"),
  onSyncStatus: (f: (s: SyncStatus) => void): Promise<UnlistenFn> =>
    listen<SyncStatus>("sync-status", (e) => f(e.payload)),
  eventForm: (id: string | null, date: string) => invoke<EventForm>("event_form", { id, date }),
  /** Returns the event's date. */
  eventSave: (input: EventInput) => invoke<string>("event_save", { input }),
  eventRemove: (id: string) => invoke<void>("event_remove", { id }),
  eventRestore: (id: string) => invoke<void>("event_restore", { id }),
  /** Adds a timetable as sukima events (with `dryRun`, only counts them). */
  timetableAdd: (input: TimetableInput, dryRun: boolean) =>
    invoke<number>("timetable_add", { input, dryRun }),
  /** The day a `sukima://day/…` link (the Android widget) started the app on. */
  openedDay: () => invoke<string | null>("opened_day"),
  /** The task a `sukima://task/…` link (the task widget) started the app on. */
  openedTask: () => invoke<TaskLink | null>("opened_task"),
  /** A task link while the app is open. */
  onOpenTask: (f: (link: TaskLink) => void): Promise<UnlistenFn> =>
    listen<TaskLink>("open-task", (e) => f(e.payload)),
  /** A link asking for a day while the app is open. */
  onOpenDay: (f: (date: string) => void): Promise<UnlistenFn> =>
    listen<string>("open-day", (e) => f(e.payload)),
  startupDone: (marks: Record<string, number>) => invoke<void>("startup_done", { marks }),
};

export const placeLabel: Record<Place, string> = {
  anywhere: "どこでも",
  home: "家",
  out: "外",
};
export const energyLabel: Record<Energy, string> = { low: "低", mid: "中", high: "高" };
export const repeatLabel: Record<Repeat, string> = {
  never: "なし",
  daily: "毎日",
  weekly: "毎週",
};

/** Errors from commands arrive as Japanese message strings. */
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
}

/** 125 → "2時間5分" */
export function duration(minutes: number): string {
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  if (h === 0) return `${m}分`;
  return m === 0 ? `${h}時間` : `${h}時間${m}分`;
}

/** "2026-12-11" shifted by `days`. */
export function shiftDate(date: string, days: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString().slice(0, 10);
}
