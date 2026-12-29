#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_base_rule(attempt, result)))]
pub(crate) fn retry_base_millis(attempt: usize) -> Option<u64> {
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
    RotatedRandom(u64),
    Counter(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_rule(attempt, jitter, result)))]
pub(crate) fn retry_delay_millis(attempt: usize, jitter: Jitter) -> u64 {
    let base = retry_base_millis(attempt);
    #[cfg(verus_keep_ghost)]
    proof! {
        let expected = choose |value: Option<u64>| retry_base_rule(attempt, value);
        retry_base_is_unique(attempt, base, expected);
    }
    let Some(base) = base else {
        return 0;
    };
    base + match jitter {
        Jitter::RotatedRandom(raw) => raw % 16,
        Jitter::Counter(raw) => raw % 8,
    }
}
