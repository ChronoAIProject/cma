//! Tests for the durable authority a leased reconcile must still hold at its
//! first provider mutation, creation of an absent pool included.
use layer2_core::warm_pool::{PoolOpKind, PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use cma_pools::{custody::Refusal, provider_authority::Authority};
use super::super::ports::PoolTargetRecord;
use super::fakes::{target, MEMBER};
use super::NOW;

fn decide(
    record: Option<&PoolTargetRecord>,
    lease: &PoolOpLease,
    now_ms: i64,
) -> Result<(), Refusal> {
    let authority = Authority::<&PoolTargetRecord, (), ()>::read(
        Ok(record),
        (),
        Authority::<&PoolTargetRecord, (), ()>::BEFORE_PROVIDER,
        lease,
        now_ms,
        |record| (&record.target, record.last_op_fence),
    );
    authority.refusal.map_or(Ok(()), Err)
}

/// An Active target whose current lease is the one returned.
fn leased() -> (PoolTargetRecord, PoolOpLease) {
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        2,
    );
    let lease = PoolOpLease::successor(
        None,
        "op-1".into(),
        PoolOpKind::ResizePool,
        MEMBER.into(),
        NOW,
    )
    .unwrap();
    record.last_op_fence = lease.op_fence;
    record.target.op_lease = Some(lease.clone());
    (record, lease)
}

#[test]
fn only_a_live_target_that_still_names_the_lease_may_be_written() {
    let (record, lease) = leased();
    assert_eq!(decide(Some(&record), &lease, NOW), Ok(()));
    assert_eq!(decide(None, &lease, NOW), Err(Refusal::TargetAbsent));

    // A retirement tombstone refuses, whatever the provider still holds.
    let mut retired = record.clone();
    retired.target.status = WarmPoolStatus::Retired;
    retired.target.op_lease = None;
    retired.last_op_fence = lease.op_fence + 2;
    assert_eq!(decide(Some(&retired), &lease, NOW), Err(Refusal::Retired));

    let mut removing = record.clone();
    removing.target.status = WarmPoolStatus::Removing;
    assert_eq!(
        decide(Some(&removing), &lease, NOW),
        Err(Refusal::RetirementStarted)
    );

    // A takeover after expiry records a greater fence.
    let successor = lease
        .take_over("cma-1".into(), lease.lease_until_ms + 1)
        .unwrap();
    let mut taken = record.clone();
    taken.last_op_fence = successor.op_fence;
    taken.target.op_lease = Some(successor);
    assert_eq!(
        decide(Some(&taken), &lease, NOW),
        Err(Refusal::FenceSuperseded)
    );

    // A settled operation's fence stays recorded after its lease clears.
    let mut settled = record.clone();
    settled.target.op_lease = None;
    assert_eq!(
        decide(Some(&settled), &lease, NOW),
        Err(Refusal::LeaseReleased)
    );
    settled.last_op_fence = lease.op_fence + 1;
    assert_eq!(
        decide(Some(&settled), &lease, NOW),
        Err(Refusal::FenceSuperseded)
    );
}

#[test]
fn a_lease_ending_within_half_its_duration_does_not_cover_a_provider_call() {
    let (record, lease) = leased();
    let half = i64::try_from(PoolOpLease::LEASE_DURATION.as_millis()).unwrap() / 2;
    let last_covered = lease.lease_until_ms - half;
    assert_eq!(decide(Some(&record), &lease, last_covered), Ok(()));
    assert_eq!(
        decide(Some(&record), &lease, last_covered + 1),
        Err(Refusal::LeaseLapsing)
    );
    assert_eq!(
        decide(Some(&record), &lease, lease.lease_until_ms),
        Err(Refusal::LeaseLapsing)
    );
    assert_eq!(decide(Some(&record), &lease, i64::MIN), Ok(()));
    assert_eq!(
        decide(Some(&record), &lease, i64::MAX),
        Err(Refusal::LeaseLapsing)
    );
}
