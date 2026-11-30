//! U24 step 10 — a fixed-seed fuzz corpus over the status word boundary.
//!
//! Every generated wrapper returns one `i64` status word, and `Status::from_word`
//! is the one decoder the whole ABI relies on. The rule is narrow on purpose:
//! `0`, `1` and `2` are the only statuses; every other value — including the
//! legitimate domain edges `-1`, `i64::MIN` and `i64::MAX` — is a result, and
//! the decoder reports the word it saw instead of reading it as success. This
//! corpus walks generated words and asserts exactly that, plus the round trip
//! `Status::word` / `from_word`, so a relaxed decoder cannot pass by treating
//! an unknown value as `Ok`.
//!
//! Determinism is the point: a seeded xorshift, no entropy and no external
//! corpus. A failure prints seed, iteration and the word.

use avm_adapter_rt::handles::{Status, STATUS_OK, STATUS_PANIC, STATUS_REFUSED};

/// xorshift64* — deterministic and dependency-free, as in the other corpora.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0, "below() needs a positive bound");
        (self.next() % n as u64) as usize
    }
}

fn seen_index(status: Status) -> usize {
    match status {
        Status::Ok => 0,
        Status::Refused => 1,
        Status::Panic => 2,
    }
}

#[test]
fn the_status_word_boundary_holds_its_contract() {
    let mut seen = [0usize; 3];
    let mut refused = 0usize;
    for seed in [0x57a7_0001u64, 0x57a7_0002, 0x57a7_0003, 0x57a7_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..1024 {
            let word = match rng.below(8) {
                0 => STATUS_OK,
                1 => STATUS_REFUSED,
                2 => STATUS_PANIC,
                3 => -1,
                4 => i64::MIN,
                5 => i64::MAX,
                6 => rng.next() as i64,
                _ => (rng.next() % 16) as i64 - 8,
            };
            match Status::from_word(word) {
                Ok(status) => {
                    if status.word() != word {
                        panic!(
                            "status round trip broke\n  seed: {seed}\n  iteration: {iteration}\n  word: {word}\n  decoded: {status:?}\n  word(): {}",
                            status.word()
                        );
                    }
                    seen[seen_index(status)] += 1;
                }
                Err(other) => {
                    if other != word {
                        panic!(
                            "decoder reported a different word\n  seed: {seed}\n  iteration: {iteration}\n  word: {word}\n  reported: {other}"
                        );
                    }
                    if matches!(word, STATUS_OK | STATUS_REFUSED | STATUS_PANIC) {
                        panic!(
                            "a declared status was refused\n  seed: {seed}\n  iteration: {iteration}\n  word: {word}"
                        );
                    }
                    refused += 1;
                }
            }
        }
    }
    for (index, count) in seen.iter().enumerate() {
        assert!(
            *count > 0,
            "the corpus never produced status variant {index}"
        );
    }
    assert!(
        refused >= 2000,
        "only {refused} of 4096 generated words were refused; the corpus is not exercising the domain edge"
    );
}

/// The edge values the wrappers must not confuse with a failure, restated as a
/// control over the whole i64 edge set rather than the random stream.
#[test]
fn every_word_outside_the_three_statuses_is_a_result_not_a_status() {
    let edges = [
        3i64,
        -1,
        -2,
        i64::MIN,
        i64::MIN + 1,
        i64::MIN / 2,
        i64::MAX,
        i64::MAX - 1,
        i64::MAX / 2,
        STATUS_OK - 1,
        STATUS_PANIC + 1,
    ];
    for word in edges {
        assert_eq!(
            Status::from_word(word),
            Err(word),
            "word {word} must stay a domain result, never a status"
        );
    }
    assert_eq!(Status::Ok.word(), STATUS_OK);
    assert_eq!(Status::Refused.word(), STATUS_REFUSED);
    assert_eq!(Status::Panic.word(), STATUS_PANIC);
    assert_ne!(STATUS_OK, STATUS_REFUSED);
    assert_ne!(STATUS_OK, STATUS_PANIC);
    assert_ne!(STATUS_REFUSED, STATUS_PANIC);
}
