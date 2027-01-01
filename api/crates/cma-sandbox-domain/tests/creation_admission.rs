use cma_sandbox_domain::creation_admission_rules::{
    creation_admission_allowed, creation_restore_participant, plan_creation_admission,
    CreationAdmissionPlan,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::revive::SandboxReviveCause;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::SandboxModelError;

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "operation".into(), kind, "member".into(), 1_000).unwrap()
}

#[test]
fn capture_and_retained_lease_gate_child_creation() {
    let mut revive = lease(MajorOpKind::ReviveSandbox);
    assert!(creation_admission_allowed(
        SandboxStatus::Active,
        false,
        None
    ));
    assert!(creation_admission_allowed(
        SandboxStatus::Paused,
        false,
        None
    ));
    assert!(!creation_admission_allowed(
        SandboxStatus::Retired,
        false,
        None
    ));
    assert!(!creation_admission_allowed(
        SandboxStatus::Reviving,
        false,
        None
    ));
    assert!(creation_admission_allowed(
        SandboxStatus::Reviving,
        false,
        Some(&revive)
    ));
    assert!(!creation_admission_allowed(
        SandboxStatus::Reviving,
        true,
        Some(&revive)
    ));
    revive.phase = OpExecPhase::FencingRollback;
    assert!(!creation_admission_allowed(
        SandboxStatus::Reviving,
        false,
        Some(&revive)
    ));
    let foreign = lease(MajorOpKind::PauseSandbox);
    assert!(!creation_admission_allowed(
        SandboxStatus::Reviving,
        false,
        Some(&foreign)
    ));
}

#[test]
fn child_plan_keeps_exact_lease_and_refuses_revision_overflow() {
    use SandboxReviveCause::{AgentCreation, AgentMessage, TriggerLaunch, WorkspaceCreation};
    use SandboxStatus::{Active, Paused, Reviving};
    let revive = lease(MajorOpKind::ReviveSandbox);
    let plan = plan_creation_admission;
    let invalid_admission = Err(SandboxModelError::InvalidValue {
        field: "sandbox.creation_admission",
    });
    assert_eq!(
        plan(Active, false, None, AgentCreation, None, 3),
        Ok(CreationAdmissionPlan::Refresh { revision: 4 }),
    );
    assert_eq!(
        plan(Active, false, None, AgentCreation, None, u64::MAX),
        Err(SandboxModelError::InvalidValue {
            field: "sandbox.revision"
        }),
    );
    assert_eq!(
        plan(Active, false, None, AgentMessage, None, u64::MAX),
        invalid_admission
    );
    assert_eq!(
        plan(Active, false, None, AgentCreation, Some(revive.clone()), 3),
        invalid_admission
    );
    assert_eq!(
        plan(Paused, false, None, TriggerLaunch, None, 3),
        invalid_admission
    );
    assert_eq!(
        plan(Paused, false, None, TriggerLaunch, Some(revive.clone()), 3),
        Ok(CreationAdmissionPlan::Revive(revive.clone())),
    );
    assert_eq!(
        plan(
            Reviving,
            false,
            Some(&revive),
            WorkspaceCreation,
            None,
            u64::MAX
        ),
        Ok(CreationAdmissionPlan::Resume),
    );
}

#[test]
fn restoration_excludes_starting_and_stopping_agents() {
    use AgentStatus::*;
    for status in [
        Starting,
        Ready,
        Working,
        WaitingApproval,
        Paused,
        Stopping,
        Stopped,
        Restarting,
        Deleting,
        Failed,
        Deleted,
    ] {
        let published = matches!(status, Ready | Working | WaitingApproval | Paused);
        assert_eq!(creation_restore_participant(true, status, false), published);
        assert!(!creation_restore_participant(false, status, false));
        assert!(!creation_restore_participant(true, status, true));
    }
}
