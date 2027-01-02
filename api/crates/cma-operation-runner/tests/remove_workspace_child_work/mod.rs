use cma_operation_runner::fenced_timeout::remove_workspace_child_work::{
    RemovalSkillStatus, claimed_removal_child_work_settled,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

#[test]
fn claimed_child_work_requires_settled_operation_cleanup_and_skill() {
    let lease = ActiveOpLease::successor(
        None,
        "fixture-delete".into(),
        MajorOpKind::DeleteAgent,
        "fixture-worker".into(),
        0,
    )
    .unwrap();

    for last in [
        None,
        Some(RemovalSkillStatus::Installed),
        Some(RemovalSkillStatus::Failed),
    ] {
        assert!(claimed_removal_child_work_settled(None, 0, None, last));
        assert!(!claimed_removal_child_work_settled(
            Some(&lease),
            0,
            None,
            last
        ));
        assert!(!claimed_removal_child_work_settled(None, 1, None, last));
        assert!(!claimed_removal_child_work_settled(None, 0, Some(""), last));
    }
    assert!(!claimed_removal_child_work_settled(
        None,
        0,
        None,
        Some(RemovalSkillStatus::Pending)
    ));
}
