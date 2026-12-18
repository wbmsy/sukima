//! `sukima://day/YYYY-MM-DD` and `sukima://task/<id|new>` links (from the
//! Android widgets).

use chrono::NaiveDate;
use sukima_core::Uuid;

/// What a task link asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum TaskLink {
    /// Show this task.
    Show(Uuid),
    /// Add a task.
    New,
}

/// The task a link opens, or `None` for anything else.
pub fn task_from_url(url: &str) -> Option<TaskLink> {
    let rest = url.strip_prefix("sukima://task/")?;
    let part = rest.split(['?', '#']).next()?.trim_end_matches('/');
    if part == "new" {
        return Some(TaskLink::New);
    }
    Uuid::parse_str(part).ok().map(TaskLink::Show)
}

/// The date a link opens, or `None` for anything else.
pub fn day_from_url(url: &str) -> Option<NaiveDate> {
    let rest = url.strip_prefix("sukima://day/")?;
    let date = rest.split(['?', '#']).next()?.trim_end_matches('/');
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_date() {
        assert_eq!(
            day_from_url("sukima://day/2026-12-20"),
            NaiveDate::from_ymd_opt(2026, 12, 20)
        );
        assert_eq!(
            day_from_url("sukima://day/2026-12-20/?from=widget"),
            NaiveDate::from_ymd_opt(2026, 12, 20)
        );
    }

    #[test]
    fn reads_task_links() {
        let id = Uuid::from_u128(7);
        assert_eq!(
            task_from_url(&format!("sukima://task/{id}")),
            Some(TaskLink::Show(id))
        );
        assert_eq!(task_from_url("sukima://task/new/"), Some(TaskLink::New));
        assert_eq!(task_from_url("sukima://task/abc"), None);
        assert_eq!(task_from_url("sukima://day/2026-12-20"), None);
    }

    #[test]
    fn rejects_other_links() {
        assert_eq!(day_from_url("sukima://day/2026-13-01"), None);
        assert_eq!(day_from_url("sukima://month/2026-12"), None);
        assert_eq!(day_from_url("https://day/2026-12-20"), None);
        assert_eq!(day_from_url("sukima://day/"), None);
    }
}
