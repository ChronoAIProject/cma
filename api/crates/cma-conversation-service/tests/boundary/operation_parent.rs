#[test]
fn operation_parent_requires_the_original_sandbox_and_owner() {
    use cma_conversation_service::operation_parent::rules::operation_parent_identity;

    assert!(operation_parent_identity("S1", "U1", Some(("S1", "U1"))));
    assert!(!operation_parent_identity("S1", "U1", Some(("S2", "U1"))));
    assert!(!operation_parent_identity("S1", "U1", Some(("S1", "U2"))));
    assert!(!operation_parent_identity("S1", "U1", None));
}

#[test]
fn operation_parent_preserves_admission_order() {
    use cma_conversation_service::operation_parent::rules::{operation_parent, ParentPlan};
    use cma_sandbox_domain::status::SandboxStatus;
    let gate = |status, checkpoint, claim, operation| {
        operation_parent::<u8, u16, u32>(status, checkpoint, claim, operation)
    };
    assert!(gate(SandboxStatus::Pausing, Some(&1), Some(&2), None) == ParentPlan::Checkpoint);
    assert!(gate(SandboxStatus::Pausing, None, Some(&2), Some(&3)) == ParentPlan::Conflict);
    assert!(gate(SandboxStatus::Active, None, Some(&2), None) == ParentPlan::Enter);
    assert!(gate(SandboxStatus::Paused, None, None, None) == ParentPlan::Queue);
    assert!(gate(SandboxStatus::Paused, None, Some(&2), None) == ParentPlan::Conflict);
    for changing in [
        SandboxStatus::Pausing,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
    ] {
        assert!(gate(changing, None, None, None) == ParentPlan::Corrupt);
        assert!(gate(changing, None, None, Some(&3)) == ParentPlan::Queue);
        assert!(gate(changing, None, Some(&2), None) == ParentPlan::Conflict);
    }
    for blocked in [
        SandboxStatus::Retired,
        SandboxStatus::Retiring,
        SandboxStatus::Provisioning,
        SandboxStatus::Failed,
    ] {
        assert!(gate(blocked, None, None, Some(&3)) == ParentPlan::Conflict);
    }
}
