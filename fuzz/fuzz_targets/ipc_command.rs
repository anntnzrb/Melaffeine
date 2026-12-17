#![no_main]

use libfuzzer_sys::{Corpus, fuzz_target};
use melaffeine_core::ipc::IpcCommand;

fuzz_target!(|data: &[u8]| -> Corpus {
    let Ok(input) = std::str::from_utf8(data) else {
        return Corpus::Reject;
    };
    if let Ok(command) = IpcCommand::parse(input) {
        let serialized = command.serialize();
        let reparsed = IpcCommand::parse(&serialized);
        assert_eq!(
            reparsed,
            Ok(command),
            "serialized command must parse to the same command: {serialized:?}"
        );
    }
    Corpus::Keep
});
