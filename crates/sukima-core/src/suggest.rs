//! Suggestions: which task to do in a gap.

use std::cmp::Reverse;

use chrono::{DateTime, Timelike, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use uuid::Uuid;

use crate::gap::Gap;
use crate::model::{Energy, Place, Priority, Task, local_days_between};

/// Where the user is right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Location {
    Home,
    Out,
}

/// The situation a suggestion is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub now: DateTime<Utc>,
    pub tz: Tz,
    /// Unknown location matches every task.
    pub location: Option<Location>,
    /// Unknown energy is inferred from the time of day.
    pub energy: Option<Energy>,
}

/// A task suggested for a gap, with a human-readable reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    pub task_id: Uuid,
    pub score: i32,
    pub reason: String,
}

/// Something that ranks tasks for a gap.
pub trait Suggester {
    fn suggest(&self, gap: &Gap, ctx: &Context, tasks: &[Task]) -> Vec<Suggestion>;
}

/// Rule-based suggester.
///
/// Score is the sum of: how well the estimate fills the gap, place match,
/// energy match, priority, and days left untouched. Tasks that do not fit the
/// remaining gap, or need a place the user is not at, are excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleSuggester {
    pub limit: usize,
}

impl Default for RuleSuggester {
    fn default() -> Self {
        Self { limit: 3 }
    }
}

const FIT_MAX: i64 = 40;
const PLACE_EXACT: i32 = 10;
const PLACE_ANYWHERE: i32 = 5;
const ENERGY_MATCH: i32 = 15;
const ENERGY_EASIER: i32 = 8;
const ENERGY_HARDER: i32 = -10;
const PRIORITY_HIGH: i32 = 15;
const PRIORITY_NORMAL: i32 = 8;
const NEGLECT_MAX_DAYS: i64 = 14;
const NEGLECT_REASON_DAYS: i64 = 3;

impl Suggester for RuleSuggester {
    fn suggest(&self, gap: &Gap, ctx: &Context, tasks: &[Task]) -> Vec<Suggestion> {
        let from = gap.start.max(ctx.now);
        if from >= gap.end {
            return Vec::new();
        }
        let available_min = (gap.end - from).num_minutes();
        let energy = ctx
            .energy
            .unwrap_or_else(|| energy_at(from.with_timezone(&ctx.tz).hour()));

        let mut ranked: Vec<(Suggestion, Priority)> = tasks
            .iter()
            .filter(|t| t.is_available(ctx.now, ctx.tz))
            .filter_map(|t| score(t, available_min, energy, ctx).map(|s| (s, t.priority)))
            .collect();
        ranked.sort_by_key(|(s, p)| (Reverse(s.score), Reverse(*p), s.task_id));
        ranked.truncate(self.limit);
        ranked.into_iter().map(|(s, _)| s).collect()
    }
}

