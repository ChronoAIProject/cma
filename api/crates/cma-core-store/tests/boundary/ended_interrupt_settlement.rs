use cma_core_store::ended_interrupt_settlement::rules::*;

#[test]
fn command_requires_owner_turn_and_permitted_recheck() {
    let exact = CommandEvidence {
        interrupt: true,
        person_owner: true,
        event_cursor: 6,
        turn: 6,
        operation: 7,
    };
    assert!(accepts_current_command(exact));
    for wrong in [
        CommandEvidence {
            event_cursor: 5,
            ..exact
        },
        CommandEvidence {
            event_cursor: 7,
            ..exact
        },
        CommandEvidence {
            person_owner: false,
            ..exact
        },
        CommandEvidence {
            interrupt: false,
            ..exact
        },
    ] {
        assert!(!accepts_current_command(wrong));
    }
    assert!(!accepts_recheck(true, false));
    assert!(accepts_recheck(true, true));
    assert!(accepts_recheck(false, false));
}

#[test]
fn audit_must_bind_every_authority_and_precede_or_equal_the_command() {
    let exact = AuditEvidence {
        dispatch: true,
        agent: true,
        owner: true,
        actor: true,
        source: true,
        credential: true,
        audit_revision: 9,
        command_revision: 9,
        command_kind: true,
        sandbox: true,
    };
    assert!(accepts_audit(exact));
    assert!(accepts_audit(AuditEvidence {
        audit_revision: 8,
        ..exact
    }));
    for wrong in [
        AuditEvidence {
            audit_revision: 10,
            ..exact
        },
        AuditEvidence {
            dispatch: false,
            ..exact
        },
        AuditEvidence {
            agent: false,
            ..exact
        },
        AuditEvidence {
            owner: false,
            ..exact
        },
        AuditEvidence {
            actor: false,
            ..exact
        },
        AuditEvidence {
            source: false,
            ..exact
        },
        AuditEvidence {
            credential: false,
            ..exact
        },
        AuditEvidence {
            command_kind: false,
            ..exact
        },
        AuditEvidence {
            sandbox: false,
            ..exact
        },
    ] {
        assert!(!accepts_audit(wrong));
    }
}

#[test]
fn target_requires_an_earlier_dispatch_in_the_same_generation() {
    let exact = TargetEvidence {
        same_agent: true,
        terminal_agrees: true,
        dispatch: Some((4, 6)),
        generation: 4,
        operation: 7,
    };
    assert!(accepts_target_response(exact));
    for wrong in [
        TargetEvidence {
            dispatch: None,
            ..exact
        },
        TargetEvidence {
            dispatch: Some((4, 7)),
            ..exact
        },
        TargetEvidence {
            generation: 5,
            ..exact
        },
        TargetEvidence {
            same_agent: false,
            ..exact
        },
        TargetEvidence {
            terminal_agrees: false,
            ..exact
        },
    ] {
        assert!(!accepts_target_response(wrong));
    }
}

#[test]
fn revision_stops_at_the_last_representable_successor() {
    assert_eq!(next_revision(0), Some(1));
    assert_eq!(next_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_revision(u64::MAX), None);
}
