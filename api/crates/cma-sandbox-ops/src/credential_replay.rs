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
#[derive(Clone, Copy)]
pub enum MaterialSource<'a> {
    Managed,
    ManagedConnection {
        service: &'a str,
        connection: &'a str,
        repository: &'a str,
        public_write: bool,
    },
    Binding {
        id: &'a str,
        tool_endpoint: Option<&'a str>,
    },
    Provided {
        key_sha256: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct MaterialOwnerObservations<'a> {
    pub source: Option<(MaterialSource<'a>, MaterialSource<'a>)>,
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
    observed: MaterialOwnerObservations<'_>,
) -> MaterialOwnerAction {
    use MaterialOwnerAction::{Accept, ReadConnection, ReadMaterial, ReadSource, Refuse};

    if actual.owner != expected.owner || actual.sandbox != expected.sandbox {
        return Refuse;
    }
    let Some((actual_source, expected_source)) = observed.source else {
        return ReadSource;
    };
    let same_source = match (actual_source, expected_source) {
        (MaterialSource::Managed, MaterialSource::Managed) => true,
        (
            MaterialSource::ManagedConnection {
                service,
                connection,
                repository,
                public_write,
            },
            MaterialSource::ManagedConnection {
                service: expected_service,
                connection: expected_connection,
                repository: expected_repository,
                public_write: expected_public_write,
            },
        ) => {
            service == expected_service
                && connection == expected_connection
                && repository == expected_repository
                && public_write == expected_public_write
        }
        (
            MaterialSource::Binding { id, tool_endpoint },
            MaterialSource::Binding {
                id: expected_id,
                tool_endpoint: expected_endpoint,
            },
        ) => {
            id == expected_id
                && match (tool_endpoint, expected_endpoint) {
                    (Some(actual), Some(expected)) => actual == expected,
                    (None, None) => true,
                    _ => false,
                }
        }
        (
            MaterialSource::Provided { key_sha256 },
            MaterialSource::Provided {
                key_sha256: expected_key_sha256,
            },
        ) => key_sha256 == expected_key_sha256,
        _ => false,
    };
    if !same_source {
        return Refuse;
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
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum IssuanceIdentity {
    Prepared {
        provider_identity: String,
        request_digest: String,
    },
    /// An old worker may have dispatched without recording a request. Preserve
    /// that uncertainty rather than inventing a digest or a no-send proof.
    LegacyUnobserved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayIntent<'a> {
    pub identity: &'a IssuanceIdentity,
    pub originating_fence: u64,
    pub generation: u64,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReplayGrant<Operation, Maintenance> {
    Create(Operation),
    Revive(Operation),
    Active(Maintenance),
}

/// An outer absence requests the read. An inner absence records a failed read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReplayObservations<'a, ClockError> {
    pub clock_seconds: Option<&'a Result<u64, ClockError>>,
    pub originating_fence: Option<u64>,
    pub expiry_seconds: Option<Option<u64>>,
    pub grant_fingerprint: Option<Option<&'a str>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMaterialAction<Operation> {
    ReturnOwned,
    ReadClock,
    ReadOrigin(Operation),
    ReadExpiry,
    ReadFingerprint,
    Uncertain,
}

/// Rule — Preserve the ownership result. For admitted Create or Revive, qualify the exact prepared issuance and live expiry before reading and comparing the admitted grant fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures replay_material_result(authority, grant, intent, observations, result),
))]
pub fn replay_material<Operation, Maintenance, ClockError>(
    authority: Option<ReplayAuthority<'_>>,
    grant: Option<ReplayGrant<Operation, Maintenance>>,
    intent: ReplayIntent<'_>,
    observations: ReplayObservations<'_, ClockError>,
) -> ReplayMaterialAction<Operation> {
    use ReplayMaterialAction::{
        ReadClock, ReadExpiry, ReadFingerprint, ReadOrigin, ReturnOwned, Uncertain,
    };

    let (Some(authority), Some(ReplayGrant::Create(operation) | ReplayGrant::Revive(operation))) =
        (authority, grant)
    else {
        return ReturnOwned;
    };
    let now = match observations.clock_seconds {
        None => return ReadClock,
        Some(Err(_)) => return Uncertain,
        Some(Ok(now)) => *now,
    };
    if !matches!(intent.identity, IssuanceIdentity::Prepared { .. }) {
        return Uncertain;
    }
    let Some(origin) = observations.originating_fence else {
        return ReadOrigin(operation);
    };
    if intent.originating_fence != origin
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
