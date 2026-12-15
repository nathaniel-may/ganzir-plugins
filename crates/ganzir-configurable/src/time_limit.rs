//! [`TimeLimit`]: a length of time, or none, as a config file writes it.

use alloc::borrow::ToOwned;
use alloc::string::String;
use core::fmt;

use serde::de::{self, Deserialize, Deserializer, Visitor};

/// The forms a time limit may take, for error messages.
const ACCEPTED: &str = "a time limit: \"<integer> <unit>\" with one space and a unit of \
    millisecond, second, minute, hour or day (or its plural), such as \"25 seconds\", \
    or \"none\"";

/// Each unit, longest first, with its length in milliseconds.
const UNITS: [(&str, u64); 5] = [
    ("day", 86_400_000),
    ("hour", 3_600_000),
    ("minute", 60_000),
    ("second", 1_000),
    ("millisecond", 1),
];

/// Specifies a waiting limit, such as a Lifecycle phase deadline or plugin Request timeout.
///
/// A config file writes it as a length with a spelled-out unit, or
/// `"none"`, as Cargo writes its durations:
///
/// ```toml
/// [driver]
/// stopping-deadline = "25 seconds"
/// starting-deadline = "none"
/// ```
///
/// A length is a non-negative integer, exactly one space, and a unit:
/// `millisecond`, `second`, `minute`, `hour` or `day`, singular or plural.
/// Nothing else is a time limit: `"25s"`, `"25 sec"`, `"0"`, `25000` and
/// `false` are all load errors, so a unit is never implied, and so is a
/// length too long to count in `u64` milliseconds.
///
/// [`FromStr`](core::str::FromStr) holds these rules, and deserializing
/// goes through it, so a plugin that reads a time limit from an
/// environment variable or a flag parses it the same way. Its
/// [`Display`](fmt::Display), and its `Debug` with quotes, print the
/// canonical form, in the largest unit that is exact, so the recorded
/// config reads like the file and parses back to the same value.
/// With the `serde` feature, serialization writes the same canonical
/// text as a string that deserializes back to the original value.
///
/// # Examples
///
/// ```
/// use ganzir_configurable::TimeLimit;
///
/// assert_eq!("25 seconds".parse(), Ok(TimeLimit::After(25_000)));
/// assert_eq!("none".parse(), Ok(TimeLimit::None));
/// assert!("25s".parse::<TimeLimit>().is_err());
///
/// assert_eq!(TimeLimit::After(120_000).to_string(), "2 minutes");
/// assert_eq!(format!("{:?}", TimeLimit::After(1_500)), r#""1500 milliseconds""#);
/// ```
///
/// Serializing to JSON requires the `serde` feature.
#[cfg_attr(feature = "serde", doc = "```")]
#[cfg_attr(not(feature = "serde"), doc = "```compile_fail")]
/// use ganzir_configurable::TimeLimit;
///
/// let limit = TimeLimit::After(60_000);
/// let json = serde_json::to_string(&limit)?;
/// assert_eq!(json, r#""1 minute""#);
/// assert_eq!(serde_json::from_str::<TimeLimit>(&json)?, limit);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TimeLimit {
    /// Cut off after this many milliseconds.
    After(u64),
    /// No limit: wait as long as it takes. For a phase deadline, the phase
    /// waits as long as Holds remain.
    // https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/holds-gate-phases.md
    None,
}

impl TimeLimit {
    /// Builds a time limit from optional milliseconds, such as an Ecosystem's default deadline.
    ///
    /// The `DriverDefaults` trait in `ganzir-run` uses this form. An absent
    /// duration gives [`TimeLimit::None`].
    pub fn from_millis(ms: Option<u64>) -> Self {
        match ms {
            Some(ms) => Self::After(ms),
            None => Self::None,
        }
    }

    /// Returns the finite duration in milliseconds, reversing
    /// [`from_millis`](Self::from_millis).
    pub fn millis(self) -> Option<u64> {
        match self {
            Self::After(ms) => Some(ms),
            Self::None => None,
        }
    }
}

impl fmt::Display for TimeLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ms = match *self {
            Self::None => return f.write_str("none"),
            // Every unit divides zero; seconds read most naturally.
            Self::After(0) => return f.write_str("0 seconds"),
            Self::After(ms) => ms,
        };
        let (unit, count) = UNITS
            .iter()
            .find(|(_, len)| ms % len == 0)
            .map_or(("millisecond", ms), |(unit, len)| (*unit, ms / len));
        let plural = if count == 1 { "" } else { "s" };
        write!(f, "{count} {unit}{plural}")
    }
}

