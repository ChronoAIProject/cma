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
