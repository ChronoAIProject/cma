use cma_core_store::operation_rules::{
    control_context_rules::ControlSubject, restart_predecessor_rules::*,
};
use cma_sandbox_domain::status::AgentStatus;

const SUBJECT: ControlSubject<'static> = ControlSubject {
    agent: "agent",
    owner: "owner",
    worktree: "worktree",
    workspace: "workspace",
    sandbox: "sandbox",
};
const AGENT: RestartAgent<'static> = RestartAgent {
    subject: SUBJECT,
    status: AgentStatus::Restarting,
    conversation: Some("conversation"),
    revision: 21,
};
const STOP: StopEvidence<'static> = StopEvidence {
    agent: "agent",
    workspace: "workspace",
    sandbox: "sandbox",
    generation: 11,
    home: "home",
    boot: "original",
    operation: "stop",
    fence: 17,
    completed_at: Some(100),
};
const RECEIPT: ConsumedStop<'static> = ConsumedStop {
    operation: "stop",
    reason: Some("owner"),
    subject: SUBJECT,
    revision: 20,
};
const ROW: RestartRecord<'static> = RestartRecord {
    revision: 21,
    conversation: "conversation",
    trimmed: "conversation",
    generation: 11,
    closed: 4,
    restarted: 5,
    close: (None, None),
    evidence: Some(STOP),
    stopped_at: Some(100),
    stop: Some(RECEIPT),
};

#[test]
fn retained_owner_stop_must_precede_the_restart() {
    assert!(times_ordered(Some(7), Some(7)));
    assert!(times_ordered(Some(7), Some(8)));
    assert!(!times_ordered(Some(8), Some(7)));
    assert!(!times_ordered(Some(7), None));
    assert!(!times_ordered(None, Some(7)));
    assert!(stop_consumed(&RECEIPT, &AGENT, 21));
    assert!(!stop_consumed(&RECEIPT, &AGENT, 20));
    for stop in [
        ConsumedStop {
            reason: None,
            ..RECEIPT
        },
        ConsumedStop {
            reason: Some("operator"),
            ..RECEIPT
        },
        ConsumedStop {
            subject: ControlSubject {
                owner: "foreign",
                ..SUBJECT
            },
            ..RECEIPT
        },
        ConsumedStop {
            revision: -1,
            ..RECEIPT
        },
        ConsumedStop {
            revision: 22,
            ..RECEIPT
        },
    ] {
        assert!(!stop_consumed(&stop, &AGENT, 23));
    }
}

#[test]
fn numbered_and_historical_predecessors_use_their_own_witnesses() {
    assert_eq!(consumed_operation(&ROW, &SUBJECT, None), Some("stop"));
    assert_eq!(
        consumed_operation(&RestartRecord { stop: None, ..ROW }, &SUBJECT, None),
        Some("stop")
    );
    for evidence in [
        StopEvidence {
            agent: "foreign",
            ..STOP
        },
        StopEvidence {
            workspace: "foreign",
            ..STOP
        },
        StopEvidence {
            sandbox: "foreign",
            ..STOP
        },
        StopEvidence {
            generation: 12,
            ..STOP
        },
        StopEvidence { home: "", ..STOP },
        StopEvidence { boot: "", ..STOP },
        StopEvidence {
            operation: "",
            ..STOP
        },
        StopEvidence {
            operation: "foreign",
            ..STOP
        },
        StopEvidence { fence: 0, ..STOP },
        StopEvidence {
            completed_at: None,
            ..STOP
        },
        StopEvidence {
            completed_at: Some(101),
            ..STOP
        },
    ] {
        let wrong = RestartRecord {
            evidence: Some(evidence),
            ..ROW
        };
        assert_eq!(consumed_operation(&wrong, &SUBJECT, None), None);
    }
    for wrong in [
        RestartRecord {
            stopped_at: None,
            ..ROW
        },
        RestartRecord {
            close: (Some("close"), None),
            ..ROW
        },
        RestartRecord {
            close: (None, Some("digest")),
            ..ROW
        },
    ] {
        assert_eq!(consumed_operation(&wrong, &SUBJECT, None), None);
    }
    let historical = RestartRecord {
        evidence: None,
        close: (Some("close"), Some("digest")),
        ..ROW
    };
    let no_stop = RestartRecord {
        stop: None,
        ..historical
    };
    assert_eq!(
        consumed_operation(&historical, &SUBJECT, Some(("close", "digest"))),
        Some("stop")
    );
    assert_eq!(
        consumed_operation(&no_stop, &SUBJECT, Some(("close", "digest"))),
        None
    );
    assert_eq!(
        consumed_operation(&historical, &SUBJECT, Some(("other", "digest"))),
        None
    );
    assert_eq!(
        consumed_operation(&historical, &SUBJECT, Some(("close", "other"))),
        None
    );
    assert_eq!(consumed_operation(&historical, &SUBJECT, None), None);
}

#[test]
fn present_restart_checks_revision_order_and_standing() {
    use AgentStatus::Starting;
    use RecordStanding::*;
    let higher = RestartAgent {
        revision: 22,
        ..AGENT
    };
    let lower = RestartAgent {
        revision: 20,
        ..AGENT
    };
    let historical = RestartRecord {
        evidence: None,
        ..ROW
    };
    assert_eq!(record_standing(&ROW, &AGENT, "stop", None, None), Present);
    assert_eq!(
        record_standing(&ROW, &higher, "stop", None, None),
        Consistent
    );
    assert_eq!(record_standing(&ROW, &lower, "stop", None, None), Refused);
    assert_eq!(
        record_standing(&historical, &AGENT, "stop", None, None),
        Refused
    );
    assert_eq!(
        record_standing(
            &historical,
            &RestartAgent {
                status: Starting,
                ..AGENT
            },
            "stop",
            None,
            None
        ),
        Consistent
    );
    assert!(later_control(None, 21, "stop"));
    assert!(later_control(Some((22, "new")), 21, "stop"));
    for receipt in [(21, "new"), (-1, "new"), (22, "stop")] {
        assert!(!later_control(Some(receipt), 21, "stop"));
        assert_eq!(
            record_standing(&ROW, &higher, "stop", Some(receipt), None),
            Refused
        );
        assert_eq!(
            record_standing(&ROW, &higher, "stop", None, Some(receipt)),
            Refused
        );
    }
    for record in [
        RestartRecord {
            revision: -1,
            ..ROW
        },
        RestartRecord {
            conversation: "wrong",
            ..ROW
        },
        RestartRecord { trimmed: "", ..ROW },
        RestartRecord {
            generation: 0,
            ..ROW
        },
        RestartRecord {
            closed: 0,
            restarted: 1,
            ..ROW
        },
        RestartRecord {
            closed: u64::MAX,
            restarted: 0,
            ..ROW
        },
        RestartRecord {
            restarted: 6,
            ..ROW
        },
    ] {
        assert_eq!(
            record_standing(&record, &AGENT, "stop", None, None),
            Refused
        );
    }
}
