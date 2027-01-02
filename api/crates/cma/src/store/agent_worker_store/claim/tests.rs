use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[test]
fn recovered_startup_first_assignment_preserves_admitted_custody() {
    let predecessor = ActiveOpLease::successor(
        None,
        "original-start".into(),
        MajorOpKind::StartAgent,
        "original-member".into(),
        0,
    )
    .unwrap();
    let mut admitted = ActiveOpLease::successor(
        Some(&predecessor),
        "recovered-start".into(),
        MajorOpKind::StartAgent,
        agents::STARTUP_UNCLAIMED.into(),
        5_000,
    )
    .unwrap();
    admitted.lease_until_ms = 0;
    let claimed =
        claimed_startup_lease(admitted.clone(), ClaimCustody::First, "next-member", 6_000).unwrap();
    assert_eq!(claimed.op_fence, 2);
    assert_eq!(claimed.originating_fence(), admitted.originating_fence());
    assert_eq!(claimed.op_id, admitted.op_id);
    assert_eq!(claimed.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(claimed.owner_member, "next-member");
    assert_eq!(claimed.lease_until_ms, 11_000);
}
