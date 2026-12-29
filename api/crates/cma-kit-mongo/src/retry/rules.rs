#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use runtime_proofs::*;

mod runtime_proofs {
    // Ordinary Rust erases proof statements. The explicit Verus import in
    // rules_spec.rs takes precedence when checking the same production body.
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_base_rule(attempt, result)))]
pub(crate) fn retry_base_millis(attempt: usize) -> Option<u64> {
    proof! { reveal_with_fuel(pow, 4); }
    match attempt {
        0 => None,
        1 => Some(10),
        2 => Some(20),
        3 => Some(40),
        _ => Some(80),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) enum Jitter {
    RandomSeed(u64),
    Counter(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_rule(attempt, jitter, result)))]
pub(crate) fn retry_delay_millis(attempt: usize, jitter: Jitter) -> u64 {
    let base = retry_base_millis(attempt);
    let Some(base) = base else {
        return 0;
    };
    base + match jitter {
        Jitter::RandomSeed(seed) => rotated_nibble(seed, attempt),
        Jitter::Counter(raw) => raw % 8,
    }
}

/// The initial attempt is immediate. A retry uses the original attempt for
/// the delay computed after drawing its jitter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_plan_rule(attempt, result)))]
pub(crate) fn retry_plan(attempt: usize) -> Option<usize> {
    if retry_base_millis(attempt).is_some() {
        Some(attempt)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotated_nibble_rule(seed, attempt, result)))]
pub(crate) fn rotated_nibble(seed: u64, attempt: usize) -> u64 {
    // A 64-bit rotation ignores every bit of the attempt beyond the low six.
    let offset = (attempt % 64) as u64;
    let rotated = if offset == 0 {
        seed
    } else {
        ((seed & 15) << offset) | (seed >> (64 - offset))
    };
    let result = rotated & 15;
    proof! {
        assert(result < 16) by(bit_vector) requires result == rotated & 15;
        assert forall |bit: u64| bit < 4 implies #[trigger] bit_at(result, bit)
            == bit_at(seed, source_bit(attempt, bit)) by {
            let source = source_bit(attempt, bit);
            assert(source == if bit >= offset {
                (bit - offset) as u64
            } else {
                (64 + bit - offset) as u64
            });
            if offset == 0 {
                assert(bit_at(result, bit) == bit_at(seed, bit)) by(bit_vector)
                    requires bit < 4, result == seed & 15;
            } else if bit >= offset {
                assert(bit_at(result, bit) == bit_at(seed, source)) by(bit_vector)
                    requires offset > 0, offset < 64, bit < 4, bit >= offset,
                        source == bit - offset,
                        result == (((seed & 15) << offset) | (seed >> ((64 - offset) as u64))) & 15;
            } else {
                assert(bit_at(result, bit) == bit_at(seed, source)) by(bit_vector)
                    requires offset > 0, offset < 64, bit < 4, bit < offset,
                        source == 64 + bit - offset,
                        result == (((seed & 15) << offset) | (seed >> ((64 - offset) as u64))) & 15;
            }
        }
    }
    result
}
