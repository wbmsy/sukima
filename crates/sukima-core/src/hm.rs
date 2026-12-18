//! Reading a time of day as people type it on a phone: "9:30", "09:30",
//! "930", "0930", "9.30", "9" and full-width "９：３０" all mean the same.

use chrono::NaiveTime;

/// The time typed as `s`, or `None` when it is not a real time of day
/// (hours 0–23, minutes 0–59).
pub fn parse_hm(s: &str) -> Option<NaiveTime> {
    let s: String = s
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => {
                char::from_u32(u32::from(c) - u32::from('０') + u32::from('0')).unwrap_or(c)
            }
            '：' | '.' | '．' => ':',
            c => c,
        })
        .collect();
    // Only digits and one ":" are left in a time (and byte positions below
    // are then character positions).
    if !s.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return None;
    }
    let (h, m) = match s.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None => match s.len() {
            1 | 2 => (s.as_str(), "00"),
            3 | 4 => s.split_at(s.len() - 2),
            _ => return None,
        },
    };
    if h.is_empty() || h.len() > 2 || !(h.bytes().chain(m.bytes())).all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hm(h: u32, m: u32) -> Option<NaiveTime> {
        NaiveTime::from_hms_opt(h, m, 0)
    }

    #[test]
    fn reads_what_people_type() {
        for (s, want) in [
            ("9:30", hm(9, 30)),
            ("09:30", hm(9, 30)),
            (" 13:05 ", hm(13, 5)),
            ("930", hm(9, 30)),
            ("0930", hm(9, 30)),
            ("1330", hm(13, 30)),
            ("9.30", hm(9, 30)),
            ("９：３０", hm(9, 30)),
            ("9", hm(9, 0)),
            ("18", hm(18, 0)),
            ("0:00", hm(0, 0)),
            ("23:59", hm(23, 59)),
        ] {
            assert_eq!(parse_hm(s), want, "{s}");
        }
    }

    #[test]
    fn refuses_times_that_do_not_exist() {
        for s in [
            "", "24:00", "25:00", "9:60", "9:5", "99:99", "2500", "960", "12345", "a:30", "9:3a",
            ":30", "-1:00", "10時半", "13時", "時半", "1:2:3",
        ] {
            assert_eq!(parse_hm(s), None, "{s}");
        }
    }
}
