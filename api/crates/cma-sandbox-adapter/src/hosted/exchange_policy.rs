use cma_runtime_wire::{has_non_whitespace, wire::WireOperation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("exchange_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MutationOrigin<T> {
    Missing,
    Invalid,
    Receiver(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequiredReceiver<T> {
    Missing,
    Receiver(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedTarget<T> {
    Changed,
    NoHome,
    VerifyHome(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpenOptions {
    CredentialMode,
    RequiredFields,
    Accepted,
}

// Rule — A present operation must equal the requested Wire operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exchange_reply_rule(requested, observed, result)))]
pub fn exchange_reply_matches(requested: WireOperation, observed: Option<WireOperation>) -> bool {
    match observed {
        Some(operation) => operation as usize == requested as usize,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_origin_rule(provenance, authority, result)))]
pub fn mutation_origin<T>(provenance: Option<(u64, T)>, authority: u64) -> MutationOrigin<T> {
    match provenance {
        None => MutationOrigin::Missing,
        Some((origin, receiver)) => {
            if origin == 0 || origin > authority {
                MutationOrigin::Invalid
            } else {
                MutationOrigin::Receiver(receiver)
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_receiver_rule(receiver, result)))]
pub fn required_receiver<T>(receiver: Option<T>) -> RequiredReceiver<T> {
    match receiver {
        Some(receiver) => RequiredReceiver::Receiver(receiver),
        None => RequiredReceiver::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_target_rule(expected, observed, home, result)))]
pub fn retained_target<T>(
    expected: (&str, u64),
    observed: (&str, u64),
    home: Option<T>,
) -> RetainedTarget<T> {
    if expected.0 != observed.0 || expected.1 != observed.1 {
        return RetainedTarget::Changed;
    }
    match home {
        Some(home) => RetainedTarget::VerifyHome(home),
        None => RetainedTarget::NoHome,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_home_rule(expected, observed, result)))]
pub fn retained_home_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_receiver_rule(expected, observed, result)))]
pub fn live_receiver_matches(
    expected: (&str, u64, &str, &str),
    observed: (&str, u64, &str, &str),
) -> bool {
    expected.0 == observed.0
        && expected.1 == observed.1
        && expected.2 == observed.2
        && expected.3 == observed.3
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_options_rule(requested_mode, retained_mode, slot, working, home, result)))]
pub fn open_options(
    requested_mode: bool,
    retained_mode: bool,
    slot: &str,
    working: &str,
    home: &str,
) -> OpenOptions {
    if requested_mode != retained_mode {
        return OpenOptions::CredentialMode;
    }
    let working = working.as_bytes();
    let home = home.as_bytes();
    if !has_non_whitespace(slot)
        || working.is_empty()
        || working[0] != b'/'
        || home.is_empty()
        || home[0] != b'/'
    {
        OpenOptions::RequiredFields
    } else {
        OpenOptions::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_receipt_rule(expected, observed, result)))]
pub fn mutation_receipt_matches(expected: (u64, &str), observed: (u64, &str)) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exchange_path_rule(bytes@, result)))]
pub fn path_component(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 || bytes[0] == b'.' {
        return false;
    }
    bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == exchange_path_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.'),
    )
}
