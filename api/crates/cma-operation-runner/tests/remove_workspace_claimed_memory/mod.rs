use cma_operation_runner::fenced_timeout::remove_workspace_claimed_memory::*;
use cma_operation_runner::fenced_timeout::workspace_removal_terminal::MemoryRemovalRoster;
use cma_operation_runner::removal::RemovalChildScope;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn evidence_mode_preserves_roster_refusals() {
    use MemoryRemovalRoster::{Conflict, Corrupt, Matched};
    use RemovalEvidenceMode::{ConfirmTerminal, ValidateDeleted};
    use RemovalEvidenceRead::{AllVictims, DeletedAgents, Drift};

    for mode in [ConfirmTerminal, ValidateDeleted] {
        assert_eq!(
            removal_evidence_read(Corrupt, mode),
            RemovalEvidenceRead::Corrupt
        );
        assert_eq!(removal_evidence_read(Conflict, mode), Drift);
    }
    assert_eq!(removal_evidence_read(Matched, ConfirmTerminal), AllVictims);
    assert_eq!(
        removal_evidence_read(Matched, ValidateDeleted),
        DeletedAgents
    );
}

#[test]
fn terminal_answer_requires_completed_evidence() {
    assert!(removal_terminal_answer::<&str>(Ok(true)));
    assert!(!removal_terminal_answer::<&str>(Ok(false)));
    assert!(!removal_terminal_answer(Err("locked lineage is corrupt")));
}

#[test]
fn roster_member_requires_the_original_workspace() {
    assert!(removal_roster_member("wks_é", "wks_é"));
    assert!(!removal_roster_member("wks_é", "wks_e"));
    assert!(!removal_roster_member("wks_é", "wks_é2"));
    assert!(!removal_roster_member("wks_é", ""));
}

#[test]
fn active_child_action_checks_scope_before_status() {
    use ActiveRemovalChildAction::{Conflict, Delete, Skip, Stop};
    use AgentStatus::*;

    let workspace = RemovalChildScope {
        workspace_id: "wks_original",
        sandbox_id: "sb_original",
        owner: "original-owner",
    };
    for (status, expected) in [
        (Starting, Stop),
        (Ready, Stop),
        (Working, Stop),
        (WaitingApproval, Stop),
        (Paused, Stop),
        (Stopping, Skip),
        (Stopped, Delete),
        (Restarting, Skip),
        (Deleting, Skip),
        (Failed, Delete),
        (Deleted, Skip),
    ] {
        assert_eq!(
            active_removal_child_action(workspace, workspace, status),
            expected
        );
        for foreign in [
            RemovalChildScope {
                workspace_id: "wks_other",
                ..workspace
            },
            RemovalChildScope {
                sandbox_id: "sb_other",
                ..workspace
            },
            RemovalChildScope {
                owner: "other-owner",
                ..workspace
            },
        ] {
            assert_eq!(
                active_removal_child_action(workspace, foreign, status),
                Conflict
            );
        }
    }
}
