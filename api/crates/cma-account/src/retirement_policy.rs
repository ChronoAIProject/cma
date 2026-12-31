//! Ordered admission of a retained Sandbox for account erasure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_policy_spec.rs");

/// Evidence available before reading the native retirement seal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementParent<L> {
    pub lease: L,
    pub custody_ready: bool,
    pub shard: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementAdmission<L> {
    Ready,
    Blocked,
    CheckSeal(L),
}

/// A legacy row has no retirement lease. For a native row, preserve the exact lease only after custody and shard checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_parent_rule(parent, expected_shard, result)))]
pub fn plan_retirement_parent<L>(
    parent: Option<RetirementParent<L>>,
    expected_shard: i64,
) -> RetirementAdmission<L> {
    let Some(parent) = parent else {
        return RetirementAdmission::Ready;
    };
    if parent.custody_ready && parent.shard == Some(expected_shard) {
        RetirementAdmission::CheckSeal(parent.lease)
    } else {
        RetirementAdmission::Blocked
    }
}

/// The observations for a retained outbox reference, in the order in which they become available.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementReference<K> {
    Adopted {
        prepared_adoption: bool,
        settled: Option<bool>,
    },
    Supplemental {
        keys: Option<K>,
        settled: Option<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementReferenceAction<K> {
    Cleared,
    Blocked,
    ReadAdopted,
    ReadSupplemental(K),
}

/// Check adopted debt without releasing an unsupported row. Supplemental keys always require their own settlement result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_reference_rule(reference, result)))]
pub fn plan_retirement_reference<K>(
    reference: RetirementReference<K>,
) -> RetirementReferenceAction<K> {
    use RetirementReferenceAction::{Blocked, Cleared, ReadAdopted, ReadSupplemental};
    match reference {
        RetirementReference::Adopted {
            prepared_adoption: false,
            ..
        } => Blocked,
        RetirementReference::Adopted { settled: None, .. } => ReadAdopted,
        RetirementReference::Supplemental { keys: None, .. } => Cleared,
        RetirementReference::Supplemental {
            keys: Some(keys),
            settled: None,
        } => ReadSupplemental(keys),
        RetirementReference::Adopted {
            settled: Some(settled),
            ..
        }
        | RetirementReference::Supplemental {
            settled: Some(settled),
            ..
        } => {
            if settled {
                Cleared
            } else {
                Blocked
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementCredentialObservation<K> {
    LateKey(Option<K>),
    ScheduledSupplement(Option<K>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementCredentialAction<K> {
    Blocked,
    ReadSealThenSchedule(K),
    Deferred,
}

/// A late key needs the original seal before scheduling. Only a persisted supplement defers removal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_credential_action_rule(observation, result)))]
pub fn plan_retirement_credential_action<K>(
    observation: RetirementCredentialObservation<K>,
) -> RetirementCredentialAction<K> {
    match observation {
        RetirementCredentialObservation::LateKey(Some(key)) => {
            RetirementCredentialAction::ReadSealThenSchedule(key)
        }
        RetirementCredentialObservation::ScheduledSupplement(Some(_)) => {
            RetirementCredentialAction::Deferred
        }
        RetirementCredentialObservation::LateKey(None)
        | RetirementCredentialObservation::ScheduledSupplement(None) => {
            RetirementCredentialAction::Blocked
        }
    }
}

/// Preserve the validated lease for any downstream operation that rereads its seal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_seal_permission_rule(allowed, lease, result)))]
pub fn retirement_seal_permission<L>(allowed: bool, lease: L) -> Option<L> {
    if allowed {
        Some(lease)
    } else {
        None
    }
}

/// The ordinary sweep excludes rows with an account claim, including a claim field set to null.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_exclusion_rule(result)))]
pub fn sandbox_claim_exclusion() -> (&'static str, &'static str, bool) {
    (SANDBOX_CLAIM_FIELD, "$exists", false)
}

/// Persisted marker that gives the account erasure worker custody of a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_CLAIM_FIELD: &str = "account_erasure_claim_v1";

/// Discover late custody only after the normal managed credential slots have cleared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures late_credential_discovery_rule(managed, current, pending, revocations, result)))]
pub fn late_credential_discovery_allowed(
    managed: bool,
    current: bool,
    pending: bool,
    revocations: usize,
) -> bool {
    managed && !current && !pending && revocations == 0
}

/// Accept only issuance whose approved owner matches the retired Sandbox's owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures late_credential_issuance_rule(accepted, evidence_owner, sandbox_owner, result)))]
pub fn late_credential_issuance_allowed(
    accepted: bool,
    evidence_owner: &str,
    sandbox_owner: &str,
) -> bool {
    accepted && evidence_owner == sandbox_owner
}

/// Plain observations establishing the envelope of a supplemental retirement debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SupplementalDebtEnvelope<'a> {
    pub identity_fields: usize,
    pub generation: i64,
    pub captured_generation: Option<i64>,
    pub shard: i64,
    pub expected_shard: i64,
    pub fence: i64,
    pub resource_kind: Option<&'a str>,
    pub resource_id: Option<&'a str>,
    pub sandbox: &'a str,
    pub kind: Option<&'a str>,
    pub credential_kind: &'a str,
    pub null_source_guard: bool,
    pub exact_target: bool,
}

/// The original identity, retirement fence and exact credential target all bind the supplement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplemental_debt_envelope_rule(evidence, result)))]
pub fn supplemental_debt_envelope_valid(evidence: SupplementalDebtEnvelope<'_>) -> bool {
    evidence.identity_fields == 3
        && evidence.generation > 0
        && evidence.captured_generation == Some(evidence.generation)
        && evidence.shard == evidence.expected_shard
        && evidence.fence > 0
        && matches!(evidence.resource_kind, Some(kind) if kind == "sandbox")
        && matches!(evidence.resource_id, Some(id) if id == evidence.sandbox)
        && matches!(evidence.kind, Some(kind) if kind == evidence.credential_kind)
        && evidence.null_source_guard
        && evidence.exact_target
}

/// Both durable keys must be the one computed from the validated envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplemental_debt_keys_rule(id, debt_key, expected, result)))]
pub fn supplemental_debt_keys_valid(
    id: Option<&str>,
    debt_key: Option<&str>,
    expected: &str,
) -> bool {
    matches!(id, Some(id) if id == expected) && matches!(debt_key, Some(key) if key == expected)
}

/// A settlement consumes a pending key only if its durable receipt is valid.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SupplementSettlement<K> {
    Consume(K),
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplement_settlement_rule(valid_receipt, key, result)))]
pub fn plan_supplement_settlement<K>(valid_receipt: bool, key: K) -> SupplementSettlement<K> {
    if valid_receipt {
        SupplementSettlement::Consume(key)
    } else {
        SupplementSettlement::Reject
    }
}

/// Only a validated managed key can become a credential revocation target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_provider_key_rule(material_managed, valid_provider_id, provided_key, result)))]
pub fn retirement_provider_key_allowed(
    material_managed: bool,
    valid_provider_id: bool,
    provided_key: bool,
) -> bool {
    material_managed && valid_provider_id && !provided_key
}

/// A supplied credential route is malformed or changes the captured connection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RetirementRouteRefused;

/// A route can supply its service only when valid and consistent with an existing connection pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_credential_route_rule(connection, route, result)))]
pub fn bind_retirement_credential_route(
    connection: Option<String>,
    route: Option<(String, bool)>,
) -> Result<Option<String>, RetirementRouteRefused> {
    let Some((service, valid)) = route else {
        return Ok(connection);
    };
    if !valid || matches!(&connection, Some(pinned) if pinned.as_str() != service.as_str()) {
        return Err(RetirementRouteRefused);
    }
    Ok(Some(service))
}

/// Foreign revocation custody excludes even a locally observed key with the same provider identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_foreign_revocation_rule(late_key, foreign_revocation, result)))]
pub fn allow_retirement_late_key<K>(late_key: K, foreign_revocation: bool) -> Option<K> {
    if foreign_revocation {
        None
    } else {
        Some(late_key)
    }
}
