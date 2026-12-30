verus! {

pub open spec fn outcome_result(evidence: Evidence, result: Outcome) -> bool {
    let stale = evidence is Stale;
    let discard = evidence matches Evidence::Discard { confirmed } && confirmed;
    let receipt = evidence is Receipt;
    let complete = evidence matches Evidence::Receipt { valid } && valid;
    &&& (result is Stale <==> stale)
    &&& (result is Discarded <==> discard)
    &&& (result is Complete <==> complete)
    &&& (result is InvalidReceipt <==> receipt && !complete)
    &&& (result is Unavailable <==> !stale && !discard && !receipt)
}

pub open spec fn publication_result<W, E>(
    outcome: Outcome, constructed: Result<Option<W>, E>, result: Publication<W, E>,
) -> bool {
    let stale = outcome is Stale;
    let failed = constructed is Err;
    let discard = outcome is Discarded && failed;
    let ready = outcome is Complete && constructed matches Ok(Some(_));
    &&& (result is Conflict <==> stale)
    &&& (result is Discard <==> discard)
    &&& (result is Ready <==> ready)
    &&& (result is RetryUnavailable <==> failed && !stale && !discard)
    &&& (result is RetryInvalidReceipt <==> !failed && !stale && !ready)
    &&& (result matches Publication::Ready(workspace) ==> constructed == Ok(Some(workspace)))
    &&& (result matches Publication::Discard(error) ==> constructed == Err(error))
    &&& (result matches Publication::RetryUnavailable(error) ==> constructed == Err(error))
}

pub open spec fn construction_input_result<R, E>(
    outcome: Outcome, reply: Result<R, E>, result: Result<Option<R>, E>,
) -> bool {
    &&& (result is Err <==> reply is Err)
    &&& (result matches Err(error) ==> reply == Err(error))
    &&& (result matches Ok(Some(response)) ==> outcome is Complete && reply == Ok(response))
    &&& (result == Ok(None) <==> reply is Ok && !(outcome is Complete))
}

pub open spec fn startup_ready_action_result(
    receipt: AgentStartupPublication, action: StartupReadyAction,
) -> bool {
    &&& (action is ActivateThenNotify <==> receipt is Committed)
    &&& (action is Activate <==> receipt is Replayed)
    &&& (action is ReportAborted <==> receipt is KnownAborted)
    &&& (action is ReportUnresolved <==> receipt is Unresolved)
    &&& (action is StaleFence <==> receipt is StaleFence)
    &&& (action is Superseded <==> receipt is Superseded)
}

}
