//! Behavioral coverage for the public duration contract.

#![cfg(test)]
use std::time::Duration;

use melaffeine_core::{
    DurationError, DurationUnit, format_compact_duration, parse_duration, parse_duration_spec,
};

const ALL_UNITS: [DurationUnit; 4] = [
    DurationUnit::Seconds,
    DurationUnit::Minutes,
    DurationUnit::Hours,
    DurationUnit::Days,
];

#[test]
fn parse_duration_rejects_invalid_inputs() {
    let invalid_inputs = [
        // Empty string and whitespace cases
        "",
        " 1",
        "1 ",
        " 1 ",
        "\t1",
        "1\n",
        "\r\n1",
        " 100 ",
        "  ",
        "\t",
        "\n",
        // Sign cases
        "-1",
        "+1",
        "-0",
        "+0",
        "-525600",
        "+100",
        // Non-numeric strings
        "abc",
        "1a",
        "a1",
        "1.0",
        "0.5",
        "1.5",
        "1,000",
        "99_000",
        "!",
        "@#$",
        "1 0",
        "1e3",
        "NaN",
        "inf",
        "-inf",
        "0x10",
        "0b10",
        // Zero cases
        "0",
        "00",
        "000",
        "0000000000000",
        // Massive numeric strings and arithmetic overflow attempts
        "18446744073709551615",                 // u64::MAX
        "18446744073709551616",                 // u64::MAX + 1
        "999999999999999999999999999999999999", // huge number
        "184467440737095516150",
        "340282366920938463463374607431768211455", // u128::MAX
    ];

    for input in invalid_inputs {
        for unit in ALL_UNITS {
            assert_eq!(
                parse_duration(input, unit).ok(),
                None,
                "expected input {input:?} to be rejected for {unit:?}"
            );
        }
    }

    // Limit boundary rejection (max limit is 365d = 8760h = 525600m = 31536000s)
    for (input, unit) in [
        ("366", DurationUnit::Days),
        ("8761", DurationUnit::Hours),
        ("525601", DurationUnit::Minutes),
        ("31536001", DurationUnit::Seconds),
        ("99000000", DurationUnit::Minutes),
    ] {
        assert_eq!(
            parse_duration(input, unit),
            Err(DurationError::TooLong),
            "expected {input:?} to be rejected as too long for {unit:?}"
        );
    }
}

#[test]
fn parse_duration_accepts_valid_inputs() {
    let cases = [
        // 1 unit for each variant (multiplier test)
        ("1", DurationUnit::Seconds, 1),
        ("1", DurationUnit::Minutes, 60),
        ("1", DurationUnit::Hours, 3600),
        ("1", DurationUnit::Days, 86_400),
        // Intermediate values
        ("2", DurationUnit::Hours, 7200),
        ("10", DurationUnit::Hours, 36_000),
        ("45", DurationUnit::Minutes, 2700),
        ("7", DurationUnit::Days, 604_800),
        // Leading zeroes on valid numbers
        ("01", DurationUnit::Minutes, 60),
        ("007", DurationUnit::Minutes, 420),
        ("00000000000000000000000000001", DurationUnit::Seconds, 1),
        ("00000000000000000000000000001", DurationUnit::Minutes, 60),
        ("00000000000000000000000000001", DurationUnit::Hours, 3600),
        ("00000000000000000000000000001", DurationUnit::Days, 86_400),
        ("000365", DurationUnit::Days, 31_536_000),
        ("0008760", DurationUnit::Hours, 31_536_000),
        ("000525600", DurationUnit::Minutes, 31_536_000),
        // Exact max boundary inputs -> all produce 31_536_000s
        ("31536000", DurationUnit::Seconds, 31_536_000),
        ("525600", DurationUnit::Minutes, 31_536_000),
        ("8760", DurationUnit::Hours, 31_536_000),
        ("365", DurationUnit::Days, 31_536_000),
    ];

    for (input, unit, secs) in cases {
        assert_eq!(
            parse_duration(input, unit),
            Ok(Duration::from_secs(secs)),
            "expected {input:?} to parse as {secs}s for {unit:?}"
        );
    }
}

