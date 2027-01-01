verus! {

pub open spec fn settlement_readback_plan_result<T>(
    id: &str, operation_time: Option<T>, plan: CommandReadback<'_, T>,
) -> bool {
    &&& plan.id_field@ == "_id"@
    &&& plan.id@ == id@
    &&& plan.causal
    &&& plan.operation_time == operation_time
    &&& plan.seconds == 2
}

#[verifier::prophetic]
pub open spec fn settlement_readback_single_answers<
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
    let publishable = status is Completed || status is Failed || status is Cancelled;
    let receipt = (observed.receipt, expected.receipt);
    let dispatch = (observed.dispatch, expected.dispatch);
    (publishable && observed.revision >= expected.revision) ==> {
        &&& same_receipt.requires(receipt)
        &&& (same_receipt.ensures(receipt, true) != same_receipt.ensures(receipt, false))
        &&& (same_receipt.ensures(receipt, true) ==> (
            same_dispatch.requires(dispatch)
                && (same_dispatch.ensures(dispatch, true) != same_dispatch.ensures(dispatch, false))
        ))
    }
}

#[verifier::prophetic]
pub open spec fn settled_readback_result<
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
    matches: bool,
) -> bool {
    let publishable = status is Completed || status is Failed || status is Cancelled;
    if !publishable || observed.revision < expected.revision {
        !matches
    } else {
        let receipt = (observed.receipt, expected.receipt);
        let dispatch = (observed.dispatch, expected.dispatch);
        (same_receipt.ensures(receipt, false) && !matches)
            || (same_receipt.ensures(receipt, true) && same_dispatch.ensures(dispatch, matches))
    }
}

}
