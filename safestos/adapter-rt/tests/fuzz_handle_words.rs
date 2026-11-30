//! U24 step 10 — a fixed-seed fuzz corpus over the handle word boundary.
//!
//! A module carries a handle as two `u64` words: `owner << 32 | slot` and
//! `provider generation << 32 | slot generation`. `HandleRegistry::get_words`
//! is the only way back, and the contract is that an arbitrary pair either
//! names the live value its words were minted for or is refused for a named
//! reason — a null pair is `Malformed`, another registry `ForeignOwner`, an
//! unloaded provider `StaleProvider`, a moved-on slot `Stale` — and never
//! resolves to a value it did not name. `handle_from_words` must preserve both
//! words exactly, because a truncating decoder would turn one handle into
//! another.
//!
//! Determinism is the point: a seeded xorshift, no entropy and no external
//! corpus. A failure prints seed, iteration and the two words.

use avm_adapter_rt::handles::{HandleError, HandleRegistry, Owner, TypeTag};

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

const OWNER: u32 = 7;
const PROVIDER: u32 = 3;
const KIND: &str = "Counter";

fn registry() -> HandleRegistry<u64> {
    HandleRegistry::new(Owner::issued(OWNER), TypeTag::named(KIND), PROVIDER)
}

/// What a pair must mean, derived from the encoding rather than from the
/// registry: the registry is the thing under test.
fn expected_error(lo: u64, hi: u64) -> Option<HandleError> {
    if lo == 0 && hi == 0 {
        return Some(HandleError::Malformed { lo, hi });
    }
    let owner = (lo >> 32) as u32;
    if owner != OWNER {
        return Some(HandleError::ForeignOwner {
            expected: OWNER,
            found: owner,
        });
    }
    let provider = (hi >> 32) as u32;
    if provider != PROVIDER {
        return Some(HandleError::StaleProvider {
            expected: PROVIDER,
            found: provider,
        });
    }
    None
}

