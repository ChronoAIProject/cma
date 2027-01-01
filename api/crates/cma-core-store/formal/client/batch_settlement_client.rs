use cma_core_store::agent_commands::batch_settlement::rules::{budget_may_exist, reservation_is_released, retirement_is_valid};
use vstd::prelude::*;

verus! {
    pub fn a_retirement_needs_its_operation_and_a_later_cutoff(has_operation: bool, readable_time: bool, cutoff: u64, in_turn: bool) {
        let valid = retirement_is_valid(has_operation, readable_time, cutoff, 5, in_turn);
        assert(valid == (has_operation && readable_time && cutoff >= 5 && (cutoff != 5 || !in_turn))); // checks valid_retirement_rule with batch_settlement_client::a_retirement_needs_its_operation_and_a_later_cutoff in batch_settlement::a_retirement_needs_its_operation_and_a_later_cutoff
    }

    pub fn only_rows_that_were_read_rule_a_budget_out() {
        let unread = budget_may_exist(None);
        let found = budget_may_exist(Some(true));
        let missing = budget_may_exist(Some(false));
        assert(unread && found && !missing); // checks possible_budget_rule with batch_settlement_client::only_rows_that_were_read_rule_a_budget_out in batch_settlement::only_rows_that_were_read_rule_a_budget_out
    }

    pub fn a_sent_command_keeps_its_reservation(sent: bool) {
        let unread = reservation_is_released(sent, None);
        let found = reservation_is_released(sent, Some(true));
        let missing = reservation_is_released(sent, Some(false));
        assert(unread == !sent && found == !sent && !missing); // checks released_reservation_rule with batch_settlement_client::a_sent_command_keeps_its_reservation in batch_settlement::a_sent_command_keeps_its_reservation
    }
}
