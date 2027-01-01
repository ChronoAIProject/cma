use cma_sandbox_domain::agent_retirement_stop::{retirement_stop_replays, RetirementStopIdentity};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::store::AgentStopReason;

#[test]
fn retirement_stop_requires_exact_retained_authority() {
    let mut lease = ActiveOpLease::successor(
        None,
        "stop".into(),
        MajorOpKind::StopAgent,
        "member".into(),
        1,
    )
    .unwrap();
    let replay = |lease: Option<&ActiveOpLease>, reason: &AgentStopReason, owner, id| {
        retirement_stop_replays(
            reason,
            AgentStatus::Stopping,
            Some(&AgentStopReason::SandboxRetired),
            lease,
            SandboxStatus::Retiring,
            RetirementStopIdentity {
                sandbox_id: "sandbox",
                owner: "owner",
            },
            RetirementStopIdentity {
                sandbox_id: id,
                owner,
            },
        )
    };
    assert!(replay(
        Some(&lease),
        &AgentStopReason::Owner,
        "owner",
        "sandbox"
    ));
    assert!(!replay(
        Some(&lease),
        &AgentStopReason::Owner,
        "other",
        "sandbox"
    ));
    assert!(!replay(
        Some(&lease),
        &AgentStopReason::Owner,
        "owner",
        "other"
    ));
    assert!(!replay(
        Some(&lease),
        &AgentStopReason::Operator,
        "owner",
        "sandbox"
    ));
    assert!(!replay(None, &AgentStopReason::Owner, "owner", "sandbox"));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!replay(
        Some(&lease),
        &AgentStopReason::Owner,
        "owner",
        "sandbox"
    ));
}
