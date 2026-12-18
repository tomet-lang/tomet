//! What text reads as a duration: a length of time.
//!
//! The one definition of what a `duration` field holds. A duration is whole
//! numbers of units, largest first, each unit at most once:
//!
//! - `w`: a week, 7 days;
//! - `d`: a day, 24 hours;
//! - `h`: an hour;
//! - `m`: a minute;
//! - `s`: a second.
//!
//! `10m`, `1h30m`, `2d`, `90s` and `0m` are durations. A unit's number is not
//! carried into the next one (`90m` is a duration as written), and nothing
//! longer than a week is a unit: a month or a year is a span of a calendar,
//! not a fixed length. A day is 24 hours here; what a day across a change of
//! clocks is belongs to whoever adds the duration to a time.

/// The units, largest first, with their lengths in seconds.
const UNITS: [(u8, u64); 5] = [
    (b'w', 7 * 24 * 3600),
    (b'd', 24 * 3600),
    (b'h', 3600),
    (b'm', 60),
    (b's', 1),
];

/// Reads a duration (`10m`, `1h30m`, `2d`) as a number of seconds.
///
/// `None` for anything else: no unit, a unit out of order or written twice,
/// a sign, a fraction, a space between the parts, or a length too long to
/// count in seconds. Surrounding whitespace is not part of it.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut rest = text.trim().as_bytes();
    if rest.is_empty() {
        return None;
    }
    let mut seconds: u64 = 0;
    // The units still allowed: those after the last one read.
    let mut units = &UNITS[..];
    while !rest.is_empty() {
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let (number, after) = rest.split_at(digits);
        let (&unit, after) = after.split_first()?;
        let at = units.iter().position(|&(name, _)| name == unit)?;
        let number: u64 = std::str::from_utf8(number).ok()?.parse().ok()?;
        seconds = seconds.checked_add(number.checked_mul(units[at].1)?)?;
        units = &units[at + 1..];
        rest = after;
    }
    Some(seconds)
}

/// Writes a number of seconds as the shortest duration that reads back as it:
/// each unit as large as it can be, the units that are zero left out, and
/// `0s` for none at all. `5400` is `1h30m`, `604800` is `1w`.
pub fn format_duration(seconds: u64) -> String {
    if seconds == 0 {
        return "0s".to_string();
    }
    let mut out = String::new();
    let mut left = seconds;
    for (name, length) in UNITS {
        let count = left / length;
        if count > 0 {
            out.push_str(&count.to_string());
            out.push(char::from(name));
            left %= length;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_units_largest_first() {
        for (text, seconds) in [
            ("10m", 600),
            ("1h30m", 5400),
            ("2d", 172_800),
            ("1w2d", 777_600),
            ("90s", 90),
            ("90m", 5400),
            ("0m", 0),
            ("1h0m5s", 3605),
            (" 45s ", 45),
        ] {
            assert_eq!(parse_duration(text), Some(seconds), "{text}");
        }
    }

    #[test]
    fn anything_else_is_not_a_duration() {
        for text in [
            "",
            "10",
            "m",
            "30m1h",
            "1h1h",
            "1.5h",
            "-10m",
            "+10m",
            "1h 30m",
            "10M",
            "1y",
            "1mo",
            "10min",
            "h30m",
            "99999999999999999999s",
            "99999999999999w",
        ] {
            assert_eq!(parse_duration(text), None, "{text}");
        }
    }

    #[test]
    fn a_duration_is_written_in_its_shortest_form() {
        for (seconds, text) in [
            (0, "0s"),
            (45, "45s"),
            (600, "10m"),
            (5400, "1h30m"),
            (3605, "1h5s"),
            (86_400, "1d"),
            (604_800, "1w"),
            (694_861, "1w1d1h1m1s"),
        ] {
            assert_eq!(format_duration(seconds), text, "{seconds}");
            assert_eq!(parse_duration(text), Some(seconds), "{text}");
        }
    }
}
