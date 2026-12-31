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

pub open spec fn funding_check_rule<F, M>(
    required: bool,
    funding: Option<&F>,
    message: Option<&M>,
    result: FundingCheck<'_, F, M>,
) -> bool {
    match result {
        FundingCheck::Skip => !required && message is None,
        FundingCheck::Unsupported => (required && message is None) || (message is Some && funding is None),
        FundingCheck::Check { funding: selected_port, message: admitted } =>
            funding == Some(selected_port) && message == Some(admitted),
    }
}

}
