use super::operation_phase::Unanswered;
use super::retained_revive_readback::revive;
use cma_core_store::sandbox_storage::receiver_incarnation_readback::EXECUTING;
use cma_core_store::sandbox_transactions::operation_claim_rules::{
    claim_custody_admitted, claim_policy_admits, claim_termination, claimed_epoch, claimed_fence,
    confirmed_renewal, lease_claim, lease_release_admitted, lost_issuance_admitted, named_member,
    released_phases, renewal_retry_phase, renewed_until, ClaimPolicy, LeaseClaim, OtherFence,
};
use cma_core_store::sandbox_transactions::operation_claims::{
    claimable_row, claimed_operation, owned_renewal, released_lease, ClaimStore, LostIssuance,
    OwnedLeaseRenewal,
};
use cma_core_store::sandbox_transactions::operation_phase::{RollbackMarker, SandboxPhases};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_kit_mongo::guarded::PreemptionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

impl ClaimStore for Unanswered {
    const MEMBERS: &'static str = "members";

    fn terminated_member() -> Document {
        panic!("no claim read a member")
    }

    fn rollback_lost_issuance<'a>(
        _phases: &'a SandboxPhases<'a, Self>,
        _ctx: &'a OperationContext,
        _session: &'a mut ClientSession,
        _lost: LostIssuance,
    ) -> BoxFuture<'a, Result<Confirmed<RollbackMarker>, ApplyError>> {
        panic!("no transaction started")
    }
}

#[tokio::test]
async fn a_claim_without_custody_is_refused() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let ctx = revive();
    let refused = Err(SandboxStoreError::InvalidTransaction(
        "expired operation claim has invalid custody",
    ));
    // The holder keeps epoch 3. Another member needs a higher one.
    for (member, epoch) in [("", 4), ("member-a", 4), ("member-b", 3), ("member-b", 2)] {
        assert_eq!(
            phases.claim_expired_operation(&ctx, member, epoch).await,
            refused
        );
    }
    assert_eq!(
        phases
            .claim_terminated_owner_operation(&ctx, "member-b", 3)
            .await,
        refused
    );
    // The policy is judged before the custody.
    assert_eq!(
        phases
            .claim_terminated_owner_operation(&ctx, "member-a", 9)
            .await,
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        phases.claim_unclaimed_operation(&ctx, "member-b", 4).await,
        Ok(Confirmed::Superseded)
    );
    assert!(store.measured().is_empty());

    let admits = claim_policy_admits;
    assert!(admits(ClaimPolicy::Expired, "member-a", "member-a"));
    assert!(admits(ClaimPolicy::TerminatedOwner, "member-a", "member-b"));
    assert!(admits(ClaimPolicy::Unclaimed, "unclaimed", "member-b"));
    assert!(!admits(ClaimPolicy::Unclaimed, "unclaimed", "unclaimed"));
    assert!(claim_custody_admitted("member-a", "member-a", 3, 3));
    assert!(claim_custody_admitted("member-a", "member-b", 3, 4));
}

#[tokio::test]
async fn an_unanswered_claim_is_not_repeated() {
    let store = Unanswered::new(None).await;
    let claimed = store
        .phases()
        .claim_expired_operation(&revive(), "member-b", 4)
        .await;
    assert!(matches!(claimed, Err(SandboxStoreError::Unavailable(_))));
    // The clock is read before the transaction, so none was measured.
    assert!(store.measured().is_empty());
}

