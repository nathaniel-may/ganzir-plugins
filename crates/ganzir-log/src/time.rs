//! Unix milliseconds as a UTC timestamp, with integer arithmetic only.

use alloc::string::String;
use core::fmt::Write;

const MS_PER_DAY: u64 = 86_400_000;

/// Formats Unix milliseconds as a UTC timestamp with millisecond precision.
///
/// # Examples
///
/// ```
/// assert_eq!(ganzir_log::format_time(0), "1970-01-01T00:00:00.000Z");
/// ```
pub fn format_time(time_ms: u64) -> String {
    let mut out = String::with_capacity(24);
    write_time(&mut out, time_ms);
    out
}

/// Appends [`format_time`]'s form of `time_ms` to `out`.
pub(crate) fn write_time(out: &mut String, time_ms: u64) {
    let days = time_ms / MS_PER_DAY;
    let in_day = time_ms % MS_PER_DAY;
    let (year, month, day) = civil_from_days(days);
    let hour = in_day / 3_600_000;
    let minute = in_day / 60_000 % 60;
    let second = in_day / 1_000 % 60;
    let ms = in_day % 1_000;
    let _ = write!(
        out,
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z"
    );
}

/// Howard Hinnant's `civil_from_days`, for days since 1970-01-01, which
/// are never negative here.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn known_instants() {
        assert_eq!(format_time(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_time(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(format_time(1_795_327_837_882), "2026-11-22T06:10:37.882Z");
        assert_eq!(format_time(253_402_300_799_999), "9999-12-31T23:59:59.999Z");
        assert_eq!(
            format_time(253_402_300_800_000),
            "10000-01-01T00:00:00.000Z"
        );
    }

    #[test]
    fn the_largest_instant_does_not_overflow() {
        assert!(format_time(u64::MAX).ends_with('Z'));
    }
}