#[test]
fn format_compact_duration_cases() {
    let cases = [
        // Zero duration
        (Duration::ZERO, "<1m"),
        (Duration::from_secs(0), "<1m"),
        // Positive sub-minute durations round up to 1m
        (Duration::from_nanos(1), "1m"),
        (Duration::from_micros(1), "1m"),
        (Duration::from_millis(1), "1m"),
        (Duration::from_millis(500), "1m"),
        (Duration::from_millis(999), "1m"),
        (Duration::from_nanos(59_999_999_999), "1m"),
        // 1..=59 seconds round up to 1m; 60s is exact
        (Duration::from_secs(1), "1m"),
        (Duration::from_secs(30), "1m"),
        (Duration::from_secs(59), "1m"),
        (Duration::from_mins(1), "1m"),
        // Positive partial minutes round up
        (Duration::from_mins(1) + Duration::from_nanos(1), "2m"),
        (Duration::from_secs(61), "2m"),
        (Duration::from_secs(119), "2m"),
        (Duration::from_mins(2), "2m"),
        (Duration::from_secs(121), "3m"),
        (Duration::from_secs(179), "3m"),
        // Minute and hour boundaries
        (Duration::from_mins(59), "59m"),     // 59 minutes
        (Duration::from_secs(3541), "1h 0m"), // 59m 1s rounds up
        (Duration::from_secs(3599), "1h 0m"), // 59m 59s rounds up
        (Duration::from_hours(1), "1h 0m"),   // exactly 1 hour
        (Duration::from_secs(3601), "1h 1m"), // 1h 0m 1s rounds up
        (Duration::from_secs(3659), "1h 1m"), // 1h 0m 59s rounds up
        (Duration::from_mins(61), "1h 1m"),   // 1h 1m 0s
        (Duration::from_mins(119), "1h 59m"),
        (Duration::from_secs(7141), "2h 0m"), // 1h 59m 1s rounds up
        (Duration::from_secs(7199), "2h 0m"), // 1h 59m 59s rounds up
        (Duration::from_hours(2), "2h 0m"),   // 2 hours
        (Duration::from_secs(7201), "2h 1m"), // 2h 0m 1s rounds up
        (Duration::from_secs(7259), "2h 1m"), // 2h 0m 59s rounds up
        (Duration::from_mins(121), "2h 1m"),  // 2h 1m 0s
        (Duration::from_mins(1439), "23h 59m"),
        (Duration::from_secs(86_399), "1d 0h"), // 23h 59m 59s rounds up
        // Day boundaries
        (Duration::from_hours(24), "1d 0h"),    // exactly 1 day
        (Duration::from_secs(86_401), "1d 0h"), // 1d 1s -> 1d 0h
        (Duration::from_mins(1499), "1d 0h"),   // 1d 59m -> 1d 0h
        (Duration::from_secs(89_999), "1d 1h"), // 1d 59m 59s rounds up
        (Duration::from_hours(25), "1d 1h"),    // 1 day 1 hour
        (Duration::from_secs(90_001), "1d 1h"), // 1d 1h 1s -> 1d 1h
        (Duration::from_hours(47), "1d 23h"),
        (Duration::from_hours(245), "10d 5h"),
        (Duration::from_hours(8760), "365d 0h"),
        // Maximum duration bounds
        (Duration::MAX, "213503982334601d 7h"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            format_compact_duration(input),
            expected,
            "unexpected format for {input:?}"
        );
    }
}

#[test]
fn test_parse_duration_spec() {
    let cases = [
        ("30s", Some(30)),
        ("30S", Some(30)),
        ("15m", Some(900)),
        ("15M", Some(900)),
        ("2h", Some(7200)),
        ("2H", Some(7200)),
        ("1d", Some(86_400)),
        ("1D", Some(86_400)),
        ("10", Some(600)),
        ("", None),
        ("0s", None),
        ("0m", None),
        ("0h", None),
        ("0d", None),
        ("31536001s", None),
        ("+30s", None),
        ("+30m", None),
        ("invalid", None),
    ];

    for (spec, expected_secs) in cases {
        assert_eq!(
            parse_duration_spec(spec).ok(),
            expected_secs.map(Duration::from_secs),
            "unexpected result for spec {spec:?}"
        );
    }
}
