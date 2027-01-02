use cma_operation_runner::fenced_timeout::provision_cold_entry_rules::{
    provision_cold_entry, ColdEntryAction, ColdEntryObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[test]
fn cold_entry_reads_only_executing_provision_and_splits_missing_from_unavailable() {
    use ColdEntryAction::*;
    use ColdEntryObservation::*;
    use MajorOpKind::*;
    use OpExecPhase::*;

    assert_eq!(
        provision_cold_entry::<u64, u64, &str>(Gate(ProvisionSandbox, Executing), 9),
        ReadParentAndWorkspace,
    );
    for (kind, phase, attempt) in [
        (ClaimPreparedSandbox, Executing, 0),
        (PauseSandbox, Executing, 0),
        (ReviveSandbox, FencingRollback, 1),
        (ProvisionSandbox, FencingRollback, 2),
    ] {
        assert_eq!(
            provision_cold_entry::<u64, u64, &str>(Gate(kind, phase), attempt),
            LoseCustody,
        );
    }

    let parent = String::from("parent-row");
    let workspace = String::from("workspace-seed");
    let parent_at = parent.as_ptr();
    let workspace_at = workspace.as_ptr();
    match provision_cold_entry::<String, String, &str>(ParentRead(Ok(Some((parent, workspace)))), 3) {
        Continue(kept_parent, kept_workspace) => {
            assert_eq!(kept_parent.as_ptr(), parent_at);
            assert_eq!(kept_workspace.as_ptr(), workspace_at);
            assert_eq!(kept_parent, "parent-row");
            assert_eq!(kept_workspace, "workspace-seed");
        }
        other => panic!("expected the original pair, got {other:?}"),
    }

    assert_eq!(
        provision_cold_entry::<String, String, &str>(ParentRead(Ok(None)), 4),
        LoseCustody,
    );
    for (attempt, delay) in [(0, 250), (1, 500), (2, 1_000), (3, 2_000), (4, 2_000)] {
        assert_eq!(
            provision_cold_entry::<String, String, _>(ParentRead(Err("unavailable")), attempt),
            RetryAfterMillis(delay),
        );
    }
    assert_eq!(
        provision_cold_entry::<String, String, _>(ParentRead(Err("unavailable")), u32::MAX),
        RetryAfterMillis(2_000),
    );
}
