use cma_core_store::agent_commands::ended_interrupt::rules::{
    accepts_proposal, audit_matches, keeps_lease, retirement, retires_command, sole_row,
    stop_target, target_ended, DispatchAuthority, DispatchPosition, Proposal, ResponseState,
    Retirement, RowRefusal, StopCommand, StopTarget, TurnEnd,
};
use cma_core_store::agent_commands::reconciliation_reason::Reason;

#[test]
fn a_changed_proposal_or_turn_is_refused() {
    let accepts = |owned, latest, agent: &u64, logs: &u64| {
        accepts_proposal(
            owned,
            latest,
            7,
            Proposal { agent, logs },
            Proposal {
                agent: &3,
                logs: &5,
            },
            PartialEq::eq,
            PartialEq::eq,
        )
    };
    assert!(accepts(true, Some(7), &3, &5));
    assert!(!accepts(false, Some(7), &3, &5));
    assert!(!accepts(true, None, &3, &5));
    assert!(!accepts(true, Some(6), &3, &5));
    assert!(!accepts(true, Some(8), &3, &5));
    assert!(!accepts(true, Some(7), &4, &5));
    assert!(!accepts(true, Some(7), &3, &6));
}

#[test]
fn one_operation_has_one_command() {
    assert_eq!(sole_row(Some(3), None), Ok(3));
    assert_eq!(sole_row(None::<u64>, None), Err(RowRefusal::Conflict));
    assert_eq!(sole_row(None, Some(4)), Err(RowRefusal::Conflict));
    assert_eq!(sole_row(Some(3), Some(4)), Err(RowRefusal::Corrupt));
}

#[test]
fn only_the_owners_stop_inside_its_turn_retires() {
    let stop = StopCommand {
        interrupt: true,
        person: Some("owner"),
        event_cursor: 7,
        blocked: false,
        recheck: None,
    };
    let retires = |command| retires_command(command, "owner", 7, 9);
    assert!(retires(stop));
    assert!(retires(StopCommand {
        event_cursor: 8,
        ..stop
    }));
    for refused in [
        StopCommand {
            interrupt: false,
            ..stop
        },
        StopCommand {
            person: Some("other"),
            ..stop
        },
        StopCommand {
            person: None,
            ..stop
        },
        StopCommand {
            event_cursor: 6,
            ..stop
        },
        StopCommand {
            event_cursor: 9,
            ..stop
        },
        StopCommand {
            blocked: true,
            ..stop
        },
        StopCommand {
            blocked: true,
            recheck: Some(Reason::StopResponseRuntimeReplaced),
            ..stop
        },
    ] {
        assert!(!retires(refused));
    }
    for recheck in [None, Some(Reason::StopResponseRuntimeReplaced)] {
        assert!(retires(StopCommand { recheck, ..stop }));
    }
    assert!(retires(StopCommand {
        blocked: true,
        recheck: Some(Reason::StopResponseTurnChanged),
        ..stop
    }));
}

fn authority() -> DispatchAuthority<u64> {
    DispatchAuthority {
        dispatch: Some(1),
        agent: 2,
        owner: 3,
        actor: 4,
        source: 5,
        credential: 6,
        kind: 7,
        sandbox: Some(8),
        revision: 10,
    }
}

#[test]
fn every_audited_identity_must_match() {
    type Change = fn(&mut DispatchAuthority<u64>);
    let matches = |audit: &DispatchAuthority<u64>| audit_matches(audit, &authority(), u64::eq);
    assert!(matches(&authority()));
    let mut earlier = authority();
    earlier.revision = 9;
    assert!(matches(&earlier));
    let changes: [Change; 11] = [
        |audit| audit.dispatch = Some(20),
        |audit| audit.dispatch = None,
        |audit| audit.agent = 20,
        |audit| audit.owner = 20,
        |audit| audit.actor = 20,
        |audit| audit.source = 20,
        |audit| audit.credential = 20,
        |audit| audit.kind = 20,
        |audit| audit.sandbox = Some(20),
        |audit| audit.sandbox = None,
        |audit| audit.revision = 11,
    ];
    for (field, change) in changes.iter().enumerate() {
        let mut audit = authority();
        change(&mut audit);
        assert!(!matches(&audit), "changed field {field}");
    }
    for absent in [
        DispatchAuthority {
            dispatch: None,
            ..authority()
        },
        DispatchAuthority {
            sandbox: None,
            ..authority()
        },
    ] {
        assert!(!audit_matches(&absent, &absent, u64::eq));
    }
}

