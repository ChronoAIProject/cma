verus! {

pub open spec fn funded_input_available_rule<M>(required: bool, funding: Option<M>, result: bool) -> bool {
    !result <==> required && funding is None
}

pub open spec fn funded_parent_rule(agent_owner: &str, parent_owner: &str, result: bool) -> bool {
    result <==> agent_owner@ == parent_owner@
}

pub open spec fn funding_outcome_rule<E>(evidence: FundingEvidence<E>, readback_detail: Option<&str>, result: FundingOutcome<'_, E>) -> bool {
    match result {
        FundingOutcome::Confirm => evidence is Finished,
        FundingOutcome::RefuseBeforeWrite(detail) => evidence is NotStarted && match readback_detail {
            Some(original) => detail@ == original@,
            None => detail@ == "the model gateway did not admit the funded request"@,
        },
        FundingOutcome::Reconcile(error) => readback_detail is None && evidence == FundingEvidence::ReadbackFailed(error),
        FundingOutcome::Ambiguous => readback_detail is Some && evidence is ReadbackFailed,
    }
}

}
