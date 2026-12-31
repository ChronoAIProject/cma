use super::lifecycle::{ActiveOpLease, MajorOpKind};
use serde_json::to_value;

#[test]
fn sandbox_hydrates_the_followup_digest_without_duplication_or_partial_mutation() {
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    let before = to_value(&sandbox).unwrap();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    sandbox
        .hydrate_pending_followup_update(Some(target.clone()))
        .unwrap();
    assert_eq!(sandbox.pending_followup_update(), Some(target.as_str()));
    assert_eq!(to_value(&sandbox).unwrap(), before);
    assert!(sandbox
        .hydrate_pending_followup_update(Some("registry.example/runtime:latest".into()))
        .is_err());
    assert_eq!(sandbox.pending_followup_update(), Some(target.as_str()));
    sandbox.hydrate_pending_followup_update(None).unwrap();
    assert!(sandbox.pending_followup_update().is_none());
}

#[test]
fn sandbox_lease_read_preserves_the_original_operation_id_after_takeover() {
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    let embedded = to_value(&sandbox).unwrap();
    let admitted = ActiveOpLease::successor(
        None,
        "operation-7".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        20_000,
    )
    .unwrap();
    let claimed = admitted.take_over("member-b".into(), 25_000).unwrap();
    sandbox.hydrate_operation_lease(Some(claimed.clone()));
    assert_eq!(sandbox.operation_lease(), Some(&claimed));
    assert_eq!(sandbox.operation_lease().unwrap().op_id, admitted.op_id);
    assert_eq!(
        sandbox.operation_lease().unwrap().originating_fence(),
        admitted.op_fence
    );
    assert_eq!(to_value(&sandbox).unwrap(), embedded);
}
