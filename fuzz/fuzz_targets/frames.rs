//! Coverage-guided fuzzing of the worker IPC frame decoder.
//!
//! The fixed-seed corpus in `umbrella/tests/fuzz_frames.rs` is the
//! deterministic evidence; this target lets libFuzzer's coverage feedback reach
//! header/truncation combinations the generator does not name. The decoder must
//! never panic or over-read, and every refusal must be decidable from the bytes
//! it saw. A crash is a finding and libFuzzer writes the input under
//! `fuzz/corpus/frames/`.
#![no_main]

use libfuzzer_sys::fuzz_target;
use umbrella::worker::{
    decode, FrameError, HEADER_LEN, MAX_PAYLOAD, MAGIC, VERSION,
};

const EXPECTED_INSTANCE: u64 = 0x5eed_1a57;

fn check(input: &[u8]) -> Result<(), FrameError> {
    let result = decode(input, EXPECTED_INSTANCE);
    match &result {
        Ok((frame, used)) => {
            assert_eq!(
                *used,
                HEADER_LEN + frame.payload.len(),
                "a decoded frame consumed more than its header and payload"
            );
            assert!(*used <= input.len(), "a decoded frame consumed bytes it did not get");
            assert_eq!(frame.instance, EXPECTED_INSTANCE, "wrong instance accepted");
            // The same front must decode identically.
            let (again, used_again) = decode(&input[..*used], EXPECTED_INSTANCE)
                .expect("a decoded frame did not decode again from its own extent");
            assert_eq!(&again, frame, "a decoded frame changed on re-decode");
            assert_eq!(used_again, *used, "re-decode consumed a different extent");
        }
        Err(FrameError::Incomplete { needed }) => {
            assert!(
                *needed > input.len(),
                "Incomplete for an input that already carries {needed} bytes"
            );
            assert!(*needed >= HEADER_LEN, "Incomplete below the header length");
        }
        Err(FrameError::BadMagic) => {
            assert!(
                input.len() >= 4 && input[0..4] != MAGIC,
                "BadMagic for an input that starts with MAGIC"
            );
        }
        Err(FrameError::UnsupportedVersion(found)) => {
            assert_ne!(*found, VERSION, "the supported version was refused");
        }
        Err(FrameError::UnknownKind(_)) => {
            // Decidable only from a well-formed header; nothing else to assert.
        }
        Err(FrameError::TooLarge { declared, limit }) => {
            assert_eq!(*limit, MAX_PAYLOAD, "refused against a different limit");
            assert!(*declared > *limit, "TooLarge at or below the limit");
        }
        Err(FrameError::ForeignInstance { expected, found }) => {
            assert_eq!(*expected, EXPECTED_INSTANCE, "refused for another receiver");
            assert_ne!(*found, *expected, "refused the receiver's own instance");
        }
    }
    result.map(|_| ())
}

fuzz_target!(|data: &[u8]| {
    let _ = check(data);
});
