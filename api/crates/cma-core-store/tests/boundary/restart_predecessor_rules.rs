use cma_core_store::operation_rules::{
    control_context_rules::ControlIdentity, restart_pin_rules::PredecessorStanding,
    restart_predecessor_rules::*,
};
use cma_operation_runner::fenced_timeout::restart_custody_rules::{
    RestartAcceptance, RestartRuntime, RestartSource,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

const AGENT: ControlIdentity<'static> = ControlIdentity {
    agent: "agent",
    owner: "owner",
    worktree: "worktree",
    workspace: "workspace",
    sandbox: "sandbox",
};
const RUNTIME: RestartRuntime<'static> = RestartRuntime {
    sandbox: "sandbox",
    generation: 11,
    home: "home",
    boot: "original",
};
const STOP: RetainedStop<'static> = RetainedStop {
    agent: "agent",
    workspace: "workspace",
    runtime: RUNTIME,
    operation: "stop",
    fence: 17,
    completed_at: "completed",
};
const ROW: PredecessorRow<'static> = PredecessorRow {
    revision: 21,
    conversation: "conversation",
    trimmed_conversation: "conversation",
    generation: 11,
    closed_incarnation: 4,
    restart_incarnation: 5,
    numbered: true,
};
const NO_CLOSE: PredecessorClose<'static> = PredecessorClose {
    operation: None,
    digest: None,
};
const RETAINED: ActivePredecessor<'static> = ActivePredecessor {
    row: ROW,
    close: NO_CLOSE,
    evidence: Some(STOP),
    receipt_operation: Some("stop"),
    stopped_seconds: Some(100),
};
const ACCEPTED: AcceptedPredecessor<'static> = AcceptedPredecessor {
    source: RestartAcceptance {
        agent: "agent",
        worktree: "worktree",
        operation: "restart",
        revision: 21,
        next_incarnation: 5,
        conversation: "conversation",
        predecessor: "stop",
        stop_agent: "agent",
        stop_workspace: "workspace",
        stop_operation: "stop",
        stop_fence: 17,
        stopped_runtime: RUNTIME,
        qualified_runtime: None,
    },
    trimmed_conversation: "conversation",
    completed_at: "completed",
    completed_seconds: Some(100),
    accepted_seconds: Some(100),
};
const CURRENT: RestartSource<'static> = RestartSource {
    agent: "agent",
    workspace: "workspace",
    worktree: "worktree",
    sandbox: "sandbox",
    conversation: Some("conversation"),
    revision: 21,
    generation: Some(4),
    operation: "restart",
    original_fence: 18,
    write_fence: 19,
};

#[test]
fn retained_owner_stop_must_precede_the_restart() {
    let valid = PredecessorReceipt {
        target: AGENT,
        revision: 20,
        owner_stop: true,
    };
    assert!(predecessor_stop(AGENT, 21, 21, None));
    assert!(predecessor_stop(AGENT, 21, 21, Some(valid)));
    for receipt in [
        PredecessorReceipt {
            owner_stop: false,
            ..valid
        },
        PredecessorReceipt {
            revision: -1,
            ..valid
        },
        PredecessorReceipt {
            revision: 21,
            ..valid
        },
        PredecessorReceipt {
            target: ControlIdentity {
                agent: "other",
                ..AGENT
            },
            ..valid
        },
        PredecessorReceipt {
            target: ControlIdentity {
                owner: "other",
                ..AGENT
            },
            ..valid
        },
        PredecessorReceipt {
            target: ControlIdentity {
                worktree: "other",
                ..AGENT
            },
            ..valid
        },
        PredecessorReceipt {
            target: ControlIdentity {
                workspace: "other",
                ..AGENT
            },
            ..valid
        },
        PredecessorReceipt {
            target: ControlIdentity {
                sandbox: "other",
                ..AGENT
            },
            ..valid
        },
    ] {
        assert!(!predecessor_stop(AGENT, 21, 21, Some(receipt)));
    }
    assert!(!predecessor_stop(AGENT, 19, 21, Some(valid)));
}