fn score(task: &Task, available_min: i64, energy: Energy, ctx: &Context) -> Option<Suggestion> {
    let estimate = i64::from(task.estimate_min);
    if estimate > available_min {
        return None;
    }
    let place_points = match (task.place, ctx.location) {
        (Place::Anywhere, Some(_)) => PLACE_ANYWHERE,
        (Place::Home, Some(Location::Home)) | (Place::Out, Some(Location::Out)) => PLACE_EXACT,
        (_, Some(_)) => return None,
        (_, None) => 0,
    };

    let mut reasons = Vec::new();
    // available_min > 0 here, and estimate <= available_min, so this is 0..=FIT_MAX.
    let fit = i32::try_from(FIT_MAX * estimate / available_min.max(1)).unwrap_or(0);
    if estimate * 10 >= available_min * 8 {
        reasons.push(format!(
            "{available_min}分の隙間にぴったり（見積もり{estimate}分）"
        ));
    } else {
        reasons.push(format!(
            "{available_min}分の隙間に収まる（見積もり{estimate}分）"
        ));
    }

    if place_points == PLACE_EXACT {
        reasons.push(match task.place {
            Place::Home => "家でできる".to_owned(),
            _ => "外出先でできる".to_owned(),
        });
    }

    let energy_points = match task.energy.cmp(&energy) {
        std::cmp::Ordering::Equal => {
            reasons.push("今の体力に合う".to_owned());
            ENERGY_MATCH
        }
        std::cmp::Ordering::Less => ENERGY_EASIER,
        std::cmp::Ordering::Greater => ENERGY_HARDER,
    };

    let priority_points = match task.priority {
        Priority::High => {
            reasons.push("優先度：高".to_owned());
            PRIORITY_HIGH
        }
        Priority::Normal => PRIORITY_NORMAL,
        Priority::Low => 0,
    };

    let neglected_days = task.last_touched().map_or(0, |t| {
        local_days_between(t, ctx.now, ctx.tz).clamp(0, NEGLECT_MAX_DAYS)
    });
    if neglected_days >= NEGLECT_REASON_DAYS {
        reasons.push(format!("{neglected_days}日手つかず"));
    }
    let neglect_points = i32::try_from(neglected_days).unwrap_or(0);

    Some(Suggestion {
        task_id: task.meta.id,
        score: fit + place_points + energy_points + priority_points + neglect_points,
        reason: reasons.join("、"),
    })
}

