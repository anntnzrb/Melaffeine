//! Bounded duration parsing and compact, minute-rounded countdown text.

use std::time::Duration;

use vstd::prelude::*;

const MIN_DURATION_VALUE: u64 = 1;
const SECONDS_PER_MINUTE: u64 = 60;
const SECONDS_PER_HOUR: u64 = 3600;
const SECONDS_PER_DAY: u64 = 86400;

verus! {

/// Maximum finite session length in seconds: 365 days.
pub const MAX_FINITE_DURATION_SECONDS: u64 = 31_536_000;

} // verus!

/// Rounds a whole-second count up to whole minutes.
///
/// Verus proves the result is the least minute count covering `seconds`.
#[verus_spec(r =>
    ensures
        r * 60 >= seconds,
        r * 60 < seconds + 60,
)]
const fn ceil_minutes(seconds: u64) -> u64 {
    // Written without `div_ceil`, which vstd does not specify. `whole + 1` cannot
    // overflow because `whole <= u64::MAX / 60`, so the fallback is unreachable.
    let whole = seconds / 60;
    let remainder = seconds % 60;
    if remainder == 0 {
        whole
    } else {
        match whole.checked_add(1) {
            Some(rounded) => rounded,
            None => whole,
        }
    }
}

/// Splits a minute count into `(days, hours, minutes)` with `hours < 24` and `minutes < 60`.
///
/// Verus proves the parts recombine to `total` for every `u64`.
#[verus_spec(r =>
    ensures
        r.0 * 1440 + r.1 * 60 + r.2 == total,
        r.1 < 24,
        r.2 < 60,
)]
const fn split_minutes(total: u64) -> (u64, u64, u64) {
    let days = total / 1440;
    let rest = total % 1440;
    (days, rest / 60, rest % 60)
}

/// Multiplies a positive count by its unit, accepting only totals within 365 days.
///
/// Verus proves the result is `Some` exactly when the true product fits the limit.
#[verus_spec(r =>
    ensures
        r.is_some() == (value * multiplier <= MAX_FINITE_DURATION_SECONDS),
        r.is_some() ==> r.unwrap() == value * multiplier,
)]
const fn bounded_total_seconds(value: u64, multiplier: u64) -> Option<u64> {
    match value.checked_mul(multiplier) {
        Some(total) if total <= MAX_FINITE_DURATION_SECONDS => Some(total),
        Some(_) | None => None,
    }
}

/// Reason a duration string is not a valid finite session length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DurationError {
    /// The input is empty after any permitted trimming.
    #[error("duration is empty")]
    Empty,
    /// The numeric part contains something other than ASCII digits.
    #[error("duration must contain only ASCII digits")]
    NotDigits,
    /// The value is zero.
    #[error("duration must be positive")]
    Zero,
    /// The value overflows or exceeds 365 days.
    #[error("duration exceeds 365 days")]
    TooLong,
}

/// Unit applied to an unsigned integer by [`parse_duration`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DurationUnit {
    /// Seconds, with no conversion multiplier.
    Seconds,
    /// Minutes of 60 seconds each.
    Minutes,
    /// Hours of 3,600 seconds each.
    Hours,
    /// Days of 86,400 seconds each.
    Days,
}

impl DurationUnit {
    /// Length of one unit in seconds.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        match self {
            Self::Seconds => 1,
            Self::Minutes => SECONDS_PER_MINUTE,
            Self::Hours => SECONDS_PER_HOUR,
            Self::Days => SECONDS_PER_DAY,
        }
    }
}

/// Parses a positive ASCII integer in the given unit, bounded to 365 days.
///
/// # Errors
///
/// Returns [`DurationError::Empty`] for empty input, [`DurationError::NotDigits`] for
/// whitespace, signs, or other non-digits, [`DurationError::Zero`] for zero, and
/// [`DurationError::TooLong`] for integer overflow or a result exceeding
/// [`MAX_FINITE_DURATION_SECONDS`].
pub fn parse_duration(input: &str, unit: DurationUnit) -> Result<Duration, DurationError> {
    if input.is_empty() {
        return Err(DurationError::Empty);
    }
    if !input.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DurationError::NotDigits);
    }

    // Every byte is a digit, so the only possible parse failure is overflow.
    let value = input
        .parse::<u64>()
        .map_err(|_overflow| DurationError::TooLong)?;

    if value < MIN_DURATION_VALUE {
        return Err(DurationError::Zero);
    }

    bounded_total_seconds(value, unit.seconds())
        .map(Duration::from_secs)
        .ok_or(DurationError::TooLong)
}

