#![no_main]

use libfuzzer_sys::{Corpus, fuzz_target};
use melaffeine_core::ipc::IpcResponse;

fuzz_target!(|data: &[u8]| -> Corpus {
    let Ok(input) = std::str::from_utf8(data) else {
        return Corpus::Reject;
    };
    if let Ok(response) = IpcResponse::parse(input) {
        let serialized = response.serialize();
        let reparsed = IpcResponse::parse(&serialized);
        assert_eq!(
            reparsed,
            Ok(response),
            "serialized response must parse to the same response: {serialized:?}"
        );
    }
    Corpus::Keep
});