#[test]
fn the_handle_word_boundary_holds_its_contract() {
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for seed in [0x4a4d_0001u64, 0x4a4d_0002, 0x4a4d_0003, 0x4a4d_0004] {
        let mut rng = Rng(seed);
        for iteration in 0..1000 {
            let mut table = registry();
            let values = [11u64, 22, 33];
            let live: Vec<(u64, u64, u64)> = values
                .iter()
                .map(|value| {
                    let handle = table.insert(*value).expect("insert must fit");
                    let (lo, hi) = handle.to_words();
                    (lo, hi, *value)
                })
                .collect();

            let (lo, hi) = match rng.below(5) {
                0 => (rng.next(), rng.next()),
                1 => {
                    let (lo, hi, _) = live[rng.below(live.len())];
                    (lo, hi)
                }
                2 => {
                    let (lo, hi, _) = live[rng.below(live.len())];
                    if rng.below(2) == 0 {
                        (lo ^ (rng.next() & 0xffff_ffff), hi)
                    } else {
                        (lo, hi ^ (rng.next() & 0xffff_ffff))
                    }
                }
                3 => (
                    ((OWNER as u64) << 32) | (rng.next() & 0xffff_ffff),
                    ((PROVIDER as u64) << 32) | (rng.next() & 0xffff_ffff),
                ),
                _ => match rng.below(4) {
                    0 => (0, 0),
                    1 => (u64::MAX, u64::MAX),
                    2 => (0, u64::MAX),
                    _ => (u64::MAX, 0),
                },
            };

            match table.handle_from_words(lo, hi) {
                Ok(words) => {
                    if words.to_words() != (lo, hi) {
                        panic!(
                            "handle words were not preserved\n  seed: {seed}\n  iteration: {iteration}\n  in: ({lo:#x}, {hi:#x})\n  out: ({:#x}, {:#x})",
                            words.to_words().0,
                            words.to_words().1
                        );
                    }
                }
                Err(error) => {
                    if lo != 0 || hi != 0 {
                        panic!(
                            "a non-null pair failed to decode\n  seed: {seed}\n  iteration: {iteration}\n  words: ({lo:#x}, {hi:#x})\n  {error:?}"
                        );
                    }
                }
            }

            let result = table.get_words(lo, hi);
            match expected_error(lo, hi) {
                Some(expected) => {
                    if result.as_ref().err() != Some(&expected) {
                        panic!(
                            "wrong refusal reason\n  seed: {seed}\n  iteration: {iteration}\n  words: ({lo:#x}, {hi:#x})\n  expected: {expected:?}\n  got: {result:?}"
                        );
                    }
                    refused += 1;
                }
                None => {
                    let live_match = live
                        .iter()
                        .find(|(live_lo, live_hi, _)| *live_lo == lo && *live_hi == hi);
                    match (result, live_match) {
                        (Ok(value), Some((_, _, expected))) => {
                            if value != expected {
                                panic!(
                                    "wrong value read back\n  seed: {seed}\n  iteration: {iteration}\n  words: ({lo:#x}, {hi:#x})\n  expected {expected}, got {value}"
                                );
                            }
                            accepted += 1;
                        }
                        (Err(HandleError::Stale { slot, generation }), None) => {
                            let slot = slot as u64;
                            let generation = generation as u64;
                            if slot != (lo & 0xffff_ffff) || generation != (hi & 0xffff_ffff) {
                                panic!(
                                    "Stale reported words other than the input\n  seed: {seed}\n  iteration: {iteration}\n  words: ({lo:#x}, {hi:#x})\n  slot {slot}, generation {generation}"
                                );
                            }
                            refused += 1;
                        }
                        (other, _) => panic!(
                            "pair resolved to something it did not name\n  seed: {seed}\n  iteration: {iteration}\n  words: ({lo:#x}, {hi:#x})\n  result: {other:?}"
                        ),
                    }
                }
            }

            // Nothing above may consume the values: a refused read must not
            // free or move a live handle.
            if table.live() != 3 {
                panic!(
                    "a read changed the live count\n  seed: {seed}\n  iteration: {iteration}\n  live: {}",
                    table.live()
                );
            }
        }
    }
    assert!(
        accepted >= 20,
        "only {accepted} of 4000 generated pairs read a live value"
    );
    assert!(
        refused >= 2000,
        "only {refused} of 4000 generated pairs were refused"
    );
}

/// The word-pair seam over hand-built cases: a minted pair round-trips, a
/// destroyed slot goes stale, and another registry / provider / the null pair
/// are refused by name rather than resolved.
#[test]
fn words_are_accepted_only_where_they_were_minted() {
    let mut table = registry();
    let handle = table.insert(41u64).expect("insert must fit");
    let (lo, hi) = handle.to_words();
    assert_eq!(table.get_words(lo, hi), Ok(&41));
    assert_eq!(table.handle_from_words(lo, hi), Ok(handle));

    let foreign = HandleRegistry::<u64>::new(
        Owner::issued(OWNER + 1),
        TypeTag::named(KIND),
        PROVIDER,
    );
    assert_eq!(
        foreign.get_words(lo, hi),
        Err(HandleError::ForeignOwner {
            expected: OWNER + 1,
            found: OWNER,
        })
    );
    let stale = HandleRegistry::<u64>::new(
        Owner::issued(OWNER),
        TypeTag::named(KIND),
        PROVIDER + 1,
    );
    assert_eq!(
        stale.get_words(lo, hi),
        Err(HandleError::StaleProvider {
            expected: PROVIDER + 1,
            found: PROVIDER,
        })
    );
    assert_eq!(
        table.get_words(0, 0),
        Err(HandleError::Malformed { lo: 0, hi: 0 })
    );

    table.destroy_words(lo, hi).expect("the minted pair destroys");
    assert_eq!(
        table.get_words(lo, hi),
        Err(HandleError::Stale {
            slot: lo as u32,
            generation: hi as u32,
        })
    );
    assert_eq!(table.live(), 0);
}