/// Formats a countdown using minutes, hours and minutes, or days and hours.
///
/// Positive durations round up to the next minute before choosing units.
/// Zero is shown as `<1m`; day-based output omits remaining minutes.
/// The conversion saturates at the maximum whole-second duration.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use melaffeine_core::format_compact_duration;
///
/// assert_eq!(format_compact_duration(Duration::from_secs(61)), "2m",
///     "partial minutes round up");
/// assert_eq!(format_compact_duration(Duration::from_secs(3660)), "1h 1m",
///     "hour-based countdowns include remaining minutes");
/// ```
#[must_use]
pub fn format_compact_duration(remaining: Duration) -> String {
    let seconds = remaining
        .as_secs()
        .saturating_add(u64::from(remaining.subsec_nanos() != 0));
    let minutes = ceil_minutes(seconds);
    if minutes == 0 {
        return String::from("<1m");
    }

    match split_minutes(minutes) {
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h {minutes}m"),
        (days, hours, _) => format!("{days}d {hours}h"),
    }
}

/// Removes a matched unit suffix; the caller has already seen it as the last character.
fn strip_unit(trimmed: &str, suffix: [char; 2]) -> Result<&str, DurationError> {
    trimmed.strip_suffix(suffix).ok_or(DurationError::NotDigits)
}

/// Parses a duration with a seconds, minutes, hours, or days suffix.
///
/// Trims surrounding whitespace and accepts case-insensitive `s`, `m`, `h`,
/// and `d` suffixes; bare integers mean minutes. The numeric part follows
/// [`parse_duration`].
///
/// # Errors
///
/// Returns [`DurationError::Empty`] for blank input and otherwise the
/// [`parse_duration`] error for the numeric part.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use melaffeine_core::parse_duration_spec;
///
/// use melaffeine_core::duration::DurationError;
///
/// assert_eq!(parse_duration_spec(" 2H "), Ok(Duration::from_hours(2)),
///     "suffixes ignore case and surrounding whitespace");
/// assert_eq!(parse_duration_spec("15"), Ok(Duration::from_mins(15)),
///     "bare integers mean minutes");
/// assert_eq!(parse_duration_spec("366d"), Err(DurationError::TooLong),
///     "finite sessions cannot exceed 365 days");
/// ```
pub fn parse_duration_spec(spec: &str) -> Result<Duration, DurationError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(DurationError::Empty);
    }

    let (num, unit) = match trimmed.chars().last() {
        Some('s' | 'S') => (strip_unit(trimmed, ['s', 'S'])?, DurationUnit::Seconds),
        Some('m' | 'M') => (strip_unit(trimmed, ['m', 'M'])?, DurationUnit::Minutes),
        Some('h' | 'H') => (strip_unit(trimmed, ['h', 'H'])?, DurationUnit::Hours),
        Some('d' | 'D') => (strip_unit(trimmed, ['d', 'D'])?, DurationUnit::Days),
        _ => (trimmed, DurationUnit::Minutes),
    };

    parse_duration(num, unit)
}

#[cfg(kani)]
mod verification {
    use super::{
        DurationError, DurationUnit, MAX_FINITE_DURATION_SECONDS, bounded_total_seconds,
        ceil_minutes, parse_duration, parse_duration_spec, split_minutes,
    };

    const UNITS: [DurationUnit; 4] = [
        DurationUnit::Seconds,
        DurationUnit::Minutes,
        DurationUnit::Hours,
        DurationUnit::Days,
    ];