#[tokio::test]
async fn an_unnamed_member_reads_no_row() {
    let store = Unanswered::new(None).await;
    assert_eq!(store.phases().is_member_terminated("").await, Ok(false));
    assert!(matches!(
        store.phases().is_member_terminated("member-a").await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(named_member(""), None);
    assert_eq!(named_member("member-a"), Some("member-a"));
}

#[test]
fn a_claim_names_the_exact_held_lease() {
    let retry = vec![
        doc! { "op_retry_at_ms": null },
        doc! { "op_retry_at_ms": { "$lte": 90_i64 } },
    ];
    assert_eq!(
        claimable_row(doc! { "_id": "sbx" }, ClaimPolicy::Expired, 60, 90),
        doc! {
            "_id": "sbx",
            "op_lease.lease_until_ms": { "$eq": 60_i64, "$lte": 90_i64 },
            "$or": retry.clone(),
        }
    );
    for policy in [ClaimPolicy::TerminatedOwner, ClaimPolicy::Unclaimed] {
        assert_eq!(
            claimable_row(doc! { "_id": "sbx" }, policy, 60, 90),
            doc! { "_id": "sbx", "op_lease.lease_until_ms": 60_i64, "$or": retry.clone() }
        );
    }
}

#[test]
fn only_a_death_claim_reads_the_member() {
    assert_eq!(
        claim_termination(ClaimPolicy::TerminatedOwner, "member-a"),
        Some("member-a")
    );
    for policy in [ClaimPolicy::Expired, ClaimPolicy::Unclaimed] {
        assert_eq!(claim_termination(policy, "member-a"), None);
    }
}

#[test]
fn a_claim_advances_the_fence_and_its_epoch() {
    let held = revive();
    let now = held.lease.lease_until_ms;
    let claim = |row: &Document, held: &OperationContext, member: &str, epoch| {
        claimed_operation::<Unanswered>(row, held, member, epoch, now)
    };
    let empty = Document::new();
    let own = claim(&empty, &held, "member-a", 3).unwrap();
    assert_eq!((own.owner_epoch, own.lease.op_fence), (3, 2));
    assert_eq!(own.lease.owner_member, "member-a");
    let taken = claim(&empty, &held, "member-b", 4).unwrap();
    assert_eq!((taken.owner_epoch, taken.lease.op_fence), (4, 2));
    assert_eq!(taken.lease.owner_member, "member-b");
    for successor in [&own, &taken] {
        assert_eq!(successor.lease.originating_fence(), 1);
        assert_eq!(successor.lease.deadline_at_ms, held.lease.deadline_at_ms);
        let mut unchanged = successor.clone();
        unchanged.lease = held.lease.clone();
        unchanged.owner_epoch = held.owner_epoch;
        assert_eq!(unchanged, held);
    }
    // An operation without an owner epoch stays without one.
    let mut unowned = held.clone();
    unowned.owner_epoch = 0;
    assert_eq!(
        claim(&empty, &unowned, "member-b", 4).unwrap().owner_epoch,
        0
    );
    // An unreadable reservation refuses the takeover, not the reacquisition.
    let corrupt = doc! { EXECUTING: "text" };
    assert!(matches!(
        claim(&corrupt, &held, "member-b", 4),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        claim(&corrupt, &held, "member-a", 3).unwrap().owner_epoch,
        3
    );

    assert_eq!(lease_claim("member-a", "member-a"), LeaseClaim::Reacquire);
    assert_eq!(lease_claim("member-a", "member-b"), LeaseClaim::TakeOver);
    assert_eq!(
        claimed_epoch(3, "member-a", "member-b", 4, |epoch| Ok::<_, ()>(epoch + 5)),
        Ok(9)
    );
}

#[test]
fn a_claim_is_confirmed_only_with_its_own_fence() {
    let written = |fence| PreemptionOutcome::Applied { fence };
    assert_eq!(
        claimed_fence(written(2), 2, "next"),
        Ok(Confirmed::Applied("next"))
    );
    assert_eq!(claimed_fence(written(3), 2, "next"), Err(OtherFence));
    assert_eq!(
        claimed_fence(PreemptionOutcome::StaleFence, 2, "next"),
        Ok(Confirmed::StaleFence)
    );
    assert_eq!(
        claimed_fence(PreemptionOutcome::Superseded, 2, "next"),
        Ok(Confirmed::Superseded)
    );
}

#[test]
fn an_executing_lease_ends_at_its_deadline() {
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(renewed_until(Executing, 90, 40, 60), Some(60));
    assert_eq!(renewed_until(Executing, 50, 40, 60), Some(50));
    assert_eq!(renewed_until(Executing, 90, 60, 60), None);
    assert_eq!(renewed_until(FencingRollback, 90, 60, 60), Some(90));
    assert_eq!(renewed_until(FencingRollback, 60, 60, 10), None);
}

#[test]
fn a_renewal_is_the_same_longer_lease() {
    let ctx = revive();
    let until = ctx.lease.lease_until_ms + 10;
    let stored = |until| {
        let mut stored = ctx.clone();
        stored.lease.lease_until_ms = until;
        stored
    };
    for until_now in [until, until + 1] {
        assert_eq!(
            owned_renewal(&ctx, Some(stored(until_now)), until),
            OwnedLeaseRenewal::Renewed(Box::new(stored(until_now)))
        );
    }
    let mut other = stored(until);
    other.attempt += 1;
    for refused in [None, Some(stored(until - 1)), Some(other)] {
        assert_eq!(
            owned_renewal(&ctx, refused, until),
            OwnedLeaseRenewal::Mismatch
        );
    }
    assert_eq!(confirmed_renewal(4, 60, 60, |stored| *stored == 4), Some(4));
    assert_eq!(confirmed_renewal(4, 60, 60, |stored| *stored == 5), None);
}

#[test]
fn a_refused_renewal_also_tries_the_rollback() {
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(
        renewal_retry_phase(&Confirmed::Superseded, Executing),
        Some(FencingRollback)
    );
    assert_eq!(
        renewal_retry_phase(&Confirmed::Superseded, FencingRollback),
        None
    );
    for outcome in [
        Confirmed::Applied(()),
        Confirmed::Replayed(()),
        Confirmed::StaleFence,
    ] {
        assert_eq!(renewal_retry_phase(&outcome, Executing), None);
    }
}

#[tokio::test]
async fn an_unanswered_renewal_confirms_no_lease() {
    let store = Unanswered::new(None).await;
    let renewed = store.phases().renew_operation_lease(&revive(), 1).await;
    assert!(matches!(renewed, Err(SandboxStoreError::Unavailable(_))));
    assert!(!store.measured().is_empty());
}

#[tokio::test]
async fn a_released_lease_names_its_phases() {
    let mut ctx = revive();
    let filter = released_lease("reviving", &ctx).unwrap();
    let mut fields: Vec<_> = filter.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "$expr",
            "_id",
            "op_lease.deadline_at_ms",
            "op_lease.op_fence",
            "op_lease.op_id",
            "op_lease.op_kind",
            "op_lease.owner_member",
            "op_lease.phase",
            "shard_id",
            "status",
        ]
    );
    let phases = |filter: &Document| filter.get("op_lease.phase").cloned();
    let both: Bson = doc! { "$in": ["executing", "fencing_rollback"] }.into();
    assert_eq!(phases(&filter), Some(both));
    assert_eq!(
        filter.get_str("op_lease.op_kind").ok(),
        Some("revive_sandbox")
    );
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let filter = released_lease("reviving", &ctx).unwrap();
    assert_eq!(
        phases(&filter),
        Some(doc! { "$in": ["fencing_rollback"] }.into())
    );
    assert_eq!(released_phases(OpExecPhase::Executing).len(), 2);

    // An Agent operation and one without a holder send no write.
    let store = Unanswered::new(None).await;
    let mut agent = ctx.clone();
    agent.resource = OperationResource::Agent("agent-a".into());
    let mut unnamed = ctx.clone();
    unnamed.lease.owner_member = String::new();
    for refused in [&agent, &unnamed] {
        assert_eq!(
            store
                .phases()
                .release_displaced_operation_lease(refused)
                .await,
            Ok(false)
        );
    }
    assert!(matches!(
        store.phases().release_displaced_operation_lease(&ctx).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(lease_release_admitted(true, "member-a"));
}

#[tokio::test]
async fn a_lost_dispatch_ends_only_an_executing_create() {
    use LostIssuance::{Predecessor, Settled};
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};
    let admitted = lost_issuance_admitted;
    assert!(admitted(Predecessor, ClaimPreparedSandbox, Executing, 4, 3));
    assert!(!admitted(
        Predecessor,
        ClaimPreparedSandbox,
        Executing,
        3,
        3
    ));
    assert!(!admitted(Predecessor, ProvisionSandbox, Executing, 4, 3));
    for kind in [ProvisionSandbox, ClaimPreparedSandbox] {
        assert!(admitted(Settled, kind, Executing, 3, 3));
        assert!(!admitted(Settled, kind, FencingRollback, 3, 3));
    }
    assert!(!admitted(Settled, ReviveSandbox, Executing, 4, 3));

    let store = Unanswered::new(None).await;
    assert_eq!(
        store
            .phases()
            .mark_lost_create_issuance_rollback(&revive(), Settled)
            .await,
        Ok(Confirmed::Superseded)
    );
    assert!(store.measured().is_empty());
}
