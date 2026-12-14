// G12.5's trap pair, Rust side: `u64` multiplication that overflows panels the
// process instead of wrapping. `checked_mul` plus `expect` is the Rust way to
// say "a product that does not fit is not a value" — the same contract the
// Austral side states with `trappingMultiply`. Built with `-C panic=abort` so
// the failure is a signal (SIGABRT), not a returned error value.
//
// The `unreachable` marker is the gate's proof that the trap fired: only a
// multiplication that returned can print it, so its absence from stdout is
// measured, not assumed.
pub fn mul(a: u64, b: u64) -> u64 {
    a.checked_mul(b).expect("Overflow in trappingMultiply (Nat64)")
}

fn main() {
    let p = mul(9223372036854775808, 2);
    println!("unreachable {}", p);
}
