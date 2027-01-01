use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_core_store::agent_commands::settlement_readback::rules::{
    matches_settlement, readback_plan, settled_readback_result, settlement_readback_single_answers,
    SettlementEvidence,
};
use vstd::prelude::*;

verus! {

fn settlement_readback_uses_the_same_command_and_prior_time(id: &str, time: Option<u64>) {
    let plan = readback_plan(id, time);
    assert(plan.id_field@ == "_id"@ && plan.id@ == id@ && plan.causal && plan.operation_time == time && plan.seconds == 2); // checks settlement_readback_plan_result with settlement_readback_uses_the_same_command_and_prior_time in settlement_readback::command_readback_preserves_the_optional_operation_time
}

fn equal(left: &u64, right: &u64) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn settlement_readback_requires_exact_terminal_evidence(
    status: AgentResponseStatus,
    revision: u64,
    receipt: u64,
    dispatch: u64,
) {
    let original_receipt = 7;
    let original_dispatch = 12;
    let observed = SettlementEvidence { revision, receipt: &receipt, dispatch: &dispatch };
    let expected = SettlementEvidence {
        revision: 4, receipt: &original_receipt, dispatch: &original_dispatch,
    };
    let settled = matches_settlement(status, &observed, &expected, equal, equal);
    assert(settled == ((status is Completed || status is Failed || status is Cancelled) && revision >= 4 && receipt == 7 && dispatch == 12)); // checks settled_readback_result with settlement_readback_requires_exact_terminal_evidence in settlement_readback::terminal_readback_preserves_both_identities_and_the_revision
}

proof fn settlement_has_one_answer<
    'a,
    R,
    D,
    Receipt: Fn(&'a R, &'a R) -> bool,
    Dispatch: Fn(&'a D, &'a D) -> bool,
>(
    status: AgentResponseStatus,
    observed: &SettlementEvidence<'a, R, D>,
    expected: &SettlementEvidence<'a, R, D>,
    receipt: Receipt,
    dispatch: Dispatch,
    one: bool,
    other: bool,
)
    requires settlement_readback_single_answers(status, observed, expected, receipt, dispatch),
        settled_readback_result(status, observed, expected, receipt, dispatch, one),
        settled_readback_result(status, observed, expected, receipt, dispatch, other),
    ensures one == other,
{
}

fn vague_receipt_or_dispatch_is_refused_when_reached() {
    let receipt = 7u64;
    let dispatch = 12u64;
    let evidence = SettlementEvidence { revision: 4, receipt: &receipt, dispatch: &dispatch };
    let vague = |left: &u64, right: &u64| -> (same: bool) ensures true { false };
    let mismatch = |left: &u64, right: &u64| -> (same: bool) ensures !same { false };
    assert(vague.ensures((&receipt, &receipt), true) && vague.ensures((&receipt, &receipt), false));
    assert(vague.ensures((&dispatch, &dispatch), true) && vague.ensures((&dispatch, &dispatch), false));
    assert(!settlement_readback_single_answers(AgentResponseStatus::Completed, &evidence, &evidence, vague, equal));
    assert(!settlement_readback_single_answers(AgentResponseStatus::Completed, &evidence, &evidence, equal, vague));
    assert(settlement_readback_single_answers(AgentResponseStatus::Completed, &evidence, &evidence, mismatch, vague));
}

}
