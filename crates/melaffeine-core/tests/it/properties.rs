//! Round-trip and boundary properties for duration parsing and the IPC protocol.

use std::time::Duration;

use melaffeine_core::duration::MAX_FINITE_DURATION_SECONDS;
use melaffeine_core::ipc::{IpcCommand, IpcResponse, SessionStatus};
use melaffeine_core::power::AssertionKind;
use melaffeine_core::{DurationError, DurationUnit, format_compact_duration, parse_duration_spec};
use proptest::prelude::*;

fn unit_and_suffix() -> impl Strategy<Value = (DurationUnit, char)> {
    prop_oneof![
        Just((DurationUnit::Seconds, 's')),
        Just((DurationUnit::Seconds, 'S')),
        Just((DurationUnit::Minutes, 'm')),
        Just((DurationUnit::Minutes, 'M')),
        Just((DurationUnit::Hours, 'h')),
        Just((DurationUnit::Hours, 'H')),
        Just((DurationUnit::Days, 'd')),
        Just((DurationUnit::Days, 'D')),
    ]
}


proptest! {
    #[test]
    fn suffixed_counts_parse_to_their_exact_seconds(
        count in 0_u64..=40_000_000,
        (unit, suffix) in unit_and_suffix(),
    ) {
        let expected = match u128::from(count).saturating_mul(u128::from(unit.seconds())) {
            0 => Err(DurationError::Zero),
            total if total > u128::from(MAX_FINITE_DURATION_SECONDS) => Err(DurationError::TooLong),
            total => Ok(Duration::from_secs(u64::try_from(total).unwrap_or(u64::MAX))),
        };
        prop_assert_eq!(
            parse_duration_spec(&format!(" {count}{suffix} ")),
            expected,
            "spec {}{} must parse by exact unit arithmetic", count, suffix
        );
    }


    #[test]
    fn compact_countdown_never_decreases(a in 0_u64..=u64::MAX, b in 0_u64..=u64::MAX) {
        let (shorter, longer) = if a <= b { (a, b) } else { (b, a) };
        let rank = |text: &str| -> u128 {
            text.split(' ').map(|part| {
                let (digits, unit) = part.split_at(part.len().saturating_sub(1));
                let value = digits.trim_start_matches('<').parse::<u128>().unwrap_or(0);
                value.saturating_mul(match unit { "d" => 1440, "h" => 60, _ => 1 })
            }).fold(0, u128::saturating_add)
        };
        let short_text = format_compact_duration(Duration::from_secs(shorter));
        let long_text = format_compact_duration(Duration::from_secs(longer));
        prop_assert!(
            rank(&short_text) <= rank(&long_text),
            "{:?} for {}s must not exceed {:?} for {}s", short_text, shorter, long_text, longer
        );
    }
}
