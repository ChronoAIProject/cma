//! Lifecycle renewal selection and predecessor fencing for the membership writer.

use super::{LifecycleLeaseClaim, LifecycleResource, OwnershipError};
use crate::fenced_timeout::{saturate_timestamp, wall_budget_open};
use cma_sandbox_domain::lease::{ActiveOpLease, OpExecPhase};
use mongodb::bson::{doc, DateTime, Document};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("membership_lifecycle_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecycleCollections<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: &'a str,
    pub outbox: &'a str,
}

/// Rule — Select the file owner’s exact collection for each lifecycle resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_collection_result(resource, names, result)))]
pub fn lifecycle_collection(resource: LifecycleResource, names: LifecycleCollections<'_>) -> &str {
    match resource {
        LifecycleResource::Sandbox => names.sandbox,
        LifecycleResource::Workspace => names.workspace,
        LifecycleResource::Agent => names.agent,
        LifecycleResource::Outbox => names.outbox,
    }
}

/// Rule — Each renewal request must name a resource and carry the serving member’s lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_resource_identity_result(resource_id, member, lease, result)))]
pub fn lifecycle_resource_identity(resource_id: &str, member: &str, lease: &ActiveOpLease) -> bool {
    !resource_id.is_empty() && lease.observe().owner == member
}

/// Rule — Renew only live custody. Executing claims must still be inside the hard deadline, while rollback can retain live cleanup custody after it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_resource_live_result(lease, now_ms, result)))]
pub fn lifecycle_resource_live(lease: &ActiveOpLease, now_ms: i64) -> bool {
    let observed = lease.observe();
    wall_budget_open(now_ms, observed.until_ms)
        && (!matches!(observed.phase, OpExecPhase::Executing)
            || wall_budget_open(now_ms, observed.deadline_ms))
}

/// Rule — The prior incarnation expires at the millisecond before the server observation, saturated at the timestamp floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures predecessor_expiry_result(now_ms, result)))]
pub fn predecessor_expiry_ms(now_ms: i64) -> i64 {
    saturate_timestamp(i128::from(now_ms) - 1)
}

pub type LifecycleRenewalSets<'a> = std::collections::BTreeMap<
    LifecycleResource,
    Vec<(&'a LifecycleLeaseClaim, LifecycleLeaseClaim)>,
>;

/// The next step for one claim before it enters a renewal set.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleRenewalAdmission {
    Reject,
    IndexClaim,
    CheckLive,
    SkipExpired,
    Renew,
}

// Rule — Reject invalid or duplicate claims before testing expiry. Only a unique live claim is renewed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_renewal_admission_result(valid, inserted, live, result)))]
pub fn lifecycle_renewal_admission(
    valid: bool,
    inserted: Option<bool>,
    live: Option<bool>,
) -> LifecycleRenewalAdmission {
    use LifecycleRenewalAdmission::*;

    if !valid {
        return Reject;
    }
    match inserted {
        None => IndexClaim,
        Some(false) => Reject,
        Some(true) => match live {
            None => CheckLive,
            Some(false) => SkipExpired,
            Some(true) => Renew,
        },
    }
}

/// A renewal result or the original lease to retain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleRenewalLease<'a, Lease> {
    Original(&'a Lease),
    Renewed(Lease),
}

// Rule — Use the exact renewed lease when present and retain the exact original lease when renewal returned none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_renewal_lease_result(original, renewed, result)))]
pub fn lifecycle_renewal_lease<Lease>(
    original: &Lease,
    renewed: Option<Lease>,
) -> LifecycleRenewalLease<'_, Lease> {
    match renewed {
        Some(lease) => LifecycleRenewalLease::Renewed(lease),
        None => LifecycleRenewalLease::Original(original),
    }
}

// formal: blocked — Apply lifecycle_renewal_admission to identity, ordered-set insertion and expiry. Apply lifecycle_renewal_lease to the actual renewal result before grouping. | membership_lifecycle::lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback
pub fn lifecycle_renewal_sets<'a>(
    member: &str,
    claims: &'a [LifecycleLeaseClaim],
    now_ms: i64,
) -> Result<LifecycleRenewalSets<'a>, OwnershipError> {
    let mut grouped = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    'claims: for claim in claims {
        let valid = lifecycle_resource_identity(&claim.resource_id, member, &claim.lease);
        let mut inserted = None;
        let mut live = None;
        loop {
            match lifecycle_renewal_admission(valid, inserted, live) {
                LifecycleRenewalAdmission::Reject => {
                    return Err(OwnershipError::Invalid(
                        "expected one exact lifecycle claim per resource of the serving member".into(),
                    ));
                }
                LifecycleRenewalAdmission::IndexClaim => {
                    inserted = Some(ids.insert((claim.resource, claim.resource_id.as_str())));
                }
                LifecycleRenewalAdmission::CheckLive => {
                    live = Some(lifecycle_resource_live(&claim.lease, now_ms));
                }
                LifecycleRenewalAdmission::SkipExpired => continue 'claims,
                LifecycleRenewalAdmission::Renew => break,
            }
        }
        let renewed = match lifecycle_renewal_lease(&claim.lease, claim.lease.renew(now_ms)) {
            LifecycleRenewalLease::Original(lease) => lease.clone(),
            LifecycleRenewalLease::Renewed(lease) => lease,
        };
        grouped
            .entry(claim.resource)
            .or_insert_with(Vec::new)
            .push((
                claim,
                LifecycleLeaseClaim {
                    lease: renewed,
                    ..claim.clone()
                },
            ));
    }
    Ok(grouped)
}

// formal: blocked — Encode the existing BSON fields and predecessor_expiry_ms before the caller closes the member. | membership_lifecycle::prior_incarnation_write_has_the_exact_target_and_expiry
pub fn prior_incarnation_write(
    member_id: &str,
    pod_uid: &str,
    prior_id: &str,
    prior_incarnation: &str,
    now_ms: i64,
) -> (Document, Document) {
    let filter = doc! {
        "_id": prior_id,
        "pod_uid": pod_uid,
        "container_incarnation": prior_incarnation,
        "terminated_by_incarnation": { "$exists": false },
    };
    let update = doc! {"$set": {
        "expires_at": DateTime::from_millis(predecessor_expiry_ms(now_ms)),
        "draining": true,
        "terminated_by_incarnation": member_id,
    }};
    (filter, update)
}
