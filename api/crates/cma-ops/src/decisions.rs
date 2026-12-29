//! Checks between cluster observations, catalog admissions, and expiry effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u32 = 20;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SCAN_PAGES: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_TOKEN_BYTES: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures scan_page_rule(pages, allowed)))]
pub(crate) fn scan_can_continue(pages: usize) -> bool {
    pages < MAX_SCAN_PAGES
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures page_size_rule(entries, allowed)))]
pub(crate) fn page_size_allowed(entries: usize) -> bool {
    entries <= PAGE_SIZE as usize
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_rule(bytes, has_control, replayed, allowed)))]
pub(crate) fn continuation_allowed(bytes: usize, has_control: bool, replayed: bool) -> bool {
    token_length_allowed(bytes) && !has_control && !replayed
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures effect_budget_rule(remaining_ns, budget_ns, allowed)))]
pub(crate) fn lease_covers_effect(remaining_ns: Option<u128>, budget_ns: u128) -> bool {
    match remaining_ns {
        Some(remaining) => remaining > budget_ns,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ExpiryCommand<Provider> {
    Idle,
    MissingProvider,
    Claim { provider: Provider, admit_new: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures expiry_command_rule(enabled, provider, command)))]
pub(crate) fn expiry_command<Provider>(
    enabled: bool,
    provider: Option<Provider>,
) -> ExpiryCommand<Provider> {
    match provider {
        Some(provider) => ExpiryCommand::Claim {
            provider,
            admit_new: enabled,
        },
        None if enabled => ExpiryCommand::MissingProvider,
        None => ExpiryCommand::Idle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_length_rule(bytes, allowed)))]
pub(crate) fn token_length_allowed(bytes: usize) -> bool {
    bytes != 0 && bytes <= MAX_TOKEN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum WorkerRegistration {
    Ready,
    MissingProvider,
    InvalidIncarnation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(registration =>
    ensures worker_registration_rule(enabled, has_provider, blank_deployment, nil_incarnation, registration)
))]
pub(crate) fn worker_registration(
    enabled: bool,
    has_provider: bool,
    blank_deployment: bool,
    nil_incarnation: bool,
) -> WorkerRegistration {
    if enabled && !has_provider {
        WorkerRegistration::MissingProvider
    } else if blank_deployment || nil_incarnation {
        WorkerRegistration::InvalidIncarnation
    } else {
        WorkerRegistration::Ready
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_batch_rule(entries, allowed)))]
pub(crate) fn index_batch_allowed(entries: usize) -> bool {
    entries != 0 && entries <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_name_rule(bytes, has_control, allowed)))]
pub(crate) fn index_name_allowed(bytes: usize, has_control: bool) -> bool {
    !has_control && bytes > 0 && bytes <= 128
}
