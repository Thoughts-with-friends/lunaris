//! The date a console's real-time clock starts from.

use std::time::SystemTime;

/// The current UTC date and time as `(year, month, day, hour, minute, second)`.
///
/// The DS RTC is set once at boot and runs on emulated time from there. Local
/// time would be preferable for carts with a day/night cycle, but the offset is
/// not reachable without pulling in a date-time crate, so UTC it is.
pub fn utc_now() -> (i32, i32, i32, i32, i32, i32) {
    let secs =
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let time_of_day = secs.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
    (
        y,
        mo,
        d,
        (time_of_day / 3600) as i32,
        (time_of_day % 3600 / 60) as i32,
        (time_of_day % 60) as i32,
    )
}

/// Days since the Unix epoch to a proleptic-Gregorian `(year, month, day)`.
///
/// Howard Hinnant's `civil_from_days`, which is exact for the whole range this
/// is ever called with. Reimplemented rather than pulled in as a dependency:
/// setting a clock once at boot does not justify a date-time crate.
const fn civil_from_days(days: i64) -> (i32, i32, i32) {
    // Shift the epoch to 0000-03-01 so leap days land at the end of the cycle.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // day of era, [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // March-based month, [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y } as i32, m as i32, d as i32)
}

#[cfg(test)]
mod tests {
    use super::civil_from_days;

    #[test]
    fn civil_from_days_matches_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // 2000-02-29: a leap day in a century year that is also a leap year.
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(20_544), (2026, 4, 1));
    }
}
