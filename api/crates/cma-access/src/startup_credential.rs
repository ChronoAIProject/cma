//! Credential admission for numbered Agent startup.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_credential_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupCredentialKey<'a> {
    pub generation: u64,
    pub provider_key_id: &'a str,
    pub expires_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupCredentialAccess {
    Enroll,
    Wait,
    Refuse,
}

// Rule — Keep enrollment closed until the confirmed managed credential is
// usable and any distinct, newer replacement for the live Open has settled.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures startup_credential_access_rule(
    delivered, current, pending, key_generation, now, numbered_fence, live_fence, decision,
)))]
pub fn startup_credential_access(
    delivered: bool,
    current: Option<StartupCredentialKey<'_>>,
    pending: Option<StartupCredentialKey<'_>>,
    key_generation: u64,
    now: Option<u64>,
    numbered_fence: Option<u64>,
    live_fence: Option<u64>,
) -> StartupCredentialAccess {
    use StartupCredentialAccess::{Enroll, Refuse, Wait};

    let (true, Some(current)) = (delivered, current) else {
        return Refuse;
    };
    let Some(expiry) = current.expires_at else {
        return Refuse;
    };
    if matches!(now, Some(now) if now >= expiry) {
        return Refuse;
    }
    let Some(pending) = pending else {
        return Enroll;
    };
    let (Some(expiry), Some(fence)) = (pending.expires_at, numbered_fence) else {
        return Refuse;
    };
    if current.generation < pending.generation
        && pending.generation == key_generation
        && current.provider_key_id != pending.provider_key_id
        && !matches!(now, Some(now) if now >= expiry)
        && fence != 0
        && live_fence == Some(fence)
    {
        Wait
    } else {
        Refuse
    }
}