#[test]
fn numbered_and_historical_predecessors_use_their_own_witnesses() {
    let numbered = |stop, stopped_seconds, completed_seconds| ConsumedStop::Numbered {
        stop,
        stopped_seconds,
        completed_seconds,
    };
    let exact = numbered(STOP, Some(100), Some(100));
    assert_eq!(
        consumed_stop(AGENT, 11, None, NO_CLOSE, exact),
        Some("stop")
    );
    assert_eq!(
        consumed_stop(AGENT, 11, Some("stop"), NO_CLOSE, exact),
        Some("stop")
    );
    for source in [
        numbered(STOP, None, Some(100)),
        numbered(STOP, Some(100), None),
        numbered(STOP, Some(100), Some(101)),
        numbered(
            RetainedStop {
                agent: "foreign",
                ..STOP
            },
            Some(100),
            Some(100),
        ),
        numbered(
            RetainedStop {
                workspace: "foreign",
                ..STOP
            },
            Some(100),
            Some(100),
        ),
        numbered(
            RetainedStop {
                operation: "",
                ..STOP
            },
            Some(100),
            Some(100),
        ),
        numbered(RetainedStop { fence: 0, ..STOP }, Some(100), Some(100)),
    ] {
        assert_eq!(
            consumed_stop(AGENT, 11, Some("stop"), NO_CLOSE, source),
            None
        );
    }
    for runtime in [
        RestartRuntime {
            sandbox: "foreign",
            ..RUNTIME
        },
        RestartRuntime {
            generation: 12,
            ..RUNTIME
        },
        RestartRuntime {
            home: "",
            ..RUNTIME
        },
        RestartRuntime {
            boot: "",
            ..RUNTIME
        },
    ] {
        let wrong = numbered(RetainedStop { runtime, ..STOP }, Some(100), Some(100));
        assert_eq!(consumed_stop(AGENT, 11, None, NO_CLOSE, wrong), None);
    }
    let close = PredecessorClose {
        operation: Some("close"),
        digest: Some("digest"),
    };
    assert_eq!(
        consumed_stop(AGENT, 11, Some("other"), NO_CLOSE, exact),
        None
    );
    assert_eq!(consumed_stop(AGENT, 11, Some("stop"), close, exact), None);
    let historical = ConsumedStop::Historical {
        operation: "close",
        digest: "digest",
    };
    assert_eq!(
        consumed_stop(AGENT, 11, Some("stop"), close, historical),
        Some("stop")
    );
    assert_eq!(consumed_stop(AGENT, 11, None, close, historical), None);
    for wrong in [
        PredecessorClose {
            operation: Some("other"),
            ..close
        },
        PredecessorClose {
            digest: Some("other"),
            ..close
        },
        PredecessorClose {
            operation: None,
            ..close
        },
        PredecessorClose {
            digest: None,
            ..close
        },
    ] {
        assert_eq!(
            consumed_stop(AGENT, 11, Some("stop"), wrong, historical),
            None
        );
    }
}

