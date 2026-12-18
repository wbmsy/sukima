//! Hybrid logical clock.
//!
//! Each update takes the physical time (`now_ms`, Unix milliseconds) as an argument,
//! so this module never reads the system clock.

use std::fmt;
use std::str::FromStr;

use crate::error::CoreError;

/// A remote timestamp further ahead of the local clock than this is rejected.
pub const MAX_DRIFT_MS: u64 = 10 * 60 * 1000;

/// Hybrid logical clock timestamp: physical milliseconds plus a logical counter.
///
/// Ordering is by `wall_ms`, then `counter`. The string form
/// (`{wall_ms:016x}-{counter:08x}`) is fixed-width lowercase hex, so comparing the
/// strings lexicographically gives the same order as comparing the values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    wall_ms: u64,
    counter: u32,
}

impl Hlc {
    pub const fn new(wall_ms: u64, counter: u32) -> Self {
        Self { wall_ms, counter }
    }

    pub const fn wall_ms(self) -> u64 {
        self.wall_ms
    }

    pub const fn counter(self) -> u32 {
        self.counter
    }

    /// Returns the timestamp for a local event (a local change, or sending).
    ///
    /// The result is always strictly greater than `self`, even if the physical
    /// clock went backwards.
    pub fn tick(self, now_ms: u64) -> Result<Self, CoreError> {
        if now_ms > self.wall_ms {
            Ok(Self::new(now_ms, 0))
        } else {
            Ok(Self::new(self.wall_ms, bump(self.counter)?))
        }
    }

    /// Merges a timestamp received from another device.
    ///
    /// The result is strictly greater than both `self` and `remote`.
    pub fn receive(self, remote: Self, now_ms: u64) -> Result<Self, CoreError> {
        if remote.wall_ms > now_ms.saturating_add(MAX_DRIFT_MS) {
            return Err(CoreError::ClockDrift { remote, now_ms });
        }
        let wall = now_ms.max(self.wall_ms).max(remote.wall_ms);
        let counter = if wall == self.wall_ms && wall == remote.wall_ms {
            bump(self.counter.max(remote.counter))?
        } else if wall == self.wall_ms {
            bump(self.counter)?
        } else if wall == remote.wall_ms {
            bump(remote.counter)?
        } else {
            0
        };
        Ok(Self::new(wall, counter))
    }
}

fn bump(counter: u32) -> Result<u32, CoreError> {
    counter.checked_add(1).ok_or(CoreError::CounterOverflow)
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}-{:08x}", self.wall_ms, self.counter)
    }
}

impl FromStr for Hlc {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || CoreError::InvalidHlc(s.to_owned());
        let (wall, counter) = s.split_once('-').ok_or_else(invalid)?;
        let is_hex = |p: &str, len: usize| {
            p.len() == len && p.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        if !is_hex(wall, 16) || !is_hex(counter, 8) {
            return Err(invalid());
        }
        Ok(Self::new(
            u64::from_str_radix(wall, 16).map_err(|_| invalid())?,
            u32::from_str_radix(counter, 16).map_err(|_| invalid())?,
        ))
    }
}

impl serde::Serialize for Hlc {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Hlc {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn tick_uses_physical_time_when_it_advances() {
        assert_eq!(Hlc::new(100, 7).tick(200).unwrap(), Hlc::new(200, 0));
    }

    #[test]
    fn tick_increments_counter_when_clock_goes_backwards() {
        assert_eq!(Hlc::new(200, 3).tick(150).unwrap(), Hlc::new(200, 4));
        assert_eq!(Hlc::new(200, 3).tick(200).unwrap(), Hlc::new(200, 4));
    }

    #[test]
    fn receive_takes_the_largest_wall_time() {
        let local = Hlc::new(100, 5);
        assert_eq!(
            local.receive(Hlc::new(90, 9), 300).unwrap(),
            Hlc::new(300, 0)
        );
        assert_eq!(
            local.receive(Hlc::new(250, 9), 200).unwrap(),
            Hlc::new(250, 10)
        );
        assert_eq!(
            local.receive(Hlc::new(90, 9), 50).unwrap(),
            Hlc::new(100, 6)
        );
        assert_eq!(
            local.receive(Hlc::new(100, 9), 50).unwrap(),
            Hlc::new(100, 10)
        );
    }

    #[test]
    fn receive_rejects_remote_far_in_the_future() {
        let remote = Hlc::new(1_000 + MAX_DRIFT_MS + 1, 0);
        assert_eq!(
            Hlc::new(0, 0).receive(remote, 1_000),
            Err(CoreError::ClockDrift {
                remote,
                now_ms: 1_000
            })
        );
        assert!(
            Hlc::new(0, 0)
                .receive(Hlc::new(1_000 + MAX_DRIFT_MS, 0), 1_000)
                .is_ok()
        );
    }

    #[test]
    fn counter_overflow_is_an_error() {
        assert_eq!(
            Hlc::new(5, u32::MAX).tick(5),
            Err(CoreError::CounterOverflow)
        );
    }

    #[test]
    fn string_form_is_fixed_width() {
        let s = Hlc::new(0x0193_abcd_ef01, 2).to_string();
        assert_eq!(s, "00000193abcdef01-00000002");
        assert_eq!(s.parse::<Hlc>().unwrap(), Hlc::new(0x0193_abcd_ef01, 2));
    }

    #[test]
    fn rejects_malformed_strings() {
        for s in [
            "",
            "-",
            "0-0",
            "00000193ABCDEF01-00000002",
            "00000193abcdef01_00000002",
        ] {
            assert!(s.parse::<Hlc>().is_err(), "{s:?} should be rejected");
        }
    }

    fn hlc() -> impl Strategy<Value = Hlc> {
        (any::<u64>(), any::<u32>()).prop_map(|(w, c)| Hlc::new(w, c))
    }

    proptest! {
        #[test]
        fn string_order_matches_value_order(a in hlc(), b in hlc()) {
            prop_assert_eq!(a.cmp(&b), a.to_string().cmp(&b.to_string()));
            prop_assert_eq!(a.to_string().parse::<Hlc>().unwrap(), a);
        }

        #[test]
        fn tick_is_strictly_monotonic(
            start in 0u64..1_000_000,
            clocks in prop::collection::vec(0u64..1_000_000, 1..50),
        ) {
            let mut h = Hlc::new(start, 0);
            for now in clocks {
                let next = h.tick(now).unwrap();
                prop_assert!(next > h);
                h = next;
            }
        }

        #[test]
        fn receive_exceeds_both_inputs(
            local in (0u64..1_000_000, 0u32..1000),
            remote in (0u64..1_000_000, 0u32..1000),
            now in 500_000u64..1_000_000,
        ) {
            let local = Hlc::new(local.0, local.1);
            let remote = Hlc::new(remote.0, remote.1);
            let merged = local.receive(remote, now).unwrap();
            prop_assert!(merged > local);
            prop_assert!(merged > remote);
            prop_assert!(merged.wall_ms() >= now);
        }
    }
}