impl fmt::Debug for TimeLimit {
    /// The canonical form in quotes, as the file writes it, so a recorded
    /// config shows `stopping_deadline: "25 seconds"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{self}\"")
    }
}

/// Why a string is not a [`TimeLimit`]. Its message lists the accepted
/// forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTimeLimit {
    text: String,
    overflow: bool,
}

impl fmt::Display for InvalidTimeLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.overflow {
            true => write!(
                f,
                "\"{}\" is too long to count in u64 milliseconds; expected {ACCEPTED}",
                self.text
            ),
            false => write!(f, "\"{}\" is not {ACCEPTED}", self.text),
        }
    }
}

impl core::error::Error for InvalidTimeLimit {}

impl core::str::FromStr for TimeLimit {
    type Err = InvalidTimeLimit;

    /// Parses a duration with a spelled-out unit or the exact string `"none"`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidTimeLimit`] for an invalid spelling or a duration
    /// that exceeds `u64::MAX` milliseconds.
    fn from_str(text: &str) -> Result<Self, InvalidTimeLimit> {
        let invalid = |overflow| InvalidTimeLimit {
            text: text.to_owned(),
            overflow,
        };
        if text == "none" {
            return Ok(Self::None);
        }
        let (number, unit) = text.split_once(' ').ok_or(invalid(false))?;
        // `u64::from_str` also takes a leading `+`; a time limit does not.
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid(false));
        }
        let ms_per_unit = UNITS
            .iter()
            .find(|(name, _)| unit.strip_suffix('s').unwrap_or(unit) == *name)
            .map(|(_, len)| *len)
            .ok_or(invalid(false))?;
        let count: u64 = number.parse().map_err(|_| invalid(true))?;
        count
            .checked_mul(ms_per_unit)
            .map(Self::After)
            .ok_or(invalid(true))
    }
}

impl TryFrom<String> for TimeLimit {
    type Error = InvalidTimeLimit;

