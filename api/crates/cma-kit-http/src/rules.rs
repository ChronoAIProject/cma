#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_rule(result)))]
pub fn follow_redirect(_previous: usize) -> bool {
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_seconds_rule(seconds, nanos, result)))]
pub fn retry_seconds(seconds: u64, nanos: u32) -> u64 {
    if seconds == 0 {
        1
    } else if nanos == 0 || seconds == u64::MAX {
        seconds
    } else {
        seconds + 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures declared_length_rule(length, max, result)))]
pub fn declared_length_fits(length: Option<u64>, max: u64) -> bool {
    match length {
        Some(length) => length <= max,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures chunk_rule(used, chunk, max, result)))]
pub fn chunk_fits(used: usize, chunk: usize, max: usize) -> bool {
    used <= max && chunk <= max - used
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_budget_rule(attempt, attempts, delay, floor, remaining, result)))]
pub fn retry_fits(attempt: u8, attempts: u8, delay: u128, floor: u128, remaining: u128) -> bool {
    attempt < attempts && floor < remaining && delay < remaining - floor
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_slots_rule(rate, concurrency, limit, result)))]
pub fn pending_slots(rate: u32, concurrency: u32, limit: u32) -> u32 {
    rate.min(limit).saturating_sub(concurrency)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_rule(class, classes, demand, result)))]
pub fn valid_stage(class: usize, classes: usize, demand: u32) -> bool {
    demand == 1 && class < classes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Registration {
    Accept,
    Duplicate,
    Capacity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures registration_rule(caller_busy, target_busy, known, callers, max, result)))]
pub fn registration(
    caller_busy: bool,
    target_busy: bool,
    known: bool,
    callers: usize,
    max: usize,
) -> Registration {
    if caller_busy || target_busy {
        Registration::Duplicate
    } else if !known && callers >= max {
        Registration::Capacity
    } else {
        Registration::Accept
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_batch_rule(limit, history, in_flight, result)))]
pub fn lease_batch(limit: u32, history: u32, in_flight: u32) -> u32 {
    let ceiling = (limit / 20).max(1);
    let floor = if limit >= 1_000 {
        (limit / 60).clamp(3, 16).min(ceiling)
    } else if limit >= 60 {
        (limit / 60).clamp(2, 3).min(ceiling)
    } else {
        1
    };
    history.max(in_flight).max(floor).min(ceiling)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures v4_rule(a, b, c, result)))]
pub fn public_v4(a: u8, b: u8, c: u8) -> bool {
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 0 || b == 168))
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_v6_rule(first, second, result)))]
pub fn public_native_v6(first: u16, second: u16) -> bool {
    #[cfg(verus_keep_ghost)]
    proof! {
        assert((first & 0xe000 == 0x2000) == (0x2000 <= first && first < 0x4000)) by (bit_vector);
    }
    first & 0xe000 == 0x2000
        && first != 0x2002
        && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
        && first != 0x3fff
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mapped_rule(prefix, result)))]
pub fn is_mapped(prefix: u128) -> bool {
    #[cfg(verus_keep_ghost)]
    proof! {
        assert((prefix >> 32 == 0xffff) == (0xffff00000000 <= prefix && prefix <= 0xffffffffffff)) by (bit_vector);
    }
    prefix >> 32 == 0xffff
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_prefix_rule(address, result)))]
pub fn network_prefix(address: u128) -> u128 {
    let network = address & 0xffffffffffffffff0000000000000000u128;
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(network == (address / 0x10000000000000000u128) * 0x10000000000000000u128) by (bit_vector)
            requires network == address & 0xffffffffffffffff0000000000000000u128;
    }
    network
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures forwarded_index_rule(length, skipped, result)))]
pub fn forwarded_index(length: usize, skipped: usize) -> Option<usize> {
    if skipped >= length {
        None
    } else {
        Some(length - 1 - skipped)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pseudo_v4_rule(first, result)))]
pub fn pseudo_v4(first: u8) -> bool {
    first >= 240
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effective_limit_rule(limit, maximum, result)))]
pub fn effective_limit(limit: Option<u16>, maximum: u32) -> u32 {
    match limit {
        Some(limit) => u32::from(limit).max(1).min(maximum),
        None => maximum,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires count_inputs(maximum, limit),
    ensures permit_count_rule(maximum, limit, result)
))]
pub fn permits_required(maximum: u32, limit: u32) -> u32 {
    maximum - (limit - 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures jitter_rule(sequence, result)))]
pub fn jitter_percent(sequence: u64) -> u64 {
    sequence % 11
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures https_target_rule(https, host, user, password, fragment, result)))]
pub fn https_target(https: bool, host: bool, user: bool, password: bool, fragment: bool) -> bool {
    https && host && !user && !password && !fragment
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_choice_rule(request, caller, result)))]
pub fn earlier_request_timeout(request: Option<u128>, caller: Option<u128>) -> bool {
    match (request, caller) {
        (Some(request), Some(caller)) => request < caller,
        _ => false,
    }
}
