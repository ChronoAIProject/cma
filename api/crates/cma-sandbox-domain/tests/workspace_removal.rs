//! Which stored operation removes a Workspace, and what the removal asks of its Agents.
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, RemovalIdentity};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use cma_sandbox_domain::workspace::removal::{
    decimal_number, removal_admitted, removal_child_action, removal_operation,
};

#[test]
fn a_number_has_only_digits() {
    let max = u64::MAX.to_string();
    for (text, number) in [
        ("0", Some(0)),
        ("042", Some(42)),
        (max.as_str(), Some(u64::MAX)),
        ("18446744073709551616", None),
        ("99999999999999999999999", None),
        ("", None),
        ("+4", None),
        ("-4", None),
        ("4 ", None),
        ("4a", None),
        ("٤", None),
    ] {
        assert_eq!(decimal_number(text.as_bytes()), number, "{text}");
    }
}

/// Whether the removal names a fence, and its number.
fn told(identity: Option<RemovalIdentity>) -> Option<(bool, u64)> {
    identity.map(|identity| match identity {
        RemovalIdentity::Revision(revision) => (false, revision),
        RemovalIdentity::PredecessorFence(fence) => (true, fence),
    })
}

#[test]
fn a_removal_is_named_after_its_workspace() {
    use RemovalIdentity::{PredecessorFence, Revision};
    for (operation, identity) in [
        ("workspace:space:remove:7", Some(Revision(7))),
        ("workspace:space:remove-after:7", Some(PredecessorFence(7))),
        (
            "workspace:space:remove:18446744073709551615",
            Some(Revision(u64::MAX)),
        ),
        ("workspace:space:remove:18446744073709551616", None),
        ("workspace:space:remove:0", None),
        ("workspace:space:remove:07", None),
        ("workspace:space:remove:+7", None),
        ("workspace:space:remove:", None),
        ("workspace:space:remove", None),
        ("workspace:space:remove-after:", None),
        ("workspace:space:remove-after:07", None),
        ("workspace:space:remove:7:8", None),
        ("workspace:space:prepare:7", None),
        ("workspace:space2:remove:7", None),
        ("workspace:other:remove:7", None),
        ("space:remove:7", None),
        ("", None),
    ] {
        assert_eq!(
            told(removal_operation(operation, "space")),
            told(identity),
            "{operation}"
        );
    }
    assert_eq!(
        told(removal_operation("workspace:a:b:remove:7", "a:b")),
        told(Some(Revision(7)))
    );
}

#[test]
fn a_removal_asks_each_agent_for_its_next_step() {
    use AgentStatus::*;
    let agents = [
        Starting,
        Ready,
        Working,
        WaitingApproval,
        Paused,
        Stopping,
        Stopped,
        Restarting,
        Deleting,
        Deleted,
        Failed,
    ];
    let sandboxes = [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ];
    for parent in sandboxes {
        for child in agents {
            let expected = match parent {
                SandboxStatus::Paused if child != Deleted => Some(MajorOpKind::DeleteAgent),
                SandboxStatus::Active if matches!(child, Stopped | Failed) => {
                    Some(MajorOpKind::DeleteAgent)
                }
                SandboxStatus::Active
                    if matches!(child, Starting | Ready | Working | WaitingApproval | Paused) =>
                {
                    Some(MajorOpKind::StopAgent)
                }
                _ => None,
            };
            assert_eq!(
                removal_child_action(parent, child),
                expected,
                "{parent:?} {child:?}"
            );
        }
    }
}

#[test]
fn a_lease_removes_only_its_own_workspace() {
    let lease = |operation: &str, kind| {
        ActiveOpLease::successor(None, operation.into(), kind, "member".into(), 0).unwrap()
    };
    let own = lease("workspace:space:remove:7", MajorOpKind::RemoveWorkspace);
    let admitted = |status, revision, lease: &ActiveOpLease, workspace| {
        removal_admitted(status, revision, lease, workspace)
    };
    assert!(admitted(WorkspaceStatus::Removing, 7, &own, "space"));
    assert!(admitted(WorkspaceStatus::Removing, 8, &own, "space"));
    assert!(!admitted(WorkspaceStatus::Removing, 6, &own, "space"));
    assert!(!admitted(WorkspaceStatus::Removing, 7, &own, "other"));
    for status in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Ready,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        assert!(!admitted(status, 7, &own, "space"));
    }
    let agent = lease("workspace:space:remove:7", MajorOpKind::DeleteAgent);
    assert!(!admitted(WorkspaceStatus::Removing, 7, &agent, "space"));
    // The first fence is 1, so its predecessor would have been 0, which no name can state.
    let first = lease(
        "workspace:space:remove-after:1",
        MajorOpKind::RemoveWorkspace,
    );
    assert!(!admitted(WorkspaceStatus::Removing, 7, &first, "space"));
    let next = ActiveOpLease::successor(
        Some(&own),
        "workspace:space:remove-after:1".into(),
        MajorOpKind::RemoveWorkspace,
        "member".into(),
        0,
    )
    .unwrap();
    assert_eq!(next.op_fence, 2);
    assert!(admitted(WorkspaceStatus::Removing, 1, &next, "space"));
}