    /// Parses an owned string using the same syntax as [`core::str::FromStr`].
    ///
    /// # Errors
    ///
    /// Returns [`InvalidTimeLimit`] for an invalid spelling or a duration
    /// that exceeds `u64::MAX` milliseconds.
    fn try_from(text: String) -> Result<Self, InvalidTimeLimit> {
        text.parse()
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for TimeLimit {
    /// Encodes the canonical time limit as a string.
    ///
    /// # Errors
    ///
    /// Returns the serializer's error if it cannot encode the value.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TimeLimit {
    /// Deserializes the string forms accepted by [`TimeLimit`].
    ///
    /// # Errors
    ///
    /// Returns the deserializer's error for a non-string input or a string
    /// that cannot be parsed as a time limit.
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        // A hand-written visitor rather than `#[serde(try_from = "String")]`,
        // so that a value of the wrong type (`25000`, `false`) is reported
        // with the accepted forms too.
        struct TimeLimitVisitor;
        impl Visitor<'_> for TimeLimitVisitor {
            type Value = TimeLimit;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(ACCEPTED)
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<TimeLimit, E> {
                text.parse().map_err(E::custom)
            }
        }
        de.deserialize_str(TimeLimitVisitor)
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::string::ToString;

    use proptest::prelude::*;

    use super::*;

    fn parse(text: &str) -> Result<TimeLimit, InvalidTimeLimit> {
        text.parse()
    }

    #[test]
    fn a_length_with_a_unit_is_that_many_milliseconds() {
        assert_eq!(parse("25 seconds"), Ok(TimeLimit::After(25_000)));
        assert_eq!(parse("500 milliseconds"), Ok(TimeLimit::After(500)));
        assert_eq!(parse("0 seconds"), Ok(TimeLimit::After(0)));
    }

    #[test]
    fn every_unit_is_accepted_singular_and_plural() {
        for (unit, ms) in [
            ("millisecond", 1),
            ("second", 1_000),
            ("minute", 60_000),
            ("hour", 3_600_000),
            ("day", 86_400_000),
        ] {
            assert_eq!(parse(&format!("1 {unit}")), Ok(TimeLimit::After(ms)));
            assert_eq!(parse(&format!("2 {unit}s")), Ok(TimeLimit::After(2 * ms)));
        }
    }

    #[test]
    fn none_is_no_limit() {
        assert_eq!(parse("none"), Ok(TimeLimit::None));
    }

    #[test]
    fn anything_else_is_rejected_with_the_accepted_forms() {
        for text in [
            "25s",
            "25 sec",
            "0",
            "25000",
            "",
            "none ",
            "None",
            "25",
            "seconds",
            " 25 seconds",
            "25  seconds",
            "25 seconds ",
            "+25 seconds",
            "-1 seconds",
            "2.5 seconds",
            "25 Seconds",
            "25 secondss",
            "25 s",
        ] {
            let err = parse(text).err();
            assert!(
                err.as_ref().is_some_and(|e| !e.overflow),
                "{text:?}: {err:?}"
            );
            let message = err.map(|e| e.to_string()).unwrap_or_default();
            assert!(message.contains("\"none\""), "{message}");
        }
    }

    #[test]
    fn a_length_that_overflows_u64_milliseconds_is_rejected_with_the_accepted_forms() {
        let max_days = u64::MAX / 86_400_000;
        assert_eq!(
            parse(&format!("{max_days} days")),
            Ok(TimeLimit::After(max_days * 86_400_000))
        );
        for text in [
            format!("{} days", max_days + 1),
            format!("{} milliseconds", u128::from(u64::MAX) + 1),
        ] {
            let err = parse(&text).err();
            assert!(err.as_ref().is_some_and(|e| e.overflow), "{text}");
            let message = err.map(|e| e.to_string()).unwrap_or_default();
            assert!(message.contains("\"none\""), "{message}");
        }
    }

    #[test]
    fn display_is_the_canonical_form_in_the_largest_exact_unit() {
        for (limit, text) in [
            (TimeLimit::None, "none"),
            (TimeLimit::After(0), "0 seconds"),
            (TimeLimit::After(1), "1 millisecond"),
            (TimeLimit::After(1_500), "1500 milliseconds"),
            (TimeLimit::After(1_000), "1 second"),
            (TimeLimit::After(25_000), "25 seconds"),
            (TimeLimit::After(90_000), "90 seconds"),
            (TimeLimit::After(120_000), "2 minutes"),
            (TimeLimit::After(3_600_000), "1 hour"),
            (TimeLimit::After(172_800_000), "2 days"),
            (
                TimeLimit::After(u64::MAX),
                "18446744073709551615 milliseconds",
            ),
        ] {
            assert_eq!(limit.to_string(), text);
            assert_eq!(format!("{limit:?}"), format!("\"{text}\""));
        }
    }

    #[test]
    fn from_millis_and_millis_are_inverse() {
        for ms in [None, Some(0), Some(25_000)] {
            assert_eq!(TimeLimit::from_millis(ms).millis(), ms);
        }
    }

    fn any_time_limit() -> impl Strategy<Value = TimeLimit> {
        prop_oneof![
            Just(TimeLimit::None),
            any::<u64>().prop_map(TimeLimit::After),
            // Exact multiples of each unit, which display in that unit.
            (0..=u64::MAX / 86_400_000).prop_map(|d| TimeLimit::After(d * 86_400_000)),
            (0u64..1_000_000).prop_map(|s| TimeLimit::After(s * 1_000)),
        ]
    }

    #[cfg(feature = "serde")]
    #[test]
    fn json_serializes_time_limits_as_canonical_strings() -> Result<(), serde_json::Error> {
        for (limit, json) in [
            (TimeLimit::None, r#""none""#),
            (TimeLimit::After(0), r#""0 seconds""#),
            (TimeLimit::After(60_000), r#""1 minute""#),
            (TimeLimit::After(1_500), r#""1500 milliseconds""#),
        ] {
            assert_eq!(serde_json::to_string(&limit)?, json);
        }
        Ok(())
    }

    proptest! {
        #[cfg(feature = "serde")]
        #[test]
        fn json_round_trips_as_display(limit in any_time_limit()) {
            let json = serde_json::to_string(&limit)?;
            prop_assert_eq!(serde_json::from_str::<String>(&json)?, limit.to_string());
            prop_assert_eq!(serde_json::from_str::<TimeLimit>(&json)?, limit);
        }

        #[test]
        fn parse_of_display_is_the_same_time_limit(limit in any_time_limit()) {
            prop_assert_eq!(parse(&limit.to_string()), Ok(limit));
        }
    }
}
