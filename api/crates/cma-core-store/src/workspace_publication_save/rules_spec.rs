verus! {

pub open spec fn save_retry_stage_rule(facts: &SaveRetryFacts<'_>, stage: Option<&str>) -> bool {
    let first_pin = facts.current_status@ == facts.target_status@
        && (facts.current_is_initial, facts.current_execution, facts.target_execution)
            == (facts.target_is_initial, false, true);
    &&& (stage is Some <==> facts.retry_enabled && facts.renews_ordinary_work
        && facts.creates_workspace && !facts.has_prepare_recovery)
    &&& (stage matches Some(label) ==> (
        (label@ == "pre_effect_pin"@ <==> first_pin)
        && (label@ == "workspace_save"@ <==> !first_pin)
    ))
}

}
