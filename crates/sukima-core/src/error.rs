use chrono::NaiveDateTime;

use crate::hlc::Hlc;

/// Errors produced by `sukima-core`.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CoreError {
    /// A local time could not be mapped to an instant (e.g. inside a long DST gap).
    #[error("local time {0} does not exist in the configured time zone")]
    NonexistentLocalTime(NaiveDateTime),

    /// A date computation left the supported range.
    #[error("date is out of range")]
    DateOutOfRange,

    /// The activity window resolved to an empty or inverted range.
    #[error("activity window is empty")]
    EmptyWindow,

    /// A remote HLC is too far ahead of the local physical clock.
    #[error("remote clock {remote} is too far ahead of local time {now_ms}ms")]
    ClockDrift { remote: Hlc, now_ms: u64 },

    /// The HLC logical counter overflowed.
    #[error("HLC counter overflow")]
    CounterOverflow,

    /// A string could not be parsed as an HLC.
    #[error("invalid HLC string: {0:?}")]
    InvalidHlc(String),
}