/// Energy typically available at a local hour.
fn energy_at(hour: u32) -> Energy {
    match hour {
        5..=11 => Energy::High,
        12..=17 => Energy::Mid,
        _ => Energy::Low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::Hlc;
    use crate::model::{DeviceId, Meta, Repeat};
    use chrono::TimeZone;

    fn tokyo(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        Tz::Asia__Tokyo
            .with_ymd_and_hms(2026, 12, d, h, m, 0)
            .unwrap()
            .to_utc()
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn task(n: u128, estimate_min: u32) -> Task {
        Task {
            meta: Meta::new(id(n), Hlc::default(), DeviceId::new("d")),
            title: format!("task {n}"),
            estimate_min,
            place: Place::Anywhere,
            energy: Energy::Mid,
            priority: Priority::Normal,
            notes: String::new(),
            done_at: None,
            repeat: Repeat::Never,
            scheduled: None,
        }
    }

    fn ctx(now: DateTime<Utc>) -> Context {
        Context {
            now,
            tz: Tz::Asia__Tokyo,
            location: None,
            energy: Some(Energy::Mid),
        }
    }

    fn gap_15() -> Gap {
        Gap {
            start: tokyo(11, 14, 0),
            end: tokyo(11, 14, 15),
        }
    }

    fn suggest(gap: &Gap, ctx: &Context, tasks: &[Task]) -> Vec<Suggestion> {
        RuleSuggester::default().suggest(gap, ctx, tasks)
    }

    fn ids(s: &[Suggestion]) -> Vec<Uuid> {
        s.iter().map(|s| s.task_id).collect()
    }

    #[test]
    fn reason_explains_the_fit() {
        let got = suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &[task(1, 12)]);
        assert_eq!(got.len(), 1);
        assert!(
            got[0]
                .reason
                .starts_with("15分の隙間にぴったり（見積もり12分）"),
            "{}",
            got[0].reason
        );
        let got = suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &[task(1, 3)]);
        assert!(
            got[0]
                .reason
                .starts_with("15分の隙間に収まる（見積もり3分）")
        );
    }

    #[test]
    fn tasks_longer_than_the_gap_are_excluded() {
        let got = suggest(
            &gap_15(),
            &ctx(tokyo(11, 13, 0)),
            &[task(1, 16), task(2, 15)],
        );
        assert_eq!(ids(&got), vec![id(2)]);
    }

    #[test]
    fn only_the_remaining_part_of_a_running_gap_counts() {
        let now = tokyo(11, 14, 10);
        let got = suggest(&gap_15(), &ctx(now), &[task(1, 12), task(2, 5)]);
        assert_eq!(ids(&got), vec![id(2)]);
        assert!(got[0].reason.starts_with("5分の隙間にぴったり"));
    }

    #[test]
    fn past_gap_gets_no_suggestions() {
        assert_eq!(
            suggest(&gap_15(), &ctx(tokyo(11, 14, 15)), &[task(1, 1)]),
            vec![]
        );
    }

    #[test]
    fn done_and_deleted_tasks_are_excluded() {
        let mut done = task(1, 5);
        done.done_at = Some(tokyo(10, 9, 0));
        let mut deleted = task(2, 5);
        deleted.meta.deleted = true;
        let mut daily = task(3, 5);
        daily.repeat = Repeat::Daily;
        daily.done_at = Some(tokyo(10, 9, 0));
        let got = suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &[done, deleted, daily]);
        assert_eq!(ids(&got), vec![id(3)]);
    }

    #[test]
    fn place_must_match_known_location() {
        let mut home = task(1, 5);
        home.place = Place::Home;
        let mut out = task(2, 5);
        out.place = Place::Out;
        let anywhere = task(3, 5);
        let tasks = [home, out, anywhere];

        let mut at_home = ctx(tokyo(11, 13, 0));
        at_home.location = Some(Location::Home);
        let got = suggest(&gap_15(), &at_home, &tasks);
        assert_eq!(ids(&got), vec![id(1), id(3)]);
        assert!(got[0].reason.contains("家でできる"));

        let unknown = ctx(tokyo(11, 13, 0));
        assert_eq!(suggest(&gap_15(), &unknown, &tasks).len(), 3);
    }

    #[test]
    fn returns_top_three_by_score() {
        let mut high = task(1, 10);
        high.priority = Priority::High;
        let mut tired = task(2, 10);
        tired.energy = Energy::High;
        let tasks = [task(5, 10), tired, task(4, 10), high, task(3, 10)];
        let got = suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &tasks);
        // `high` wins on priority; the equal tasks tie-break by id; `tired` needs
        // more energy than available and drops out.
        assert_eq!(ids(&got), vec![id(1), id(3), id(4)]);
        assert!(got[0].reason.contains("優先度：高"));
        assert!(got.windows(2).all(|w| w[0].score >= w[1].score));
    }

    #[test]
    fn better_fit_scores_higher() {
        let got = suggest(
            &gap_15(),
            &ctx(tokyo(11, 13, 0)),
            &[task(1, 3), task(2, 14)],
        );
        assert_eq!(ids(&got), vec![id(2), id(1)]);
    }

    #[test]
    fn neglected_tasks_score_higher() {
        let fresh = task(2, 10);
        let mut old = task(1, 10);
        old.repeat = Repeat::Weekly;
        old.done_at = Some(tokyo(1, 9, 0));
        let got = suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &[fresh, old]);
        assert_eq!(ids(&got), vec![id(1), id(2)]);
        assert!(got[0].reason.contains("10日手つかず"), "{}", got[0].reason);
    }

    #[test]
    fn energy_is_inferred_from_time_of_day() {
        let mut demanding = task(1, 5);
        demanding.energy = Energy::High;
        let mut light = task(2, 5);
        light.energy = Energy::Low;
        let tasks = [demanding, light];
        let night = Gap {
            start: tokyo(11, 22, 0),
            end: tokyo(11, 22, 15),
        };
        let mut c = ctx(tokyo(11, 21, 0));
        c.energy = None;
        assert_eq!(ids(&suggest(&night, &c, &tasks)), vec![id(2), id(1)]);
        let morning = Gap {
            start: tokyo(11, 8, 0),
            end: tokyo(11, 8, 15),
        };
        c.now = tokyo(11, 7, 0);
        assert_eq!(ids(&suggest(&morning, &c, &tasks)), vec![id(1), id(2)]);
    }

    #[test]
    fn limit_is_configurable() {
        let tasks: Vec<Task> = (1..=5).map(|n| task(n, 5)).collect();
        let got = RuleSuggester { limit: 1 }.suggest(&gap_15(), &ctx(tokyo(11, 13, 0)), &tasks);
        assert_eq!(got.len(), 1);
    }
}
