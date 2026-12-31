verus! {

pub open spec fn open_reply_claim_plan_rule(sandbox: &str, plan: &ClaimPlan<'_>) -> bool {
    &&& plan.sandbox.0@ == "_id"@
    &&& plan.sandbox.1@ == sandbox@
    &&& plan.status.0@ == "status"@
    &&& plan.status.1@ == "active"@
    &&& plan.absent.0@ == "staging_open_reply_loss_claimed"@
    &&& plan.absent.1@ == "$exists"@
    &&& !plan.absent.2
    &&& plan.update.0@ == "$set"@
    &&& plan.update.1@ == plan.absent.0@
    &&& plan.update.2
    &&& plan.timeout_seconds == 2
}

pub open spec fn open_reply_claim_ack_rule(modified: Option<u64>, result: ClaimAcknowledgement) -> bool {
    &&& (result is Claimed) <==> modified == Some(1)
    &&& (result is Unconfirmed) <==> modified is None
}

} // verus!
