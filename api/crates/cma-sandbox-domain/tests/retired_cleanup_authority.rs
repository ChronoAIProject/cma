use cma_sandbox_domain::agent_retirement_stop::RetirementStopIdentity;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::store::retired_cleanup::{
    check_retired_cleanup_agent, retired_cleanup_parent_observation, RetiredCleanupRefusal,
};

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "op".into(), kind, "member".into(), 1).unwrap()
}

fn subject(owner: &str) -> RetirementStopIdentity<'_> {
    RetirementStopIdentity {
        sandbox_id: "sandbox",
        owner,
    }
}

#[test]
fn child_refusal_precedes_retired_parent_check() {
    let check = |status, held, empty, owner| {
        check_retired_cleanup_agent(status, held, empty, subject(owner), subject("owner"))
    };
    let deleting = lease(MajorOpKind::DeleteAgent);
    let wrong_kind = lease(MajorOpKind::RetireSandbox);
    let mut rollback = deleting.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    for held in [None, Some(&wrong_kind), Some(&rollback)] {
        assert_eq!(
            check(AgentStatus::Deleting, held, false, "other"),
            Err(RetiredCleanupRefusal::AgentState)
        );
    }
    assert_eq!(
        check(AgentStatus::Stopped, Some(&deleting), false, "other"),
        Err(RetiredCleanupRefusal::AgentState)
    );
    assert_eq!(
        check(AgentStatus::Deleting, Some(&deleting), false, "other"),
        Err(RetiredCleanupRefusal::QueuedInput)
    );
    assert_eq!(
        check(AgentStatus::Deleting, Some(&deleting), true, "other"),
        Err(RetiredCleanupRefusal::LineageMismatch)
    );
    assert_eq!(
        check(AgentStatus::Deleting, Some(&deleting), true, "owner"),
        Ok(())
    );
}

#[test]
fn parent_requires_terminal_retirement_evidence() {
    let check = retired_cleanup_parent_observation;
    let retiring = lease(MajorOpKind::RetireSandbox);
    let deleting = lease(MajorOpKind::DeleteAgent);
    for held in [None, Some(&retiring)] {
        assert!(check(
            SandboxStatus::Retired,
            true,
            false,
            false,
            false,
            held
        ));
        assert!(!check(
            SandboxStatus::Retiring,
            true,
            false,
            false,
            false,
            held
        ));
        assert!(!check(
            SandboxStatus::Retired,
            false,
            false,
            false,
            false,
            held
        ));
        assert!(!check(
            SandboxStatus::Retired,
            true,
            true,
            false,
            false,
            held
        ));
        assert!(!check(
            SandboxStatus::Retired,
            true,
            false,
            true,
            false,
            held
        ));
        assert!(!check(
            SandboxStatus::Retired,
            true,
            false,
            false,
            true,
            held
        ));
    }
    assert!(!check(
        SandboxStatus::Retired,
        true,
        false,
        false,
        false,
        Some(&deleting)
    ));
}
