use cma_core_store::agent_commands::turn_cancel_settlement::rules::{
    agent_was_stopped, cutoff_is_retained, interrupted_message_holds, interruption_is_stored, pause_ends_turn,
    paused_message_step, stop_lease_ends, ClaimIdentity, PausedMessage, PausedMessageStep, TurnAgent, TurnCutoff,
};
use vstd::prelude::*;

verus! {
    pub fn a_pause_ends_only_the_running_turn(pause: bool, turn: u64, sequence: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = pause_ends_turn(pause, TurnCutoff { agent: "a", turn, sequence }, "a", 9, Some(7));
        let idle = pause_ends_turn(true, TurnCutoff { agent: "a", turn: 7, sequence: 10 }, "a", 9, None);
        let other = pause_ends_turn(true, TurnCutoff { agent: "b", turn: 7, sequence: 10 }, "a", 9, Some(7));
        assert(own == (pause && turn == 7 && sequence > 9) && !idle && !other); // checks paused_turn_rule with turn_cancel_settlement_client::a_pause_ends_only_the_running_turn in turn_cancel_settlement::a_pause_ends_only_the_running_turn
    }

    pub fn only_the_agent_that_ran_the_turn_was_stopped(generation: u64, in_turn: bool, last_seq: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let previous = TurnAgent { owner: "a", sandbox: "a", created_at: "a", conversation: Some("a"), generation: Some(3) };
        let own = agent_was_stopped(TurnAgent { owner: "a", sandbox: "a", created_at: "a", conversation: Some("a"), generation: Some(generation) }, previous, in_turn, last_seq, 9);
        let owner = agent_was_stopped(TurnAgent { owner: "b", sandbox: "a", created_at: "a", conversation: Some("a"), generation: Some(3) }, previous, false, 9, 9);
        let sandbox = agent_was_stopped(TurnAgent { owner: "a", sandbox: "b", created_at: "a", conversation: Some("a"), generation: Some(3) }, previous, false, 9, 9);
        let created = agent_was_stopped(TurnAgent { owner: "a", sandbox: "a", created_at: "b", conversation: Some("a"), generation: Some(3) }, previous, false, 9, 9);
        let conversation = agent_was_stopped(TurnAgent { owner: "a", sandbox: "a", created_at: "a", conversation: Some("b"), generation: Some(3) }, previous, false, 9, 9);
        let closed = agent_was_stopped(TurnAgent { owner: "a", sandbox: "a", created_at: "a", conversation: None, generation: Some(3) }, previous, false, 9, 9);
        let released = agent_was_stopped(TurnAgent { owner: "a", sandbox: "a", created_at: "a", conversation: Some("a"), generation: None }, previous, false, 9, 9);
        assert(own == (generation == 3 && !in_turn && last_seq >= 9) && !owner && !sandbox && !created && !conversation && !closed && !released); // checks stopped_agent_rule with turn_cancel_settlement_client::only_the_agent_that_ran_the_turn_was_stopped in turn_cancel_settlement::only_the_agent_that_ran_the_turn_was_stopped
    }

    pub fn an_ended_message_must_hold_this_interruption(same_interruption: bool, sequence: u64) {
        let without = paused_message_step(false, None, 9);
        let ended = paused_message_step(false, Some(PausedMessage { ended: true, same_interruption, dispatched_at: Some(sequence) }), 9);
        let running = paused_message_step(false, Some(PausedMessage { ended: false, same_interruption, dispatched_at: Some(sequence) }), 9);
        let unsent = paused_message_step(false, Some(PausedMessage { ended: false, same_interruption, dispatched_at: None }), 9);
        let several = paused_message_step(true, None, 9);
        assert(without == PausedMessageStep::Without && (ended == PausedMessageStep::Confirm) == same_interruption && (ended == PausedMessageStep::Conflict) == !same_interruption && (running == PausedMessageStep::Interrupt) == (sequence <= 9) && (running == PausedMessageStep::Conflict) == (sequence > 9) && unsent == PausedMessageStep::Conflict && several == PausedMessageStep::Conflict); // checks paused_message_rule with turn_cancel_settlement_client::an_ended_message_must_hold_this_interruption in turn_cancel_settlement::an_ended_message_must_hold_this_interruption
    }

    pub fn a_stop_releases_only_its_own_claim(fence: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let sent_by = ClaimIdentity { agent: "a", command: "a", holder: "a", fence: 3 };
        let own = stop_lease_ends(Some(ClaimIdentity { agent: "a", command: "a", holder: "a", fence }), sent_by);
        let agent = stop_lease_ends(Some(ClaimIdentity { agent: "b", command: "a", holder: "a", fence: 3 }), sent_by);
        let command = stop_lease_ends(Some(ClaimIdentity { agent: "a", command: "b", holder: "a", fence: 3 }), sent_by);
        let holder = stop_lease_ends(Some(ClaimIdentity { agent: "a", command: "a", holder: "b", fence: 3 }), sent_by);
        let free = stop_lease_ends(None, sent_by);
        assert(own == (fence == 3) && !agent && !command && !holder && !free); // checks stop_lease_rule with turn_cancel_settlement_client::a_stop_releases_only_its_own_claim in turn_cancel_settlement::a_stop_releases_only_its_own_claim
    }

    pub fn an_outcome_needs_its_interrupted_message(interrupted: bool, same_outcome: bool, sent_to: u64, generation: u64) {
        let sent = interrupted_message_holds(interrupted, same_outcome, Some(sent_to), Some(generation));
        let unsent = interrupted_message_holds(interrupted, same_outcome, None, Some(generation));
        let unread = interrupted_message_holds(interrupted, same_outcome, None, None);
        assert(sent == (interrupted && same_outcome && sent_to == generation) && !unsent && !unread); // checks interrupted_message_rule with turn_cancel_settlement_client::an_outcome_needs_its_interrupted_message in turn_cancel_settlement::an_outcome_needs_its_interrupted_message
    }

    pub fn a_cutoff_stays_inside_the_history(last_seq: u64, cutoff: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = cutoff_is_retained("a", "a", last_seq, cutoff);
        let recreated = cutoff_is_retained("b", "a", last_seq, cutoff);
        assert(own == (cutoff <= last_seq) && !recreated); // checks retained_cutoff_rule with turn_cancel_settlement_client::a_cutoff_stays_inside_the_history in turn_cancel_settlement::a_cutoff_stays_inside_the_history
    }

    pub fn an_interruption_is_settled_from_its_stored_entry(same: bool) {
        let read = interruption_is_stored(Some(same));
        let absent = interruption_is_stored(None);
        assert(read == same && !absent); // checks stored_interruption_rule with turn_cancel_settlement_client::an_interruption_is_settled_from_its_stored_entry in turn_cancel_settlement::an_interruption_is_settled_from_its_stored_entry
    }
}