#[test]
fn a_retained_target_needs_its_checked_receipt() {
    assert_eq!(stop_target(Some(3), None::<u64>), StopTarget::Guarded(3));
    assert_eq!(stop_target(Some(3), Some(4)), StopTarget::Guarded(3));
    assert_eq!(stop_target(None::<u64>, Some(4)), StopTarget::Unproven);
    assert_eq!(
        stop_target(None::<u64>, None::<u64>),
        StopTarget::Untargeted
    );
}

#[test]
fn the_target_agrees_with_its_ended_turn() {
    let operation = DispatchPosition {
        generation: 2,
        sequence: 9,
    };
    let at = |generation, sequence| {
        Some(DispatchPosition {
            generation,
            sequence,
        })
    };
    let ended = |agent, end, response, dispatch| {
        target_ended("created", agent, end, response, dispatch, operation)
    };
    for (end, response, agrees) in [
        (TurnEnd::Completed, ResponseState::Queued, true),
        (TurnEnd::Completed, ResponseState::InProgress, true),
        (TurnEnd::Completed, ResponseState::WaitingAction, true),
        (TurnEnd::Completed, ResponseState::Completed, true),
        (TurnEnd::Completed, ResponseState::Failed, false),
        (TurnEnd::Completed, ResponseState::Cancelled, false),
        (TurnEnd::Failed, ResponseState::Queued, true),
        (TurnEnd::Failed, ResponseState::InProgress, true),
        (TurnEnd::Failed, ResponseState::WaitingAction, true),
        (TurnEnd::Failed, ResponseState::Completed, false),
        (TurnEnd::Failed, ResponseState::Failed, true),
        (TurnEnd::Failed, ResponseState::Cancelled, false),
        (TurnEnd::Other, ResponseState::Queued, false),
        (TurnEnd::Other, ResponseState::Completed, false),
        (TurnEnd::Other, ResponseState::Failed, false),
    ] {
        assert_eq!(
            ended("created", end, response, at(2, 8)),
            agrees,
            "{end:?} {response:?}"
        );
    }
    let completed = |agent, dispatch| {
        ended(
            agent,
            TurnEnd::Completed,
            ResponseState::Completed,
            dispatch,
        )
    };
    assert!(!completed("recreated", at(2, 8)));
    assert!(!completed("created", None));
    assert!(!completed("created", at(1, 8)));
    assert!(!completed("created", at(3, 8)));
    assert!(!completed("created", at(2, 9)));
    assert!(!completed("created", at(2, 10)));
}

#[test]
fn a_newer_or_released_lane_claim_is_kept() {
    assert!(keeps_lease(None::<&u64>, None, PartialEq::eq));
    assert!(keeps_lease(Some(&4), Some(&4), PartialEq::eq));
    assert!(!keeps_lease(Some(&5), Some(&4), PartialEq::eq));
    assert!(!keeps_lease(None, Some(&4), PartialEq::eq));
    assert!(!keeps_lease(Some(&4), None, PartialEq::eq));
}

#[test]
fn settlement_advances_once_and_releases_both_leases() {
    assert_eq!(
        retirement::<_, u64>(7, "ended"),
        Some(Retirement {
            expected_revision: 7,
            revision: 8,
            failed_at: "ended",
            command_lease: None,
            lane_lease: None,
        })
    );
    assert_eq!(retirement::<_, u64>(u64::MAX, "ended"), None);
}
