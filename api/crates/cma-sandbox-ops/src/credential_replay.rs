//! Custody-preserving replay of retained issuance material.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_replay_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MaterialOwner<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialOwnerAction {
    Refuse,
    ReadSource,
    ReadMaterial,
    ReadConnection,
    Accept,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct MaterialOwnerObservations {
    pub source: Option<bool>,
    pub material: Option<bool>,
    pub connection: Option<bool>,
}

/// Rule — Check the exact owner and Sandbox before the stored credential source, material, and connection. Stop on the first mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    material_owner_result(actual, expected, observed, result),
))]
pub fn material_owner(
    actual: &MaterialOwner<'_>,
    expected: &MaterialOwner<'_>,
    observed: MaterialOwnerObservations,
) -> MaterialOwnerAction {
    use MaterialOwnerAction::{Accept, ReadConnection, ReadMaterial, ReadSource, Refuse};

    if actual.owner != expected.owner || actual.sandbox != expected.sandbox {
        return Refuse;
    }
    match observed.source {
        None => return ReadSource,
        Some(false) => return Refuse,
        Some(true) => {}
    }
    match observed.material {
        None => return ReadMaterial,
        Some(false) => return Refuse,
        Some(true) => {}
    }
    match observed.connection {
        None => ReadConnection,
        Some(false) => Refuse,
        Some(true) => Accept,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayAuthority<'a> {
    pub generation: u64,
    pub issued_at: &'a str,
    pub grant_fingerprint: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayIntent<'a> {
    pub prepared: bool,
    pub originating_fence: u64,
    pub generation: u64,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReplayGrant {
    Existing,
    Create(u64),
    Revive(u64),
}

/// An outer absence requests the read. An inner absence records a failed read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayObservations<'a> {
    pub clock_seconds: Option<Option<u64>>,
    pub expiry_seconds: Option<Option<u64>>,
    pub grant_fingerprint: Option<Option<&'a str>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMaterialAction {
    ReturnOwned,
    ReadClock,
    ReadExpiry,
    ReadFingerprint,
    Uncertain,
}

/// Rule — Preserve the ownership result. For admitted Create or Revive, qualify the exact prepared issuance and live expiry before reading and comparing the admitted grant fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures replay_material_result(authority, grant, intent, observations, result),
))]
pub fn replay_material(
    authority: Option<ReplayAuthority<'_>>,
    grant: ReplayGrant,
    intent: ReplayIntent<'_>,
    observations: ReplayObservations<'_>,
) -> ReplayMaterialAction {
    use ReplayMaterialAction::{ReadClock, ReadExpiry, ReadFingerprint, ReturnOwned, Uncertain};

    let (Some(authority), ReplayGrant::Create(origin) | ReplayGrant::Revive(origin)) =
        (authority, grant)
    else {
        return ReturnOwned;
    };
    let now = match observations.clock_seconds {
        None => return ReadClock,
        Some(None) => return Uncertain,
        Some(Some(now)) => now,
    };
    if !intent.prepared
        || intent.originating_fence != origin
        || authority.generation != intent.generation
        || authority.issued_at != intent.created_at
    {
        return Uncertain;
    }
    match observations.expiry_seconds {
        None => return ReadExpiry,
        Some(None) => return Uncertain,
        Some(Some(expiry)) if expiry <= now => return Uncertain,
        Some(Some(_)) => {}
    }
    match observations.grant_fingerprint {
        None => ReadFingerprint,
        Some(Some(fingerprint)) if fingerprint == authority.grant_fingerprint => ReturnOwned,
        Some(_) => Uncertain,
    }
}
