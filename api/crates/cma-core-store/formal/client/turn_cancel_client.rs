use cma_core_store::agent_commands::turn_cancel::rules::{
    cancel_presence, cancel_receipt_holds, outcome_presence, response_state, stop_outcome_holds, stop_was_requested,
    target_state, AgentOperation, CancelPresence, CancelReceipt, CompletedStop, CurrentTarget, OutcomePresence,
    ResponseState, StopCommand, StopOutcome, StopTarget, StoredStop, TargetState,
};
use vstd::prelude::*;

verus! {
    pub fn an_outcome_without_a_receipt_is_corrupt(outcome: bool, recheck: bool) {
        let receipt = cancel_presence(true, outcome, recheck);
        let bare = cancel_presence(false, outcome, recheck);
        assert(receipt == CancelPresence::Read && (bare == CancelPresence::Corrupt) == (outcome || recheck) && (bare == CancelPresence::Without) == (!outcome && !recheck)); // checks cancel_presence_rule with turn_cancel_client::an_outcome_without_a_receipt_is_corrupt in turn_cancel::an_outcome_without_a_receipt_is_corrupt
    }

    pub fn a_receipt_names_its_own_command(interrupt: bool, fence: u64, turn: u64, generation: u64, sent: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let stop = StopCommand { interrupt, op_key: "a", deadline: "a", turn: 7, dispatched_generation: Some(sent) };
        let receipt = CancelReceipt { op_key: Some("a"), deadline: Some("a"), fence, turn, generation };
        let own = cancel_receipt_holds(receipt, stop);
        let waiting = cancel_receipt_holds(CancelReceipt { op_key: Some("a"), deadline: Some("a"), fence: 1, turn: 7, generation: 3 }, StopCommand { interrupt: true, op_key: "a", deadline: "a", turn: 7, dispatched_generation: None });
        let key = cancel_receipt_holds(CancelReceipt { op_key: Some("b"), deadline: Some("a"), fence: 1, turn: 7, generation: 3 }, stop);
        let deadline = cancel_receipt_holds(CancelReceipt { op_key: Some("a"), deadline: Some("b"), fence: 1, turn: 7, generation: 3 }, stop);
        let unnamed = cancel_receipt_holds(CancelReceipt { op_key: None, deadline: None, fence: 1, turn: 7, generation: 3 }, stop);
        assert(own == (interrupt && fence > 0 && turn == 7 && generation > 0 && generation == sent) && waiting && !key && !deadline && !unnamed); // checks cancel_receipt_rule with turn_cancel_client::a_receipt_names_its_own_command in turn_cancel::a_receipt_names_its_own_command
    }

    pub fn only_a_completed_stop_holds_an_outcome(stored: bool, readable: bool) {
        let completed = outcome_presence(true, stored, readable);
        let open = outcome_presence(false, stored, readable);
        assert((completed == OutcomePresence::Read) == readable && (completed == OutcomePresence::Missing) == !readable && (open == OutcomePresence::Unexpected) == stored && (open == OutcomePresence::Without) == !stored); // checks outcome_presence_rule with turn_cancel_client::only_a_completed_stop_holds_an_outcome in turn_cancel::only_a_completed_stop_holds_an_outcome
    }

    pub fn an_outcome_follows_everything_the_stop_has_seen(fence: u64, cutoff: u64, turn: u64, generation: u64, readable_time: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let stop = CompletedStop { op_key: "a", turn: 7, generation: 3, received_at: 8, dispatched_at: Some(9), observed_at: Some(10) };
        let own = stop_outcome_holds(StopOutcome { op_key: Some("a"), fence, cutoff, turn, generation, readable_time }, stop);
        let early = stop_outcome_holds(StopOutcome { op_key: Some("a"), fence: 1, cutoff, turn: 7, generation: 3, readable_time: true }, CompletedStop { op_key: "a", turn: 7, generation: 3, received_at: 8, dispatched_at: None, observed_at: None });
        let other = stop_outcome_holds(StopOutcome { op_key: Some("b"), fence: 1, cutoff: 11, turn: 7, generation: 3, readable_time: true }, stop);
        let unnamed = stop_outcome_holds(StopOutcome { op_key: None, fence: 1, cutoff: 11, turn: 7, generation: 3, readable_time: true }, stop);
        assert(own == (fence > 0 && cutoff > 10 && turn == 7 && generation == 3 && readable_time) && early == (cutoff > 8) && !other && !unnamed); // checks stop_outcome_rule with turn_cancel_client::an_outcome_follows_everything_the_stop_has_seen in turn_cancel::an_outcome_follows_everything_the_stop_has_seen
    }

    pub fn only_the_confirmed_open_stop_requested_the_end(in_progress: bool, own_response: bool, organization: bool, settled: bool, parked: bool, rechecked: bool, sequence: u64, turn: u64, generation: u64, receipt_generation: u64, interrupt: bool, confirmed: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let operation = AgentOperation { requested_id: "a", agent_owner: "a", agent_created_at: "a", interrupt, confirmed, sequence: 9, fenced_at: "a", turn: 7, generation: 3 };
        let own = stop_was_requested(StoredStop { command_id: "a", agent_created_at: "a", in_progress, own_response, person: if organization { None } else { Some("a") }, settled, parked, rechecked, sequence, fenced_at: "a", turn, generation, receipt_generation }, operation);
        let other = stop_was_requested(StoredStop { command_id: "b", agent_created_at: "a", in_progress: true, own_response: true, person: Some("a"), settled: false, parked: false, rechecked: false, sequence: 9, fenced_at: "a", turn: 7, generation: 3, receipt_generation: 3 }, operation);
        let recreated = stop_was_requested(StoredStop { command_id: "a", agent_created_at: "b", in_progress: true, own_response: true, person: Some("a"), settled: false, parked: false, rechecked: false, sequence: 9, fenced_at: "a", turn: 7, generation: 3, receipt_generation: 3 }, operation);
        let refenced = stop_was_requested(StoredStop { command_id: "a", agent_created_at: "a", in_progress: true, own_response: true, person: Some("a"), settled: false, parked: false, rechecked: false, sequence: 9, fenced_at: "b", turn: 7, generation: 3, receipt_generation: 3 }, operation);
        let stranger = stop_was_requested(StoredStop { command_id: "a", agent_created_at: "a", in_progress: true, own_response: true, person: Some("b"), settled: false, parked: false, rechecked: false, sequence: 9, fenced_at: "a", turn: 7, generation: 3, receipt_generation: 3 }, operation);
        assert(own == (in_progress && own_response && !organization && !settled && !parked && !rechecked && sequence == 9 && turn == 7 && generation == 3 && receipt_generation == 3 && interrupt && confirmed) && !other && !recreated && !refenced && !stranger); // checks requested_stop_rule with turn_cancel_client::only_the_confirmed_open_stop_requested_the_end in turn_cancel::only_the_confirmed_open_stop_requested_the_end
    }

    pub fn a_replaced_runtime_is_reported_before_a_changed_turn(live: bool, generation: u64, turn: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let target = StopTarget { agent_created_at: "a", generation: 3, turn: 7 };
        let current = target_state(target, CurrentTarget { agent_created_at: "a", live, generation: Some(generation), turn: Some(turn) });
        let idle = target_state(target, CurrentTarget { agent_created_at: "a", live: true, generation: Some(3), turn: None });
        let other = target_state(target, CurrentTarget { agent_created_at: "b", live: true, generation: Some(3), turn: Some(7) });
        let stopped = target_state(target, CurrentTarget { agent_created_at: "a", live: true, generation: None, turn: Some(7) });
        assert((current == TargetState::RuntimeReplaced) == (!live || generation != 3) && (current == TargetState::Held) == (live && generation == 3 && turn == 7) && idle == TargetState::TurnChanged && other == TargetState::RuntimeReplaced && stopped == TargetState::RuntimeReplaced); // checks stop_target_rule with turn_cancel_client::a_replaced_runtime_is_reported_before_a_changed_turn in turn_cancel::a_replaced_runtime_is_reported_before_a_changed_turn
    }

    pub fn a_held_target_is_lost_with_its_response(sent_to: u64, ended: bool) {
        let sent = response_state(Some(sent_to), 3, ended);
        let waiting = response_state(None, 3, ended);
        assert((sent == ResponseState::Corrupt) == (sent_to != 3) && (sent == ResponseState::Settled) == (sent_to == 3 && ended) && waiting == ResponseState::Corrupt); // checks stop_response_rule with turn_cancel_client::a_held_target_is_lost_with_its_response in turn_cancel::a_held_target_is_lost_with_its_response
    }
}
