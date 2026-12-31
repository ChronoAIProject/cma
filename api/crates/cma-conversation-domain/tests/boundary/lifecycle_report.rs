use cma_conversation_domain::lifecycle_report::{
    active_publication, agent_status_source, lifecycle_report, turn_is_interruptible,
    ActivePublication, AgentStatusSource, LifecycleReport,
};
use cma_conversation_domain::lifecycle_states::{
    AgentState, LifecycleOperation, OperationPhase, SandboxState,
};

#[test]
fn a_change_reports_one_thing() {
    for bits in 0..16u8 {
        let [quiesced, credential, failed, status] = [8, 4, 2, 1].map(|bit| bits & bit != 0);
        let expected = match bits {
            8..=15 => LifecycleReport::RecoveryQuiesced,
            4..=7 => LifecycleReport::CredentialChanged,
            2..=3 => LifecycleReport::Failed,
            1 => LifecycleReport::StatusChanged,
            _ => LifecycleReport::Nothing,
        };
        assert_eq!(
            lifecycle_report(quiesced, credential, failed, status),
            expected
        );
    }
}

#[test]
fn only_a_recovery_makes_a_sandbox_active() {
    let accepted = [
        (
            SandboxState::Reviving,
            LifecycleOperation::ReviveSandbox,
            OperationPhase::Executing,
            ActivePublication::Revived,
        ),
        (
            SandboxState::Pausing,
            LifecycleOperation::PauseSandbox,
            OperationPhase::FencingRollback,
            ActivePublication::PauseRolledBack,
        ),
        (
            SandboxState::Rotating,
            LifecycleOperation::UpdateSandboxImage,
            OperationPhase::Executing,
            ActivePublication::Rotated,
        ),
    ];
    for (from, _, _, _) in accepted {
        for (_, operation, _, _) in accepted {
            for phase in [OperationPhase::Executing, OperationPhase::FencingRollback] {
                let expected = accepted
                    .iter()
                    .find(|row| (row.0, row.1, row.2) == (from, operation, phase))
                    .map(|row| row.3);
                assert_eq!(active_publication(from, operation, phase), expected);
            }
        }
    }
}

#[test]
fn three_operations_report_their_agents() {
    for (operation, expected) in [
        (
            Some(LifecycleOperation::PauseSandbox),
            AgentStatusSource::Logged,
        ),
        (
            Some(LifecycleOperation::ReviveSandbox),
            AgentStatusSource::Paused,
        ),
        (
            Some(LifecycleOperation::UpdateSandboxImage),
            AgentStatusSource::Paused,
        ),
        (
            Some(LifecycleOperation::Other),
            AgentStatusSource::Unreported,
        ),
        (None, AgentStatusSource::Unreported),
    ] {
        assert_eq!(agent_status_source(operation), expected);
    }
}

#[test]
fn an_interrupt_needs_a_running_turn() {
    let active = SandboxState::Active;
    assert!(turn_is_interruptible(active, AgentState::Working, false));
    assert!(turn_is_interruptible(
        active,
        AgentState::WaitingApproval,
        false
    ));
    assert!(!turn_is_interruptible(active, AgentState::Ready, false));
    assert!(!turn_is_interruptible(active, AgentState::Working, true));
    assert!(!turn_is_interruptible(
        SandboxState::Pausing,
        AgentState::Working,
        false
    ));
}
