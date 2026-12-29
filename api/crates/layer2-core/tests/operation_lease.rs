use cma_sandbox_domain::lease as domain;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxLifecycle};

fn same<T>(_: T, _: T) {}

#[test]
fn layer2_lifecycle_reexports_the_numbered_operation_contract() {
    same(ActiveOpLease::successor, domain::ActiveOpLease::successor);
    same(ActiveOpLease::renew, domain::ActiveOpLease::renew);
    same(ActiveOpLease::renews, domain::ActiveOpLease::renews);
    same(
        ActiveOpLease::reacquire_expired,
        domain::ActiveOpLease::reacquire_expired,
    );
    same(ActiveOpLease::take_over, domain::ActiveOpLease::take_over);
    same(
        ActiveOpLease::originating_fence,
        domain::ActiveOpLease::originating_fence,
    );
    same::<fn(&ActiveOpLease, String) -> layer2_core::DeterministicKeyTree>(
        ActiveOpLease::effect_keys,
        domain::ActiveOpLease::effect_keys,
    );
    same(
        MajorOpKind::hard_deadline,
        domain::MajorOpKind::hard_deadline,
    );

    let op: domain::MajorOpKind = MajorOpKind::CreateWorkspace;
    let domain_lease =
        domain::ActiveOpLease::successor(None, "operation".into(), op, "member".into(), 100)
            .unwrap();
    let lease: ActiveOpLease = domain_lease;
    let phase: domain::OpExecPhase = OpExecPhase::Executing;
    assert_eq!(lease.phase, phase);
    assert_eq!(lease.lease_until_ms, 5_100);
    assert_eq!(lease.deadline_at_ms, 180_100);

    let lifecycle: SandboxLifecycle = serde_json::from_value(serde_json::json!({
        "status": "active",
        "op_lease": lease,
    }))
    .unwrap();
    let retained: domain::ActiveOpLease = lifecycle.op_lease.unwrap();
    assert_eq!(retained.op_kind, op);
    assert_eq!(retained.op_fence, 1);
}
