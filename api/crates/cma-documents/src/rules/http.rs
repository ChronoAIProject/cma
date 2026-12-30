use super::DocumentError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("http_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialReplay {
    Available,
    Used,
}

/// Rule — An operation may refresh and replay once, only after an HTTP 401.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_replay_result(state, status, result)))]
pub fn credential_replay(state: CredentialReplay, status: u16) -> Option<CredentialReplay> {
    if status == 401 && matches!(state, CredentialReplay::Available) {
        Some(CredentialReplay::Used)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeListAction {
    Decode,
    BucketFallback,
    Refuse,
}

/// Rule — Only a native HTTP 400 selects the legacy bucket listing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_list_action_result(status, result)))]
pub fn native_list_action(status: u16) -> NativeListAction {
    if status == 400 {
        NativeListAction::BucketFallback
    } else if (200..=299).contains(&status) {
        NativeListAction::Decode
    } else {
        NativeListAction::Refuse
    }
}

/// Rule — Read transport may retry only within the enabled attempt budget and for a retryable failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transport_retry_available_result(enabled, retryable, attempt, limit, result)))]
pub fn transport_retry_available(
    enabled: bool,
    retryable: bool,
    attempt: usize,
    limit: usize,
) -> bool {
    enabled && retryable && attempt < limit.saturating_sub(1)
}

/// Rule — A read needs at least three seconds remaining before it can wait for a transport retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transport_retry_budget_result(remaining_nanos, result)))]
pub fn transport_retry_budget(remaining_nanos: u128) -> bool {
    remaining_nanos >= 3_000_000_000
}

/// Rule — Read-only storage refuses a write before taking a deadline or sending a request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_write_access_result(read_only, result)))]
pub fn storage_write_access(read_only: bool) -> Result<(), DocumentError> {
    if read_only {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}
