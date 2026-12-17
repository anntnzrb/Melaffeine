#![no_main]

use libfuzzer_sys::{Corpus, fuzz_target};
use melaffeine_core::duration::{MAX_FINITE_DURATION_SECONDS, parse_duration_spec};

fuzz_target!(|data: &[u8]| -> Corpus {
    let Ok(input) = std::str::from_utf8(data) else {
        return Corpus::Reject;
    };
    if let Ok(duration) = parse_duration_spec(input) {
        let seconds = duration.as_secs();
        assert!(
            (1..=MAX_FINITE_DURATION_SECONDS).contains(&seconds),
            "accepted duration must stay within 1..={MAX_FINITE_DURATION_SECONDS} seconds, got {seconds}"
        );
    }
    Corpus::Keep
});