    /// All `u64` inputs: the rounded minute count is the least one covering the seconds.
    #[kani::proof]
    fn ceil_minutes_is_least_cover() {
        let seconds: u64 = kani::any();
        let minutes = u128::from(ceil_minutes(seconds));
        let seconds = u128::from(seconds);
        assert!(minutes * 60 >= seconds, "covers every second");
        assert!(minutes * 60 < seconds + 60, "no extra minute");
    }

    /// All `u64` inputs: parts stay in range and recombine exactly.
    #[kani::proof]
    fn split_minutes_recombines() {
        let total: u64 = kani::any();
        let (days, hours, minutes) = split_minutes(total);
        assert!(hours < 24, "hours stay below a day");
        assert!(minutes < 60, "minutes stay below an hour");
        let recombined = u128::from(days) * 1440 + u128::from(hours) * 60 + u128::from(minutes);
        assert_eq!(
            recombined,
            u128::from(total),
            "parts recombine to the total"
        );
    }

    /// All `u64` counts and every unit: `Some` exactly when the wide product fits 365 days.
    #[kani::proof]
    fn bounded_total_seconds_matches_wide_math() {
        let value: u64 = kani::any();
        let index: usize = kani::any_where(|index| *index < UNITS.len());
        let multiplier = UNITS.get(index).map_or(1, |unit| unit.seconds());
        let wide = u128::from(value) * u128::from(multiplier);
        match bounded_total_seconds(value, multiplier) {
            Some(total) => assert_eq!(u128::from(total), wide, "exact product"),
            None => assert!(
                wide > u128::from(MAX_FINITE_DURATION_SECONDS),
                "only totals over 365 days are rejected"
            ),
        }
        kani::cover!(
            wide > u128::from(u64::MAX),
            "overflowing products are reachable"
        );
        kani::cover!(
            wide == u128::from(MAX_FINITE_DURATION_SECONDS),
            "the exact limit is reachable"
        );
    }

    /// Every ASCII input of at most 3 bytes and every unit, checked against an independent
    /// reference. The 3-byte bound limits values to 999, which still reaches the 365-day
    /// limit through hours and days; longer inputs and overflow are covered by
    /// `bounded_total_seconds_matches_wide_math` and the unit tests.
    #[kani::proof]
    #[kani::unwind(5)]
    fn parse_duration_matches_reference() {
        let bytes: [u8; 3] = kani::any();
        let len: usize = kani::any_where(|len| *len <= 3);
        kani::assume(bytes.iter().all(u8::is_ascii));
        let Some(input) = bytes
            .get(..len)
            .and_then(|prefix| core::str::from_utf8(prefix).ok())
        else {
            return;
        };
        let index: usize = kani::any_where(|index| *index < UNITS.len());
        let Some(&unit) = UNITS.get(index) else {
            return;
        };

        let expected = if input.is_empty() {
            Err(DurationError::Empty)
        } else if !input.bytes().all(|b| b.is_ascii_digit()) {
            Err(DurationError::NotDigits)
        } else {
            let value = input
                .bytes()
                .fold(0_u128, |acc, b| acc * 10 + u128::from(b - b'0'));
            let total = value * u128::from(unit.seconds());
            if value == 0 {
                Err(DurationError::Zero)
            } else if total > u128::from(MAX_FINITE_DURATION_SECONDS) {
                Err(DurationError::TooLong)
            } else {
                Ok(total)
            }
        };
        let actual = parse_duration(input, unit).map(|duration| u128::from(duration.as_secs()));
        assert_eq!(actual, expected, "parse_duration agrees with the reference");
        kani::cover!(actual.is_ok(), "accepted inputs are reachable");
        kani::cover!(
            actual == Err(DurationError::TooLong),
            "over-limit inputs are reachable"
        );
        kani::cover!(actual == Err(DurationError::Zero), "zero is reachable");
        kani::cover!(
            actual == Err(DurationError::NotDigits),
            "non-digits are reachable"
        );
    }

    const SPEC_INPUT_LEN: usize = 5;

