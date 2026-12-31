use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const READBACK_SECONDS: u64 = 2;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CommandReadback<'a, T> {
    pub id_field: &'static str,
    pub id: &'a str,
    pub causal: bool,
    pub operation_time: Option<T>,
    pub seconds: u64,
}

// Rule — Read the original command causally, preserving an optional prior
// operation time and the two-second query budget.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures settlement_readback_plan_result(id, operation_time, plan)))]
pub fn readback_plan<T>(id: &str, operation_time: Option<T>) -> CommandReadback<'_, T> {
    CommandReadback {
        id_field: "_id",
        id,
        causal: true,
        operation_time,
        seconds: READBACK_SECONDS,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SettlementEvidence<'a, Receipt, Dispatch> {
    pub revision: u64,
    pub receipt: &'a Receipt,
    pub dispatch: &'a Dispatch,
}

// Rule — Only the same receipt and dispatch, at a nonregressing terminal revision,
// can confirm a settlement by readback.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires
        forall |left: &'a Receipt, right: &'a Receipt| #[trigger] same_receipt.requires((left, right)),
        forall |left: &'a Dispatch, right: &'a Dispatch| #[trigger] same_dispatch.requires((left, right)),
    ensures settled_readback_result(status, observed, expected, same_receipt, same_dispatch, matches),
))]
pub fn matches_settlement<
    'a,
    Receipt,
    Dispatch,
    MatchReceipt: Fn(&'a Receipt, &'a Receipt) -> bool,
    MatchDispatch: Fn(&'a Dispatch, &'a Dispatch) -> bool,
>(
    status: AgentResponseStatus,
    observed: &SettlementEvidence<'a, Receipt, Dispatch>,
    expected: &SettlementEvidence<'a, Receipt, Dispatch>,
    same_receipt: MatchReceipt,
    same_dispatch: MatchDispatch,
) -> bool {
    status.is_terminal()
        && observed.revision >= expected.revision
        && same_receipt(observed.receipt, expected.receipt)
        && same_dispatch(observed.dispatch, expected.dispatch)
}
