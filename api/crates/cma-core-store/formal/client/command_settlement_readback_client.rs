use cma_core_store::command_settlement_readback::rules::{readback_order, settled_readback_matches};
use vstd::prelude::*;

verus! {
    fn check_evidence(terminal: bool, revision: u64, expected: u64, receipt: bool, dispatch: bool) {
        let foreign_dispatch = settled_readback_matches(true, 8, 8, true, false);
        assert(!foreign_dispatch); // checks settled_readback_rule with command_settlement_readback_client::check_evidence in command_settlement_readback::majority_readback_requires_exact_receipt_dispatch_and_terminal_status
        let retained = settled_readback_matches(true, 9, 8, true, true);
        assert(retained);
        if settled_readback_matches(terminal, revision, expected, receipt, dispatch) {
            assert(terminal && receipt && dispatch && revision >= expected);
        }
    }

    fn check_order(key: &str) {
        let (_, request) = readback_order("cmd_recorded");
        assert(request.command_id@ == "cmd_recorded"@); // checks settled_readback_order_rule with command_settlement_readback_client::check_order in command_settlement_readback::starts_causal_session_before_reading_the_same_command
        let (_, generic) = readback_order(key);
        assert(generic.command_id@ == key@);
    }
}
