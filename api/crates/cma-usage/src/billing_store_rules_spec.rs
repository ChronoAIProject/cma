verus! {

pub open spec fn billing_claim_write_rule(matched: u64, applied: bool) -> bool {
    applied <==> matched == 1
}

pub open spec fn billing_finish_rule(error: Option<&str>, plan: &FinishPlan) -> bool {
    match plan.error {
        FinishError::Clear => error is None && plan.delivered,
        FinishError::RetainOrRecord { uncertain, received } =>
            (error matches Some(original) && received@ == original@)
            && uncertain@ == "provider_outcome_unknown"@ && !plan.delivered,
    }
}

pub open spec fn billing_begin_rule(sending: bool, marker: Option<&str>) -> bool {
    match marker {
        Some(value) => sending && value@ == "provider_outcome_unknown"@,
        None => !sending,
    }
}

}
