use cma_operation_runner::agent_ownership::{
    membership_lifecycle::{
        lifecycle_collection, lifecycle_renewal_admission, lifecycle_renewal_lease,
        lifecycle_renewal_sets, prior_incarnation_write, LifecycleCollections,
        LifecycleRenewalAdmission, LifecycleRenewalLease,
    },
    LifecycleLeaseClaim, LifecycleResource, OwnershipError,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use mongodb::bson::{doc, DateTime};

#[test]
fn lifecycle_collections_are_selected_by_resource() {
    let names = LifecycleCollections {
        sandbox: "sandbox-table",
        workspace: "workspace-table",
        agent: "agent-table",
        outbox: "outbox-table",
    };
    for (resource, expected) in [
        (LifecycleResource::Sandbox, "sandbox-table"),
        (LifecycleResource::Workspace, "workspace-table"),
        (LifecycleResource::Agent, "agent-table"),
        (LifecycleResource::Outbox, "outbox-table"),
    ] {
        assert_eq!(lifecycle_collection(resource, names), expected);
    }
}

#[test]
fn lifecycle_assembly_refuses_ambiguous_claims_and_keeps_rollback() {
    use LifecycleRenewalAdmission::*;
    for (valid, inserted, live, expected) in [
        (false, None, None, Reject),
        (true, None, None, IndexClaim),
        (true, Some(false), Some(false), Reject),
        (true, Some(true), None, CheckLive),
        (true, Some(true), Some(false), SkipExpired),
        (true, Some(true), Some(true), Renew),
    ] {
        assert_eq!(lifecycle_renewal_admission(valid, inserted, live), expected);
    }
    let original = 7u8;
    let fallback = lifecycle_renewal_lease(&original, None);
    assert!(matches!(fallback, LifecycleRenewalLease::Original(lease) if std::ptr::eq(lease, &original)));
    assert_eq!(lifecycle_renewal_lease(&original, Some(8)), LifecycleRenewalLease::Renewed(8));

    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        0,
    )
    .unwrap();
    lease.deadline_at_ms = 3_000;
    let claim = LifecycleLeaseClaim {
        resource: LifecycleResource::Agent,
        resource_id: "agent".into(),
        status: "stopping".into(),
        lease,
    };
    let expired = [claim.clone()];
    assert!(lifecycle_renewal_sets("member", &expired, 3_000)
        .unwrap()
        .is_empty());
    let invalid = OwnershipError::Invalid(
        "expected one exact lifecycle claim per resource of the serving member".into(),
    );
    for claims in [
        vec![LifecycleLeaseClaim {
            resource_id: String::new(),
            ..claim.clone()
        }],
        vec![claim.clone(), claim.clone()],
    ] {
        assert_eq!(
            lifecycle_renewal_sets("member", &claims, 3_000).err(),
            Some(invalid.clone())
        );
    }
    assert_eq!(
        lifecycle_renewal_sets("other", &expired, 2_999).err(),
        Some(invalid)
    );
    let mut rollback = claim;
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let rollback = [rollback];
    let groups = lifecycle_renewal_sets("member", &rollback, 3_000).unwrap();
    let (original, renewed) = &groups[&LifecycleResource::Agent][0];
    assert_eq!(original.lease.deadline_at_ms, 3_000);
    assert_eq!(renewed.lease.deadline_at_ms, 3_000);
    assert_eq!(renewed.lease.lease_until_ms, 8_000);
    assert_eq!(renewed.lease.op_fence, 1);
    assert_eq!(renewed.lease.op_id, "operation");
    assert_eq!(renewed.lease.phase, OpExecPhase::FencingRollback);

    let mut cannot_extend = rollback[0].clone();
    cannot_extend.lease.lease_until_ms = 10_000;
    let claims = [cannot_extend];
    assert!(claims[0].lease.renew(3_000).is_none());
    let groups = lifecycle_renewal_sets("member", &claims, 3_000).unwrap();
    let (admitted, proposed) = &groups[&LifecycleResource::Agent][0];
    assert!(std::ptr::eq(*admitted, &claims[0]));
    assert_eq!(proposed, &claims[0]);
}

#[test]
fn prior_incarnation_write_has_the_exact_target_and_expiry() {
    for (sample, expiry) in [(42, 41), (i64::MIN + 1, i64::MIN), (i64::MIN, i64::MIN)] {
        let (filter, write) = prior_incarnation_write("new", "pod", "old", "container", sample);
        assert_eq!(
            filter,
            doc! {
                "_id": "old", "pod_uid": "pod", "container_incarnation": "container",
                "terminated_by_incarnation": { "$exists": false },
            }
        );
        assert_eq!(
            write,
            doc! { "$set": {
                "expires_at": DateTime::from_millis(expiry),
                "draining": true,
                "terminated_by_incarnation": "new",
            }}
        );
    }
}
