verus! {

pub open spec fn archive_budget_census_rule(plan: BudgetCensus) -> bool {
    &&& plan.collection@ == "model_budget_reservations"@
    &&& plan.timeout_seconds == 30
    &&& plan.key_field@ == "_id"@
    &&& plan.utc_seconds@ == r"(?:[0-9]{4}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12][0-9]|3[01])|(?:0[469]|11)-(?:0[1-9]|[12][0-9]|30)|02-(?:0[1-9]|1[0-9]|2[0-8]))|(?:[0-9]{2}(?:0[48]|[2468][048]|[13579][26])|(?:[02468][048]|[13579][26])00)-02-29)T(?:[01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z"@
    &&& plan.shapes@[0].pattern@ == "^owner:.+$"@
    &&& (plan.shapes@[0].support is Key)
    &&& plan.shapes@[1].pattern@ == "^command:.+$"@
    &&& (plan.shapes@[1].support matches BudgetSupport::AgentField(field) && field@ == "record.agent_id"@)
    &&& plan.shapes@[2].pattern@ == "^turn:[^:]+:[0-9]+$"@
    &&& (plan.shapes@[2].support matches BudgetSupport::AgentField(field) && field@ == "record.agent_id"@)
    &&& plan.shapes@[3].pattern@ == "^request:[^:]+:.+$"@
    &&& (plan.shapes@[3].support matches BudgetSupport::AgentField(field) && field@ == "record.hold.scope.agent_id"@)
    &&& plan.shapes@[4].pattern@ == "^request-turn:[^:]+:[0-9]+$"@
    &&& (plan.shapes@[4].support is Key)
    &&& plan.shapes@[5].pattern@ == r"\Aplatform-counter:(?:0|[1-9][0-9]{0,18}):(?:[0-9]|1[0-5])\z"@
    &&& (plan.shapes@[5].support is SignedCounter)
    &&& plan.shapes@[6].pattern@ == r"\Astop:[^:]+:[0-9]+\z"@
    &&& (plan.shapes@[6].support is ScalarStop)
    &&& plan.shapes@[7].pattern@ == r"\Aplatform:"@
    &&& (plan.shapes@[7].support is PlatformTime)
    &&& plan.shapes@[8].pattern@ == r"\Aobservation:cloud:"@
    &&& (plan.shapes@[8].support is CloudObservation)
}

pub open spec fn archive_budget_counter_rule(key: CounterKey) -> bool {
    &&& key.key_expression@ == "$_id"@
    &&& key.string_type@ == "string"@
    &&& key.separator@ == ":"@
    &&& key.seconds_index == 1
    &&& key.integer_type@ == "long"@
}

pub open spec fn archive_budget_known_rule(unknown_shape_seen: bool, known: bool) -> bool {
    &&& known == !unknown_shape_seen
}

}