#[test]
fn present_restart_checks_revision_order_and_standing() {
    use AgentStatus::{Restarting, Starting};
    use PredecessorStanding::*;
    let position = |row, revision, status, stop, delete| {
        predecessor_position(
            row,
            revision,
            Some("conversation"),
            status,
            "stop",
            stop,
            delete,
        )
    };
    assert_eq!(position(ROW, 20, Restarting, None, None), Refused);
    assert_eq!(position(ROW, 21, Restarting, None, None), Present);
    assert_eq!(position(ROW, 22, Restarting, None, None), Consistent);
    let historical = PredecessorRow {
        numbered: false,
        ..ROW
    };
    assert_eq!(position(historical, 21, Starting, None, None), Consistent);
    assert_eq!(position(historical, 21, Restarting, None, None), Refused);
    for wrong in [
        PredecessorRow {
            conversation: "other",
            ..ROW
        },
        PredecessorRow {
            trimmed_conversation: "",
            ..ROW
        },
        PredecessorRow {
            generation: 0,
            ..ROW
        },
        PredecessorRow {
            closed_incarnation: 0,
            ..ROW
        },
        PredecessorRow {
            closed_incarnation: u64::MAX,
            ..ROW
        },
        PredecessorRow {
            restart_incarnation: 6,
            ..ROW
        },
    ] {
        assert_eq!(position(wrong, 21, Restarting, None, None), Refused);
    }
    for receipt in [
        LaterReceipt {
            operation: "later",
            revision: 21,
        },
        LaterReceipt {
            operation: "later",
            revision: -1,
        },
        LaterReceipt {
            operation: "stop",
            revision: 22,
        },
    ] {
        assert_eq!(position(ROW, 22, Restarting, Some(receipt), None), Refused);
        assert_eq!(position(ROW, 22, Restarting, None, Some(receipt)), Refused);
    }
    let later = LaterReceipt {
        operation: "later",
        revision: 22,
    };
    assert_eq!(position(ROW, 22, Restarting, None, Some(later)), Consistent);
}

#[test]
fn acceptance_binds_the_original_numbered_stop() {
    assert!(accepted_predecessor_matches(RETAINED, ACCEPTED));
    for stop in [
        RetainedStop {
            agent: "other",
            ..STOP
        },
        RetainedStop {
            workspace: "other",
            ..STOP
        },
        RetainedStop {
            operation: "other",
            ..STOP
        },
        RetainedStop { fence: 18, ..STOP },
        RetainedStop {
            completed_at: "other",
            ..STOP
        },
        RetainedStop {
            runtime: RestartRuntime {
                sandbox: "other",
                ..RUNTIME
            },
            ..STOP
        },
        RetainedStop {
            runtime: RestartRuntime {
                generation: 12,
                ..RUNTIME
            },
            ..STOP
        },
        RetainedStop {
            runtime: RestartRuntime {
                home: "other",
                ..RUNTIME
            },
            ..STOP
        },
        RetainedStop {
            runtime: RestartRuntime {
                boot: "other",
                ..RUNTIME
            },
            ..STOP
        },
    ] {
        assert!(!accepted_predecessor_matches(
            ActivePredecessor {
                evidence: Some(stop),
                ..RETAINED
            },
            ACCEPTED,
        ));
    }
    for stopped_seconds in [None, Some(99), Some(101)] {
        assert!(!accepted_predecessor_matches(
            ActivePredecessor {
                stopped_seconds,
                ..RETAINED
            },
            ACCEPTED,
        ));
    }
    assert!(!accepted_predecessor_matches(
        ActivePredecessor {
            receipt_operation: Some("other"),
            ..RETAINED
        },
        ACCEPTED,
    ));
    assert!(!accepted_predecessor_matches(
        ActivePredecessor {
            evidence: None,
            ..RETAINED
        },
        ACCEPTED,
    ));
}

#[test]
fn current_predecessor_requires_a_current_restart_lease() {
    let valid =
        |status, kind, current| active_predecessor(RETAINED, status, kind, current, ACCEPTED);
    assert!(valid(
        AgentStatus::Restarting,
        MajorOpKind::RestartAgent,
        CURRENT
    ));
    assert!(!valid(
        AgentStatus::Starting,
        MajorOpKind::RestartAgent,
        CURRENT
    ));
    assert!(!valid(
        AgentStatus::Restarting,
        MajorOpKind::DeleteAgent,
        CURRENT
    ));
    for wrong in [
        RestartSource {
            operation: "other",
            ..CURRENT
        },
        RestartSource {
            write_fence: 17,
            ..CURRENT
        },
        RestartSource {
            generation: Some(u64::MAX),
            ..CURRENT
        },
        RestartSource {
            conversation: None,
            ..CURRENT
        },
    ] {
        assert!(!valid(
            AgentStatus::Restarting,
            MajorOpKind::RestartAgent,
            wrong
        ));
    }
}
