use cma_conversation_domain::reopen_guard::{
    reopen_agent_allowed, reopen_generation, reopen_parent_allowed, reopen_work_held,
    valid_reopen_digest, ReopenAgent, ReopenAuthority, ReopenDelivery, ReopenExpiry, ReopenLease,
    ReopenParent, ReopenReservation, ReopenRestart,
};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::OpExecPhase;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn agent() -> ReopenAgent<'static> {
    ReopenAgent {
        id: "agent",
        sandbox: "box",
        owner: "person",
        status: AgentStatus::Paused,
        leased: false,
        operation_fence: 4,
        stop_requested: false,
        active_turn: None,
        delivery: None,
        conversation: Some("talk"),
        generation: Some(6),
    }
}

fn authority() -> ReopenAuthority<'static> {
    ReopenAuthority {
        sandbox: "box",
        owner: "person",
        operation_fence: 4,
        conversation: "talk",
        generation: 7,
        restart: None,
    }
}

#[test]
fn a_restart_reopens_only_with_its_exact_lease() {
    assert!(valid_reopen_digest(DIGEST));
    assert!(!valid_reopen_digest(&DIGEST[1..]));
    assert!(!valid_reopen_digest(&DIGEST.to_uppercase()));

    let restart = ReopenRestart {
        agent: "agent",
        lease_held: true,
        kind: MajorOpKind::RestartAgent,
        phase: OpExecPhase::Executing,
        operation: "op",
        lease_operation: "op",
        open_operation: "open",
        lease_open_operation: "open",
        request_sha256: DIGEST,
    };
    let restarting = ReopenAgent {
        status: AgentStatus::Restarting,
        leased: true,
        ..agent()
    };
    let with = |restart| ReopenAuthority {
        restart: Some(restart),
        ..authority()
    };
    assert!(reopen_work_held(restarting, with(restart)));
    assert!(reopen_agent_allowed(restarting, with(restart)));
    for changed in [
        ReopenRestart {
            agent: "other",
            ..restart
        },
        ReopenRestart {
            lease_held: false,
            ..restart
        },
        ReopenRestart {
            kind: MajorOpKind::StopAgent,
            ..restart
        },
        ReopenRestart {
            phase: OpExecPhase::FencingRollback,
            ..restart
        },
        ReopenRestart {
            operation: "other",
            ..restart
        },
        ReopenRestart {
            open_operation: "other",
            ..restart
        },
        ReopenRestart {
            request_sha256: "",
            ..restart
        },
    ] {
        assert!(!reopen_work_held(restarting, with(changed)));
    }
    let skipped = ReopenAuthority {
        generation: 8,
        ..with(restart)
    };
    assert!(!reopen_work_held(restarting, skipped));
    assert!(!reopen_work_held(agent(), with(restart)));
}

#[test]
fn a_paused_agent_reopens_with_its_own_conversation() {
    assert!(reopen_agent_allowed(agent(), authority()));
    for changed in [
        ReopenAgent {
            sandbox: "other",
            ..agent()
        },
        ReopenAgent {
            owner: "other",
            ..agent()
        },
        ReopenAgent {
            status: AgentStatus::Ready,
            ..agent()
        },
        ReopenAgent {
            leased: true,
            ..agent()
        },
        ReopenAgent {
            operation_fence: 5,
            ..agent()
        },
        ReopenAgent {
            stop_requested: true,
            ..agent()
        },
        ReopenAgent {
            active_turn: Some(3),
            ..agent()
        },
        ReopenAgent {
            delivery: Some(ReopenDelivery::DispatchFenced),
            ..agent()
        },
        ReopenAgent {
            delivery: Some(ReopenDelivery::RecoveryRequired),
            ..agent()
        },
        ReopenAgent {
            conversation: None,
            ..agent()
        },
        ReopenAgent {
            conversation: Some("other"),
            ..agent()
        },
        ReopenAgent {
            generation: None,
            ..agent()
        },
        ReopenAgent {
            generation: Some(7),
            ..agent()
        },
    ] {
        assert!(!reopen_agent_allowed(changed, authority()));
    }
}

#[test]
fn a_settled_operation_does_not_hold_up_a_reopening() {
    for delivery in [
        ReopenDelivery::WriteConfirmed,
        ReopenDelivery::ExecutionObserved,
        ReopenDelivery::PreWriteFailed,
        ReopenDelivery::RuntimeLost,
    ] {
        let settled = ReopenAgent {
            delivery: Some(delivery),
            ..agent()
        };
        assert!(reopen_agent_allowed(settled, authority()), "{delivery:?}");
    }
}

fn revive() -> ReopenLease<'static> {
    ReopenLease {
        operation: "revive",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
        lease_until_ms: 100,
        deadline_at_ms: 200,
    }
}

fn parent() -> ReopenParent<'static> {
    ReopenParent {
        unchanged: true,
        status: SandboxStatus::Reviving,
        lease: Some(revive()),
        runtime_generation: None,
        reservation: Some(ReopenReservation {
            operation: "revive",
            generation: 7,
        }),
    }
}

#[test]
fn a_revive_uses_only_its_own_reservation() {
    assert_eq!(reopen_generation(parent(), revive()), Some(7));
    let published = ReopenParent {
        runtime_generation: Some(8),
        ..parent()
    };
    assert_eq!(reopen_generation(published, revive()), Some(8));
    let foreign = ReopenParent {
        reservation: Some(ReopenReservation {
            operation: "other",
            generation: 7,
        }),
        ..parent()
    };
    assert_eq!(reopen_generation(foreign, revive()), None);
    let rotating = ReopenParent {
        status: SandboxStatus::Rotating,
        ..parent()
    };
    assert_eq!(reopen_generation(rotating, revive()), None);
}

#[test]
fn the_sandbox_must_hold_a_live_reopen_lease() {
    assert!(reopen_parent_allowed(parent(), None, 7, 99));
    assert!(!reopen_parent_allowed(parent(), None, 7, 100));
    assert!(!reopen_parent_allowed(parent(), None, 8, 99));
    for changed in [
        ReopenParent {
            unchanged: false,
            ..parent()
        },
        ReopenParent {
            lease: None,
            ..parent()
        },
        ReopenParent {
            status: SandboxStatus::Active,
            ..parent()
        },
        ReopenParent {
            lease: Some(ReopenLease {
                phase: OpExecPhase::FencingRollback,
                ..revive()
            }),
            ..parent()
        },
        ReopenParent {
            lease: Some(ReopenLease {
                deadline_at_ms: 99,
                ..revive()
            }),
            ..parent()
        },
    ] {
        assert!(!reopen_parent_allowed(changed, None, 7, 99));
    }
    let update = ReopenParent {
        status: SandboxStatus::Rotating,
        lease: Some(ReopenLease {
            kind: MajorOpKind::UpdateSandboxImage,
            ..revive()
        }),
        runtime_generation: Some(7),
        ..parent()
    };
    assert!(reopen_parent_allowed(update, None, 7, 99));

    let active = ReopenParent {
        status: SandboxStatus::Active,
        ..parent()
    };
    let expiry = ReopenExpiry {
        lease_until_ms: 100,
        deadline_at_ms: 200,
    };
    assert!(reopen_parent_allowed(active, Some(expiry), 7, 99));
    assert!(!reopen_parent_allowed(active, Some(expiry), 7, 100));
    assert!(!reopen_parent_allowed(parent(), Some(expiry), 7, 99));
}
