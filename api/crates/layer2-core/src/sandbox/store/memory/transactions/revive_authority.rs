use cma_operation_runner::receiver::{
    provider_object_frame_matches, ReceiverClaim, ReceiverQuiescence, ReceiverResource,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_authority_spec.rs");

/// A fresh retained Revive begins at Paused and installs a Reviving row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_revive_result(previous, staged, result)))]
pub fn fresh_revive(previous: SandboxStatus, staged: SandboxStatus) -> bool {
    matches!(previous, SandboxStatus::Paused) && matches!(staged, SandboxStatus::Reviving)
}

/// Select the numbered lease from the actual Reviving row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_claim_lease_result(status, lease, result)))]
pub fn revive_claim_lease(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let lease = lease?;
    if matches!(status, SandboxStatus::Reviving)
        && matches!(lease.observe().kind, MajorOpKind::ReviveSandbox)
    {
        Some(lease)
    } else {
        None
    }
}

/// Reserve the next generation once, including when the existing command planner staged it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_generation_result(previous, source, staged, result)))]
pub fn revive_generation(previous: u64, source: u64, staged: u64) -> Option<u64> {
    let successor = previous.checked_add(1)?;
    if successor > source && (staged == previous || staged == successor) {
        Some(successor)
    } else {
        None
    }
}

/// Read the actual lease for the admitted allocation and generation after renewal or takeover.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_revive_lease_result(admitted, sandbox, status, lease, generation, current_claim, result)))]
pub fn observed_revive_lease<'a>(
    admitted: ReceiverClaim<'_>,
    sandbox: &str,
    status: SandboxStatus,
    lease: Option<&'a ActiveOpLease>,
    generation: u64,
    current_claim: Option<(&str, &str)>,
) -> Option<&'a ActiveOpLease> {
    let stored = revive_claim_lease(status, lease)?;
    let ReceiverQuiescence::Allocation {
        id,
        claim: Some(claim),
        controller: None,
    } = admitted.target
    else {
        return None;
    };
    let original = admitted.lease.observe();
    let current = stored.observe();
    if matches!(admitted.resource, ReceiverResource::Sandbox)
        && matches!(original.kind, MajorOpKind::ReviveSandbox)
        && admitted.sandbox == sandbox
        && id == sandbox
        && provider_object_frame_matches(Some(claim), current_claim)
        && admitted.generation == generation
        && original.id == current.id
        && original.origin == current.origin
        && original.deadline_ms == current.deadline_ms
    {
        Some(stored)
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn fresh_revive_reserves_only_the_next_generation() {
    assert!(fresh_revive(SandboxStatus::Paused, SandboxStatus::Reviving));
    assert!(!fresh_revive(
        SandboxStatus::Reviving,
        SandboxStatus::Reviving
    ));
    assert_eq!(revive_generation(7, 6, 7), Some(8));
    assert_eq!(revive_generation(7, 7, 8), Some(8));
    assert_eq!(revive_generation(7, 8, 8), None);
    assert_eq!(revive_generation(7, 6, 9), None);
    assert_eq!(revive_generation(u64::MAX, 6, u64::MAX), None);
}

#[cfg(test)]
#[test]
fn revive_readback_uses_the_original_allocation_and_current_lease() {
    let lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "old".into(),
        1_000,
    )
    .unwrap();
    let successor = lease.take_over("new".into(), lease.lease_until_ms).unwrap();
    let admitted = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation {
            id: "sbx_a",
            claim: Some(("claim-a", "1")),
            controller: None,
        },
        lease: &lease,
        epoch: 0,
        generation: 8,
        attempt: 0,
    };
    let read = |status, generation, claim| {
        observed_revive_lease(
            admitted,
            "sbx_a",
            status,
            Some(&successor),
            generation,
            claim,
        )
    };
    assert_eq!(
        read(SandboxStatus::Reviving, 8, Some(("claim-a", "1"))),
        Some(&successor)
    );
    assert_eq!(read(SandboxStatus::Paused, 8, Some(("claim-a", "1"))), None);
    assert_eq!(
        read(SandboxStatus::Reviving, 9, Some(("claim-a", "1"))),
        None
    );
    assert_eq!(
        read(SandboxStatus::Reviving, 8, Some(("claim-a", "2"))),
        None
    );
    assert_eq!(read(SandboxStatus::Reviving, 8, None), None);
}
