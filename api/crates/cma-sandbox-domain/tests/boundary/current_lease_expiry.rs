use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase, current_lease_expiry};

#[test]
fn current_lease_expiry_preserves_exact_admission() {
    let mut admitted = ActiveOpLease::successor(
        None,
        "original-key".into(),
        MajorOpKind::PauseSandbox,
        "old-member".into(),
        1_000,
    )
    .unwrap();
    admitted.phase = OpExecPhase::FencingRollback;
    let admitted = admitted
        .take_over("new-member".into(), admitted.lease_until_ms)
        .unwrap();
    assert_ne!(admitted.op_fence, admitted.originating_fence());
    for observed in [i64::MIN, 1, admitted.lease_until_ms, i64::MAX] {
        let changed = current_lease_expiry(admitted.clone(), observed);
        let mut expected = admitted.clone();
        expected.lease_until_ms = observed;
        assert_eq!(changed, expected);
    }
}
