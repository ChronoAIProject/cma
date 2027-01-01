use cma_core_store::agent_commands::unfinished_settlement::rules::{
    agent_is_settled, budget_names_turn, command_is_inside_cutoff, cutoff_is_valid, first_message_was_interrupted,
    lane_lease_ends, same_number, unfinished_kind, AgentIdentity, BudgetedTurn, UnfinishedKind,
};
use vstd::prelude::*;

verus! {
    pub fn a_cutoff_follows_the_stored_history(readable_time: bool, cutoff: u64, in_turn: bool) {
        let valid = cutoff_is_valid(readable_time, cutoff, 5, in_turn);
        assert(valid == (readable_time && cutoff >= 5 && (cutoff != 5 || !in_turn))); // checks settlement_cutoff_rule with unfinished_settlement_client::a_cutoff_follows_the_stored_history in unfinished_settlement::a_cutoff_follows_the_stored_history
    }

    pub fn only_the_interrupted_agent_at_its_cutoff_is_settled(last_seq: u64, in_turn: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let interrupted = AgentIdentity { owner: "a", sandbox: "a", created_at: "a" };
        let same = agent_is_settled(interrupted, interrupted, last_seq, 9, in_turn);
        let owner = agent_is_settled(AgentIdentity { owner: "b", sandbox: "a", created_at: "a" }, interrupted, 9, 9, false);
        let sandbox = agent_is_settled(AgentIdentity { owner: "a", sandbox: "b", created_at: "a" }, interrupted, 9, 9, false);
        let created = agent_is_settled(AgentIdentity { owner: "a", sandbox: "a", created_at: "b" }, interrupted, 9, 9, false);
        assert(same == (last_seq == 9 && !in_turn) && !owner && !sandbox && !created); // checks settled_agent_rule with unfinished_settlement_client::only_the_interrupted_agent_at_its_cutoff_is_settled in unfinished_settlement::only_the_interrupted_agent_at_its_cutoff_is_settled
    }

    pub fn a_later_command_is_outside_the_settlement(admitted: u64, sequence: u64) {
        let waiting = command_is_inside_cutoff(admitted, None, 9);
        let dispatched = command_is_inside_cutoff(admitted, Some(sequence), 9);
        assert(waiting == (admitted <= 9) && dispatched == (admitted <= 9 && sequence <= 9)); // checks command_cutoff_rule with unfinished_settlement_client::a_later_command_is_outside_the_settlement in unfinished_settlement::a_later_command_is_outside_the_settlement
    }

    pub fn every_unfinished_status_has_one_heading() {
        proof {
            reveal_strlit("admitted"); reveal_strlit("pending_startup"); reveal_strlit("queued"); reveal_strlit("in_progress");
            reveal_strlit("running"); reveal_strlit("waiting_action"); reveal_strlit("completed");
            assert("completed"@[0] != "admitted"@[0] && "completed"@[0] != "pending_startup"@[0] && "completed"@[0] != "queued"@[0]);
            assert("completed"@[0] != "in_progress"@[0] && "completed"@[0] != "running"@[0] && "completed"@[0] != "waiting_action"@[0]);
            assert("waiting_action"@[0] != "admitted"@[0] && "waiting_action"@[0] != "pending_startup"@[0] && "waiting_action"@[0] != "queued"@[0]);
            assert("queued"@[0] != "admitted"@[0] && "queued"@[0] != "pending_startup"@[0]);
            assert("pending_startup"@[0] != "admitted"@[0]);
            assert("in_progress"@[0] != "admitted"@[0] && "in_progress"@[0] != "pending_startup"@[0] && "in_progress"@[0] != "queued"@[0]);
        }
        let admitted = unfinished_kind("admitted");
        let pending = unfinished_kind("pending_startup");
        let queued = unfinished_kind("queued");
        let older = unfinished_kind("in_progress");
        let waiting = unfinished_kind("waiting_action");
        let ended = unfinished_kind("completed");
        assert(admitted == Some(UnfinishedKind::Admitted) && pending == Some(UnfinishedKind::PendingStartup) && queued == Some(UnfinishedKind::Queued) && older == Some(UnfinishedKind::Running) && waiting == Some(UnfinishedKind::Running) && ended is None); // checks unfinished_kind_rule with unfinished_settlement_client::every_unfinished_status_has_one_heading in unfinished_settlement::every_unfinished_status_has_one_heading
    }

    pub fn the_first_message_answers_only_for_its_own_turn(turn: u64, failed: bool) {
        let own = first_message_was_interrupted(Some(turn), Some(3), failed);
        let idle = first_message_was_interrupted(None, None, failed);
        let without = first_message_was_interrupted(Some(turn), None, failed);
        assert(own == (turn == 3 && failed) && !idle && !without); // checks first_message_interruption_rule with unfinished_settlement_client::the_first_message_answers_only_for_its_own_turn in unfinished_settlement::the_first_message_answers_only_for_its_own_turn
    }

    pub fn another_commands_lease_stays() {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = lane_lease_ends(Some("a"), "a");
        let other = lane_lease_ends(Some("b"), "a");
        let free = lane_lease_ends(None, "a");
        assert(own && !other && !free); // checks lane_lease_end_rule with unfinished_settlement_client::another_commands_lease_stays in unfinished_settlement::another_commands_lease_stays
    }

    pub fn a_budget_names_one_exact_turn(turn: u64, generation: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let interrupted = BudgetedTurn { owner: "a", agent: "a", turn: Some(3), generation: Some(2) };
        let same = budget_names_turn(BudgetedTurn { owner: "a", agent: "a", turn: Some(turn), generation: Some(generation) }, interrupted);
        let owner = budget_names_turn(BudgetedTurn { owner: "b", agent: "a", turn: Some(3), generation: Some(2) }, interrupted);
        let agent = budget_names_turn(BudgetedTurn { owner: "a", agent: "b", turn: Some(3), generation: Some(2) }, interrupted);
        assert(same == (turn == 3 && generation == 2) && !owner && !agent); // checks budgeted_turn_rule with unfinished_settlement_client::a_budget_names_one_exact_turn in unfinished_settlement::a_budget_names_one_exact_turn
    }

    pub fn an_absent_number_equals_only_an_absent_one(number: u64) {
        let both = same_number(Some(number), Some(4));
        let absent = same_number(None, None);
        let left = same_number(Some(number), None);
        let right = same_number(None, Some(number));
        assert(both == (number == 4) && absent && !left && !right); // checks same_number_rule with unfinished_settlement_client::an_absent_number_equals_only_an_absent_one in unfinished_settlement::an_absent_number_equals_only_an_absent_one
    }
}
