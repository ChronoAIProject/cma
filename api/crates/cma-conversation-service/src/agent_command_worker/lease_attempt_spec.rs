verus! {

pub open spec fn lease_attempt_budget_rule(
    remaining: u128, bound: u128, budget: LeaseAttemptBudget,
) -> bool {
    match budget {
        LeaseAttemptBudget::Expired => remaining == 0,
        LeaseAttemptBudget::Remaining => 0 < remaining < bound,
        LeaseAttemptBudget::Configured => remaining > 0 && bound <= remaining,
    }
}

pub open spec fn lease_reply_action_rule<Error>(
    observed: &LeaseReply<Error>, previous: u32, action: &LeaseReplyAction<Error>,
) -> bool {
    match action {
        LeaseReplyAction::ReadConfirmedClock => observed is Confirmed,
        LeaseReplyAction::Retry { reason, failures } =>
            observed matches LeaseReply::Transient(original) && reason == original
                && *failures as int == vstd::math::min(previous as int + 1, u32::MAX as int),
        LeaseReplyAction::Abort(error) => observed matches LeaseReply::Refused(original)
            && error == original,
    }
}

pub open spec fn lease_retry_warning_rule(failures: u32, warn: bool) -> bool {
    warn <==> failures as nat == 1
}

}
