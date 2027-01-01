use cma_pools::runtime_activity_lease_policy::{
    runtime_activity_lease_kind_allowed, valid_runtime_activity_lease,
    valid_runtime_activity_lease_bounds, ActivityLeaseSubject,
};
use cma_sandbox_domain::lease::MajorOpKind;

#[test]
fn runtime_activity_lease_matches_the_record_subject_and_bounds() {
    use ActivityLeaseSubject::{Agent, Sandbox, Workspace};
    use MajorOpKind::*;

    for (kind, sandbox, agent, workspace) in [
        (ClaimPreparedSandbox, true, false, false),
        (ProvisionSandbox, true, false, false),
        (CreateWorkspace, false, false, true),
        (RemoveWorkspace, false, false, true),
        (StartAgent, false, true, false),
        (Turn, false, true, false),
        (StopAgent, false, true, false),
        (RestartAgent, false, true, false),
        (DeleteAgent, false, true, false),
        (PauseSandbox, true, true, false),
        (ReviveSandbox, true, true, false),
        (UpdateSandboxImage, true, true, false),
        (RetireSandbox, true, false, false),
    ] {
        assert_eq!(runtime_activity_lease_kind_allowed(Sandbox, kind), sandbox);
        assert_eq!(runtime_activity_lease_kind_allowed(Agent, kind), agent);
        assert_eq!(
            runtime_activity_lease_kind_allowed(Workspace, kind),
            workspace
        );
    }

    assert!(valid_runtime_activity_lease_bounds(1, 1, 0, 0));
    assert!(valid_runtime_activity_lease_bounds(2, 1, 0, 0));
    assert!(valid_runtime_activity_lease_bounds(
        u64::MAX,
        u64::MAX,
        i64::MAX,
        i64::MAX
    ));
    assert!(!valid_runtime_activity_lease_bounds(0, 0, 0, 0));
    assert!(!valid_runtime_activity_lease_bounds(1, 0, 0, 0));
    assert!(!valid_runtime_activity_lease_bounds(1, 2, 0, 0));
    assert!(!valid_runtime_activity_lease_bounds(1, 1, -1, 0));
    assert!(!valid_runtime_activity_lease_bounds(1, 1, 0, -1));
    assert!(valid_runtime_activity_lease(
        Agent,
        ReviveSandbox,
        2,
        1,
        0,
        0
    ));
    assert!(!valid_runtime_activity_lease(
        Workspace,
        ReviveSandbox,
        2,
        1,
        0,
        0
    ));
    assert!(!valid_runtime_activity_lease(
        Agent,
        ReviveSandbox,
        2,
        3,
        0,
        0
    ));
}
