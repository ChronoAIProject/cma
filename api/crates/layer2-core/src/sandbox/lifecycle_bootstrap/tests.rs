use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{SandboxOrigin, SandboxStatus};
use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::lifecycle_test_support::sandbox;
use crate::sandbox::store::WorkspaceAdmissionKind;

#[test]
fn profile_bootstrap_requires_the_exact_executing_create() {
    let mut parent = sandbox();
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: "original-launch".into(),
    };
    parent.status = SandboxStatus::Provisioning;
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));

    let create_id = format!("create:{}", parent.id);
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::ClaimPreparedSandbox,
    ] {
        let lease = ActiveOpLease::successor(None, create_id.clone(), kind, "member".into(), 0)
            .unwrap();
        parent.hydrate_operation_lease(Some(lease));
        assert!(parent.accepts_lifecycle_bootstrap("original-launch"));
        assert!(WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));
        assert!(!parent.accepts_lifecycle_bootstrap("another-launch"));
        assert!(!parent.accepts_lifecycle_bootstrap(&create_id));
    }
    let executing = parent.operation_lease().unwrap().clone();
    parent.status = SandboxStatus::Active;
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));
    parent.status = SandboxStatus::Provisioning;

    let mut unrelated = executing.clone();
    unrelated.op_id = "create:another-sandbox".into();
    parent.hydrate_operation_lease(Some(unrelated));
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    let mut unrelated = executing.clone();
    unrelated.op_kind = MajorOpKind::ReviveSandbox;
    parent.hydrate_operation_lease(Some(unrelated));
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    let mut rollback = executing.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(rollback));
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
    assert!(!WorkspaceAdmissionKind::SandboxProfile.accepts(&parent));

    parent.hydrate_operation_lease(Some(executing));
    parent.origin = SandboxOrigin::Manual;
    assert!(!parent.accepts_lifecycle_bootstrap("original-launch"));
}