    /// ASCII bytes that `str::trim` removes. The vertical tab is not ASCII
    /// whitespace according to `u8::is_ascii_whitespace`, but it is Unicode
    /// whitespace and therefore is trimmed by `str::trim`.
    fn is_trimmed_ascii_whitespace(byte: u8) -> bool {
        matches!(byte, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
    }

    /// Independently parses an ASCII input as a duration specification.
    ///
    /// The returned Boolean records whether trimming left a unit suffix. A
    /// suffix-only input has an empty numeric part, which `parse_duration`
    /// rejects as `Empty` before its digit check.
    fn reference_parse_duration_spec(input: &str) -> (Result<u128, DurationError>, bool) {
        let len = input.len();
        let mut start = 0_usize;
        let mut end = len;
        let mut trimming_start = true;
        let mut trimming_end = true;

        for (index, byte) in input.bytes().enumerate() {
            if trimming_start {
                if is_trimmed_ascii_whitespace(byte) {
                    start = index + 1;
                } else {
                    trimming_start = false;
                }
            }
        }
        for (index, byte) in input.bytes().enumerate().rev() {
            if trimming_end {
                if is_trimmed_ascii_whitespace(byte) {
                    end = index;
                } else {
                    trimming_end = false;
                }
            }
        }

        if start >= end {
            return (Err(DurationError::Empty), false);
        }

        let mut last = 0_u8;
        for (index, byte) in input.bytes().enumerate() {
            if index >= start && index < end {
                last = byte;
            }
        }

        let (unit, suffixed) = match last {
            b's' | b'S' => (DurationUnit::Seconds, true),
            b'm' | b'M' => (DurationUnit::Minutes, true),
            b'h' | b'H' => (DurationUnit::Hours, true),
            b'd' | b'D' => (DurationUnit::Days, true),
            _ => (DurationUnit::Minutes, false),
        };
        let numeric_end = if suffixed { end - 1 } else { end };
        let numeric_len = numeric_end - start;
        let mut all_digits = true;
        let mut value = 0_u128;
        for (index, byte) in input.bytes().enumerate() {
            if index >= start && index < numeric_end {
                if byte.is_ascii_digit() {
                    value = value * 10 + u128::from(byte - b'0');
                } else {
                    all_digits = false;
                }
            }
        }

        if numeric_len == 0 {
            return (Err(DurationError::Empty), suffixed);
        }
        if !all_digits {
            return (Err(DurationError::NotDigits), suffixed);
        }
        if value == 0 {
            return (Err(DurationError::Zero), suffixed);
        }
        let total = value * u128::from(unit.seconds());
        if total > u128::from(MAX_FINITE_DURATION_SECONDS) {
            (Err(DurationError::TooLong), suffixed)
        } else {
            (Ok(total), suffixed)
        }
    }

    /// Every ASCII input of at most 5 bytes, checked against an independent
    /// reference covering ASCII trimming, optional unit suffixes, digit
    /// validation, and exact `u128` arithmetic. The longest loops scan the
    /// 5 input bytes once, so `unwind(6)` is one past the 5-iteration maximum.
    #[kani::proof]
    #[kani::unwind(6)]
    fn parse_duration_spec_matches_reference() {
        let bytes: [u8; SPEC_INPUT_LEN] = kani::any();
        let len: usize = kani::any_where(|len| *len <= SPEC_INPUT_LEN);
        kani::assume(bytes.iter().all(u8::is_ascii));
        let Some(input) = bytes
            .get(..len)
            .and_then(|prefix| core::str::from_utf8(prefix).ok())
        else {
            return;
        };

        let actual = parse_duration_spec(input).map(|duration| u128::from(duration.as_secs()));
        let (expected, suffixed) = reference_parse_duration_spec(input);
        assert_eq!(
            actual, expected,
            "parse_duration_spec agrees with the reference"
        );
        kani::cover!(actual.is_ok(), "accepted inputs are reachable");
        kani::cover!(
            actual == Err(DurationError::Empty),
            "empty inputs are reachable"
        );
        kani::cover!(
            actual == Err(DurationError::NotDigits),
            "non-digits are reachable"
        );
        kani::cover!(actual == Err(DurationError::Zero), "zero is reachable");
        kani::cover!(
            actual == Err(DurationError::TooLong),
            "over-limit inputs are reachable"
        );
        kani::cover!(suffixed, "suffixed inputs are reachable");
    }
}
