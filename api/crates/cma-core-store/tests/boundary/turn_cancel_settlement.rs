use cma_core_store::agent_commands::turn_cancel_settlement::{
    require_stopped_agent,
    rules::{
        agent_was_stopped, cutoff_is_retained, interrupted_message_holds, interruption_is_stored,
        pause_ends_turn, paused_message_step, stop_lease_ends, ClaimIdentity, PausedMessage,
        PausedMessageStep, TurnAgent, TurnCutoff,
    },
};
use layer2_core::{
    sandbox::{agent_io::CommandLedgerError, Agent, AgentLogEntry, AgentLogKind},
    SandboxId, SubjectId,
};

use crate::turn_cancel::stop;

const CUTOFF: TurnCutoff<'static> = TurnCutoff {
    agent: "agent",
    turn: 7,
    sequence: 11,
};

#[test]
fn a_pause_ends_only_the_running_turn() {
    assert!(pause_ends_turn(true, CUTOFF, "agent", 10, Some(7)));
    assert!(!pause_ends_turn(false, CUTOFF, "agent", 10, Some(7)));
    assert!(!pause_ends_turn(true, CUTOFF, "another", 10, Some(7)));
    // The cutoff must be a new entry.
    assert!(!pause_ends_turn(true, CUTOFF, "agent", 11, Some(7)));
    assert!(!pause_ends_turn(true, CUTOFF, "agent", 10, Some(8)));
    assert!(!pause_ends_turn(true, CUTOFF, "agent", 10, None));
}

#[test]
fn only_the_agent_that_ran_the_turn_was_stopped() {
    let mut previous = stop().agent;
    previous.conversation.conversation_id = Some("conversation".into());
    let cutoff = AgentLogEntry {
        agent_id: previous.id.clone(),
        seq: 11,
        appended_at: previous.updated_at.clone(),
        kind: AgentLogKind::TurnInterrupted { turn_sequence: 7 },
    };
    let mut stored = previous.clone();
    stored.conversation.active_turn = None;
    stored.conversation.last_seq = 11;
    assert_eq!(require_stopped_agent(&stored, &previous, &cutoff), Ok(()));
    type Change = fn(&mut Agent);
    let changes: [Change; 9] = [
        |agent| agent.owner = SubjectId("another".into()),
        |agent| agent.sandbox_id = SandboxId("another".into()),
        |agent| agent.created_at = "2026-09-05T00:00:01Z".into(),
        |agent| agent.conversation.conversation_id = Some("another".into()),
        |agent| agent.conversation.conversation_id = None,
        |agent| agent.conversation.runtime_generation = Some(5),
        |agent| agent.conversation.runtime_generation = None,
        |agent| agent.conversation.active_turn = Some(12),
        |agent| agent.conversation.last_seq = 10,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut stored = stored.clone();
        change(&mut stored);
        assert_eq!(
            require_stopped_agent(&stored, &previous, &cutoff),
            Err(CommandLedgerError::StaleClaim),
            "{index}"
        );
    }
    let bare = TurnAgent {
        owner: "owner",
        sandbox: "sandbox",
        created_at: "created",
        conversation: None,
        generation: None,
    };
    assert!(agent_was_stopped(bare, bare, false, 11, 11));
    let opened = TurnAgent {
        conversation: Some("conversation"),
        ..bare
    };
    assert!(!agent_was_stopped(opened, bare, false, 11, 11));
}

#[test]
fn an_ended_message_must_hold_this_interruption() {
    let running = PausedMessage {
        ended: false,
        same_interruption: false,
        dispatched_at: Some(10),
    };
    let ended = PausedMessage {
        ended: true,
        same_interruption: true,
        // The place of an ended message is not asked again.
        dispatched_at: Some(11),
    };
    let step = |message| paused_message_step(false, Some(message), 10);
    assert_eq!(
        paused_message_step(false, None, 10),
        PausedMessageStep::Without
    );
    assert_eq!(step(running), PausedMessageStep::Interrupt);
    assert_eq!(step(ended), PausedMessageStep::Confirm);
    for conflict in [
        PausedMessage {
            same_interruption: false,
            ..ended
        },
        PausedMessage {
            dispatched_at: Some(11),
            ..running
        },
        PausedMessage {
            dispatched_at: None,
            ..running
        },
    ] {
        assert_eq!(step(conflict), PausedMessageStep::Conflict);
    }
    for message in [None, Some(running), Some(ended)] {
        assert_eq!(
            paused_message_step(true, message, 10),
            PausedMessageStep::Conflict
        );
    }
}

#[test]
fn a_stop_releases_only_its_own_claim() {
    let claim = ClaimIdentity {
        agent: "agent",
        command: "stop",
        holder: "worker",
        fence: 2,
    };
    assert!(stop_lease_ends(Some(claim), claim));
    assert!(!stop_lease_ends(None, claim));
    for other in [
        ClaimIdentity {
            agent: "another",
            ..claim
        },
        ClaimIdentity {
            command: "another",
            ..claim
        },
        ClaimIdentity {
            holder: "another",
            ..claim
        },
        ClaimIdentity { fence: 3, ..claim },
    ] {
        assert!(!stop_lease_ends(Some(other), claim));
    }
}

#[test]
fn an_outcome_needs_its_interrupted_message() {
    assert!(interrupted_message_holds(true, true, Some(4), Some(4)));
    assert!(!interrupted_message_holds(false, true, Some(4), Some(4)));
    assert!(!interrupted_message_holds(true, false, Some(4), Some(4)));
    assert!(!interrupted_message_holds(true, true, Some(5), Some(4)));
    assert!(!interrupted_message_holds(true, true, None, Some(4)));
    assert!(!interrupted_message_holds(true, true, Some(4), None));
    assert!(!interrupted_message_holds(true, true, None, None));
}

#[test]
fn a_cutoff_stays_inside_the_history() {
    assert!(cutoff_is_retained("created", "created", 11, 11));
    assert!(!cutoff_is_retained("created", "created", 10, 11));
    assert!(!cutoff_is_retained("later", "created", 11, 11));
}

#[test]
fn an_interruption_is_settled_from_its_stored_entry() {
    assert!(interruption_is_stored(Some(true)));
    assert!(!interruption_is_stored(Some(false)));
    assert!(!interruption_is_stored(None));
}
