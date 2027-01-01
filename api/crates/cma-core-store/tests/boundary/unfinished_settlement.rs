use cma_core_store::agent_commands::{
    records::UNFINISHED,
    unfinished_settlement::rules::{
        agent_is_settled, budget_names_turn, command_is_inside_cutoff, cutoff_is_valid,
        first_message_was_interrupted, lane_lease_ends, same_number, unfinished_kind,
        AgentIdentity, BudgetedTurn, UnfinishedKind,
    },
};

#[test]
fn a_cutoff_follows_the_stored_history() {
    assert!(cutoff_is_valid(true, 6, 5, true));
    assert!(cutoff_is_valid(true, 5, 5, false));
    // A running turn needs its own interruption after the stored history.
    assert!(!cutoff_is_valid(true, 5, 5, true));
    assert!(!cutoff_is_valid(true, 4, 5, false));
    assert!(!cutoff_is_valid(false, 6, 5, false));
}

#[test]
fn only_the_interrupted_agent_at_its_cutoff_is_settled() {
    let agent = AgentIdentity {
        owner: "owner",
        sandbox: "sandbox",
        created_at: "2026-12-31T00:00:00Z",
    };
    assert!(agent_is_settled(agent, agent, 9, 9, false));
    assert!(!agent_is_settled(agent, agent, 8, 9, false));
    assert!(!agent_is_settled(agent, agent, 10, 9, false));
    assert!(!agent_is_settled(agent, agent, 9, 9, true));
    for other in [
        AgentIdentity {
            owner: "other",
            ..agent
        },
        AgentIdentity {
            sandbox: "other",
            ..agent
        },
        AgentIdentity {
            created_at: "other",
            ..agent
        },
    ] {
        assert!(!agent_is_settled(other, agent, 9, 9, false));
    }
}

#[test]
fn a_later_command_is_outside_the_settlement() {
    assert!(command_is_inside_cutoff(9, None, 9));
    assert!(command_is_inside_cutoff(9, Some(9), 9));
    assert!(!command_is_inside_cutoff(10, None, 9));
    assert!(!command_is_inside_cutoff(10, Some(9), 9));
    assert!(!command_is_inside_cutoff(9, Some(10), 9));
}

#[test]
fn every_unfinished_status_has_one_heading() {
    use UnfinishedKind::{Admitted, PendingStartup, Queued, Running};
    // The settlement reads exactly the statuses of this list.
    assert_eq!(
        UNFINISHED.map(unfinished_kind),
        [
            Some(Admitted),
            Some(PendingStartup),
            Some(Queued),
            Some(Running),
            Some(Running),
            Some(Running)
        ]
    );
    for ended in ["completed", "failed", "interrupted", "", "Queued"] {
        assert_eq!(unfinished_kind(ended), None);
    }
}

#[test]
fn the_first_message_answers_only_for_its_own_turn() {
    assert!(first_message_was_interrupted(Some(3), Some(3), true));
    assert!(!first_message_was_interrupted(Some(3), Some(3), false));
    assert!(!first_message_was_interrupted(Some(4), Some(3), true));
    assert!(!first_message_was_interrupted(Some(3), None, true));
    assert!(!first_message_was_interrupted(None, None, true));
    assert!(!first_message_was_interrupted(None, Some(3), true));
}

#[test]
fn another_commands_lease_stays() {
    assert!(lane_lease_ends(Some("command"), "command"));
    assert!(!lane_lease_ends(Some("other"), "command"));
    assert!(!lane_lease_ends(None, "command"));
}

#[test]
fn a_budget_names_one_exact_turn() {
    let turn = BudgetedTurn {
        owner: "owner",
        agent: "agent",
        turn: Some(3),
        generation: Some(2),
    };
    assert!(budget_names_turn(turn, turn));
    let unbound = BudgetedTurn {
        generation: None,
        ..turn
    };
    assert!(budget_names_turn(unbound, unbound));
    for other in [
        BudgetedTurn {
            owner: "other",
            ..turn
        },
        BudgetedTurn {
            agent: "other",
            ..turn
        },
        BudgetedTurn {
            turn: Some(4),
            ..turn
        },
        BudgetedTurn { turn: None, ..turn },
        BudgetedTurn {
            generation: Some(3),
            ..turn
        },
        unbound,
    ] {
        assert!(!budget_names_turn(other, turn));
    }
}

#[test]
fn an_absent_number_equals_only_an_absent_one() {
    assert!(same_number(Some(4), Some(4)));
    assert!(same_number(None, None));
    assert!(!same_number(Some(4), Some(5)));
    assert!(!same_number(Some(0), None));
    assert!(!same_number(None, Some(0)));
}
