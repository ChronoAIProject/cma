use crate::credential::credential_generation_successor;
use crate::credential_records::SandboxCredentialAuthority;
use crate::lease::{LeaseObservation, MajorOpKind, OpExecPhase};
use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A cold grant requires a paused Sandbox without retained runtime activity or pending credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_access_settled_rule(status, has_runtime, has_capture, has_pending, result)
))]
pub fn cold_service_access_settled(
    status: SandboxStatus,
    has_runtime: bool,
    has_capture: bool,
    has_pending: bool,
) -> bool {
    matches!(status, SandboxStatus::Paused) && !has_runtime && !has_capture && !has_pending
}

/// A positive generation floor fences an absent or older credential, including equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_access_rotation_rule(floor, current, result)
))]
pub fn service_access_rotation_required(floor: u64, current: Option<u64>) -> bool {
    floor > 0 && !matches!(current, Some(generation) if generation > floor)
}

/// Require stale or absent authority, no pending delivery, and the exact successor generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_credential_generation_rule(floor, current, has_pending, reserved, incoming, result)))]
pub fn revive_credential_generation_allowed(
    floor: u64,
    current: Option<u64>,
    has_pending: bool,
    reserved: u64,
    incoming: u64,
) -> bool {
    service_access_rotation_required(floor, current)
        && !has_pending
        && credential_generation_successor(reserved) == Some(incoming)
}

/// Legacy additive services may contain Unicode text and interior whitespace.
#[allow(clippy::needless_as_bytes, reason = "Verify the UTF-8 byte bound")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures additive_service_name_rule(name@, result)))]
pub fn additive_service_name_valid(name: &str) -> bool {
    if name.as_bytes().len() > 256 {
        return false;
    }
    let mut scalars = name.chars();
    let Some(first) = scalars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !scalars.next_back().unwrap_or(first).is_whitespace()
        && !name.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control ==
                ((scalar as u32) < 32 || 127 <= (scalar as u32) < 160)))]
            |scalar: char| matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}

/// The original observations for a retained grant's authority and order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredServiceGrantHeader<'a> {
    pub owner: &'a str,
    pub author: &'a str,
    pub previous_time: u64,
    pub issued_time: u64,
    pub updated_time: u64,
    pub previous_floor: u64,
    pub floor: u64,
    pub reserved: u64,
}

/// A retained grant must have the Sandbox owner, ordered time and a newly reserved generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_grant_header_rule(header, result)
))]
pub fn stored_service_grant_header_valid(header: StoredServiceGrantHeader<'_>) -> bool {
    header.owner == header.author
        && header.previous_time <= header.issued_time
        && header.issued_time <= header.updated_time
        && header.previous_floor < header.floor
        && header.floor <= header.reserved
}

/// A new grant cannot precede the original Sandbox update.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_access_request_time_rule(issued, updated, result)
))]
pub fn service_access_request_time_valid(issued: Option<u64>, updated: Option<u64>) -> bool {
    matches!((issued, updated), (Some(issued), Some(updated)) if issued >= updated)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveServiceDelivery<'a> {
    Refuse,
    Replay,
    Install {
        previous: &'a SandboxCredentialAuthority,
    },
}

/// An acknowledged authority is the same only when every persisted receipt field matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_delivery_authority_rule(recorded, delivered, result)
))]
pub fn live_delivery_authority_matches(
    recorded: &SandboxCredentialAuthority,
    delivered: &SandboxCredentialAuthority,
) -> bool {
    recorded.generation == delivered.generation
        && recorded.provider_key_id.as_str() == delivered.provider_key_id.as_str()
        && recorded.provider_state_version == delivered.provider_state_version
        && recorded.issued_at.as_str() == delivered.issued_at.as_str()
        && recorded.expires_at.as_str() == delivered.expires_at.as_str()
        && recorded.grant_fingerprint.as_str() == delivered.grant_fingerprint.as_str()
}

/// An exact replay has no pending authority. Installation returns the original key to retire.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_service_delivery_rule(current, pending, delivered, result)
))]
pub fn route_live_service_delivery<'a>(
    current: Option<&'a SandboxCredentialAuthority>,
    pending: Option<&SandboxCredentialAuthority>,
    delivered: &SandboxCredentialAuthority,
) -> LiveServiceDelivery<'a> {
    let Some(previous) = current else {
        return LiveServiceDelivery::Refuse;
    };
    match pending {
        None if live_delivery_authority_matches(previous, delivered) => LiveServiceDelivery::Replay,
        Some(pending)
            if live_delivery_authority_matches(pending, delivered)
                && previous.provider_key_id.as_str() != delivered.provider_key_id.as_str() =>
        {
            LiveServiceDelivery::Install { previous }
        }
        _ => LiveServiceDelivery::Refuse,
    }
}

/// Route a receipt only when it describes the effective service scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures scoped_live_service_delivery_rule(fingerprint, current, pending, delivered, result)
))]
pub fn route_scoped_live_service_delivery<'a>(
    fingerprint: &str,
    current: Option<&'a SandboxCredentialAuthority>,
    pending: Option<&SandboxCredentialAuthority>,
    delivered: &SandboxCredentialAuthority,
) -> LiveServiceDelivery<'a> {
    if fingerprint != delivered.grant_fingerprint.as_str() {
        return LiveServiceDelivery::Refuse;
    }
    route_live_service_delivery(current, pending, delivered)
}

/// A live delivery begins only for the exact active runtime and reserved credential generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_service_delivery_runtime_rule(status, retained, reported, reserved, delivered, result)
))]
pub fn live_service_delivery_runtime_matches(
    status: SandboxStatus,
    retained: Option<&RuntimeBinding>,
    reported: &RuntimeBinding,
    reserved: u64,
    delivered: u64,
) -> bool {
    if !matches!(status, SandboxStatus::Active) {
        return false;
    }
    let Some(retained) = retained else {
        return false;
    };
    same_runtime_binding(retained, reported)
        && matches!(reported.provision_generation, Some(generation) if generation != 0)
        && reserved == delivered
}

/// Credential replacement requires the exact executing Revive lease and its retained runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_service_access_authority_rule(runtime, high_water, lease, holder, fence, result)
))]
pub fn revive_service_access_authority_matches(
    runtime: Option<&RuntimeBinding>,
    high_water: u64,
    lease: Option<LeaseObservation<'_>>,
    holder: &str,
    fence: u64,
) -> bool {
    let (Some(runtime), Some(lease)) = (runtime, lease) else {
        return false;
    };
    high_water != 0
        && runtime.provision_generation == Some(high_water)
        && matches!(lease.kind, MajorOpKind::ReviveSandbox)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.owner == holder
        && lease.fence == fence
}
